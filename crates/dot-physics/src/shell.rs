use std::collections::HashMap;

use dot_core::pose::{pose_matrices, rest_joints};
use dot_format::Model;
use glam::{IVec3, Vec2, Vec3};

use crate::probe::{Contact, Probe};
use crate::tree::{Aabb, Ray, Tree};

/// Morceaux de surface au plus : au-delà, ils sont élargis.
const MAX_PATCHES: usize = 400_000;
/// Un point sans normale n'a pas de face : feuillage, fumée, étincelle.
const LEAST_NORMAL: f32 = 0.3;

/// Rectangle orienté qui résume les points d'une petite zone.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Patch {
    centre: Vec3,
    normal: Vec3,
    /// Direction du premier côté.
    along: Vec3,
    /// Demi-longueur des deux côtés.
    half: Vec2,
}

/// Surface solide tirée des points d'un modèle.
#[derive(Clone, Debug)]
pub struct Shell {
    patches: Vec<Patch>,
    /// Marge qui ferme les fentes entre rectangles voisins, pour les rayons seulement : une boule
    /// ne les sent pas.
    slack: f32,
    tree: Tree,
    bounds: Aabb,
}

#[derive(Clone, Copy, Default)]
struct Heap {
    centre: Vec3,
    normal: Vec3,
    weight: f32,
}

impl Shell {
    /// Résume la surface d'un modèle au repos par des rectangles de la taille `detail`. Seuls
    /// comptent les points orientés dont la matière forme une surface fermée.
    pub fn of(model: &Model, detail: f32) -> Self {
        let places = pose_matrices(&model.groups, &rest_joints(&model.groups));
        let solid = |dot: &&dot_format::Dot| {
            let group = &model.groups[usize::from(dot.group)];
            model.materials[usize::from(dot.material)].solid && group.visible
        };
        let points: Vec<(Vec3, Vec3, f32)> = model
            .dots
            .iter()
            .filter(solid)
            .filter_map(|dot| {
                let place = &places[usize::from(dot.group)];
                let normal = place.transform_vector3(dot.normal()?.into()).try_normalize()?;
                let size = dot.size * place.matrix3.x_axis.length();
                Some((place.transform_point3(dot.position.into()), normal, size))
            })
            .collect();
        let mut detail = detail.max(1.0e-4);
        let mut patches = gather(&points, detail);
        while patches.len() > MAX_PATCHES {
            detail *= 1.5;
            patches = gather(&points, detail);
        }
        let slack = points.iter().map(|point| point.2).sum::<f32>() / points.len().max(1) as f32;
        let boxes: Vec<(Aabb, u32)> =
            patches.iter().zip(0..).map(|(patch, index)| (patch.bounds(slack), index)).collect();
        let bounds = boxes.iter().fold(Aabb::NOWHERE, |whole, (item, _)| whole.union(item));
        Self { patches, slack, tree: Tree::new(boxes), bounds }
    }

    /// Nombre de rectangles.
    pub fn len(&self) -> usize {
        self.patches.len()
    }

    pub fn is_empty(&self) -> bool {
        self.patches.is_empty()
    }

    pub(crate) fn bounds(&self) -> Option<Aabb> {
        (!self.is_empty()).then_some(self.bounds)
    }

    pub(crate) fn touch(&self, probe: &Probe, margin: f32, visit: &mut dyn FnMut(Contact)) {
        self.tree.overlaps(&probe.bounds(margin), &mut |index| {
            let found = self.patches[index as usize].touch(probe);
            if let Some(contact) = found.filter(|contact| contact.depth > -margin) {
                visit(contact);
            }
        });
    }

    pub(crate) fn cast(&self, ray: &Ray, reach: f32) -> Option<(f32, Vec3)> {
        let mut nearest = (reach, None);
        self.tree.along(ray, reach, &mut |index| {
            let patch = &self.patches[index as usize];
            let distance = patch.cast(ray, self.slack);
            if let Some(distance) = distance.filter(|distance| *distance <= nearest.0) {
                nearest = (distance, Some(patch.normal));
            }
            nearest.0
        });
        nearest.1.map(|normal| (nearest.0, normal))
    }
}

/// Regroupe les points par case et par orientation dominante, puis ajuste un rectangle sur chaque
/// groupe.
fn gather(points: &[(Vec3, Vec3, f32)], detail: f32) -> Vec<Patch> {
    let key = |(point, normal, _): &(Vec3, Vec3, f32)| {
        let axis = normal.abs().max_position();
        let cell = (point / detail).floor().clamp(Vec3::splat(-1.0e9), Vec3::splat(1.0e9));
        (cell.as_ivec3(), axis as u8 * 2 + u8::from(normal[axis] < 0.0))
    };
    let mut heaps: HashMap<(IVec3, u8), Heap> = HashMap::new();
    for point in points {
        let heap = heaps.entry(key(point)).or_default();
        let weight = point.2 * point.2;
        heap.centre += point.0 * weight;
        heap.normal += point.1 * weight;
        heap.weight += weight;
    }
    let mut patches: HashMap<(IVec3, u8), (Patch, Vec2, Vec2)> = heaps
        .into_iter()
        .filter_map(|(key, heap)| {
            let mean = heap.normal / heap.weight;
            let normal = mean.try_normalize().filter(|_| mean.length() > LEAST_NORMAL)?;
            // Un côté le long des axes du monde : les murs droits sont couverts exactement.
            let axis = Vec3::AXES[(usize::from(key.1 / 2) + 1) % 3];
            let along = (axis - normal * axis.dot(normal)).try_normalize()?;
            let centre = heap.centre / heap.weight;
            let patch = Patch { centre, normal, along, half: Vec2::ZERO };
            let is_sound = centre.is_finite();
            is_sound.then_some((key, (patch, Vec2::INFINITY, Vec2::NEG_INFINITY)))
        })
        .collect();
    for point in points {
        if let Some((patch, low, high)) = patches.get_mut(&key(point)) {
            let spot = patch.spot(point.0);
            (*low, *high) = (low.min(spot), high.max(spot));
        }
    }
    let mut patches: Vec<Patch> = patches
        .into_values()
        .map(|(patch, low, high)| {
            let middle = (low + high) * 0.5;
            let centre = patch.centre + patch.along * middle.x + patch.across() * middle.y;
            Patch { centre, half: (high - low) * 0.5, ..patch }
        })
        .collect();
    // L'ordre d'une table de hachage change à chaque lancement, pas celui des collisions.
    patches.sort_unstable_by(|a, b| {
        let by = |axis: usize| a.centre[axis].total_cmp(&b.centre[axis]);
        by(0).then(by(1)).then(by(2)).then(a.normal.x.total_cmp(&b.normal.x))
    });
    patches
}

impl Patch {
    fn across(&self) -> Vec3 {
        self.normal.cross(self.along)
    }

    fn bounds(&self, slack: f32) -> Aabb {
        let half = self.half + slack;
        Aabb::around(self.centre, self.along.abs() * half.x + self.across().abs() * half.y)
    }

    /// Coordonnées d'un point dans le plan du rectangle.
    fn spot(&self, point: Vec3) -> Vec2 {
        let gap = point - self.centre;
        Vec2::new(gap.dot(self.along), gap.dot(self.across()))
    }

    fn closest(&self, point: Vec3) -> Vec3 {
        let spot = self.spot(point).clamp(-self.half, self.half);
        self.centre + self.along * spot.x + self.across() * spot.y
    }

    fn height(&self, point: Vec3) -> f32 {
        (point - self.centre).dot(self.normal)
    }

    fn is_above(&self, point: Vec3, slack: f32) -> bool {
        self.spot(point).abs().cmple(self.half + slack).all()
    }

    fn touch(&self, probe: &Probe) -> Option<Contact> {
        let (on_axis, on_patch) = probe.approach(self.centre, |point| self.closest(point));
        // Une face repousse toujours vers l'extérieur, même quand la sonde l'a un peu dépassée.
        let lowest = [probe.a, probe.b, on_axis]
            .into_iter()
            .filter(|point| self.is_above(*point, 0.0))
            .map(|point| (self.height(point), point))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((height, point)) = lowest {
            let contact = Contact {
                point: point - self.normal * height,
                normal: self.normal,
                depth: probe.radius - height,
            };
            return (height > -probe.radius).then_some(contact);
        }
        probe.against(on_axis, on_patch).filter(|_| self.height(on_axis) > 0.0)
    }

    fn cast(&self, ray: &Ray, slack: f32) -> Option<f32> {
        let facing = ray.direction.dot(self.normal);
        if facing >= 0.0 {
            return None;
        }
        let distance = (self.centre - ray.origin).dot(self.normal) / facing;
        let point = ray.origin + ray.direction * distance;
        (distance >= 0.0 && self.is_above(point, slack)).then_some(distance)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use dot_core::Primitive;
    use dot_core::rng::Rng;
    use dot_format::{Dot, Model};
    use glam::{Vec2, Vec3};

    use super::Shell;
    use crate::probe::{Contact, Probe};
    use crate::tree::Ray;

    fn shell(primitive: Primitive, detail: f32) -> Shell {
        Shell::of(&Model::from_dots(primitive.sample(0.03, [255; 4], 5)), detail)
    }

    fn deepest(shell: &Shell, probe: &Probe) -> Option<Contact> {
        let mut found: Option<Contact> = None;
        shell.touch(probe, 0.0, &mut |contact| {
            if found.is_none_or(|best| contact.depth > best.depth) {
                found = Some(contact);
            }
        });
        found
    }

    #[test]
    fn une_plaque_porte_partout_a_la_meme_hauteur() {
        let floor = shell(Primitive::Plane { size: Vec2::splat(4.0) }, 0.25);
        assert!(floor.len() < 400);
        let mut rng = Rng::new(1);
        for _ in 0..2000 {
            let place = Vec3::new(rng.range(-1.9, 1.9), 0.19, rng.range(-1.9, 1.9));
            let contact = deepest(&floor, &Probe::ball(place, 0.2)).unwrap();
            assert!((contact.depth - 0.01).abs() < 1.0e-3 && contact.normal.y > 0.999);
            assert!(deepest(&floor, &Probe::ball(place + Vec3::Y * 0.02, 0.2)).is_none());
        }
    }

    #[test]
    fn une_sphere_de_points_se_comporte_comme_une_sphere() {
        let ball = shell(Primitive::Sphere { radius: 1.0 }, 0.2);
        let mut rng = Rng::new(2);
        for _ in 0..2000 {
            let direction = rng.direction();
            let probe = Probe::ball(direction * 1.25, 0.3);
            let contact = deepest(&ball, &probe).unwrap();
            assert!((contact.depth - 0.05).abs() < 0.02, "{contact:?}");
            assert!(contact.normal.dot(direction) > 0.96);
            let ray = Ray::new(direction * 3.0, -direction);
            let (distance, normal) = ball.cast(&ray, 10.0).unwrap();
            assert!((distance - 2.0).abs() < 0.03 && normal.dot(direction) > 0.96);
        }
    }

    #[test]
    fn une_capsule_debout_touche_le_sol_et_le_mur() {
        let block = shell(Primitive::Cuboid { size: Vec3::splat(2.0) }, 0.2);
        let standing = |x: f32, y: f32| Probe {
            a: Vec3::new(x, y + 0.3, 0.1),
            b: Vec3::new(x, y + 1.5, 0.1),
            radius: 0.3,
        };
        let top = deepest(&block, &standing(0.2, 0.95)).unwrap();
        assert!(top.normal.y > 0.99 && (top.depth - 0.05).abs() < 0.01, "{top:?}");
        let side = deepest(&block, &standing(1.25, -0.5)).unwrap();
        assert!(side.normal.x > 0.99 && (side.depth - 0.05).abs() < 0.01, "{side:?}");
        assert!(deepest(&block, &standing(1.35, -0.5)).is_none());
    }

    #[test]
    fn les_points_sans_face_ne_sont_pas_solides() {
        let mut model = Model::from_dots(vec![Dot::new([0.0; 3], 0.1, [255; 4]); 10]);
        assert!(Shell::of(&model, 0.1).is_empty());
        model.dots = Primitive::Sphere { radius: 1.0 }.sample(0.1, [255; 4], 1);
        model.materials[0].solid = false;
        assert!(Shell::of(&model, 0.1).bounds().is_none());
    }

    #[test]
    fn un_rayon_traverse_une_face_vue_de_dos() {
        let ball = shell(Primitive::Sphere { radius: 1.0 }, 0.2);
        assert!(ball.cast(&Ray::new(Vec3::ZERO, Vec3::X), 10.0).is_none());
        assert!(ball.cast(&Ray::new(Vec3::X * 3.0, Vec3::X), 10.0).is_none());
        assert!(ball.cast(&Ray::new(Vec3::X * 3.0, Vec3::NEG_X), 1.5).is_none());
    }
}
