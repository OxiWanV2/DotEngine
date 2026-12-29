use dot_format::{Dot, Shape};
use glam::{Affine3A, Vec3};

use crate::document::{Key, State};

const FLAT: f32 = 1.0e-9;

/// Point visé par le pointeur.
#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub key: Key,
    /// Rang du point dans son morceau.
    pub index: usize,
    pub dot: Dot,
    pub place: Vec3,
    pub normal: Vec3,
    pub distance: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Ray {
    pub origin: Vec3,
    pub way: Vec3,
}

impl Ray {
    pub fn at(&self, distance: f32) -> Vec3 {
        self.origin + self.way * distance
    }

    /// Passage dans le repère d'un groupe. Les distances y sont divisées par son échelle.
    fn within(&self, pose: &Affine3A) -> Self {
        let inverse = pose.inverse();
        // Une composante nulle rendrait indécis un rayon qui longe une face.
        let way = inverse.transform_vector3(self.way).normalize_or_zero();
        let way = Vec3::select(way.abs().cmplt(Vec3::splat(FLAT)), Vec3::splat(FLAT), way);
        Self { origin: inverse.transform_point3(self.origin), way }
    }

    /// Entrée dans une boîte, et axe de la face traversée.
    fn enter(&self, low: Vec3, high: Vec3) -> Option<(f32, usize)> {
        let (a, b) = ((low - self.origin) / self.way, (high - self.origin) / self.way);
        let (near, far) = (a.min(b), a.max(b));
        let axis = near.max_position();
        let is_met = near[axis] <= far.min_element() && far.min_element() >= 0.0;
        is_met.then_some((near[axis], axis))
    }

    pub fn meets_plane(&self, place: Vec3, normal: Vec3) -> Option<f32> {
        let facing = self.way.dot(normal);
        let distance = (place - self.origin).dot(normal) / facing;
        (distance.is_finite() && distance > 0.0).then_some(distance)
    }

    fn meets_dot(&self, dot: &Dot, is_solid: bool) -> Option<(f32, Vec3)> {
        let (place, reach) = (Vec3::from(dot.position), dot.size * 0.5);
        if dot.shape == Shape::Cube.id() {
            let (distance, axis) = self.enter(place - reach, place + reach)?;
            let normal = -Vec3::AXES[axis] * self.way[axis].signum();
            return (distance > 0.0).then_some((distance, normal));
        }
        let Some(normal) = dot.normal().map(Vec3::from) else {
            let along = (place - self.origin).dot(self.way);
            let is_met = along > 0.0 && self.at(along).distance_squared(place) <= reach * reach;
            return is_met.then_some((along, -self.way));
        };
        let is_back = self.way.dot(normal) >= 0.0;
        if is_back && is_solid {
            return None;
        }
        let distance = self.meets_plane(place, normal)?;
        let is_met = self.at(distance).distance_squared(place) <= reach * reach;
        is_met.then_some((distance, if is_back { -normal } else { normal }))
    }
}

/// Premier point visible rencontré par un rayon.
pub fn pick(state: &State, poses: &[Affine3A], ray: &Ray) -> Option<Hit> {
    let views: Vec<Option<(&Affine3A, f32, Ray)>> = (0u16..)
        .zip(poses)
        .map(|(group, pose)| {
            state.is_shown(group).then(|| (pose, pose.matrix3.x_axis.length(), ray.within(pose)))
        })
        .collect();
    let mut nearest: Option<Hit> = None;
    for (key, chunk) in &state.chunks {
        let Some(Some((pose, scale, local))) = views.get(usize::from(key.0)) else {
            continue;
        };
        let limit = nearest.map_or(f32::INFINITY, |hit| hit.distance) / scale;
        if local.enter(chunk.low, chunk.high).is_none_or(|(entry, _)| entry > limit) {
            continue;
        }
        let mut best = (limit, None);
        for (index, dot) in chunk.dots.iter().enumerate() {
            let material = state.frame.materials.get(usize::from(dot.material));
            let is_solid = material.is_some_and(|material| material.solid);
            if let Some((distance, normal)) = local.meets_dot(dot, is_solid)
                && distance < best.0
            {
                best = (distance, Some((index, *dot, normal)));
            }
        }
        if let (distance, Some((index, dot, normal))) = best {
            nearest = Some(Hit {
                key: *key,
                index,
                dot,
                place: ray.at(distance * scale),
                normal: pose.transform_vector3(normal).normalize_or(Vec3::Y),
                distance: distance * scale,
            });
        }
    }
    nearest
}
