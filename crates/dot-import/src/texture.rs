use std::io::Cursor;
use std::sync::LazyLock;

use glam::{UVec2, Vec2, Vec3, Vec4};
use image::{DynamicImage, ImageReader, Limits};

use crate::error::{Result, invalid};

const MAX_SIDE: u32 = 16_384;
const MAX_MEMORY: u64 = 1 << 30;

static LINEAR: LazyLock<[f32; 256]> =
    LazyLock::new(|| std::array::from_fn(|value| srgb_to_linear(value as f32 / 255.0)));

pub(crate) fn srgb_to_linear(value: f32) -> f32 {
    if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
}

fn linear_to_srgb(value: f32) -> f32 {
    if value <= 0.003_130_8 { value * 12.92 } else { 1.055 * value.powf(1.0 / 2.4) - 0.055 }
}

/// Couleur d'un point, en sRGB, à partir d'une lumière linéaire.
pub(crate) fn to_color(light: Vec3, alpha: f32) -> [u8; 4] {
    let part = |value: f32| (linear_to_srgb(value.clamp(0.0, 1.0)) * 255.0).round() as u8;
    [part(light.x), part(light.y), part(light.z), (alpha.clamp(0.0, 1.0) * 255.0).round() as u8]
}

pub(crate) fn decode(bytes: &[u8]) -> Result<DynamicImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_MEMORY);
    reader.limits(limits);
    Ok(reader.decode()?)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Wrap {
    #[default]
    Repeat,
    Mirror,
    Clamp,
}

impl Wrap {
    fn apply(self, index: i32, side: i32) -> i32 {
        match self {
            Wrap::Repeat => index.rem_euclid(side),
            Wrap::Clamp => index.clamp(0, side - 1),
            Wrap::Mirror => {
                let turn = index.rem_euclid(2 * side);
                turn.min(2 * side - 1 - turn)
            }
        }
    }
}

struct Level {
    size: UVec2,
    pixels: Vec<[u8; 4]>,
}

/// Image et ses réductions successives : un point prend la couleur moyenne de ce qu'il couvre.
pub(crate) struct Texture {
    levels: Vec<Level>,
}

impl Texture {
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let image = decode(bytes)?.into_rgba8();
        let size = UVec2::new(image.width(), image.height());
        if size.min_element() == 0 {
            return Err(invalid("image vide"));
        }
        let pixels = image.as_raw().as_chunks::<4>().0.to_vec();
        Ok(Self::new(size, pixels))
    }

    pub fn white() -> Self {
        Self::new(UVec2::ONE, vec![[255; 4]])
    }

    fn new(size: UVec2, pixels: Vec<[u8; 4]>) -> Self {
        let mut levels = vec![Level { size, pixels }];
        while let Some(last) = levels.last().filter(|level| level.size.max_element() > 1) {
            levels.push(half(last));
        }
        Self { levels }
    }

    pub fn size(&self) -> Vec2 {
        self.levels[0].size.as_vec2()
    }

    /// Couleur linéaire et opacité. `width` est la largeur couverte, en pixels de l'image.
    pub fn color(&self, uv: Vec2, wrap: [Wrap; 2], width: f32) -> Vec4 {
        self.sample(uv, wrap, width, |pixel| {
            let [r, g, b, a] = pixel.map(usize::from);
            Vec4::new(LINEAR[r], LINEAR[g], LINEAR[b], a as f32 / 255.0)
        })
    }

    /// Valeurs brutes, pour une rugosité ou un aspect métallique.
    pub fn data(&self, uv: Vec2, wrap: [Wrap; 2], width: f32) -> Vec4 {
        self.sample(uv, wrap, width, |pixel| Vec4::from_array(pixel.map(f32::from)) / 255.0)
    }

    fn sample(
        &self,
        uv: Vec2,
        wrap: [Wrap; 2],
        width: f32,
        read: impl Fn([u8; 4]) -> Vec4,
    ) -> Vec4 {
        let depth = width.max(1.0).log2().round() as usize;
        let level = &self.levels[depth.min(self.levels.len() - 1)];
        let far = Vec2::splat(1.0e4);
        let uv = if uv.is_finite() { uv.clamp(-far, far) } else { Vec2::ZERO };
        let place = uv * level.size.as_vec2() - 0.5;
        let corner = place.floor();
        let share = place - corner;
        let corner = corner.as_ivec2();
        let side = level.size.as_ivec2();
        let pixel = |x: i32, y: i32| {
            let x = wrap[0].apply(corner.x + x, side.x);
            let y = wrap[1].apply(corner.y + y, side.y);
            read(level.pixels[(y * side.x + x) as usize])
        };
        let row = |y: i32| pixel(0, y).lerp(pixel(1, y), share.x);
        row(0).lerp(row(1), share.y)
    }
}

fn half(level: &Level) -> Level {
    let size = (level.size / 2).max(UVec2::ONE);
    let mut pixels = Vec::with_capacity((size.x * size.y) as usize);
    let last = level.size - 1;
    for y in 0..size.y {
        for x in 0..size.x {
            let pixel = |dx: u32, dy: u32| {
                let (x, y) = ((x * 2 + dx).min(last.x), (y * 2 + dy).min(last.y));
                level.pixels[(y * level.size.x + x) as usize].map(f32::from)
            };
            let four = [pixel(0, 0), pixel(1, 0), pixel(0, 1), pixel(1, 1)];
            // La moyenne des carrés approche celle des lumières.
            let light =
                |part: usize| (four.iter().map(|p| p[part] * p[part]).sum::<f32>() / 4.0).sqrt();
            let alpha = four.iter().map(|p| p[3]).sum::<f32>() / 4.0;
            pixels.push([light(0), light(1), light(2), alpha].map(|value| value.round() as u8));
        }
    }
    Level { size, pixels }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];

    fn checker() -> Texture {
        let pixels = (0..64).map(|i| if (i % 8 + i / 8) % 2 == 0 { RED } else { BLUE }).collect();
        Texture::new(UVec2::splat(8), pixels)
    }

    #[test]
    fn un_pixel_garde_sa_couleur_de_pres() {
        let texture = checker();
        let wrap = [Wrap::Repeat; 2];
        let at = |x: f32, y: f32| texture.color(Vec2::new(x, y) / 8.0, wrap, 1.0);
        assert_eq!(at(0.5, 0.5), Vec4::new(1.0, 0.0, 0.0, 1.0));
        assert_eq!(at(1.5, 0.5), Vec4::new(0.0, 0.0, 1.0, 1.0));
        assert_eq!(at(9.5, 0.5), Vec4::new(0.0, 0.0, 1.0, 1.0), "l'image se répète");
        let clamped = texture.color(Vec2::new(9.0, 0.06), [Wrap::Clamp; 2], 1.0);
        assert_eq!(clamped, Vec4::new(0.0, 0.0, 1.0, 1.0));
    }

    #[test]
    fn de_loin_un_damier_devient_uni() {
        let texture = checker();
        for x in 0..20 {
            let color = texture.color(Vec2::new(x as f32 * 0.13, 0.4), [Wrap::Mirror; 2], 2.0);
            assert!((color.x - 0.5).abs() < 0.06 && (color.z - 0.5).abs() < 0.06, "{color}");
        }
        assert!(texture.color(Vec2::splat(f32::NAN), [Wrap::Repeat; 2], 1.0e9).is_finite());
    }

    #[test]
    fn les_couleurs_font_l_aller_retour() {
        for value in 0..=255u8 {
            let light = LINEAR[usize::from(value)];
            assert_eq!(to_color(Vec3::splat(light), 1.0), [value, value, value, 255]);
        }
    }
}
