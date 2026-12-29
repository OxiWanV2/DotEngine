use std::collections::HashMap;

use dot_core::pose::{pose_matrices, rest_joints};
use dot_format::Model;
use glam::{IVec3, Mat3, Vec2, Vec3};
use rayon::prelude::*;

use crate::field::Field;
use crate::hull::SHARP;
use crate::probe::{Contact, Feeler, Probe};
use crate::shape::Shape;
use crate::tree::{Aabb, Ray, Tree};

/// Morceaux de surface au plus : au-delà, ils sont élargis.
const MAX_PATCHES: usize = 400_000;
/// Part du champ de vision au-delà de laquelle un point est à l'intérieur d'une surface.
const ENCLOSED: f32 = 0.6;
/// Finesse du champ de distance, en cases le long du plus grand côté.
const FIELD: f32 = 28.0;
/// Directions dans lesquelles sont cherchés les points les plus avancés, et points examinés.
const OUTWARD: usize = 192;
const EXAMINED: usize = 1 << 20;
/// Un point sans normale n'a pas de face : feuillage, fumée, étincelle.
const LEAST_NORMAL: f32 = 0.3;
/// Surface qu'un point couvre autour de son centre, en part de sa taille. Les points qui longent
/// une arête sont en retrait d'autant.
const COVERED: f32 = 0.445;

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

const CORNERS: [Vec2; 4] =
    [Vec2::new(-1.0, -1.0), Vec2::new(1.0, -1.0), Vec2::new(-1.0, 1.0), Vec2::new(1.0, 1.0)];
const SIDES: [Vec2; 4] = [Vec2::X, Vec2::NEG_X, Vec2::Y, Vec2::NEG_Y];

/// Surface solide tirée des points d'un modèle.
#[derive(Clone, Debug)]
pub struct Shell {
    patches: Vec<Patch>,
    /// Côtés de chaque rectangle au-delà desquels la surface s'arrête ou plonge, un par bit.
    sharp: Vec<u8>,
    /// Marge qui ferme les fentes entre rectangles voisins, pour les rayons seulement : une boule
    /// ne les sent pas.
    slack: f32,
    /// Taille voulue des rectangles.
    detail: f32,
    tree: Tree,
    bounds: Aabb,
    /// Encombrement réel, sans la marge des rayons.
    extent: Aabb,
    /// Points les plus avancés dans toutes les directions.
    rim: Vec<Vec3>,
}

/// Rectangle qui va d'un centre de point à l'autre.
struct Draft {
    patch: Patch,
    /// Coins opposés de ce que les points couvrent vraiment.
    covered: [Vec2; 2],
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
        let mut drafts = gather(&points, detail);
        while drafts.len() > MAX_PATCHES {
            detail *= 1.5;
            drafts = gather(&points, detail);
        }
        let slack = points.iter().map(|point| point.2).sum::<f32>() / points.len().max(1) as f32;
        let rim = rim(&points, slack);
        let patches = drafts.iter().map(|draft| draft.patch).collect();
        let mut shell = Self {
            patches,
            sharp: Vec::new(),
            slack,
            detail,
            tree: Tree::new(Vec::new()),
            bounds: Aabb::NOWHERE,
            extent: Aabb::NOWHERE,
            rim,
        };
        shell.enclose();
        shell.sharp = shell.patches.par_iter().map(|patch| shell.sharp_sides(patch)).collect();
        shell.patches =
            drafts.iter().zip(&shell.sharp).map(|(draft, sharp)| draft.finish(*sharp)).collect();
        shell.enclose();
        shell
    }

    fn enclose(&mut self) {
        let grown = |slack: f32| self.patches.iter().map(move |patch| patch.bounds(slack));
        let whole = |boxes: &mut dyn Iterator<Item = Aabb>| {
            boxes.fold(Aabb::NOWHERE, |whole, item| whole.union(&item))
        };
        let (bounds, extent) = (whole(&mut grown(self.slack)), whole(&mut grown(0.0)));
        self.tree = Tree::new(grown(self.slack).zip(0..).collect());
        (self.bounds, self.extent) = (bounds, extent);
    }

    fn sharp_sides(&self, patch: &Patch) -> u8 {
        // Au-delà de la marge qui élargit aussi ce rectangle pour les rayons.
        let step = (patch.half.min_element() * 0.5).max(self.slack * 1.5);
        let is_sharp = |side: &Vec2| {
            let from = patch.at((patch.half + step) * side) + patch.normal * step;
            self.cast(&Ray::new(from, -patch.normal), step * 1.5).is_none()
        };
        SIDES.iter().zip(0..).map(|(side, bit)| u8::from(is_sharp(side)) << bit).sum()
    }

    /// Champ de distance de la matière enfermée, ou rien si la surface n'enferme rien.
    pub(crate) fn field(&self) -> Option<Field> {
        let field = Field::new(&self.extent()?, FIELD, |point| {
            let (mut nearest, mut turns) = (f32::INFINITY, 0.0);
            for patch in &self.patches {
                nearest = nearest.min(patch.closest(point).distance_squared(point));
                turns += patch.turns(point);
            }
            nearest.sqrt() * if turns > ENCLOSED { -1.0 } else { 1.0 }
        });
        field.is_solid().then_some(field)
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

    pub(crate) fn extent(&self) -> Option<Aabb> {
        (!self.is_empty()).then_some(self.extent)
    }

    pub(crate) fn rim(&self) -> &[Vec3] {
        &self.rim
    }

    /// Petites boules posées contre l'intérieur de la surface, au milieu des rectangles et le long
    /// de leurs côtés saillants.
    pub(crate) fn feelers(&self, area: &Aabb, visit: &mut dyn FnMut(Feeler)) {
        let radius = Shape::rounding(self.extent.half()).min(self.detail * 0.25);
        self.tree.overlaps(area, &mut |index| {
            let (patch, sharp) = (&self.patches[index as usize], self.sharp[index as usize]);
            let under = |place: Vec2| patch.at(place) - patch.normal * radius;
            let mut put = |a: Vec2, b: Vec2, part: u32| {
                let probe = Probe { a: under(a), b: under(b), radius };
                if area.overlaps(&probe.bounds(0.0)) {
                    visit(Feeler { probe, mark: index * 5 + part, is_tip: part > 0 });
                }
            };
            put(Vec2::ZERO, Vec2::ZERO, 0);
            let inner = (patch.half - radius).max(Vec2::ZERO);
            for (side, bit) in SIDES.iter().zip(0..).filter(|(_, bit)| sharp >> bit & 1 == 1) {
                let (place, along) = (inner * side, patch.half * side.perp());
                put(place - along, place + along, bit + 1);
            }
        });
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

fn rim(points: &[(Vec3, Vec3, f32)], size: f32) -> Vec<Vec3> {
    let stride = points.len().div_ceil(EXAMINED).max(1);
    let farthest = |way: Vec3| {
        let ahead = |index: &usize| points[*index].0.dot(way);
        (0..points.len()).step_by(stride).max_by(|a, b| ahead(a).total_cmp(&ahead(b)))
    };
    let mut found: Vec<usize> =
        (0..OUTWARD).into_par_iter().filter_map(|index| farthest(spread(index, OUTWARD))).collect();
    found.sort_unstable();
    found.dedup();
    found.into_par_iter().map(|index| ridge(points, &points[index], size)).collect()
}

/// Endroit où les faces voisines d'un point se rejoignent, ou le point lui-même s'il n'est pas près
/// d'une arête : les points d'une arête ou d'un coin sont en retrait.
fn ridge(points: &[(Vec3, Vec3, f32)], own: &(Vec3, Vec3, f32), size: f32) -> Vec3 {
    let (mut planes, mut pull, mut is_sharp) = (Mat3::ZERO, Vec3::ZERO, false);
    for (spot, normal, _) in points {
        let (gap, turn) = (*spot - own.0, normal.dot(own.1));
        // Une face opposée est celle de l'autre côté d'une plaque fine.
        if gap.length_squared() < size * size && turn > -0.5 {
            is_sharp |= turn < SHARP;
            planes += Mat3::from_cols(*normal * normal.x, *normal * normal.y, *normal * normal.z);
            pull += *normal * normal.dot(gap);
        }
    }
    if !is_sharp {
        return own.0;
    }
    let trace = planes.x_axis.x + planes.y_axis.y + planes.z_axis.z;
    let shift = (planes + Mat3::from_diagonal(Vec3::splat(trace * 1.0e-3))).inverse() * pull;
    if shift.length_squared() < size * size { own.0 + shift } else { own.0 }
}

/// Direction numéro `index` parmi `count` bien réparties.
fn spread(index: usize, count: usize) -> Vec3 {
    let turn = std::f32::consts::PI * (3.0 - 5f32.sqrt());
    let height = 1.0 - (2 * index + 1) as f32 / count as f32;
    let (sin, cos) = (index as f32 * turn).sin_cos();
    let across = (1.0 - height * height).sqrt();
    Vec3::new(across * cos, height, across * sin)
}

/// Regroupe les points par case et par orientation dominante, puis ajuste un rectangle sur chaque
/// groupe.
fn gather(points: &[(Vec3, Vec3, f32)], detail: f32) -> Vec<Draft> {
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
    let mut patches: HashMap<(IVec3, u8), (Patch, [Vec2; 4])> = heaps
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
            let (low, high) = (Vec2::INFINITY, Vec2::NEG_INFINITY);
            is_sound.then_some((key, (patch, [low, high, low, high])))
        })
        .collect();
    for point in points {
        if let Some((patch, [low, high, from, to])) = patches.get_mut(&key(point)) {
            let (spot, reach) = (patch.spot(point.0), point.2 * COVERED);
            (*low, *high) = (low.min(spot), high.max(spot));
            (*from, *to) = (from.min(spot - reach), to.max(spot + reach));
        }
    }
    let mut drafts: Vec<Draft> = patches
        .into_values()
        .map(|(patch, [low, high, from, to])| {
            let middle = (low + high) * 0.5;
            let patch = Patch { centre: patch.at(middle), half: (high - low) * 0.5, ..patch };
            Draft { patch, covered: [from - middle, to - middle] }
        })
        .collect();
    // L'ordre d'une table de hachage change à chaque lancement, pas celui des collisions.
    drafts.sort_unstable_by(|a, b| {
        let (a, b) = (&a.patch, &b.patch);
        let by = |axis: usize| a.centre[axis].total_cmp(&b.centre[axis]);
        by(0).then(by(1)).then(by(2)).then(a.normal.x.total_cmp(&b.normal.x))
    });
    drafts
}

impl Draft {
    /// Prolonge les côtés saillants jusqu'au bord des points. Les autres touchent un voisin.
    fn finish(&self, sharp: u8) -> Patch {
        let (mut low, mut high) = (-self.patch.half, self.patch.half);
        let [from, to] = self.covered;
        for (side, _) in SIDES.iter().zip(0..).filter(|(_, bit)| sharp >> bit & 1 == 1) {
            low = Vec2::select(side.cmplt(Vec2::ZERO), from, low);
            high = Vec2::select(side.cmpgt(Vec2::ZERO), to, high);
        }
        let centre = self.patch.at((low + high) * 0.5);
        Patch { centre, half: (high - low) * 0.5, ..self.patch }
    }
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

    fn at(&self, spot: Vec2) -> Vec3 {
        self.centre + self.along * spot.x + self.across() * spot.y
    }

    fn closest(&self, point: Vec3) -> Vec3 {
        self.at(self.spot(point).clamp(-self.half, self.half))
    }

    /// Part du champ de vision que le rectangle occupe vu d'un point, négative vu de dehors. La
    /// somme sur une surface fermée vaut un à l'intérieur et zéro à l'extérieur.
    fn turns(&self, point: Vec3) -> f32 {
        let gap = self.centre - point;
        let square = gap.length_squared();
        let turn = 4.0 * std::f32::consts::PI;
        if square > self.half.length_squared() * 16.0 {
            let area = 4.0 * self.half.x * self.half.y;
            return area * gap.dot(self.normal) / (turn * square * square.sqrt());
        }
        let height = self.height(point);
        let height = height.abs().max(1.0e-6).copysign(height);
        let spot = self.spot(point);
        let seen = |sign: &Vec2| {
            let side = self.half * sign - spot;
            let far = Vec3::new(side.x, side.y, height).length();
            sign.x * sign.y * (side.x * side.y / (height * far)).atan()
        };
        -CORNERS.iter().map(seen).sum::<f32>() / turn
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
                is_face: true,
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
            assert!((contact.depth - 0.01).abs() < 1.0e-3 && contact.normal.y > 0.995);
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
