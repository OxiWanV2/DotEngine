use glam::Vec3;

/// Points gardés ensemble au bout d'une branche.
const LEAF: usize = 8;
/// En dessous, répartir le travail coûte plus cher que de le faire.
const SHARED: usize = 4096;

#[derive(Clone, Copy, Debug, Default)]
struct Split {
    axis: u32,
    at: f32,
}

/// Index spatial figé, pour les recherches de voisins. Leur coût ne dépend pas de la répartition
/// des points, même tous confondus.
#[derive(Debug)]
pub struct PointIndex {
    points: Vec<(Vec3, u32)>,
    /// Arbre binaire complet, chaque nœud suivi de sa branche basse puis de sa branche haute.
    splits: Vec<Split>,
}

struct Search {
    centre: Vec3,
    count: usize,
    reach: f32,
    found: Vec<(u32, f32)>,
}

impl PointIndex {
    pub fn new(points: &[Vec3]) -> Self {
        let mut points: Vec<(Vec3, u32)> = points.iter().copied().zip(0..).collect();
        let leaves = points.len().div_ceil(LEAF).next_power_of_two();
        let mut splits = vec![Split::default(); leaves - 1];
        split(&mut points, &mut splits);
        Self { points, splits }
    }

    /// Les `count` plus proches voisins à moins de `reach`, du plus proche au plus lointain, avec
    /// le carré de leur distance. Un point de l'index est son propre voisin.
    pub fn nearest(&self, centre: Vec3, count: usize, reach: f32) -> Vec<(u32, f32)> {
        if count == 0 {
            return Vec::new();
        }
        let found = Vec::with_capacity(count + 1);
        let mut search = Search { centre, count, reach: reach * reach, found };
        search.visit(&self.points, &self.splits);
        search.found
    }
}

fn split(points: &mut [(Vec3, u32)], splits: &mut [Split]) {
    let Some((node, below)) = splits.split_first_mut() else {
        return;
    };
    let first = points.first().map_or(Vec3::ZERO, |(point, _)| *point);
    let (low, high) = points
        .iter()
        .fold((first, first), |(low, high), (point, _)| (low.min(*point), high.max(*point)));
    let axis = (high - low).max_position();
    let middle = points.len() / 2;
    if middle > 0 {
        points.select_nth_unstable_by(middle, |a, b| a.0[axis].total_cmp(&b.0[axis]));
        *node = Split { axis: axis as u32, at: points[middle].0[axis] };
    }
    let (low, high) = points.split_at_mut(middle);
    let (left, right) = below.split_at_mut(below.len() / 2);
    if low.len() < SHARED {
        split(low, left);
        split(high, right);
    } else {
        rayon::join(|| split(low, left), || split(high, right));
    }
}

impl Search {
    fn visit(&mut self, points: &[(Vec3, u32)], splits: &[Split]) {
        let Some((node, below)) = splits.split_first() else {
            points.iter().for_each(|(point, index)| self.try_add(*point, *index));
            return;
        };
        let (low, high) = points.split_at(points.len() / 2);
        let (left, right) = below.split_at(below.len() / 2);
        let gap = self.centre[node.axis as usize] - node.at;
        let (near, far) =
            if gap < 0.0 { ((low, left), (high, right)) } else { ((high, right), (low, left)) };
        self.visit(near.0, near.1);
        if gap * gap < self.reach {
            self.visit(far.0, far.1);
        }
    }

    fn try_add(&mut self, point: Vec3, index: u32) {
        let distance = point.distance_squared(self.centre);
        if distance <= self.reach && (self.found.len() < self.count || distance < self.reach) {
            let place = self.found.partition_point(|(_, other)| *other <= distance);
            self.found.insert(place, (index, distance));
            self.found.truncate(self.count);
            if self.found.len() == self.count {
                self.reach = self.found[self.count - 1].1;
            }
        }
    }
}
