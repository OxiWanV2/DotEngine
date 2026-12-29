use dot_format::Model;
use glam::{DVec3, Vec3};

use crate::blocks::Blocks;
use crate::ground::Ground;
use crate::manifold::feel_box;
use crate::probe::{Contact, Feeler, Probe};
use crate::shell::Shell;
use crate::tree::{Aabb, Ray};

/// Forme solide, dans le repère de l'objet qui la porte.
#[derive(Clone, Debug)]
pub enum Shape {
    Ball {
        radius: f32,
    },
    /// Boîte centrée sur l'origine.
    Cuboid {
        half: Vec3,
    },
    /// Cylindre debout aux bouts arrondis, centré sur l'origine.
    Capsule {
        half: f32,
        radius: f32,
    },
    Shell(Shell),
    Blocks(Blocks),
    Ground(Ground),
}

impl Shape {
    /// Forme d'un modèle : ses cases exactes s'il est posé sur une grille, sa surface résumée à la
    /// taille `detail` sinon.
    pub fn of(model: &Model, detail: f32) -> Self {
        match model.grid {
            Some(grid) => Self::Blocks(Blocks::of(model, grid)),
            None => Self::Shell(Shell::of(model, detail)),
        }
    }

    pub fn cuboid(size: Vec3) -> Self {
        Self::Cuboid { half: size * 0.5 }
    }

    /// Boîte englobante au plus juste.
    pub(crate) fn extent(&self) -> Option<Aabb> {
        match self {
            Self::Shell(shell) => shell.extent(),
            _ => self.bounds(),
        }
    }

    /// Rayon des boules qui arrondissent à peine les coins d'une forme.
    pub(crate) fn rounding(half: Vec3) -> f32 {
        let thin = half.min_element();
        let girth = half.element_sum() - thin - half.max_element();
        (thin * 0.9).min(girth * 0.1)
    }

    /// Coins, arêtes et autres endroits par où la forme peut en toucher une autre dans une zone.
    pub(crate) fn feelers(&self, area: &Aabb, visit: &mut dyn FnMut(Feeler)) {
        match self {
            Self::Ball { radius } => {
                visit(Feeler { probe: Probe::ball(Vec3::ZERO, *radius), mark: 0, is_tip: true });
            }
            Self::Capsule { half, radius } => {
                let (low, high) = (Vec3::NEG_Y * *half, Vec3::Y * *half);
                for (mark, (a, b)) in (0..).zip([(low, low), (high, high), (low, high)]) {
                    visit(Feeler { probe: Probe { a, b, radius: *radius }, mark, is_tip: true });
                }
            }
            Self::Cuboid { half } => feel_box(*half, area, visit),
            Self::Shell(shell) => shell.feelers(area, visit),
            Self::Blocks(blocks) => blocks.feelers(area, visit),
            Self::Ground(_) => {}
        }
    }

    /// Sans limites, comme un sol ou un monde en blocs tenu par le jeu.
    pub(crate) fn is_endless(&self) -> bool {
        match self {
            Self::Ground(_) => true,
            Self::Blocks(blocks) => blocks.is_live(),
            _ => false,
        }
    }

    /// Boîte englobante, ou rien si la forme est vide. Un sol n'a pas de limites.
    pub(crate) fn bounds(&self) -> Option<Aabb> {
        match self {
            Self::Ball { radius } => Some(Aabb::around(Vec3::ZERO, Vec3::splat(*radius))),
            Self::Cuboid { half } => Some(Aabb::around(Vec3::ZERO, *half)),
            Self::Capsule { half, radius } => {
                Some(Aabb::around(Vec3::ZERO, Vec3::new(*radius, half + radius, *radius)))
            }
            Self::Shell(shell) => shell.bounds(),
            Self::Blocks(blocks) => blocks.bounds(),
            Self::Ground(_) => Some(Aabb::around(Vec3::ZERO, Vec3::INFINITY)),
        }
    }

    /// Rencontres d'une sonde placée par rapport à `base`. Les points sont rendus dans ce même
    /// repère.
    pub(crate) fn touch(
        &self,
        base: DVec3,
        probe: &Probe,
        margin: f32,
        visit: &mut dyn FnMut(Contact),
    ) {
        if let Self::Blocks(blocks) = self
            && let Some((near, base)) = blocks.around(base)
        {
            let offset = base.as_vec3();
            return near.touch(&probe.shifted(offset), margin, &mut |contact| {
                visit(Contact { point: contact.point - offset, ..contact });
            });
        }
        let offset = base.as_vec3();
        let local = probe.shifted(offset);
        let mut back = |contact: Contact| {
            if contact.depth > -margin {
                visit(Contact { point: contact.point - offset, ..contact });
            }
        };
        match self {
            Self::Ball { radius } => {
                if let Some(contact) = against_ball(&local, Vec3::ZERO, *radius) {
                    back(contact);
                }
            }
            Self::Capsule { half, radius } => {
                let axis = Probe { a: Vec3::NEG_Y * *half, b: Vec3::Y * *half, radius: 0.0 };
                let (_, on_other) = local.approach(Vec3::ZERO, |point| axis.closest(point));
                if let Some(contact) = against_ball(&local, on_other, *radius) {
                    back(contact);
                }
            }
            Self::Cuboid { half } => {
                if let Some(contact) = against_box(&local, *half) {
                    back(contact);
                }
            }
            Self::Shell(shell) => shell.touch(&local, margin, &mut back),
            Self::Blocks(blocks) => blocks.touch(&local, margin, &mut back),
            Self::Ground(ground) => ground.touch(base, probe, margin, visit),
        }
    }

    pub(crate) fn cast(&self, base: DVec3, direction: Vec3, reach: f32) -> Option<(f32, Vec3)> {
        if let Self::Blocks(blocks) = self
            && let Some((near, base)) = blocks.around(base)
        {
            return near.cast(&Ray::new(base.as_vec3(), direction), reach);
        }
        let ray = Ray::new(base.as_vec3(), direction);
        match self {
            Self::Ball { radius } => cast_ball(&ray, Vec3::ZERO, *radius),
            Self::Capsule { half, radius } => cast_capsule(&ray, *half, *radius),
            Self::Cuboid { half } => cast_box(&ray, *half),
            Self::Shell(shell) => shell.cast(&ray, reach),
            Self::Blocks(blocks) => blocks.cast(&ray, reach),
            Self::Ground(ground) => ground.cast(base, direction, reach),
        }
        .filter(|(distance, _)| *distance <= reach)
    }
}

fn against_ball(probe: &Probe, centre: Vec3, radius: f32) -> Option<Contact> {
    let on_axis = probe.closest(centre);
    let gap = on_axis - centre;
    let normal = gap.try_normalize().unwrap_or(Vec3::Y);
    let depth = probe.radius + radius - gap.length();
    Some(Contact { point: centre + normal * radius, normal, depth, is_face: true })
}

fn against_box(probe: &Probe, half: Vec3) -> Option<Contact> {
    let (on_axis, on_box) = probe.approach(Vec3::ZERO, |point| point.clamp(-half, half));
    if on_axis != on_box {
        let is_face = (on_axis - on_box).abs().cmpgt(Vec3::ZERO).bitmask().count_ones() == 1;
        return probe.against(on_axis, on_box).map(|contact| Contact { is_face, ..contact });
    }
    let gaps = half - on_axis.abs();
    let axis = gaps.min_position();
    let normal = Vec3::AXES[axis] * 1f32.copysign(on_axis[axis]);
    let depth = probe.radius + gaps[axis];
    Some(Contact { point: on_axis + normal * gaps[axis], normal, depth, is_face: true })
}

fn cast_ball(ray: &Ray, centre: Vec3, radius: f32) -> Option<(f32, Vec3)> {
    let gap = ray.origin - centre;
    let along = gap.dot(ray.direction);
    let excess = gap.length_squared() - radius * radius;
    let under = along * along - excess;
    if excess < 0.0 || along > 0.0 || under < 0.0 {
        return None;
    }
    let distance = -along - under.sqrt();
    Some((distance, (gap + ray.direction * distance) / radius))
}

fn cast_capsule(ray: &Ray, half: f32, radius: f32) -> Option<(f32, Vec3)> {
    let flat = |v: Vec3| glam::Vec2::new(v.x, v.z);
    let (origin, direction) = (flat(ray.origin), flat(ray.direction));
    let (a, b) = (direction.length_squared(), origin.dot(direction));
    let c = origin.length_squared() - radius * radius;
    let under = b * b - a * c;
    let side = (a > 1.0e-12 && c >= 0.0 && b < 0.0 && under >= 0.0).then(|| {
        let distance = (-b - under.sqrt()) / a;
        let point = ray.origin + ray.direction * distance;
        (point.y.abs() <= half).then(|| (distance, Vec3::new(point.x, 0.0, point.z) / radius))
    });
    let caps = [Vec3::Y * half, Vec3::NEG_Y * half].map(|centre| cast_ball(ray, centre, radius));
    let hits = caps.into_iter().chain([side.flatten()]).flatten();
    hits.min_by(|a, b| a.0.total_cmp(&b.0))
}

fn cast_box(ray: &Ray, half: Vec3) -> Option<(f32, Vec3)> {
    let block = Aabb::around(Vec3::ZERO, half);
    if ray.origin.abs().cmplt(half).all() {
        return None;
    }
    let distance = block.entry(ray)?;
    let point = ray.origin + ray.direction * distance;
    let axis = (point.abs() - half).max_position();
    Some((distance, Vec3::AXES[axis] * 1f32.copysign(point[axis])))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use dot_core::rng::Rng;
    use glam::{DVec3, Vec3};

    use super::Shape;
    use crate::probe::{Contact, Probe};

    fn deepest(shape: &Shape, base: Vec3, probe: &Probe) -> Option<Contact> {
        let mut found: Option<Contact> = None;
        shape.touch(base.as_dvec3(), probe, 100.0, &mut |contact| {
            if found.is_none_or(|best| contact.depth > best.depth) {
                found = Some(contact);
            }
        });
        found
    }

    /// Une sonde poussée hors de la forme de sa profondeur doit tout juste la frôler, et un rayon
    /// lancé contre la normale doit retrouver la surface.
    #[test]
    fn sortir_de_la_profondeur_annoncee_suffit() {
        let shapes = [
            Shape::Ball { radius: 1.2 },
            Shape::cuboid(Vec3::new(1.0, 2.0, 3.0)),
            Shape::Capsule { half: 0.8, radius: 0.5 },
        ];
        let mut rng = Rng::new(6);
        for shape in &shapes {
            for _ in 0..2000 {
                let base = rng.direction() * rng.range(0.05, 3.0);
                let probe = if rng.unit() < 0.5 {
                    Probe::ball(Vec3::ZERO, 0.3)
                } else {
                    Probe { a: Vec3::NEG_Y * 0.5, b: Vec3::Y * 0.5, radius: 0.3 }
                };
                let contact = deepest(shape, base, &probe).unwrap();
                assert!((contact.normal.length() - 1.0).abs() < 1.0e-4);
                let moved = base + contact.normal * contact.depth;
                let after = deepest(shape, moved, &probe).unwrap();
                assert!(after.depth < 1.0e-2, "{shape:?} {base} {contact:?} {after:?}");

                let outside = moved + contact.normal * 5.0;
                let toward = shape.cast(outside.as_dvec3(), -contact.normal, 20.0);
                if probe.a == probe.b {
                    let (distance, normal) = toward.unwrap();
                    assert!((distance - 5.3).abs() < 1.0e-2, "{shape:?} {distance}");
                    assert!(normal.dot(contact.normal) > 0.0);
                }
            }
        }
    }

    #[test]
    fn un_rayon_parti_de_l_interieur_ne_touche_rien() {
        for shape in [Shape::Ball { radius: 1.0 }, Shape::cuboid(Vec3::splat(2.0))] {
            assert!(shape.cast(DVec3::ZERO, Vec3::X, 10.0).is_none());
            assert!(shape.cast(DVec3::X * 3.0, Vec3::X, 10.0).is_none());
            let (distance, normal) = shape.cast(DVec3::X * 3.0, Vec3::NEG_X, 10.0).unwrap();
            assert!((distance - 2.0).abs() < 1.0e-5 && normal == Vec3::X);
        }
    }
}
