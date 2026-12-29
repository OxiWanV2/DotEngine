use std::array::from_fn;

use bytemuck::{Pod, Zeroable};
use dot_core::noise::{self, Wide};
use glam::Vec3;
use pulp::Arch;

pub const REGISTERS: usize = 32;
pub const MAX_INSTRUCTIONS: usize = 256;
/// Registres remplis avant l'exécution : position, normale, couleur du point, puis tirage,
/// courbure et tirage du point d'origine, enfin place dans ce point.
pub(crate) const INPUTS: usize = 5;
pub(crate) const OUTPUTS: usize = 4;
/// Étale le bruit pour qu'il occupe à peu près tout l'intervalle `[0, 1]`.
const NOISE_GAIN: f32 = 0.7;

macro_rules! opcodes {
    ($($name:ident = $wgsl:literal),* $(,)?) => {
        #[repr(u8)]
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub(crate) enum Op { $($name),* }

        impl Op {
            /// Chaque opération et son écriture en WGSL.
            pub(crate) const ALL: &'static [(Op, &'static str)] = &[$((Op::$name, $wgsl)),*];
        }
    };
}

opcodes! {
    Constant = "",
    Pick = "vec3f($a[min($x, 2u)])",
    Join = "vec3f($a.x, $b.x, $c.x)",
    Add = "$a + $b",
    Sub = "$a - $b",
    Mul = "$a * $b",
    Div = "$a / nonzero($b)",
    Min = "min($a, $b)",
    Max = "max($a, $b)",
    Pow = "pow(max($a, vec3f(1.0e-6)), $b)",
    Step = "select(vec3f(0.0), vec3f(1.0), $b >= $a)",
    Mod = "modulo($a, $b)",
    Abs = "abs($a)",
    Floor = "floor($a)",
    Fract = "$a - floor($a)",
    Sqrt = "sqrt(max($a, vec3f(0.0)))",
    Sin = "sin($a)",
    Cos = "cos($a)",
    Mix = "$a + ($b - $a) * $c",
    Smoothstep = "ease($a, $b, $c)",
    Dot = "vec3f(dot($a, $b))",
    Length = "vec3f(length($a))",
    Normalize = "$a / max(length($a), 1.0e-6)",
    Noise = "vec3f(clamp(0.5 + 0.7 * fbm($a, $x, 0u), 0.0, 1.0))",
    Ridges = "vec3f(ridges($a, $x, 0u))",
    Cells = "gaps(cells($a, 0u))",
    Turbulence = "vec3f(noise($a, 11u), noise($a, 23u), noise($a, 37u))",
    Output = "$a",
}

impl Op {
    /// Coût relatif, dominé par le nombre de cases de bruit visitées.
    pub fn cost(self, extra: u8) -> u32 {
        match self {
            Op::Constant | Op::Output => 0,
            Op::Noise | Op::Ridges => 6 * u32::from(extra),
            Op::Turbulence => 18,
            Op::Cells => 20,
            _ => 1,
        }
    }

    /// Applique l'opération à une seule prise.
    pub fn apply(self, args: [Vec3; 3], extra: u8) -> Vec3 {
        let [a, b, c] = args.map(|arg| arg.to_array().map(|part| [part]));
        Vec3::from_array(self.apply_wide::<1>([&a, &b, &c], extra).map(|[part]| part))
    }

    /// Applique l'opération à plusieurs prises à la fois.
    #[inline(always)]
    fn apply_wide<const N: usize>(self, [a, b, c]: [&Wide<N>; 3], extra: u8) -> Wide<N> {
        match self {
            Op::Constant | Op::Output => *a,
            Op::Pick => [a[usize::from(extra).min(2)]; 3],
            Op::Join => [a[0], b[1], c[2]],
            Op::Add => each(|x, i| a[x][i] + b[x][i]),
            Op::Sub => each(|x, i| a[x][i] - b[x][i]),
            Op::Mul => each(|x, i| a[x][i] * b[x][i]),
            Op::Div => each(|x, i| a[x][i] / nonzero(b[x][i])),
            Op::Min => each(|x, i| a[x][i].min(b[x][i])),
            Op::Max => each(|x, i| a[x][i].max(b[x][i])),
            Op::Pow => each(|x, i| a[x][i].max(1.0e-6).powf(b[x][i])),
            Op::Step => each(|x, i| if b[x][i] >= a[x][i] { 1.0 } else { 0.0 }),
            Op::Mod => each(|x, i| {
                // Pour un très grand `a`, l'arrondi seul dépasserait le diviseur.
                let (a, b) = (a[x][i], nonzero(b[x][i]));
                (a - b * (a / b).floor()).max(-b.abs()).min(b.abs())
            }),
            Op::Abs => each(|x, i| a[x][i].abs()),
            Op::Floor => each(|x, i| a[x][i].floor()),
            Op::Fract => each(|x, i| a[x][i] - a[x][i].floor()),
            Op::Sqrt => each(|x, i| a[x][i].max(0.0).sqrt()),
            Op::Sin => each(|x, i| a[x][i].sin()),
            Op::Cos => each(|x, i| a[x][i].cos()),
            Op::Mix => each(|x, i| a[x][i] + (b[x][i] - a[x][i]) * c[x][i]),
            Op::Smoothstep => each(|x, i| {
                let t = (c[x][i] - a[x][i]) / nonzero(b[x][i] - a[x][i]);
                let t = saturate(t);
                t * t * (3.0 - 2.0 * t)
            }),
            Op::Dot => [dot(a, b); 3],
            Op::Length => [dot(a, a).map(f32::sqrt); 3],
            Op::Normalize => {
                let length = dot(a, a).map(|square| square.sqrt().max(1.0e-6));
                each(|x, i| a[x][i] / length[i])
            }
            Op::Noise => {
                let value = noise::fbm_wide(a, extra.into(), 0);
                [value.map(|value| saturate(0.5 + NOISE_GAIN * value)); 3]
            }
            Op::Ridges => [noise::ridges_wide(a, extra.into(), 0); 3],
            Op::Cells => {
                let [first, second, identity] = noise::cells_wide(a, 0);
                [first, from_fn(|i| second[i] - first[i]), identity]
            }
            Op::Turbulence => [11, 23, 37].map(|seed| noise::noise_wide(a, seed)),
        }
    }
}

#[inline(always)]
fn each<const N: usize>(value: impl Fn(usize, usize) -> f32) -> Wide<N> {
    from_fn(|axis| from_fn(|lane| value(axis, lane)))
}

#[inline(always)]
fn dot<const N: usize>(a: &Wide<N>, b: &Wide<N>) -> [f32; N] {
    from_fn(|i| a[0][i] * b[0][i] + a[1][i] * b[1][i] + a[2][i] * b[2][i])
}

/// Ramène entre 0 et 1, et un NaN à zéro, ce que `clamp` ne ferait pas.
#[allow(clippy::manual_clamp)]
#[inline(always)]
fn saturate(x: f32) -> f32 {
    x.max(0.0).min(1.0)
}

#[inline(always)]
fn nonzero(x: f32) -> f32 {
    if x.abs() < 1.0e-6 { 1.0e-6f32.copysign(x) } else { x }
}

/// Instruction telle que le GPU la lit. Le premier mot porte l'opération, le registre de
/// destination et deux arguments ; les suivants, une constante ou le reste des arguments.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
pub struct Instruction(pub [u32; 4]);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Decoded {
    pub op: Op,
    pub target: usize,
    pub args: [usize; 3],
    pub extra: u8,
    pub constant: Vec3,
}

impl Instruction {
    pub(crate) fn constant(target: u8, value: Vec3) -> Self {
        let [x, y, z] = value.to_array().map(f32::to_bits);
        Self([Op::Constant as u32 | u32::from(target) << 8, x, y, z])
    }

    pub(crate) fn new(op: Op, target: u8, [a, b, c]: [u8; 3], extra: u8) -> Self {
        let head = [op as u8, target, a, b];
        Self([u32::from_le_bytes(head), u32::from(c) | u32::from(extra) << 8, 0, 0])
    }

    pub(crate) fn decode(&self) -> Decoded {
        let [op, target, a, b] = self.0[0].to_le_bytes();
        let op = Op::ALL.get(usize::from(op)).map_or(Op::Constant, |(op, _)| *op);
        let [c, extra, ..] = self.0[1].to_le_bytes();
        let index = |register: u8| usize::from(register) % REGISTERS;
        Decoded {
            op,
            target: index(target),
            args: [index(a), index(b), index(c)],
            extra,
            constant: Vec3::from_array([self.0[1], self.0[2], self.0[3]].map(f32::from_bits)),
        }
    }
}

/// Endroit où une règle est évaluée.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Site {
    pub position: Vec3,
    pub normal: Vec3,
    /// Couleur d'origine du point, en sRVB entre zéro et un.
    pub base: Vec3,
    /// Valeur propre au point, dans `[0, 1)`.
    pub random: f32,
    /// Positive sur une arête, négative dans un creux.
    pub curvature: f32,
    /// Valeur propre au point posé par l'auteur, commune à tous les détails qui en sont tirés.
    pub piece: f32,
    /// Place dans ce point, de -1 à 1 selon x et y. Zéro pour le point lui-même.
    pub spot: Vec3,
}

/// Résultat d'une règle, ramené dans des bornes sûres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Painted {
    pub color: Vec3,
    pub height: f32,
    /// Multiplie la taille du point.
    pub size: f32,
    /// Probabilité que le point existe.
    pub density: f32,
    pub roughness: f32,
    pub metallic: f32,
    pub emission: f32,
    pub translucency: f32,
}

/// Règle compilée : une suite d'instructions sans saut, donc de durée connue d'avance.
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub(crate) full: Vec<Instruction>,
    pub(crate) relief: Vec<Instruction>,
    pub(crate) moves: bool,
    pub(crate) pierces: bool,
    pub(crate) cost: u32,
}

impl Program {
    /// Instructions complètes, puis celles qui ne calculent que la hauteur.
    pub fn instructions(&self) -> (&[Instruction], &[Instruction]) {
        (&self.full, &self.relief)
    }

    fn reads(&self, test: impl Fn(&Decoded) -> bool) -> bool {
        self.full.iter().map(Instruction::decode).any(|one| one.op != Op::Constant && test(&one))
    }

    pub fn uses_curvature(&self) -> bool {
        self.reads(|one| one.op == Op::Pick && one.args[0] == 3 && one.extra == 1)
    }

    /// La règle dessine dans chaque point au lieu de couvrir une surface : elle se sert de
    /// `piece` ou de `spot`.
    pub fn draws_dots(&self) -> bool {
        self.reads(|one| {
            one.args.contains(&4) || (one.op == Op::Pick && one.args[0] == 3 && one.extra == 2)
        })
    }

    /// La règle déplace des points le long de la normale.
    pub fn moves(&self) -> bool {
        self.moves
    }

    /// La règle laisse des vides dans la surface.
    pub fn pierces(&self) -> bool {
        self.pierces
    }

    pub fn cost(&self) -> u32 {
        self.cost
    }

    pub fn paint(&self, site: &Site) -> Painted {
        let [painted] = self.paint_many(&[*site]);
        painted
    }

    /// Évalue plusieurs prises à la fois, bien plus vite que l'une après l'autre.
    pub fn paint_many<const N: usize>(&self, sites: &[Site; N]) -> [Painted; N] {
        let [color, shape, light, last] = execute(&self.full, sites);
        let tidy = |value: f32, low: f32, high: f32| {
            if value.is_finite() { value.clamp(low, high) } else { low.max(0.0) }
        };
        from_fn(|i| Painted {
            color: Vec3::from_array(color.map(|part| tidy(part[i], 0.0, 1.0))),
            height: tidy(shape[0][i], -MAX_HEIGHT, MAX_HEIGHT),
            size: tidy(shape[1][i], 0.05, 8.0),
            density: tidy(shape[2][i], 0.0, 1.0),
            roughness: tidy(light[0][i], 0.0, 1.0),
            metallic: tidy(light[1][i], 0.0, 1.0),
            emission: tidy(light[2][i], 0.0, MAX_EMISSION),
            translucency: tidy(last[0][i], 0.0, 1.0),
        })
    }

    pub fn height(&self, site: &Site) -> f32 {
        let height = execute(&self.relief, &[*site])[1][0][0];
        if height.is_finite() { height.clamp(-MAX_HEIGHT, MAX_HEIGHT) } else { 0.0 }
    }
}

pub(crate) const MAX_HEIGHT: f32 = 1000.0;
pub(crate) const MAX_EMISSION: f32 = 10_000.0;

/// Exécute une règle avec les instructions vectorielles les plus larges du processeur.
fn execute<const N: usize>(code: &[Instruction], sites: &[Site; N]) -> [Wide<N>; OUTPUTS] {
    Arch::new().dispatch(
        #[inline(always)]
        || interpret(code, sites),
    )
}

#[inline(always)]
fn interpret<const N: usize>(code: &[Instruction], sites: &[Site; N]) -> [Wide<N>; OUTPUTS] {
    let spread = |value: fn(&Site) -> Vec3| -> Wide<N> {
        let values = sites.each_ref().map(value);
        each(|axis, lane| values[lane][axis])
    };
    let mut registers = [[[0.0; N]; 3]; REGISTERS];
    registers[0] = spread(|site| site.position);
    registers[1] = spread(|site| site.normal);
    registers[2] = spread(|site| site.base);
    registers[3] = spread(|site| Vec3::new(site.random, site.curvature, site.piece));
    registers[4] = spread(|site| site.spot);
    let mut outputs = [[[0.0; N]; 3]; OUTPUTS];
    for instruction in code {
        let Decoded { op, target, args, extra, constant } = instruction.decode();
        let args = args.map(|index| &registers[index]);
        match op {
            Op::Constant => registers[target] = each(|axis, _| constant[axis]),
            Op::Output => outputs[target % OUTPUTS] = *args[0],
            _ => registers[target] = op.apply_wide(args, extra),
        }
    }
    outputs
}
