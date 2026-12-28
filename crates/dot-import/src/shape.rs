use dot_format::{CustomShape, SHAPE_RESOLUTION};
use image::imageops::FilterType;
use image::{GrayImage, Luma};

use crate::error::{Result, invalid};
use crate::texture::decode;
use crate::tidy_name;

/// Côté du dessin sur lequel les distances sont mesurées.
const SIDE: usize = 4 * SHAPE_RESOLUTION;
const CONTOUR: f32 = 128.0;

/// Police de point tirée d'une image : sa partie opaque, ou ce qui est sombre si elle n'a pas de
/// transparence.
pub fn read_shape(bytes: &[u8], name: &str) -> Result<CustomShape> {
    let image = decode(bytes)?.into_rgba8();
    let has_alpha = image.pixels().any(|pixel| pixel[3] < 255);
    let ink = |pixel: &image::Rgba<u8>| {
        let [r, g, b, a] = pixel.0.map(u32::from);
        if has_alpha { a as u8 } else { 255 - ((r * 2 + g * 5 + b) / 8) as u8 }
    };
    let (width, height) = image.dimensions();
    let long = width.max(height);
    // L'image entière tient dans le point, sans être déformée.
    let fitted = |length: u32| (length * SIDE as u32 / long).max(1);
    let drawing = GrayImage::from_fn(width, height, |x, y| Luma([ink(image.get_pixel(x, y))]));
    let drawing =
        image::imageops::resize(&drawing, fitted(width), fitted(height), FilterType::Triangle);
    let shift = [drawing.width(), drawing.height()].map(|length| (SIDE - length as usize) / 2);
    let mut mask = vec![false; SIDE * SIDE];
    for (x, y, pixel) in drawing.enumerate_pixels() {
        mask[(y as usize + shift[1]) * SIDE + x as usize + shift[0]] = pixel[0] >= 128;
    }
    if !mask.contains(&true) {
        return Err(invalid("ce dessin est vide"));
    }

    let (to_ink, to_blank) = (distances(&mask, true), distances(&mask, false));
    let unit = 255.0 * 2.0 / SIDE as f32;
    let step = SIDE / SHAPE_RESOLUTION;
    let field = (0..SHAPE_RESOLUTION * SHAPE_RESOLUTION).map(|index| {
        let corner = [index % SHAPE_RESOLUTION, index / SHAPE_RESOLUTION].map(|at| at * step);
        let signed = (0..step * step).map(|inside| {
            let at = (corner[1] + inside / step) * SIDE + corner[0] + inside % step;
            // Le contour passe entre deux pixels.
            if mask[at] { to_blank[at] - 0.5 } else { 0.5 - to_ink[at] }
        });
        let mean = signed.sum::<f32>() / (step * step) as f32;
        (CONTOUR + mean * unit).round().clamp(0.0, 255.0) as u8
    });
    let name = tidy_name(Some(name), || "police".into());
    Ok(CustomShape { name, field: field.collect() })
}

/// Distance de chaque pixel au plus proche qui a la valeur voulue, par lignes puis par colonnes.
fn distances(mask: &[bool], wanted: bool) -> Vec<f32> {
    let far = (4 * SIDE * SIDE) as f32;
    let mut squared: Vec<f32> =
        mask.iter().map(|value| if *value == wanted { 0.0 } else { far }).collect();
    let mut line = vec![0.0; SIDE];
    for row in squared.as_chunks_mut::<SIDE>().0 {
        line.copy_from_slice(row);
        lower_envelope(&line, |at, value| row[at] = value);
    }
    for column in 0..SIDE {
        for (row, value) in line.iter_mut().enumerate() {
            *value = squared[row * SIDE + column];
        }
        lower_envelope(&line, |row, value| squared[row * SIDE + column] = value);
    }
    squared.into_iter().map(f32::sqrt).collect()
}

/// Minimum des paraboles posées sur chaque valeur (Felzenszwalb et Huttenlocher).
fn lower_envelope(line: &[f32], mut write: impl FnMut(usize, f32)) {
    let mut hull: Vec<(usize, f32)> = Vec::with_capacity(line.len());
    for (at, value) in line.iter().enumerate() {
        let start = loop {
            let Some(&(other, start)) = hull.last() else {
                break f32::NEG_INFINITY;
            };
            let gap = (at * at) as f32 - (other * other) as f32 + value - line[other];
            let crossing = gap / (2 * (at - other)) as f32;
            if crossing > start {
                break crossing;
            }
            hull.pop();
        };
        hull.push((at, start));
    }
    let mut current = 0;
    for at in 0..line.len() {
        while hull.get(current + 1).is_some_and(|(_, start)| *start < at as f32) {
            current += 1;
        }
        let gap = at.abs_diff(hull[current].0);
        write(at, (gap * gap) as f32 + line[hull[current].0]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_distances_sont_exactes() {
        let mut mask = vec![false; SIDE * SIDE];
        let dots = [(3, 7), (200, 50), (130, 255)];
        dots.iter().for_each(|(x, y)| mask[y * SIDE + x] = true);
        let found = distances(&mask, true);
        for (index, found) in found.iter().enumerate().step_by(37) {
            let gap = |(x, y): &(usize, usize)| {
                let (dx, dy) = ((index % SIDE).abs_diff(*x), (index / SIDE).abs_diff(*y));
                ((dx * dx + dy * dy) as f32).sqrt()
            };
            let expected = dots.iter().map(gap).fold(f32::MAX, f32::min);
            assert!((found - expected).abs() < 1.0e-3, "{index} : {found} {expected}");
        }
    }
}
