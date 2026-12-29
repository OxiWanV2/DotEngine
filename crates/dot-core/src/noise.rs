use std::array::from_fn;

use glam::Vec3;

use crate::rng::{hash, unit};

pub const MAX_OCTAVES: u32 = 8;
/// Au-delà, la simple précision ne distingue plus deux points d'une même case.
const FAR: f32 = 1.0e6;

/// `N` positions calculées ensemble, composante par composante : le compilateur en fait des
/// instructions vectorielles.
pub type Wide<const N: usize> = [[f32; N]; 3];

/// Case du réseau et position dans cette case.
#[inline(always)]
fn locate<const N: usize>(points: &Wide<N>) -> ([[u32; N]; 3], Wide<N>) {
    let mut cell = [[0; N]; 3];
    let mut inside = [[0.0; N]; 3];
    for axis in 0..3 {
        for lane in 0..N {
            // `clamp` laisserait passer un NaN.
            #[allow(clippy::manual_clamp)]
            let place = points[axis][lane].max(-FAR).min(FAR);
            // `floor` serait un appel de fonction sur les processeurs les plus anciens.
            let near = place as i32;
            let low = near - i32::from(near as f32 > place);
            cell[axis][lane] = low as u32;
            inside[axis][lane] = place - low as f32;
        }
    }
    (cell, inside)
}

#[inline(always)]
fn corner(value: u32) -> [f32; 3] {
    [0, 10, 20].map(|shift| (value >> shift & 1023) as f32 / 511.5 - 1.0)
}

/// Bruit de gradient, à peu près dans `[-1, 1]`, reproduit à l'identique dans les shaders.
pub fn noise(point: Vec3, seed: u32) -> f32 {
    noise_wide::<1>(&one(point), seed)[0]
}

/// Somme d'octaves de bruit, chacune deux fois plus fine et deux fois plus faible.
pub fn fbm(point: Vec3, octaves: u32, seed: u32) -> f32 {
    fbm_wide::<1>(&one(point), octaves, seed)[0]
}

/// Crêtes : bruit replié sur lui-même, dans `[0, 1]`, proche de un le long de lignes fines.
pub fn ridges(point: Vec3, octaves: u32, seed: u32) -> f32 {
    ridges_wide::<1>(&one(point), octaves, seed)[0]
}

/// Cellules de Voronoï : distances aux deux germes les plus proches et valeur propre à la
/// cellule, dans `[0, 1)`.
pub fn cells(point: Vec3, seed: u32) -> (f32, f32, f32) {
    let [[first], [second], [identity]] = cells_wide::<1>(&one(point), seed);
    (first, second, identity)
}

fn one(point: Vec3) -> Wide<1> {
    point.to_array().map(|part| [part])
}

/// Suite du hachage d'une case, une composante après l'autre.
#[inline(always)]
fn chain<const N: usize>(cell: &[u32; N], step: u32, key: &[u32; N]) -> [u32; N] {
    from_fn(|lane| hash(cell[lane].wrapping_add(step) ^ key[lane]))
}

#[inline(always)]
fn mix<const N: usize>(ends: &[[f32; N]], fade: &[f32; N]) -> [f32; N] {
    from_fn(|lane| ends[0][lane] + (ends[1][lane] - ends[0][lane]) * fade[lane])
}

#[inline(always)]
pub fn noise_wide<const N: usize>(points: &Wide<N>, seed: u32) -> [f32; N] {
    let (cell, inside) = locate(points);
    let mut fade = inside;
    for t in fade.iter_mut().flatten() {
        *t = *t * *t * *t * (*t * (*t * 6.0 - 15.0) + 10.0);
    }
    let mut faces = [[0.0; N]; 2];
    for z in 0..2 {
        let layer = chain(&cell[2], z, &[seed; N]);
        let mut edges = [[0.0; N]; 2];
        for y in 0..2 {
            let row = chain(&cell[1], y, &layer);
            let mut ends = [[0.0; N]; 2];
            for x in 0..2 {
                let key = chain(&cell[0], x, &row);
                for lane in 0..N {
                    let [a, b, c] = corner(key[lane]);
                    ends[x as usize][lane] = a * (inside[0][lane] - x as f32)
                        + b * (inside[1][lane] - y as f32)
                        + c * (inside[2][lane] - z as f32);
                }
            }
            edges[y as usize] = mix(&ends, &fade[0]);
        }
        faces[z as usize] = mix(&edges, &fade[1]);
    }
    mix(&faces, &fade[2]).map(|value| 1.4 * value)
}

/// Additionne des octaves de plus en plus fines et faibles, puis ramène la somme à une moyenne.
#[inline(always)]
fn octaves_wide<const N: usize>(
    points: &Wide<N>,
    octaves: u32,
    seed: u32,
    shape: impl Fn(f32) -> f32,
) -> [f32; N] {
    let mut total = [0.0; N];
    let (mut weight, mut amplitude) = (0.0, 1.0);
    let mut position = *points;
    for octave in 0..octaves.clamp(1, MAX_OCTAVES) {
        let value = noise_wide(&position, seed.wrapping_add(octave));
        for lane in 0..N {
            total[lane] += amplitude * shape(value[lane]);
        }
        weight += amplitude;
        amplitude *= 0.5;
        // Le décalage évite que toutes les octaves s'annulent ensemble à l'origine.
        position = position.map(|axis| axis.map(|part| part * 2.0 + 17.3));
    }
    total.map(|total| total / weight)
}

#[inline(always)]
pub fn fbm_wide<const N: usize>(points: &Wide<N>, octaves: u32, seed: u32) -> [f32; N] {
    octaves_wide(points, octaves, seed, |value| value)
}

#[inline(always)]
pub fn ridges_wide<const N: usize>(points: &Wide<N>, octaves: u32, seed: u32) -> [f32; N] {
    let crest = |value: f32| {
        let crest = (1.0 - value.abs()).max(0.0);
        crest * crest
    };
    octaves_wide(points, octaves, seed, crest).map(|value| value.min(1.0))
}

#[inline(always)]
pub fn cells_wide<const N: usize>(points: &Wide<N>, seed: u32) -> Wide<N> {
    let (cell, inside) = locate(points);
    let (mut first, mut second) = ([64.0f32; N], [64.0f32; N]);
    let mut identity = [0u32; N];
    // La recherche commence une case plus bas.
    let cell = cell.map(|axis| axis.map(|part| part.wrapping_sub(1)));
    for z in 0..3 {
        let layer = chain(&cell[2], z, &[seed; N]);
        for y in 0..3 {
            let row = chain(&cell[1], y, &layer);
            for x in 0..3 {
                let key = chain(&cell[0], x, &row);
                for lane in 0..N {
                    let [a, b, c] = corner(key[lane]).map(|part| part * 0.5 - 0.5);
                    let x = x as f32 + a - inside[0][lane];
                    let y = y as f32 + b - inside[1][lane];
                    let z = z as f32 + c - inside[2][lane];
                    let square = x * x + y * y + z * z;
                    let (near, far) = (first[lane], second[lane]);
                    let is_first = square < near;
                    first[lane] = if is_first { square } else { near };
                    second[lane] = if is_first { near } else { far.min(square) };
                    identity[lane] = if is_first { key[lane] } else { identity[lane] };
                }
            }
        }
    }
    [first.map(f32::sqrt), second.map(f32::sqrt), identity.map(|value| unit(hash(value)))]
}
