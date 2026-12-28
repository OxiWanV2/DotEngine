use glam::{IVec3, Vec3};

use crate::rng::{hash, unit};

pub const MAX_OCTAVES: u32 = 8;
/// Au-delà, la simple précision ne distingue plus deux points d'une même case.
const FAR: f32 = 1.0e6;

/// Case du réseau et position dans cette case.
fn locate(point: Vec3) -> (IVec3, Vec3) {
    let point = point.clamp(Vec3::splat(-FAR), Vec3::splat(FAR));
    let floor = point.floor();
    (floor.as_ivec3(), point - floor)
}

fn lattice(cell: IVec3, seed: u32) -> u32 {
    hash(cell.x as u32 ^ hash(cell.y as u32 ^ hash(cell.z as u32 ^ seed)))
}

fn corner(value: u32) -> Vec3 {
    let part = |shift: u32| (value >> shift & 1023) as f32 / 511.5 - 1.0;
    Vec3::new(part(0), part(10), part(20))
}

/// Bruit de gradient, à peu près dans `[-1, 1]`, reproduit à l'identique dans les shaders.
pub fn noise(point: Vec3, seed: u32) -> f32 {
    let (cell, inside) = locate(point);
    let fade = inside * inside * inside * (inside * (inside * 6.0 - 15.0) + 10.0);
    let at = |x: i32, y: i32, z: i32| {
        let offset = IVec3::new(x, y, z);
        corner(lattice(cell + offset, seed)).dot(inside - offset.as_vec3())
    };
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let edge = |y: i32, z: i32| mix(at(0, y, z), at(1, y, z), fade.x);
    let face = |z: i32| mix(edge(0, z), edge(1, z), fade.y);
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
    let (mut first, mut second, mut identity) = (8.0f32, 8.0f32, 0u32);
    for index in 0..27 {
        let offset = IVec3::new(index % 3 - 1, index / 3 % 3 - 1, index / 9 - 1);
        let value = lattice(cell + offset, seed);
        let germ = offset.as_vec3() + (corner(value) * 0.5 + 0.5);
        let distance = germ.distance(inside);
        if distance < first {
            (first, second, identity) = (distance, first, value);
        } else {
            second = second.min(distance);
        }
    }
    (first, second, unit(hash(identity)))
}
