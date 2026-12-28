use std::io::Cursor;
use std::sync::LazyLock;

use glam::{IVec2, UVec2, Vec2, Vec3, Vec4};
use image::{DynamicImage, ImageReader, Limits};
use rayon::prelude::*;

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

/// Pixels d'une image que montrent les faces d'un modèle. Le reste est souvent un fond sans
/// rapport, qui ne doit pas se mélanger aux bords.
pub(crate) struct Coverage {
    side: IVec2,
    /// Vide quand toute l'image sert.
    used: Vec<u8>,
    budget: i64,
}

impl Coverage {
    pub fn new(size: UVec2) -> Self {
        let area = u64::from(size.x) * u64::from(size.y);
        Self { side: size.as_ivec2(), used: vec![0; area as usize], budget: area as i64 * 8 }
    }

    /// Ajoute un triangle, en coordonnées d'image de 0 à 1.
    pub fn add(&mut self, corners: [Vec2; 3], wrap: [Wrap; 2]) {
        let side = self.side.as_vec2();
        let corners = corners.map(|corner| corner * side);
        let low = corners[0].min(corners[1]).min(corners[2]);
        let high = corners[0].max(corners[1]).max(corners[2]);
        let is_small =
            (high - low).cmplt(side).all() && high.abs().max(low.abs()).max_element() < 1.0e8;
        if !is_small || self.budget < 0 {
            self.used.clear();
        }
        if self.used.is_empty() {
            return;
        }
        for row in low.y.floor() as i32..=high.y.floor() as i32 {
            let (mut first, mut last) = (f32::MAX, f32::MIN);
            for (start, end) in [(0, 1), (1, 2), (2, 0)] {
                let (start, end) = (corners[start], corners[end]);
                let band = [row as f32, row as f32 + 1.0];
                if start.y.max(end.y) < band[0] || start.y.min(end.y) > band[1] {
                    continue;
                }
                for y in [start.y.clamp(band[0], band[1]), end.y.clamp(band[0], band[1])] {
                    let along = (y - start.y) / (end.y - start.y);
                    let at = |along: f32| start.x + (end.x - start.x) * along;
                    // Un côté horizontal compte en entier.
                    let ends = if along.is_finite() { [at(along); 2] } else { [start.x, end.x] };
                    first = first.min(ends[0]).min(ends[1]);
                    last = last.max(ends[0]).max(ends[1]);
                }
            }
            if first > last {
                continue;
            }
            let line = wrap[1].apply(row, self.side.y) * self.side.x;
            for column in first.floor() as i32..=last.floor() as i32 {
                self.used[(line + wrap[0].apply(column, self.side.x)) as usize] = 255;
            }
            self.budget -= (last - first) as i64 + 1;
        }
    }
}

struct Level {
    size: UVec2,
    pixels: Vec<[u8; 4]>,
    /// Part utile de chaque pixel, ou rien quand toute l'image sert.
    used: Vec<u8>,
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
        Self { levels: vec![Level { size, pixels, used: Vec::new() }] }
    }

    /// Prépare les réductions de l'image. `is_color` distingue une couleur d'une autre mesure.
    pub fn reduce(&mut self, coverage: Coverage, is_color: bool) {
        self.levels.truncate(1);
        self.levels[0].used = coverage.used;
        while let Some(last) = self.levels.last().filter(|level| level.size.max_element() > 1) {
            self.levels.push(half(last, is_color));
        }
    }

    pub fn size(&self) -> UVec2 {
        self.levels[0].size
    }

    /// Couleur linéaire et opacité. `width` est la largeur couverte, en pixels de l'image.
    pub fn color(&self, uv: Vec2, wrap: [Wrap; 2], width: f32) -> Vec4 {
        self.sample(uv, wrap, width, |pixel| {
            let [r, g, b, a] = pixel.map(usize::from);
            Vec4::new(LINEAR[r], LINEAR[g], LINEAR[b], a as f32 / 255.0)
        })
    }

    /// Valeurs brutes, pour une rugosité ou une normale.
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

        let (mut useful, mut useful_weight) = (Vec4::ZERO, 0.0);
        let mut plain = Vec4::ZERO;
        for (x, y) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let column = wrap[0].apply(corner.x + x, side.x);
            let row = wrap[1].apply(corner.y + y, side.y);
            let index = (row * side.x + column) as usize;
            let weight = if x == 0 { 1.0 - share.x } else { share.x }
                * if y == 0 { 1.0 - share.y } else { share.y };
            let value = read(level.pixels[index]);
            plain += value * weight;
            if let Some(used) = level.used.get(index) {
                let weight = weight * f32::from(*used);
                useful += value * weight;
                useful_weight += weight;
            }
        }
        if useful_weight > 0.0 { useful / useful_weight } else { plain }
    }
}

fn half(level: &Level, is_color: bool) -> Level {
    let size = (level.size / 2).max(UVec2::ONE);
    let last = level.size - 1;
    let reduced = |index: u32| {
        let corner = UVec2::new(index % size.x, index / size.x) * 2;
        let sources = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(x, y)| {
            let place = (corner + UVec2::new(x, y)).min(last);
            (place.y * level.size.x + place.x) as usize
        });
        let used = sources.map(|index| level.used.get(index).copied().unwrap_or(255));
        let total: u32 = used.iter().map(|used| u32::from(*used)).sum();
        let mut sum = Vec4::ZERO;
        for (index, used) in sources.into_iter().zip(used) {
            let value = Vec4::from_array(level.pixels[index].map(f32::from));
            let weight = if total == 0 { 0.25 } else { f32::from(used) / total as f32 };
            // La moyenne des carrés approche celle des lumières.
            let light = if is_color { value * value } else { value };
            sum += light.with_w(value.w) * weight;
        }
        let mean =
            if is_color { Vec4::new(sum.x.sqrt(), sum.y.sqrt(), sum.z.sqrt(), sum.w) } else { sum };
        (mean.round().to_array().map(|value| value as u8), total.div_ceil(4) as u8)
    };
    let (pixels, used): (Vec<_>, Vec<_>) =
        (0..size.x * size.y).into_par_iter().with_min_len(4096).map(reduced).unzip();
    Level { size, pixels, used: if level.used.is_empty() { Vec::new() } else { used } }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];

    fn checker() -> Texture {
        let pixels = (0..64).map(|i| if (i % 8 + i / 8) % 2 == 0 { RED } else { BLUE }).collect();
        let mut texture = Texture::new(UVec2::splat(8), pixels);
        let mut everything = Coverage::new(texture.size());
        everything.add([Vec2::ZERO, Vec2::X * 2.0, Vec2::Y * 2.0], [Wrap::Repeat; 2]);
        texture.reduce(everything, true);
        texture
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
    fn le_fond_ne_bave_pas_sur_les_bords() {
        let pixels = (0..64 * 64).map(|i| if i % 64 < 32 { RED } else { BLUE }).collect();
        let mut texture = Texture::new(UVec2::splat(64), pixels);
        let wrap = [Wrap::Repeat; 2];
        let mut left = Coverage::new(texture.size());
        let corners = [Vec2::ZERO, Vec2::new(0.499, 0.0), Vec2::new(0.0, 0.999)];
        left.add(corners, wrap);
        left.add([corners[1], corners[2], Vec2::new(0.499, 0.999)], wrap);
        texture.reduce(left, true);
        for width in [1.0, 4.0, 16.0, 64.0] {
            for y in 0..20 {
                let color = texture.color(Vec2::new(0.498, y as f32 / 20.0), wrap, width);
                assert!(color.z < 1.0e-3 && color.x > 0.99, "largeur {width} : {color}");
            }
        }
    }

    #[test]
    fn un_triangle_marque_tous_les_pixels_qu_il_touche() {
        let size = UVec2::new(40, 24);
        let corners = [Vec2::new(-0.11, 0.2), Vec2::new(0.43, 0.31), Vec2::new(0.17, 0.77)];
        let mut coverage = Coverage::new(size);
        coverage.add(corners, [Wrap::Repeat; 2]);
        let marked = coverage.used.iter().filter(|used| **used > 0).count();
        for step in 0..10_000 {
            let (u, v) = ((step % 100) as f32 / 99.0, (step / 100) as f32 / 99.0);
            let (u, v) = if u + v > 1.0 { (1.0 - u, 1.0 - v) } else { (u, v) };
            let place = corners[0] * (1.0 - u - v) + corners[1] * u + corners[2] * v;
            let pixel = (place * size.as_vec2()).floor().as_ivec2().rem_euclid(size.as_ivec2());
            assert_eq!(coverage.used[(pixel.y * 40 + pixel.x) as usize], 255, "{pixel}");
        }
        assert!((130..220).contains(&marked), "{marked}");
    }

    #[test]
    fn les_couleurs_font_l_aller_retour() {
        for value in 0..=255u8 {
            let light = LINEAR[usize::from(value)];
            assert_eq!(to_color(Vec3::splat(light), 1.0), [value, value, value, 255]);
        }
    }
}
