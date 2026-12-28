use std::f32::consts::{PI, TAU};

use dot_format::Dot;
use glam::{Vec2, Vec3};

use crate::grid::PoissonSet;
use crate::rng::Rng;

/// Diamètre d'un point, en espacements, pour couvrir une surface sans trou.
pub const COVER: f32 = 2.2;
/// Candidats proposés par carré d'un espacement de côté, à chaque passe.
const CANDIDATES: f32 = 6.0;
/// La seconde passe comble les trous laissés par la première en serrant un peu les points.
const PASSES: [f32; 2] = [1.0, 0.9];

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

    /// Couvre une surface d'aire donnée. `place` reçoit deux coordonnées dans `[0, 1)` et doit
    /// leur faire correspondre un point de densité uniforme, ou rien là où la surface est percée.
    pub fn cover(&mut self, area: f32, mut place: impl FnMut(Vec2) -> Option<Dot>) {
        for tightness in PASSES {
            let wanted = area / (self.spacing * self.spacing) * CANDIDATES + self.rng.unit();
            let start = Vec2::new(self.rng.unit(), self.rng.unit());
            for index in 0..wanted.min(4.0e9) as u32 {
                // Suite R2 : chaque nouveau candidat tombe loin des précédents.
                let step = |ratio: f64| (f64::from(index) * ratio).fract() as f32;
                let spot =
                    start + Vec2::new(step(0.754_877_666_246_692_7), step(0.569_840_290_998_053_2));
                let Some(dot) = place(spot.fract()) else {
                    continue;
                };
                let position = dot.position.into();
                let normal = dot.normal().map_or(Vec3::ZERO, Vec3::from);
                if self.set.is_free(position, normal, self.spacing * tightness) {
                    self.set.insert(position, normal);
                    self.dots.push(dot);
                }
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

    /// Couvre un triangle. `place` reçoit des coordonnées barycentriques.
    pub fn triangle(
        &mut self,
        corners: [Vec3; 3],
        mut place: impl FnMut(Vec3, Vec3) -> Option<Dot>,
    ) {
        let [a, b, c] = corners;
        let area = (b - a).cross(c - a).length() * 0.5;
        self.cover(area, |spot| {
            let spot = if spot.x + spot.y > 1.0 { 1.0 - spot } else { spot };
            let weights = Vec3::new(1.0 - spot.x - spot.y, spot.x, spot.y);
            place(a * weights.x + b * weights.y + c * weights.z, weights)
        });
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

impl Primitive {
    pub fn sample(self, spacing: f32, color: [u8; 4], seed: u64) -> Vec<Dot> {
        let mut sampler = Sampler::new(spacing, seed);
        let dot = |position: Vec3, normal: Vec3| {
            Some(Dot::new(position.into(), spacing * COVER, color).with_normal(normal.into()))
        };
        let ring = |turn: f32| {
            let (sin, cos) = (turn * TAU).sin_cos();
            Vec3::new(cos, 0.0, sin)
        };
        let disc = |sampler: &mut Sampler, radius: f32, y: f32, normal: Vec3| {
            sampler.cover(PI * radius * radius, |spot| {
                dot(ring(spot.x) * radius * spot.y.sqrt() + Vec3::Y * y, normal)
            });
        };

        match self {
            Self::Plane { size } => sampler.cover(size.x * size.y, |spot| {
                let flat = (spot - 0.5) * size;
                dot(Vec3::new(flat.x, 0.0, flat.y), Vec3::Y)
            }),
            Self::Cuboid { size } => {
                for axis in 0..3 {
                    let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                    for side in [-1.0, 1.0] {
                        let normal = Vec3::AXES[axis] * side;
                        sampler.cover(size[u] * size[v], |spot| {
                            let mut unit = normal * 0.5;
                            unit[u] = spot.x - 0.5;
                            unit[v] = spot.y - 0.5;
                            dot(unit * size, normal)
                        });
                    }
                }
            }
            Self::Sphere { radius } => sampler.cover(4.0 * PI * radius * radius, |spot| {
                let y = spot.y * 2.0 - 1.0;
                let normal = ring(spot.x) * (1.0 - y * y).max(0.0).sqrt() + Vec3::Y * y;
                dot(normal * radius, normal)
            }),
            Self::Cylinder { radius, height } => {
                sampler.cover(TAU * radius * height, |spot| {
                    let normal = ring(spot.x);
                    dot(normal * radius + Vec3::Y * (spot.y - 0.5) * height, normal)
                });
                disc(&mut sampler, radius, height * 0.5, Vec3::Y);
                disc(&mut sampler, radius, height * -0.5, Vec3::NEG_Y);
            }
            Self::Cone { radius, height } => {
                let slant = radius.hypot(height);
                sampler.cover(PI * radius * slant, |spot| {
                    let down = spot.y.sqrt();
                    let outward = ring(spot.x);
                    let normal = (outward * height + Vec3::Y * radius) / slant;
                    dot(outward * radius * down + Vec3::Y * height * (0.5 - down), normal)
                });
                disc(&mut sampler, radius, height * -0.5, Vec3::NEG_Y);
            }
            Self::Capsule { radius, height } => {
                // La sphère et le cylindre ont la même aire par unité de hauteur.
                let whole = height + 2.0 * radius;
                sampler.cover(TAU * radius * whole, |spot| {
                    let y = (spot.y - 0.5) * whole;
                    let core = y.clamp(height * -0.5, height * 0.5);
                    let rise = (y - core) / radius;
                    let normal =
                        ring(spot.x) * (1.0 - rise * rise).max(0.0).sqrt() + Vec3::Y * rise;
                    dot(normal * radius + Vec3::Y * core, normal)
                });
            }
            Self::Torus { radius, tube } => {
                let mut rng = Rng::new(seed);
                sampler.cover(TAU * TAU * radius * tube, |spot| {
                    // Le bord extérieur a plus de surface que le bord intérieur : on y tire
                    // proportionnellement plus de points.
                    let mut turn = spot.y;
                    if rng.unit() * (radius + tube) > radius + tube * (turn * TAU).cos() {
                        turn = 0.5 - turn;
                    }
                    let (sin, cos) = (turn * TAU).sin_cos();
                    let outward = ring(spot.x);
                    let normal = outward * cos + Vec3::Y * sin;
                    dot(outward * radius + normal * tube, normal)
                });
            }
        }
        sampler.into_dots()
    }
}
