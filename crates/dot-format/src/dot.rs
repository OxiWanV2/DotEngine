use bytemuck::{Pod, Zeroable};

pub const DOT_BYTES: usize = 28;
pub const MAX_DOT_SIZE: f32 = 1.0e5;
pub const MAX_COORDINATE: f32 = 1.0e7;
pub const NO_NORMAL: [i16; 2] = [i16::MIN; 2];
/// Les identifiants inférieurs désignent les polices intégrées, les autres celles du modèle.
pub const FIRST_CUSTOM_SHAPE: u8 = 32;

#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Shape {
    #[default]
    Round = 0,
    Square = 1,
    Diamond = 2,
    Ring = 3,
    Triangle = 4,
    Plus = 5,
    Star = 6,
    Hexagon = 7,
    Soft = 8,
    Cube = 9,
}

impl Shape {
    pub const ALL: [Shape; 10] = [
        Shape::Round,
        Shape::Square,
        Shape::Diamond,
        Shape::Ring,
        Shape::Triangle,
        Shape::Plus,
        Shape::Star,
        Shape::Hexagon,
        Shape::Soft,
        Shape::Cube,
    ];

    pub fn from_id(id: u8) -> Option<Shape> {
        Shape::ALL.get(usize::from(id)).copied()
    }

    pub fn id(self) -> u8 {
        self as u8
    }

    pub fn name(self) -> &'static str {
        match self {
            Shape::Round => "Rond",
            Shape::Square => "Carré",
            Shape::Diamond => "Losange",
            Shape::Ring => "Anneau",
            Shape::Triangle => "Triangle",
            Shape::Plus => "Plus",
            Shape::Star => "Étoile",
            Shape::Hexagon => "Hexagone",
            Shape::Soft => "Doux",
            Shape::Cube => "Cube",
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct Dot {
    pub position: [f32; 3],
    pub size: f32,
    pub color: [u8; 4],
    /// Normale en projection octaédrique, ou [`NO_NORMAL`].
    pub normal: [i16; 2],
    pub shape: u8,
    pub material: u8,
    pub group: u16,
}

const _: () = assert!(size_of::<Dot>() == DOT_BYTES);

impl Dot {
    pub fn new(position: [f32; 3], size: f32, color: [u8; 4]) -> Self {
        Self { position, size, color, normal: NO_NORMAL, shape: 0, material: 0, group: 0 }
    }

    pub fn with_normal(mut self, normal: [f32; 3]) -> Self {
        self.normal = encode_normal(normal);
        self
    }

    pub fn with_shape(mut self, shape: Shape) -> Self {
        self.shape = shape.id();
        self
    }

    pub fn with_material(mut self, material: u8) -> Self {
        self.material = material;
        self
    }

    pub fn with_group(mut self, group: u16) -> Self {
        self.group = group;
        self
    }

    pub fn normal(&self) -> Option<[f32; 3]> {
        decode_normal(self.normal)
    }

    pub(crate) fn swap_bytes(mut self) -> Self {
        let swap = |v: f32| f32::from_bits(v.to_bits().swap_bytes());
        self.position = self.position.map(swap);
        self.size = swap(self.size);
        self.normal = self.normal.map(i16::swap_bytes);
        self.group = self.group.swap_bytes();
        self
    }
}

/// Un vecteur nul ou non fini donne [`NO_NORMAL`].
pub fn encode_normal([x, y, z]: [f32; 3]) -> [i16; 2] {
    let length = x.abs() + y.abs() + z.abs();
    if !length.is_finite() || length <= f32::EPSILON {
        return NO_NORMAL;
    }
    let (mut u, mut v) = (x / length, y / length);
    if z < 0.0 {
        (u, v) = ((1.0 - v.abs()) * 1f32.copysign(u), (1.0 - u.abs()) * 1f32.copysign(v));
    }
    let quantize = |value: f32| (value * 32767.0).round().clamp(-32767.0, 32767.0) as i16;
    [quantize(u), quantize(v)]
}

pub fn decode_normal(encoded: [i16; 2]) -> Option<[f32; 3]> {
    if encoded == NO_NORMAL {
        return None;
    }
    let [mut x, mut y] = encoded.map(|v| (f32::from(v) / 32767.0).max(-1.0));
    let z = 1.0 - x.abs() - y.abs();
    let fold = (-z).max(0.0);
    x -= fold.copysign(x);
    y -= fold.copysign(y);
    let inverse = (x * x + y * y + z * z).sqrt().recip();
    Some([x * inverse, y * inverse, z * inverse])
}
