use glam::Vec3;

use crate::program::{Decoded, INPUTS, Instruction, MAX_HEIGHT, OUTPUTS, Op, Program, REGISTERS};

const WIDE: f32 = 1.0e9;
/// Borne du bruit de gradient, atteinte seulement si tous les gradients s'alignent.
const NOISE_PEAK: f32 = 2.1;

/// Intervalle contenant à coup sûr toutes les valeurs d'un registre.
#[derive(Clone, Copy, Debug)]
struct Range {
    low: Vec3,
    high: Vec3,
}

impl Range {
    const ZERO: Self = Self { low: Vec3::ZERO, high: Vec3::ZERO };

    fn new(low: f32, high: f32) -> Self {
        Self { low: Vec3::splat(low), high: Vec3::splat(high) }
    }

    fn hull(corners: impl IntoIterator<Item = Vec3>) -> Self {
        let empty = Self { low: Vec3::INFINITY, high: Vec3::NEG_INFINITY };
        let all =
            corners.into_iter().fold(empty, |r, v| Self { low: r.low.min(v), high: r.high.max(v) });
        all.tame()
    }

    fn tame(self) -> Self {
        let fix = |v: Vec3, fallback: f32| {
            v.map(|x| if x.is_nan() { fallback } else { x.clamp(-WIDE, WIDE) })
        };
        Self { low: fix(self.low, -WIDE), high: fix(self.high, WIDE) }
    }

    fn map(self, f: impl Fn(Vec3) -> Vec3) -> Self {
        Self::hull([f(self.low), f(self.high)])
    }

    fn each(self, other: Self, f: impl Fn(Vec3, Vec3) -> Vec3) -> Self {
        Self::hull([
            f(self.low, other.low),
            f(self.low, other.high),
            f(self.high, other.low),
            f(self.high, other.high),
        ])
    }

    fn within(self, low: f32, high: f32) -> bool {
        self.low.cmpge(Vec3::splat(low)).all() && self.high.cmple(Vec3::splat(high)).all()
    }

    fn reach(self) -> Vec3 {
        self.low.abs().max(self.high.abs())
    }
}

fn step(op: Op, [a, b, c]: [Range; 3], extra: u8) -> Range {
    let on = |x: Vec3, y: Vec3| op.apply([x, y, Vec3::ZERO], extra);
    match op {
        Op::Constant | Op::Output => a,
        Op::Pick | Op::Floor | Op::Sqrt => a.map(|v| on(v, Vec3::ZERO)),
        Op::Join => Range {
            low: Vec3::new(a.low.x, b.low.x, c.low.x),
            high: Vec3::new(a.high.x, b.high.x, c.high.x),
        },
        Op::Add | Op::Sub | Op::Mul | Op::Min | Op::Max | Op::Pow => a.each(b, on),
        Op::Div => {
            let safe = (b.low.cmpgt(Vec3::ZERO) | b.high.cmplt(Vec3::ZERO)).all();
            if safe { a.each(b, on) } else { Range::new(-WIDE, WIDE) }
        }
        Op::Mod => {
            let reach = b.reach().max_element().max(1.0e-6);
            Range::new(-reach, reach)
        }
        Op::Abs => {
            let across = a.low.cmplt(Vec3::ZERO) & a.high.cmpgt(Vec3::ZERO);
            let folded = a.map(Vec3::abs);
            Range { low: Vec3::select(across, Vec3::ZERO, folded.low), high: folded.high }
        }
        Op::Step | Op::Fract | Op::Smoothstep | Op::Noise | Op::Ridges => Range::new(0.0, 1.0),
        Op::Sin | Op::Cos | Op::Normalize => Range::new(-1.0, 1.0),
        Op::Mix if c.within(0.0, 1.0) => Range::hull([a.low, a.high, b.low, b.high]),
        Op::Mix => {
            let slope = step(Op::Mul, [step(Op::Sub, [b, a, c], 0), c, c], 0);
            step(Op::Add, [a, slope, c], 0)
        }
        Op::Dot => {
            let parts = a.each(b, |x, y| x * y);
            Range::new(parts.low.element_sum(), parts.high.element_sum()).tame()
        }
        Op::Length => Range::new(0.0, a.reach().length()).tame(),
        Op::Cells => Range { low: Vec3::ZERO, high: Vec3::new(1.8, 8.0, 1.0) },
        Op::Turbulence => Range::new(-NOISE_PEAK, NOISE_PEAK),
    }
}

impl Program {
    /// Déplacement maximal que la règle peut produire pour des points compris dans une boîte.
    pub fn max_height(&self, low: Vec3, high: Vec3) -> f32 {
        let mut registers = [Range::ZERO; REGISTERS];
        let inputs: [Range; INPUTS] = [
            Range { low, high },
            Range::new(-1.0, 1.0),
            Range::new(0.0, 1.0),
            Range { low: Vec3::new(0.0, -1.0, 0.0), high: Vec3::ONE },
            Range::new(-1.0, 1.0),
        ];
        registers[..INPUTS].copy_from_slice(&inputs);
        let mut outputs = [Range::ZERO; OUTPUTS];
        for Decoded { op, target, args, extra, constant } in
            self.relief.iter().map(Instruction::decode)
        {
            let args = args.map(|index| registers[index]);
            match op {
                Op::Constant => registers[target] = Range { low: constant, high: constant },
                Op::Output => outputs[target % OUTPUTS] = args[0],
                _ => registers[target] = step(op, args, extra),
            }
        }
        outputs[1].reach().x.min(MAX_HEIGHT)
    }
}
