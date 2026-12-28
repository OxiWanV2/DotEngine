use glam::{UVec3, Vec3};

use crate::rng::{hash, unit};

pub const MAX_OCTAVES: u32 = 8;
/// Au-delà, la simple précision ne distingue plus deux points d'une même case.
const FAR: f32 = 1.0e6;

/// Case du réseau et position dans cette case.
fn locate(point: Vec3) -> (UVec3, Vec3) {
    let point = point.clamp(Vec3::splat(-FAR), Vec3::splat(FAR));
    let floor = point.floor();
    (floor.as_ivec3().as_uvec3(), point - floor)
}

fn corner(value: u32) -> Vec3 {
    let part = |shift: u32| (value >> shift & 1023) as f32 / 511.5 - 1.0;
    Vec3::new(part(0), part(10), part(20))
}

/// Bruit de gradient, à peu près dans `[-1, 1]`, reproduit à l'identique dans les shaders.
pub fn noise(point: Vec3, seed: u32) -> f32 {
    let (cell, inside) = locate(point);
    let fade = inside * inside * inside * (inside * (inside * 6.0 - 15.0) + 10.0);
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let face = |z: u32| {
        let layer = hash(cell.z.wrapping_add(z) ^ seed);
        let edge = |y: u32| {
            let row = hash(cell.y.wrapping_add(y) ^ layer);
            let at = |x: u32| {
                let offset = UVec3::new(x, y, z).as_vec3();
                corner(hash(cell.x.wrapping_add(x) ^ row)).dot(inside - offset)
            };
            mix(at(0), at(1), fade.x)
        };
        mix(edge(0), edge(1), fade.y)
    };
    1.4 * mix(face(0), face(1), fade.z)
}

/// Somme d'octaves de bruit, chacune deux fois plus fine et deux fois plus faible.
pub fn fbm(point: Vec3, octaves: u32, seed: u32) -> f32 {
    let mut total = 0.0;
    let mut weight = 0.0;
    let mut amplitude = 1.0;
    let mut position = point;
    for octave in 0..octaves.clamp(1, MAX_OCTAVES) {
        total += amplitude * noise(position, seed.wrapping_add(octave));
        weight += amplitude;
        amplitude *= 0.5;
        // Le décalage évite que toutes les octaves s'annulent ensemble à l'origine.
        position = position * 2.0 + 17.3;
    }
    total / weight
}

/// Crêtes : bruit replié sur lui-même, dans `[0, 1]`, proche de un le long de lignes fines.
pub fn ridges(point: Vec3, octaves: u32, seed: u32) -> f32 {
    let mut total = 0.0;
    let mut weight = 0.0;
    let mut amplitude = 1.0;
    let mut position = point;
    for octave in 0..octaves.clamp(1, MAX_OCTAVES) {
        let crest = (1.0 - noise(position, seed.wrapping_add(octave)).abs()).max(0.0);
        total += amplitude * crest * crest;
        weight += amplitude;
        amplitude *= 0.5;
        position = position * 2.0 + 17.3;
    }
    (total / weight).min(1.0)
}

/// Cellules de Voronoï : distances aux deux germes les plus proches et valeur propre à la
/// cellule, dans `[0, 1)`.
pub fn cells(point: Vec3, seed: u32) -> (f32, f32, f32) {
    let (cell, inside) = locate(point);
    let cell = UVec3::from_array(cell.to_array().map(|v| v.wrapping_sub(1)));
    let (mut first, mut second, mut identity) = (64.0f32, 64.0f32, 0u32);
    for z in 0..3 {
        let layer = hash(cell.z.wrapping_add(z) ^ seed);
        for y in 0..3 {
            let row = hash(cell.y.wrapping_add(y) ^ layer);
            for x in 0..3 {
                let value = hash(cell.x.wrapping_add(x) ^ row);
                let gap = UVec3::new(x, y, z).as_vec3() - 0.5 + corner(value) * 0.5 - inside;
                let square = gap.length_squared();
                if square < first {
                    (first, second, identity) = (square, first, value);
                } else {
                    second = second.min(square);
                }
            }
        }
    }
    (first.sqrt(), second.sqrt(), unit(hash(identity)))
}
