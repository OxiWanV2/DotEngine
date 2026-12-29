use bytemuck::{Pod, Zeroable};
use dot_format::{Dot, LOD_STEPS, Node, Shape, decode_normal};
use glam::{IVec3, Vec3};

use crate::rng::hash;

pub const PACKED_BYTES: usize = 12;
const POSITION_STEPS: f32 = 4096.0;
const SIZE_STEPS: f32 = 12.0;
const SIZE_ORIGIN: f32 = 160.0;
const ALPHA_LEVELS: u8 = 15;

/// Point compressé pour le GPU, relatif au nœud qui le contient.
///
/// | Mot | Bits |
/// | --- | --- |
/// | 0 | x sur 12, y sur 12, z (8 bits bas) |
/// | 1 | z (4 bits hauts), palier de détail sur 4, taille sur 8, normale sur 16 |
/// | 2 | rouge, vert, bleu, surface |
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
pub struct PackedDot(pub [u32; 3]);

const _: () = assert!(size_of::<PackedDot>() == PACKED_BYTES);

/// Combinaison de matière, de police et d'opacité partagée par de nombreux points.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SurfaceKey {
    pub material: u8,
    pub shape: u8,
    /// Opacité sur quinze niveaux.
    pub alpha: u8,
}

impl SurfaceKey {
    pub fn of(dot: &Dot) -> Self {
        let alpha = (u32::from(dot.color[3]) * u32::from(ALPHA_LEVELS) + 127) / 255;
        Self { material: dot.material, shape: dot.shape, alpha: alpha as u8 }
    }

    pub fn opacity(self) -> f32 {
        f32::from(self.alpha) / f32::from(ALPHA_LEVELS)
    }
}

/// Table des surfaces d'un modèle, limitée à 256 entrées par la taille de l'indice.
#[derive(Clone, Debug, Default)]
pub struct SurfaceTable {
    keys: Vec<SurfaceKey>,
    last: Option<(SurfaceKey, u8)>,
}

impl SurfaceTable {
    pub fn keys(&self) -> &[SurfaceKey] {
        &self.keys
    }

    pub fn index_of(&mut self, key: SurfaceKey) -> u8 {
        if let Some((_, index)) = self.last.filter(|(last, _)| *last == key) {
            return index;
        }
        let index = match self.keys.iter().position(|known| *known == key) {
            Some(index) => index,
            None if self.keys.len() < 256 => {
                self.keys.push(key);
                self.keys.len() - 1
            }
            None => self.closest(key),
        } as u8;
        self.last = Some((key, index));
        index
    }

    fn closest(&self, key: SurfaceKey) -> usize {
        let distance = |known: &SurfaceKey| {
            let material = if known.material == key.material { 0 } else { 1024 };
            let shape = if known.shape == key.shape { 0 } else { 256 };
            material + shape + u32::from(known.alpha.abs_diff(key.alpha))
        };
        (0..self.keys.len()).min_by_key(|&index| distance(&self.keys[index])).unwrap_or(0)
    }
}

pub fn pack_node(node: &Node, dots: &[Dot], surfaces: &mut SurfaceTable) -> Vec<PackedDot> {
    let min = Vec3::from(node.min);
    let scale = POSITION_STEPS / node.size;
    let mut step = 0;
    let mut packed = Vec::with_capacity(dots.len());
    for (index, dot) in dots.iter().enumerate() {
        while step < LOD_STEPS - 1 && index as u32 >= node.lod[step] {
            step += 1;
        }
        let position = ((Vec3::from(dot.position) - min) * scale)
            .round()
            .clamp(Vec3::ZERO, Vec3::splat(POSITION_STEPS - 1.0))
            .as_uvec3();
        let surface = surfaces.index_of(SurfaceKey::of(dot));
        let [red, green, blue, _] = dot.color.map(u32::from);
        packed.push(PackedDot([
            position.x | position.y << 12 | position.z << 24,
            position.z >> 8
                | (step as u32) << 4
                | u32::from(pack_size(dot.size)) << 8
                | u32::from(pack_normal(dot.normal())) << 16,
            red | green << 8 | blue << 16 | u32::from(surface) << 24,
        ]));
    }
    packed
}

/// Échelle logarithmique : douze pas par octave, de 10⁻⁴ à 240 unités. Zéro désigne un point
/// masqué.
pub fn pack_size(size: f32) -> u8 {
    if size <= 0.0 {
        return 0;
    }
    (size.log2() * SIZE_STEPS + SIZE_ORIGIN).round().clamp(1.0, 255.0) as u8
}

pub fn unpack_size(packed: u8) -> f32 {
    if packed == 0 { 0.0 } else { ((f32::from(packed) - SIZE_ORIGIN) / SIZE_STEPS).exp2() }
}

/// Ce que la règle de sa matière a fait d'un point.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Origin {
    /// Déplacement, rapporté au plus grand que la règle puisse produire.
    pub height: f32,
    pub curvature: f32,
    /// Diamètre de la surface que ses détails doivent couvrir, nul s'il n'en montre pas.
    pub size: f32,
    /// Faces dégagées d'un cube, dans l'ordre de [`FACES`].
    pub faces: u8,
}

/// Direction de chaque face d'un cube.
pub const FACES: [IVec3; 6] =
    [IVec3::X, IVec3::Y, IVec3::Z, IVec3::NEG_X, IVec3::NEG_Y, IVec3::NEG_Z];

/// État d'un point avant sa règle, pour la rejouer de près.
///
/// | Mot | Bits |
/// | --- | --- |
/// | 0 | hauteur (ou faces d'un cube) sur 11, courbure sur 5, normale sur 16 |
/// | 1 | rouge, vert, bleu, taille à couvrir |
pub fn pack_origin(dot: &Dot, origin: Origin) -> [u32; 2] {
    let level = |value: f32, half: f32| (value.clamp(-1.0, 1.0) * half + half).round() as u32;
    let [red, green, blue, _] = dot.color.map(u32::from);
    let shift = match dot.shape == Shape::Cube.id() {
        true => origin.faces.into(),
        false => level(origin.height, 1023.0),
    };
    [
        shift | level(origin.curvature, 15.0) << 11 | u32::from(pack_normal(dot.normal())) << 16,
        red | green << 8 | blue << 16 | u32::from(pack_size(origin.size)) << 24,
    ]
}

/// Tirage propre à un point, que les shaders savent refaire.
pub fn dot_seed(node: &Node, index: u32) -> u32 {
    let place = node.min.iter().fold(0, |seed, low| hash(seed ^ low.to_bits()));
    hash(place ^ index)
}

pub const PACKED_NO_NORMAL: u16 = 0xffff;

pub fn pack_normal(normal: Option<[f32; 3]>) -> u16 {
    let Some([x, y, z]) = normal else {
        return PACKED_NO_NORMAL;
    };
    let length = x.abs() + y.abs() + z.abs();
    let (mut u, mut v) = (x / length, y / length);
    if z < 0.0 {
        (u, v) = ((1.0 - v.abs()) * 1f32.copysign(u), (1.0 - u.abs()) * 1f32.copysign(v));
    }
    let quantize = |value: f32| ((value * 0.5 + 0.5) * 254.0).round() as u16;
    quantize(u) | quantize(v) << 8
}

pub fn unpack_normal(packed: u16) -> Option<[f32; 3]> {
    if packed == PACKED_NO_NORMAL {
        return None;
    }
    let expand = |byte: u16| ((f32::from(byte) / 127.0 - 1.0) * 32767.0) as i16;
    decode_normal([expand(packed & 0xff), expand(packed >> 8)])
}

#[derive(Clone, Copy, Debug)]
pub struct UnpackedDot {
    pub position: Vec3,
    pub size: f32,
    pub normal: Option<[f32; 3]>,
    pub color: [u8; 3],
    pub surface: u8,
    pub lod: u8,
}

pub fn unpack(node: &Node, packed: PackedDot) -> UnpackedDot {
    let [a, b, c] = packed.0;
    let steps = glam::UVec3::new(a & 0xfff, a >> 12 & 0xfff, a >> 24 | (b & 0xf) << 8);
    UnpackedDot {
        position: Vec3::from(node.min) + steps.as_vec3() * (node.size / POSITION_STEPS),
        size: unpack_size((b >> 8) as u8),
        normal: unpack_normal((b >> 16) as u16),
        color: [c as u8, (c >> 8) as u8, (c >> 16) as u8],
        surface: (c >> 24) as u8,
        lod: (b >> 4 & 0xf) as u8,
    }
}
