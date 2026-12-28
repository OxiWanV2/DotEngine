use glam::Vec3;

use crate::tree::Aabb;

/// Segment épaissi, qu'on teste contre une forme : une boule si ses deux bouts se confondent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Probe {
    pub a: Vec3,
    pub b: Vec3,
    pub radius: f32,
}

/// Rencontre d'une sonde et d'une forme.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    /// Point de la forme le plus enfoncé.
    pub point: Vec3,
    /// Direction qui sort de la forme.
    pub normal: Vec3,
    /// Longueur à parcourir le long de la normale pour ne plus se toucher. Négative si les deux
    /// sont seulement proches.
    pub depth: f32,
}

impl Probe {
    pub fn ball(centre: Vec3, radius: f32) -> Self {
        Self { a: centre, b: centre, radius }
    }

    pub fn shifted(&self, offset: Vec3) -> Self {
        Self { a: self.a + offset, b: self.b + offset, radius: self.radius }
    }

    pub fn bounds(&self, margin: f32) -> Aabb {
        let line = Aabb { low: self.a.min(self.b), high: self.a.max(self.b) };
        line.grown(self.radius + margin)
    }

    /// Point de l'axe le plus proche d'un point donné.
    pub fn closest(&self, point: Vec3) -> Vec3 {
        let along = self.b - self.a;
        let length = along.length_squared();
        if length <= 0.0 {
            return self.a;
        }
        self.a + along * ((point - self.a).dot(along) / length).clamp(0.0, 1.0)
    }

    /// Couple de points les plus proches entre l'axe et une forme convexe, connue par son point le
    /// plus proche d'un point donné.
    pub fn approach(&self, start: Vec3, nearest: impl Fn(Vec3) -> Vec3) -> (Vec3, Vec3) {
        let mut on_axis = self.closest(start);
        let mut on_shape = nearest(on_axis);
        if self.a != self.b {
            for _ in 0..6 {
                let next = self.closest(on_shape);
                if next.distance_squared(on_axis) < 1.0e-12 {
                    break;
                }
                on_axis = next;
                on_shape = nearest(on_axis);
            }
        }
        (on_axis, on_shape)
    }

    /// Rencontre avec un point extérieur à l'axe.
    pub fn against(&self, on_axis: Vec3, point: Vec3) -> Option<Contact> {
        let gap = on_axis - point;
        let distance = gap.length();
        let normal = gap.try_normalize()?;
        Some(Contact { point, normal, depth: self.radius - distance })
    }
}
