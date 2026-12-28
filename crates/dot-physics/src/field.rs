use glam::{IVec3, Mat3, Vec3};
use rayon::prelude::*;

use crate::probe::{Contact, Probe};
use crate::tree::{Aabb, Ray};

/// Cases sur chaque côté, au moins.
const LEAST: f32 = 6.0;
/// Cases ajoutées autour de la forme.
const PADDING: f32 = 2.0;
/// Endroits d'un segment où la distance est mesurée.
const ALONG: u32 = 5;

/// Distance signée à la surface d'une forme, mesurée sur une grille : négative à l'intérieur.
#[derive(Clone, Debug)]
pub(crate) struct Field {
    low: Vec3,
    cell: Vec3,
    nodes: IVec3,
    values: Vec<f32>,
}

impl Field {
    /// `longest` est le nombre de cases le long du plus grand côté.
    pub fn new(bounds: &Aabb, longest: f32, distance: impl Fn(Vec3) -> f32 + Sync) -> Self {
        let size = (bounds.high - bounds.low).max(Vec3::splat(1.0e-4));
        let step = size.max_element() / longest.max(LEAST);
        let count = (size / step - 1.0e-3).ceil().max(Vec3::splat(LEAST));
        let cell = size / count;
        let low = bounds.low - cell * PADDING;
        let nodes = (count + 2.0 * PADDING + 1.0).as_ivec3();
        let values = (0..nodes.element_product())
            .into_par_iter()
            .with_min_len(64)
            .map(|index| {
                let node = IVec3::new(
                    index % nodes.x,
                    index / nodes.x % nodes.y,
                    index / nodes.x / nodes.y,
                );
                distance(low + cell * node.as_vec3())
            })
            .collect();
        Self { low, cell, nodes, values }
    }

    /// Vrai si la forme enferme assez de matière pour que son intérieur ait un sens.
    pub fn is_solid(&self) -> bool {
        let deep = -0.5 * self.cell.min_element();
        self.values.iter().filter(|value| **value < deep).count() >= 8
    }

    pub fn volume(&self) -> f32 {
        self.filled().map(|(_, share)| share).sum::<f32>() * self.cell.element_product()
    }

    /// Distance à la surface, et direction qui s'en éloigne vers l'extérieur.
    pub fn at(&self, point: Vec3) -> (f32, Vec3) {
        let spot = (point - self.low) / self.cell;
        let near = spot.clamp(Vec3::ZERO, (self.nodes - 1).as_vec3());
        let (value, slope) = self.measure(near);
        let normal = slope.normalize_or_zero();
        if near == spot {
            return (value, normal);
        }
        let away = (spot - near) * self.cell + normal * value;
        (away.length(), away.normalize_or_zero())
    }

    /// Distance et pente en un point donné en nombre de cases. La pente vaut un partout, sauf là
    /// où deux faces se disputent le point : elle y est plus faible.
    fn measure(&self, near: Vec3) -> (f32, Vec3) {
        let last = (self.nodes - 1).as_vec3();
        let base = near.floor().min(last - 1.0);
        let share = near - base;
        let base = base.as_ivec3();
        let start = (base.x + self.nodes.x * (base.y + self.nodes.y * base.z)) as usize;
        let (row, layer) = (self.nodes.x as usize, (self.nodes.x * self.nodes.y) as usize);
        let mix = |a: f32, b: f32, share: f32| a + (b - a) * share;
        let line = |from: usize| {
            let (a, b) = (self.values[from], self.values[from + 1]);
            (mix(a, b, share.x), b - a)
        };
        let ((a, da), (b, db)) = (line(start), line(start + row));
        let ((c, dc), (d, dd)) = (line(start + layer), line(start + layer + row));
        let (front, back) = (mix(a, b, share.y), mix(c, d, share.y));
        let slope = Vec3::new(
            mix(mix(da, db, share.y), mix(dc, dd, share.y), share.z),
            mix(b - a, d - c, share.z),
            back - front,
        );
        (mix(front, back, share.z), slope / self.cell)
    }

    pub fn touch(&self, probe: &Probe, margin: f32) -> Option<Contact> {
        let (spot, (distance, normal)) = self.closest(probe, margin)?;
        let depth = probe.radius - distance;
        if depth <= -margin || normal == Vec3::ZERO {
            return None;
        }
        // Au-delà d'une arête, la direction change dès qu'on entre dans la matière.
        let inward = distance + self.cell.dot(normal.abs());
        let within = (spot - normal * inward - self.low) / self.cell;
        let within = within.clamp(Vec3::ZERO, (self.nodes - 1).as_vec3());
        let is_face = self.measure(within).1.dot(normal) > 0.9;
        let point = spot - normal * distance;
        Some(Contact { point, normal, depth, is_face })
    }

    /// Endroit d'une sonde le plus proche de la surface, ou le plus enfoncé.
    fn closest(&self, probe: &Probe, margin: f32) -> Option<(Vec3, (f32, Vec3))> {
        if probe.a == probe.b {
            return Some((probe.a, self.at(probe.a)));
        }
        let bounds =
            Aabb { low: self.low, high: self.low + self.cell * (self.nodes - 1).as_vec3() };
        let line = probe.b - probe.a;
        let near = bounds.grown(margin + probe.radius);
        let from = near.entry(&Ray::new(probe.a, line)).filter(|start| *start <= 1.0)?;
        let back = near.entry(&Ray::new(probe.b, -line)).filter(|start| *start <= 1.0)?;
        let (mut low, mut high) = (from, 1.0 - back);
        let mut found: Option<(f32, (f32, Vec3))> = None;
        for _ in 0..2 {
            let step = (high - low) / (ALONG - 1) as f32;
            for index in 0..ALONG {
                let share = low + step * index as f32;
                let here = self.at(probe.a + line * share);
                if found.is_none_or(|best| here.0 < best.1.0) {
                    found = Some((share, here));
                }
            }
            let (share, _) = found?;
            (low, high) = ((share - step * 0.5).max(low), (share + step * 0.5).min(high));
        }
        found.map(|(share, here)| (probe.a + line * share, here))
    }

    /// Centre de gravité et inertie de la matière, pour une masse de un.
    pub fn weigh(&self) -> Option<(Vec3, Mat3)> {
        weigh(self.filled(), self.cell)
    }

    /// Mesures de l'intérieur, avec la part de matière autour de chacune.
    fn filled(&self) -> impl Iterator<Item = (Vec3, f32)> {
        let thick = self.cell.element_sum() / 3.0;
        (0..self.nodes.element_product()).zip(&self.values).map(move |(index, value)| {
            let node = IVec3::new(
                index % self.nodes.x,
                index / self.nodes.x % self.nodes.y,
                index / self.nodes.x / self.nodes.y,
            );
            (self.low + self.cell * node.as_vec3(), (0.5 - value / thick).clamp(0.0, 1.0))
        })
    }
}

/// Centre de gravité et inertie d'un ensemble de petites boîtes de même taille.
pub(crate) fn weigh(boxes: impl Iterator<Item = (Vec3, f32)>, size: Vec3) -> Option<(Vec3, Mat3)> {
    let (mut mass, mut first, mut second) = (0.0, Vec3::ZERO, Mat3::ZERO);
    for (spot, weight) in boxes.filter(|(_, weight)| *weight > 0.0) {
        let moved = spot * weight;
        mass += weight;
        first += moved;
        second += Mat3::from_cols(moved * spot.x, moved * spot.y, moved * spot.z);
    }
    if mass < 8.0 {
        return None;
    }
    let centre = first / mass;
    let own = Mat3::from_diagonal(size * size / 12.0);
    let shifted = Mat3::from_cols(centre * centre.x, centre * centre.y, centre * centre.z);
    let spread = second * mass.recip() - shifted + own;
    let trace = spread.x_axis.x + spread.y_axis.y + spread.z_axis.z;
    Some((centre, Mat3::from_diagonal(Vec3::splat(trace)) - spread))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use dot_core::Primitive;
    use dot_core::rng::Rng;
    use dot_format::Model;
    use glam::{Vec2, Vec3};

    use crate::probe::Probe;
    use crate::shell::Shell;

    #[test]
    fn le_champ_tire_des_points_mesure_la_vraie_distance() {
        let size = Vec3::new(1.2, 0.5, 0.8);
        let dots = Primitive::Cuboid { size }.sample(0.03, [255; 4], 5);
        let field = Shell::of(&Model::from_dots(dots), 0.15).field().unwrap();
        let mut rng = Rng::new(2);
        for _ in 0..4000 {
            let point = rng.direction() * rng.range(0.0, 1.2);
            let out = point.abs() - size * 0.5;
            let expected = out.max(Vec3::ZERO).length() + out.max_element().min(0.0);
            let (distance, normal) = field.at(point);
            assert!((distance - expected).abs() < 0.05, "{point} {distance} {expected}");
            if expected.abs() > 0.02 && out.max_element() > 0.0 {
                assert!(normal.dot(point) > 0.0, "{point} {normal}");
            }
        }
        let on_top = field.touch(&Probe::ball(Vec3::new(0.2, 0.27, 0.1), 0.05), 0.0).unwrap();
        assert!(on_top.is_face && on_top.normal.y > 0.99 && (on_top.depth - 0.03).abs() < 0.01);
        let beside = field.touch(&Probe::ball(Vec3::new(0.63, 0.28, 0.0), 0.06), 0.0).unwrap();
        assert!(!beside.is_face, "{beside:?}");

        let (centre, inertia) = field.weigh().unwrap();
        assert!(centre.length() < 0.01, "{centre}");
        let square = size * size;
        let expected =
            Vec3::new(square.y + square.z, square.x + square.z, square.x + square.y) / 12.0;
        let found = Vec3::new(inertia.x_axis.x, inertia.y_axis.y, inertia.z_axis.z);
        assert!((found / expected - 1.0).abs().max_element() < 0.12, "{found} {expected}");
    }

    #[test]
    fn une_nappe_ouverte_n_a_pas_d_interieur() {
        let dots = Primitive::Plane { size: Vec2::splat(2.0) };
        let shell = Shell::of(&Model::from_dots(dots.sample(0.05, [255; 4], 5)), 0.2);
        assert!(shell.field().is_none());
    }
}
