use std::f32::consts::{PI, TAU};

use dot_format::Dot;
use glam::{Vec2, Vec3};
use rayon::prelude::*;

use crate::grid::{PoissonSet, TiledSet};
use crate::rng::Rng;

/// Diamètre d'un point, en espacements, pour couvrir une surface sans trou.
pub const COVER: f32 = 2.2;
/// Candidats proposés par carré d'un espacement de côté, à chaque passe.
const CANDIDATES: f32 = 6.0;
/// La seconde passe comble les trous laissés par la première en serrant un peu les points.
const PASSES: [f32; 2] = [1.0, 0.9];
/// Retrait des points qui longent une arête, en part de leur rayon : ils la couvrent alors sans
/// presque en déborder.
const INSET: f32 = 0.89;
/// Taille du petit point qui remplit chaque coin d'un rectangle, en part des autres.
const CORNER: f32 = 0.4;

/// Surface, en carrés d'un espacement de côté, à partir de laquelle le travail est réparti.
const SHARED: f32 = 4096.0;
/// Candidats examinés ensemble quand le travail est réparti.
const BATCH: usize = 1 << 18;

/// Endroit d'un candidat : la suite R2 place chacun loin des précédents.
fn spread(start: Vec2, index: u32) -> Vec2 {
    let step = |ratio: f64| (f64::from(index) * ratio).fract() as f32;
    (start + Vec2::new(step(0.754_877_666_246_692_7), step(0.569_840_290_998_053_2))).fract()
}

/// Répartit des points sur des surfaces en respectant une distance minimale entre eux.
#[derive(Debug)]
pub struct Sampler {
    spacing: f32,
    set: PoissonSet,
    rng: Rng,
    dots: Vec<Dot>,
}

impl Sampler {
    pub fn new(spacing: f32, seed: u64) -> Self {
        Self { spacing, set: PoissonSet::new(spacing, 1024), rng: Rng::new(seed), dots: Vec::new() }
    }

    pub fn len(&self) -> usize {
        self.dots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.dots.is_empty()
    }

    /// Couvre une surface d'aire donnée. `place` reçoit deux coordonnées dans `[0, 1)` et leur
    /// fait correspondre une position, de densité uniforme, et sa normale. `dress` n'est appelé que
    /// pour les places libres : il rend le point, ou rien là où la surface est percée.
    pub fn cover(
        &mut self,
        area: f32,
        mut place: impl FnMut(Vec2) -> (Vec3, Vec3),
        mut dress: impl FnMut(Vec2, Vec3, Vec3) -> Option<Dot>,
    ) {
        for tightness in PASSES {
            let (start, count) = self.plan(area);
            for index in 0..count {
                let spot = spread(start, index);
                let (position, normal) = place(spot);
                if !self.set.is_free(position, normal, self.spacing * tightness) {
                    continue;
                }
                if let Some(dot) = dress(spot, position, normal) {
                    self.set.insert(position, normal);
                    self.dots.push(dot);
                }
            }
        }
    }

    /// Départ et nombre des candidats d'une passe.
    fn plan(&mut self, area: f32) -> (Vec2, u32) {
        let wanted = area / (self.spacing * self.spacing) * CANDIDATES + self.rng.unit();
        (Vec2::new(self.rng.unit(), self.rng.unit()), wanted.min(4.0e9) as u32)
    }

    /// Comme [`Self::cover`], mais répartie sur tous les cœurs quand la surface est grande.
    fn cover_wide(
        &mut self,
        area: f32,
        place: impl Fn(Vec2) -> (Vec3, Vec3) + Sync,
        dress: impl Fn(Vec3, Vec3) -> Dot + Sync,
    ) {
        if area < SHARED * self.spacing * self.spacing {
            return self.cover(area, place, |_, position, normal| Some(dress(position, normal)));
        }
        let mut tiles = TiledSet::new(self.spacing, &self.set);
        for tightness in PASSES {
            let (start, count) = self.plan(area);
            for first in (0..count).step_by(BATCH) {
                let batch = first..count.min(first.saturating_add(BATCH as u32));
                let places = batch.into_par_iter().map(|index| place(spread(start, index)));
                let kept = tiles.extend(places.collect(), self.spacing * tightness);
                self.dots.par_extend(kept.par_iter().map(|(place, normal)| dress(*place, *normal)));
                kept.into_iter().for_each(|(place, normal)| self.set.insert(place, normal));
            }
        }
    }

    /// Aligne des points réguliers sur une courbe, qui revient ou non à son départ.
    fn row(
        &mut self,
        length: f32,
        is_loop: bool,
        place: impl Fn(f32) -> (Vec3, Vec3),
        dress: impl Fn(Vec3, Vec3) -> Dot,
    ) {
        let parts = (length / self.spacing).ceil().clamp(1.0, 4.0e9);
        for index in 0..parts as u32 + u32::from(!is_loop) {
            let (position, normal) = place(index as f32 / parts);
            // Les deux rangées d'une face très étroite tombent au même endroit.
            if self.set.is_free(position, normal, self.spacing * 0.5) {
                self.set.insert(position, normal);
                self.dots.push(dress(position, normal));
            }
        }
    }

    /// Retient l'emplacement s'il est assez loin de tous les précédents.
    pub fn try_place(&mut self, position: Vec3, normal: Vec3) -> bool {
        let is_free = self.set.is_free(position, normal, self.spacing);
        if is_free {
            self.set.insert(position, normal);
        }
        is_free
    }

    /// Couvre un triangle, dont la normale peut varier. `dress` reçoit les coordonnées
    /// barycentriques de chaque point, sa position et sa normale.
    pub fn triangle(
        &mut self,
        [a, b, c]: [Vec3; 3],
        normal: impl Fn(Vec3) -> Vec3,
        mut dress: impl FnMut(Vec3, Vec3, Vec3) -> Option<Dot>,
    ) {
        let weights = |spot: Vec2| {
            let spot = if spot.x + spot.y > 1.0 { 1.0 - spot } else { spot };
            Vec3::new(1.0 - spot.x - spot.y, spot.x, spot.y)
        };
        let place = |spot| {
            let weights = weights(spot);
            (a * weights.x + b * weights.y + c * weights.z, normal(weights))
        };
        let area = (b - a).cross(c - a).length() * 0.5;
        self.cover(area, place, |spot, position, normal| dress(weights(spot), position, normal));
    }

    pub fn into_dots(self) -> Vec<Dot> {
        self.dots
    }
}

/// Volumes de base, centrés sur l'origine et d'axe vertical.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Primitive {
    Plane { size: Vec2 },
    Cuboid { size: Vec3 },
    Sphere { radius: f32 },
    Cylinder { radius: f32, height: f32 },
    Cone { radius: f32, height: f32 },
    Capsule { radius: f32, height: f32 },
    Torus { radius: f32, tube: f32 },
}

/// Rectangle centré en `centre`, de côtés `sides`.
struct Face {
    centre: Vec3,
    sides: [Vec3; 2],
    normal: Vec3,
}

impl Face {
    /// Couvre le rectangle jusqu'à ses arêtes, avec des points plus serrés s'il est étroit.
    fn cover(&self, spacing: f32, seed: u64, color: [u8; 4], dots: &mut Vec<Dot>) {
        let half = Vec2::from(self.sides.map(|side| side.length() * 0.5));
        let spacing = spacing.min(half.min_element() * 2.0 / COVER).max(1.0e-5);
        let radius = spacing * COVER * 0.5;
        let inner = (half - radius * INSET).max(Vec2::ZERO);
        let [u, v] = self.sides.map(Vec3::normalize_or_zero);
        let at = |spot: Vec2| (self.centre + u * spot.x + v * spot.y, self.normal);
        let dress = |size: f32, position: Vec3| {
            Dot::new(position.into(), size, color).with_normal(self.normal.into())
        };
        let mut sampler = Sampler::new(spacing, seed);
        for side in [Vec2::X, Vec2::NEG_X, Vec2::Y, Vec2::NEG_Y] {
            let (middle, along) = (side * inner, side.perp() * inner);
            let place = |share: f32| at(middle + along * (share * 2.0 - 1.0));
            sampler.row(along.length() * 2.0, false, place, |spot, _| dress(radius * 2.0, spot));
        }
        let place = |spot: Vec2| at((spot * 2.0 - 1.0) * inner);
        let area = 4.0 * inner.x * inner.y;
        sampler.cover_wide(area, place, |spot, _| dress(radius * 2.0, spot));
        let far = half - radius * CORNER * INSET;
        for corner in [Vec2::ONE, Vec2::NEG_ONE, Vec2::new(1.0, -1.0), Vec2::new(-1.0, 1.0)] {
            sampler.dots.push(dress(radius * 2.0 * CORNER, at(corner * far).0));
        }
        dots.append(&mut sampler.dots);
    }
}

impl Primitive {
    pub fn sample(self, spacing: f32, color: [u8; 4], seed: u64) -> Vec<Dot> {
        let mut sampler = Sampler::new(spacing, seed);
        let dress = |position: Vec3, normal: Vec3| {
            Dot::new(position.into(), spacing * COVER, color).with_normal(normal.into())
        };
        let ring = |turn: f32| {
            let (sin, cos) = (turn * TAU).sin_cos();
            Vec3::new(cos, 0.0, sin)
        };
        let inset = spacing * COVER * 0.5 * INSET;
        let disc = |sampler: &mut Sampler, radius: f32, y: f32, normal: Vec3| {
            let reach = (radius - inset).max(0.0);
            let round = |share: f32| (ring(share) * reach + Vec3::Y * y, normal);
            sampler.row(TAU * reach, true, round, dress);
            let place = |spot: Vec2| (ring(spot.x) * reach * spot.y.sqrt() + Vec3::Y * y, normal);
            sampler.cover_wide(PI * reach * reach, place, dress);
        };

        match self {
            Self::Plane { size } => {
                let face = Face {
                    centre: Vec3::ZERO,
                    sides: [Vec3::X * size.x, Vec3::Z * size.y],
                    normal: Vec3::Y,
                };
                face.cover(spacing, seed, color, &mut sampler.dots);
            }
            Self::Cuboid { size } => {
                for axis in 0..3 {
                    for (side, number) in [(-1.0, 0), (1.0, 1)] {
                        let normal = Vec3::AXES[axis] * side;
                        let face = Face {
                            centre: normal * size * 0.5,
                            sides: [1, 2].map(|next| {
                                let across = (axis + next) % 3;
                                Vec3::AXES[across] * size[across]
                            }),
                            normal,
                        };
                        let seed = seed.wrapping_mul(6).wrapping_add(axis as u64 * 2 + number);
                        face.cover(spacing, seed, color, &mut sampler.dots);
                    }
                }
            }
            Self::Sphere { radius } => {
                let place = |spot: Vec2| {
                    let y = spot.y * 2.0 - 1.0;
                    let normal = ring(spot.x) * (1.0 - y * y).max(0.0).sqrt() + Vec3::Y * y;
                    (normal * radius, normal)
                };
                sampler.cover_wide(4.0 * PI * radius * radius, place, dress);
            }
            Self::Cylinder { radius, height } => {
                let inner = (height - inset * 2.0).max(0.0);
                let at = |turn: f32, rise: f32| {
                    let normal = ring(turn);
                    (normal * radius + Vec3::Y * (rise - 0.5) * inner, normal)
                };
                sampler.row(TAU * radius, true, |turn| at(turn, 0.0), dress);
                sampler.row(TAU * radius, true, |turn| at(turn, 1.0), dress);
                sampler.cover_wide(TAU * radius * inner, |spot| at(spot.x, spot.y), dress);
                disc(&mut sampler, radius, height * 0.5, Vec3::Y);
                disc(&mut sampler, radius, height * -0.5, Vec3::NEG_Y);
            }
            Self::Cone { radius, height } => {
                let slant = radius.hypot(height).max(1.0e-6);
                let lowest = (1.0 - inset / slant).max(0.0);
                let at = |turn: f32, down: f32| {
                    let outward = ring(turn);
                    let normal = (outward * height + Vec3::Y * radius) / slant;
                    (outward * radius * down + Vec3::Y * height * (0.5 - down), normal)
                };
                sampler.row(TAU * radius * lowest, true, |turn| at(turn, lowest), dress);
                let place = |spot: Vec2| at(spot.x, spot.y.sqrt() * lowest);
                sampler.cover_wide(PI * radius * slant * lowest * lowest, place, dress);
                disc(&mut sampler, radius, height * -0.5, Vec3::NEG_Y);
            }
            Self::Capsule { radius, height } => {
                // La sphère et le cylindre ont la même aire par unité de hauteur.
                let whole = height + 2.0 * radius;
                let place = |spot: Vec2| {
                    let y = (spot.y - 0.5) * whole;
                    let core = y.clamp(height * -0.5, height * 0.5);
                    let rise = (y - core) / radius;
                    let normal =
                        ring(spot.x) * (1.0 - rise * rise).max(0.0).sqrt() + Vec3::Y * rise;
                    (normal * radius + Vec3::Y * core, normal)
                };
                sampler.cover_wide(TAU * radius * whole, place, dress);
            }
            Self::Torus { radius, tube } => {
                let place = |spot: Vec2| {
                    // Le bord extérieur a plus de surface que le bord intérieur : on y tire
                    // proportionnellement plus de points.
                    let mut turn = spot.y;
                    let toss = (spot.x * 4099.0 + spot.y * 2053.0).fract();
                    if toss * (radius + tube) > radius + tube * (turn * TAU).cos() {
                        turn = 0.5 - turn;
                    }
                    let (sin, cos) = (turn * TAU).sin_cos();
                    let outward = ring(spot.x);
                    let normal = outward * cos + Vec3::Y * sin;
                    (outward * radius + normal * tube, normal)
                };
                sampler.cover_wide(TAU * TAU * radius * tube, place, dress);
            }
        }
        sampler.into_dots()
    }
}
