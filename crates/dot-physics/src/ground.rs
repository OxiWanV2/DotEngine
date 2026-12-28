use std::fmt;
use std::sync::Arc;

use glam::{DVec2, DVec3, Vec3};

use crate::probe::{Contact, Probe};

type Height = dyn Fn(DVec2) -> f64 + Send + Sync;

/// Sol sans limites, donné par une fonction : sa hauteur en chaque point du plan XZ.
#[derive(Clone)]
pub struct Ground {
    height: Arc<Height>,
    /// Écart entre deux mesures de la pente.
    detail: f64,
}

impl fmt::Debug for Ground {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ground").field("detail", &self.detail).finish_non_exhaustive()
    }
}

impl Ground {
    /// `detail` est la taille des plus petits reliefs à ressentir.
    pub fn new(detail: f32, height: impl Fn(DVec2) -> f64 + Send + Sync + 'static) -> Self {
        Self { height: Arc::new(height), detail: f64::from(detail).max(1.0e-4) }
    }

    pub fn height(&self, place: DVec2) -> f64 {
        (self.height)(place)
    }

    pub fn normal(&self, place: DVec2) -> Vec3 {
        let half = self.detail * 0.5;
        let slope = |axis: DVec2| {
            (self.height(place + axis * half) - self.height(place - axis * half)) / self.detail
        };
        DVec3::new(-slope(DVec2::X), 1.0, -slope(DVec2::Y)).normalize().as_vec3()
    }

    pub(crate) fn touch(
        &self,
        base: DVec3,
        probe: &Probe,
        margin: f32,
        visit: &mut dyn FnMut(Contact),
    ) {
        let ends = [probe.a, probe.b];
        for end in &ends[..if probe.a == probe.b { 1 } else { 2 }] {
            let centre = base + end.as_dvec3();
            let mut place = centre.xz();
            let mut nearest = (0.0, Vec3::Y);
            // En pente, le point le plus proche n'est pas exactement dessous : on s'en approche.
            for _ in 0..3 {
                let foot = DVec3::new(place.x, self.height(place), place.y);
                let normal = self.normal(place);
                let gap = (centre - foot).dot(normal.as_dvec3());
                nearest = (gap as f32, normal);
                place = (centre - normal.as_dvec3() * gap).xz();
            }
            let (gap, normal) = nearest;
            let depth = probe.radius - gap;
            if depth > -margin {
                visit(Contact { point: *end - normal * gap, normal, depth, is_face: true });
            }
        }
    }

    pub(crate) fn cast(&self, base: DVec3, direction: Vec3, reach: f32) -> Option<(f32, Vec3)> {
        let direction = direction.as_dvec3();
        let above = |distance: f64| {
            let point = base + direction * distance;
            point.y - self.height(point.xz())
        };
        let reach = f64::from(reach);
        let mut last = 0.0;
        let mut height = above(0.0);
        if height < 0.0 {
            return None;
        }
        while last < reach {
            // Loin du sol, on avance plus vite ; au ras du sol, jamais plus qu'un relief.
            let step = (height * 0.4).max(self.detail);
            let next = (last + step).min(reach);
            let now = above(next);
            if now < 0.0 {
                let (mut low, mut high) = (last, next);
                for _ in 0..24 {
                    let middle = (low + high) * 0.5;
                    if above(middle) < 0.0 { high = middle } else { low = middle }
                }
                let point = base + direction * high;
                return Some((high as f32, self.normal(point.xz())));
            }
            (last, height) = (next, now);
        }
        None
    }
}

trait Flat {
    fn xz(self) -> DVec2;
}

impl Flat for DVec3 {
    fn xz(self) -> DVec2 {
        DVec2::new(self.x, self.z)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use dot_core::rng::Rng;
    use glam::{DVec2, DVec3, Vec3};

    use super::Ground;
    use crate::probe::Probe;

    fn hills() -> Ground {
        Ground::new(0.1, |p: DVec2| (p.x * 0.3).sin() * 2.0 + (p.y * 0.2).cos() * 3.0)
    }

    #[test]
    fn une_boule_posee_affleure_le_sol() {
        let ground = hills();
        let mut rng = Rng::new(8);
        for _ in 0..500 {
            let place = DVec2::new(f64::from(rng.range(-1.0e4, 1.0e4)), f64::from(rng.unit()));
            let foot = DVec3::new(place.x, ground.height(place), place.y);
            for (gap, expected) in [(0.0, 0.0), (0.05, -0.05), (-0.1, 0.1)] {
                let centre = foot + (ground.normal(place) * (0.4 + gap)).as_dvec3();
                let mut depth = f32::NAN;
                ground.touch(centre, &Probe::ball(Vec3::ZERO, 0.4), 1.0, &mut |c| depth = c.depth);
                assert!((depth - expected).abs() < 5.0e-3, "{gap} : {depth}");
            }
        }
    }

    #[test]
    fn un_rayon_touche_la_premiere_colline() {
        let ground = hills();
        let start = DVec3::new(0.0, 30.0, 0.0);
        let (distance, normal) = ground.cast(start, Vec3::NEG_Y, 100.0).unwrap();
        assert!((distance - 27.0).abs() < 1.0e-3 && normal.y > 0.8);
        assert!(ground.cast(start, Vec3::Y, 100.0).is_none());
        assert!(ground.cast(start, Vec3::NEG_Y, 20.0).is_none());
        let skim = Vec3::new(1.0, -0.2, 0.3).normalize();
        let (distance, _) = ground.cast(start, skim, 500.0).unwrap();
        let hit = start + skim.as_dvec3() * f64::from(distance);
        assert!((hit.y - ground.height(DVec2::new(hit.x, hit.z))).abs() < 1.0e-2);
    }
}
