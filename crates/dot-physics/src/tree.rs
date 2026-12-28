use glam::{DVec3, Vec3};

/// Éléments gardés ensemble au bout d'une branche.
const LEAF: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Aabb {
    pub low: Vec3,
    pub high: Vec3,
}

impl Aabb {
    pub const NOWHERE: Self =
        Self { low: Vec3::splat(f32::INFINITY), high: Vec3::splat(f32::NEG_INFINITY) };

    pub const EVERYWHERE: Self =
        Self { low: Vec3::splat(f32::NEG_INFINITY), high: Vec3::splat(f32::INFINITY) };

    pub fn around(centre: Vec3, half: Vec3) -> Self {
        Self { low: centre - half, high: centre + half }
    }

    /// Boîte d'un élément du monde, élargie de ce que l'arrondi peut coûter loin de l'origine.
    pub fn in_world(centre: DVec3, half: Vec3) -> Self {
        let slack = centre.as_vec3().abs() * 2.0 * f32::EPSILON + 1.0e-4;
        Self::around(centre.as_vec3(), half + slack)
    }

    pub fn union(&self, other: &Self) -> Self {
        Self { low: self.low.min(other.low), high: self.high.max(other.high) }
    }

    pub fn grown(&self, margin: f32) -> Self {
        Self { low: self.low - margin, high: self.high + margin }
    }

    pub fn overlaps(&self, other: &Self) -> bool {
        self.low.cmple(other.high).all() && other.low.cmple(self.high).all()
    }

    pub fn centre(&self) -> Vec3 {
        (self.low + self.high) * 0.5
    }

    pub fn half(&self) -> Vec3 {
        (self.high - self.low) * 0.5
    }

    /// Distance à laquelle un rayon entre dans la boîte.
    pub fn entry(&self, ray: &Ray) -> Option<f32> {
        let a = (self.low - ray.origin) * ray.inverse;
        let b = (self.high - ray.origin) * ray.inverse;
        let enter = a.min(b).max_element().max(0.0);
        let leave = a.max(b).min_element();
        (enter <= leave).then_some(enter)
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Ray {
    pub origin: Vec3,
    pub direction: Vec3,
    pub inverse: Vec3,
}

impl Ray {
    pub fn new(origin: Vec3, direction: Vec3) -> Self {
        // Un axe exactement nul donnerait des bornes indéfinies au ras d'une boîte.
        let safe =
            Vec3::from_array(direction.to_array().map(|value| {
                if value.abs() < 1.0e-12 { 1.0e-12f32.copysign(value) } else { value }
            }));
        Self { origin, direction, inverse: safe.recip() }
    }
}

/// Arbre de boîtes, figé une fois construit.
#[derive(Clone, Debug, Default)]
pub(crate) struct Tree {
    items: Vec<(Aabb, u32)>,
    /// Arbre binaire complet, chaque nœud suivi de sa branche basse puis de sa branche haute.
    boxes: Vec<Aabb>,
}

impl Tree {
    pub fn new(mut items: Vec<(Aabb, u32)>) -> Self {
        if items.is_empty() {
            return Self::default();
        }
        let leaves = items.len().div_ceil(LEAF).next_power_of_two();
        let mut boxes = vec![Aabb::NOWHERE; leaves * 2 - 1];
        split(&mut items, &mut boxes);
        Self { items, boxes }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn overlaps(&self, area: &Aabb, visit: &mut dyn FnMut(u32)) {
        overlaps(&self.items, &self.boxes, area, visit);
    }

    /// Visite ce que rencontre un rayon, à peu près du plus proche au plus lointain. `visit` rend
    /// la distance au-delà de laquelle il n'est plus utile de chercher.
    pub fn along(&self, ray: &Ray, reach: f32, visit: &mut dyn FnMut(u32) -> f32) {
        let mut reach = reach;
        along(&self.items, &self.boxes, ray, &mut reach, visit);
    }
}

fn split(items: &mut [(Aabb, u32)], boxes: &mut [Aabb]) {
    let Some((node, below)) = boxes.split_first_mut() else {
        return;
    };
    *node = items.iter().fold(Aabb::NOWHERE, |whole, (item, _)| whole.union(item));
    if below.is_empty() {
        return;
    }
    let centres = items.iter().map(|(item, _)| item.centre());
    let spread = centres
        .fold(Aabb::NOWHERE, |whole, centre| whole.union(&Aabb { low: centre, high: centre }));
    let axis = (spread.high - spread.low).max_position();
    let middle = items.len() / 2;
    if middle > 0 {
        items.select_nth_unstable_by(middle, |a, b| {
            a.0.centre()[axis].total_cmp(&b.0.centre()[axis])
        });
    }
    let (low, high) = items.split_at_mut(middle);
    let (left, right) = below.split_at_mut(below.len() / 2);
    split(low, left);
    split(high, right);
}

fn overlaps(items: &[(Aabb, u32)], boxes: &[Aabb], area: &Aabb, visit: &mut dyn FnMut(u32)) {
    let Some((node, below)) = boxes.split_first() else {
        return;
    };
    if !node.overlaps(area) {
        return;
    }
    if below.is_empty() {
        items.iter().filter(|(item, _)| item.overlaps(area)).for_each(|(_, index)| visit(*index));
        return;
    }
    let (low, high) = items.split_at(items.len() / 2);
    let (left, right) = below.split_at(below.len() / 2);
    overlaps(low, left, area, visit);
    overlaps(high, right, area, visit);
}

fn along(
    items: &[(Aabb, u32)],
    boxes: &[Aabb],
    ray: &Ray,
    reach: &mut f32,
    visit: &mut dyn FnMut(u32) -> f32,
) {
    let Some((node, below)) = boxes.split_first() else {
        return;
    };
    if node.entry(ray).is_none_or(|entry| entry > *reach) {
        return;
    }
    if below.is_empty() {
        for (item, index) in items {
            if item.entry(ray).is_some_and(|entry| entry <= *reach) {
                *reach = reach.min(visit(*index));
            }
        }
        return;
    }
    let (low, high) = items.split_at(items.len() / 2);
    let (left, right) = below.split_at(below.len() / 2);
    let entry = |boxes: &[Aabb]| boxes[0].entry(ray).unwrap_or(f32::INFINITY);
    if entry(left) <= entry(right) {
        along(low, left, ray, reach, visit);
        along(high, right, ray, reach, visit);
    } else {
        along(high, right, ray, reach, visit);
        along(low, left, ray, reach, visit);
    }
}

#[cfg(test)]
mod tests {
    use dot_core::rng::Rng;
    use glam::Vec3;

    use super::{Aabb, Ray, Tree};

    fn crowd(count: u32) -> Vec<(Aabb, u32)> {
        let mut rng = Rng::new(u64::from(count));
        (0..count)
            .map(|index| {
                let centre = rng.direction() * rng.range(0.0, 20.0);
                let half = Vec3::new(rng.unit(), rng.unit(), rng.unit());
                (Aabb::around(centre, half), index)
            })
            .collect()
    }

    #[test]
    fn l_arbre_trouve_exactement_ce_que_trouve_une_liste() {
        for count in [0, 1, 4, 5, 63, 1000] {
            let items = crowd(count);
            let tree = Tree::new(items.clone());
            let mut rng = Rng::new(9);
            for _ in 0..200 {
                let centre = rng.direction() * rng.range(0.0, 22.0);
                let area = Aabb::around(centre, Vec3::splat(rng.range(0.0, 4.0)));
                let mut found = Vec::new();
                tree.overlaps(&area, &mut |index| found.push(index));
                found.sort_unstable();
                let mut expected: Vec<u32> =
                    items.iter().filter(|(item, _)| item.overlaps(&area)).map(|i| i.1).collect();
                expected.sort_unstable();
                assert_eq!(found, expected);

                let ray = Ray::new(centre, rng.direction());
                let entry = |index: u32| items[index as usize].0.entry(&ray);
                let mut nearest = f32::INFINITY;
                tree.along(&ray, 50.0, &mut |index| {
                    nearest = nearest.min(entry(index).unwrap_or(f32::INFINITY));
                    nearest
                });
                let expected = (0..count).filter_map(entry).fold(f32::INFINITY, f32::min);
                assert_eq!(nearest, expected);
            }
        }
    }

    #[test]
    fn un_rayon_parallele_a_une_face_reste_defini() {
        let cube = Aabb::around(Vec3::ZERO, Vec3::ONE);
        for (height, expected) in [(0.0, Some(4.0)), (0.999, Some(4.0)), (1.001, None)] {
            let origin = Vec3::new(-5.0, height, -height);
            assert_eq!(cube.entry(&Ray::new(origin, Vec3::X)), expected);
        }
        let flush = cube.entry(&Ray::new(Vec3::new(-5.0, 1.0, 0.0), Vec3::X));
        assert!(flush.is_none_or(|entry| entry == 4.0));
        assert_eq!(cube.entry(&Ray::new(Vec3::ZERO, Vec3::Y)), Some(0.0));
    }
}
