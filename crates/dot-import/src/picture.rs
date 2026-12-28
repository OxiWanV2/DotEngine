use dot_core::COVER;
use dot_format::{Dot, Grid, Material, Model, Shape};
use glam::{Vec2, Vec3};

use crate::error::{Result, check_limit, invalid};
use crate::texture::decode;
use crate::{Density, Options};

/// Un point carré par pixel visible, dans le plan vertical face à l'axe Z.
pub(crate) fn sprite(bytes: &[u8], options: &Options) -> Result<Model> {
    let image = decode(bytes)?.into_rgba8();
    let count = u64::from(image.width()) * u64::from(image.height());
    check_limit("nombre de pixels", count, options.limits.max_dots.into())?;
    let cell = options.cell * options.scale;
    let origin = Vec2::new(image.width() as f32, image.height() as f32) * -0.5 * cell;
    let dots = image.enumerate_pixels().filter(|(_, _, pixel)| pixel[3] > 0);
    let dots = dots.map(|(x, y, pixel)| {
        let spot = Vec2::new(x as f32 + 0.5, (image.height() - 1 - y) as f32 + 0.5) * cell + origin;
        Dot::new([spot.x, spot.y, 0.0], cell, pixel.0)
            .with_shape(Shape::Square)
            .with_normal([0.0, 0.0, 1.0])
    });
    let mut model = Model::from_dots(dots.collect());
    model.materials = vec![Material { lit: false, solid: false, ..Material::new("image") }];
    model.grid = Some(Grid { origin: [origin.x, origin.y, -0.5 * cell], cell });
    Ok(model)
}

/// Altitudes d'une image, lues entre ses pixels.
struct Relief {
    side: [u32; 2],
    values: Vec<f32>,
}

impl Relief {
    fn at(&self, place: Vec2) -> f32 {
        let place = place.max(Vec2::ZERO);
        let corner = place.floor();
        let share = place - corner;
        // Une courbe adoucie évite que chaque pixel se devine.
        let share = share * share * (3.0 - 2.0 * share);
        let value = |dx: u32, dy: u32| {
            let x = (corner.x as u32 + dx).min(self.side[0] - 1);
            let y = (corner.y as u32 + dy).min(self.side[1] - 1);
            self.values[(y * self.side[0] + x) as usize]
        };
        let row = |dy: u32| value(0, dy) + (value(1, dy) - value(0, dy)) * share.x;
        row(0) + (row(1) - row(0)) * share.y
    }
}

/// Terrain dont chaque pixel donne l'altitude.
pub(crate) fn heights(bytes: &[u8], options: &Options) -> Result<Model> {
    let image = decode(bytes)?.into_luma16();
    let side = [image.width(), image.height()];
    if side[0] < 2 || side[1] < 2 {
        return Err(invalid("image trop petite pour un terrain"));
    }
    let cell = options.cell * options.scale;
    let extent = Vec2::new(side[0] as f32 - 1.0, side[1] as f32 - 1.0) * cell;
    let step = match options.density {
        Some(Density::Spacing(spacing)) => spacing,
        Some(Density::Count(count)) => (extent.x * extent.y / count.max(1) as f32).sqrt(),
        None => cell,
    }
    .max(1.0e-6);
    let count = (extent / step).floor() + 1.0;
    let total = f64::from(count.x) * f64::from(count.y);
    check_limit("nombre de points", total as u64, options.limits.max_dots.into())?;

    let height = options.height * options.scale;
    let values = image.as_raw().iter().map(|value| f32::from(*value) / 65_535.0 * height);
    let relief = Relief { side, values: values.collect() };
    let at = |x: f32, z: f32| relief.at(Vec2::new(x, z) / cell);
    let mut dots = Vec::with_capacity(total as usize);
    for row in 0..count.y as u32 {
        for column in 0..count.x as u32 {
            let (x, z) = (column as f32 * step, row as f32 * step);
            let reach = cell.max(step);
            let slope = |low: f32, high: f32| (high - low) / (2.0 * reach);
            let normal = Vec3::new(
                -slope(at(x - reach, z), at(x + reach, z)),
                1.0,
                -slope(at(x, z - reach), at(x, z + reach)),
            );
            // Une pente étire la surface entre deux points.
            let size = step * COVER * 0.75 * normal.length().min(4.0);
            let place = Vec3::new(x - extent.x * 0.5, at(x, z), z - extent.y * 0.5);
            dots.push(
                Dot::new(place.into(), size, [122, 128, 104, 255])
                    .with_normal(normal.normalize().into()),
            );
        }
    }
    let mut model = Model::from_dots(dots);
    model.materials = vec![Material { roughness: 0.95, ..Material::new("terrain") }];
    Ok(model)
}
