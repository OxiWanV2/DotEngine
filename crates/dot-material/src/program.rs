use bytemuck::{Pod, Zeroable};
use dot_core::noise;
use glam::Vec3;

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

    pub fn apply(self, [a, b, c]: [Vec3; 3], extra: u8) -> Vec3 {
        match self {
            Op::Constant | Op::Output => a,
            Op::Pick => Vec3::splat(a[usize::from(extra).min(2)]),
            Op::Join => Vec3::new(a.x, b.x, c.x),
            Op::Add => a + b,
            Op::Sub => a - b,
            Op::Mul => a * b,
            Op::Div => a / nonzero(b),
            Op::Min => a.min(b),
            Op::Max => a.max(b),
            Op::Pow => Vec3::from_array([0, 1, 2].map(|i| a[i].max(1.0e-6).powf(b[i]))),
            Op::Step => Vec3::select(b.cmpge(a), Vec3::ONE, Vec3::ZERO),
            Op::Mod => {
                // Pour un très grand `a`, l'arrondi seul dépasserait le diviseur.
                let (b, reach) = (nonzero(b), nonzero(b).abs());
                (a - b * (a / b).floor()).clamp(-reach, reach)
            }
            Op::Abs => a.abs(),
            Op::Floor => a.floor(),
            Op::Fract => a - a.floor(),
            Op::Sqrt => a.max(Vec3::ZERO).map(f32::sqrt),
            Op::Sin => a.map(f32::sin),
            Op::Cos => a.map(f32::cos),
            Op::Mix => a + (b - a) * c,
            Op::Smoothstep => {
                let t = ((c - a) / nonzero(b - a)).clamp(Vec3::ZERO, Vec3::ONE);
                t * t * (3.0 - 2.0 * t)
            }
            Op::Dot => Vec3::splat(a.dot(b)),
            Op::Length => Vec3::splat(a.length()),
            Op::Normalize => a / a.length().max(1.0e-6),
            Op::Noise => {
                let value = noise::fbm(a, extra.into(), 0);
                Vec3::splat((0.5 + NOISE_GAIN * value).clamp(0.0, 1.0))
            }
            Op::Ridges => Vec3::splat(noise::ridges(a, extra.into(), 0)),
            Op::Cells => {
                let (first, second, identity) = noise::cells(a, 0);
                Vec3::new(first, second - first, identity)
            }
            Op::Turbulence => {
                Vec3::new(noise::noise(a, 11), noise::noise(a, 23), noise::noise(a, 37))
            }
        }
    }
}

fn nonzero(v: Vec3) -> Vec3 {
    v.map(|x| if x.abs() < 1.0e-6 { 1.0e-6f32.copysign(x) } else { x })
}

/// Instruction telle que le GPU la lit. Le premier mot porte l'opération, le registre de
/// destination et deux arguments ; les suivants, une constante ou le reste des arguments.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
pub struct Instruction(pub [u32; 4]);

#[derive(Clone, Copy, Debug)]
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

    pub fn cost(&self) -> u32 {
        self.cost
    }

    pub fn paint(&self, site: &Site) -> Painted {
        let [color, shape, light, last] = execute(&self.full, site);
        let tidy = |value: f32, low: f32, high: f32| {
            if value.is_finite() { value.clamp(low, high) } else { low.max(0.0) }
        };
        Painted {
            color: color.map(|v| tidy(v, 0.0, 1.0)),
            height: tidy(shape.x, -MAX_HEIGHT, MAX_HEIGHT),
            size: tidy(shape.y, 0.05, 8.0),
            density: tidy(shape.z, 0.0, 1.0),
            roughness: tidy(light.x, 0.0, 1.0),
            metallic: tidy(light.y, 0.0, 1.0),
            emission: tidy(light.z, 0.0, MAX_EMISSION),
            translucency: tidy(last.x, 0.0, 1.0),
        }
    }

    pub fn height(&self, site: &Site) -> f32 {
        let height = execute(&self.relief, site)[1].x;
        if height.is_finite() { height.clamp(-MAX_HEIGHT, MAX_HEIGHT) } else { 0.0 }
    }
}

pub(crate) const MAX_HEIGHT: f32 = 1000.0;
pub(crate) const MAX_EMISSION: f32 = 10_000.0;

fn execute(code: &[Instruction], site: &Site) -> [Vec3; OUTPUTS] {
    let mut registers = [Vec3::ZERO; REGISTERS];
    registers[0] = site.position;
    registers[1] = site.normal;
    registers[2] = site.base;
    registers[3] = Vec3::new(site.random, site.curvature, site.piece);
    registers[4] = site.spot;
    let mut outputs = [Vec3::ZERO; OUTPUTS];
    for instruction in code {
        let Decoded { op, target, args, extra, constant } = instruction.decode();
        let args = args.map(|index| registers[index]);
        match op {
            Op::Constant => registers[target] = constant,
            Op::Output => outputs[target % OUTPUTS] = args[0],
            _ => registers[target] = op.apply(args, extra),
        }
    }
    outputs
}
