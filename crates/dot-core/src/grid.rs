use glam::{IVec3, Vec3};

const EMPTY: u32 = u32::MAX;

pub(crate) fn hash_cell(cell: IVec3) -> usize {
    let mut hash = (cell.x as u32 as u64).wrapping_mul(0x9e37_79b1_85eb_ca87);
    hash = (hash ^ cell.y as u32 as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f);
    hash = (hash ^ cell.z as u32 as u64).wrapping_mul(0x1656_67b1_9e37_79f9);
    (hash ^ (hash >> 32)) as usize
}

fn neighbours() -> impl Iterator<Item = IVec3> {
    const ORDER: [i32; 3] = [0, -1, 1];
    ORDER.into_iter().flat_map(|x| {
        ORDER.into_iter().flat_map(move |y| ORDER.into_iter().map(move |z| IVec3::new(x, y, z)))
    })
}

#[derive(Clone, Copy)]
struct Slot {
    cell: IVec3,
    head: u32,
}

/// Ensemble de points deux à deux distants d'au moins un rayon donné.
#[derive(Debug)]
pub struct PoissonSet {
    radius: f32,
    slots: Slots,
    points: Vec<(Vec3, u32)>,
}

struct Slots(Vec<Slot>);

impl std::fmt::Debug for Slots {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} cases", self.0.len())
    }
}

impl PoissonSet {
    pub fn new(radius: f32, expected: usize) -> Self {
        let capacity = (expected * 2).next_power_of_two().max(64);
        Self {
            radius,
            slots: Slots(vec![Slot { cell: IVec3::ZERO, head: EMPTY }; capacity]),
            points: Vec::with_capacity(expected),
        }
    }

    pub fn len(&self) -> usize {
        self.points.len()
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// Ajoute le point s'il respecte la distance minimale et indique s'il a été retenu.
    pub fn try_insert(&mut self, point: Vec3) -> bool {
        let free = self.is_free(point);
        if free {
            self.insert(point);
        }
        free
    }

    pub fn insert(&mut self, point: Vec3) {
        if self.points.len() * 2 >= self.slots.0.len() {
            self.grow();
        }
        let index = self.points.len() as u32;
        let slot = self.slot_index(self.cell_of(point));
        let previous = self.slots.0[slot].head;
        self.slots.0[slot] = Slot { cell: self.cell_of(point), head: index };
        self.points.push((point, previous));
    }

    pub fn is_free(&self, point: Vec3) -> bool {
        self.is_free_within(point, self.radius)
    }

    /// Variante plus tolérante, pour une distance inférieure au rayon de l'ensemble.
    pub fn is_free_within(&self, point: Vec3, reach: f32) -> bool {
        let scaled = point / self.radius;
        let cell = scaled.floor();
        let inside = scaled - cell;
        let cell = cell.as_ivec3();
        let reach = reach.min(self.radius);
        let limit = reach * reach;
        let span = limit / (self.radius * self.radius);

        for offset in neighbours() {
            let gap = Vec3::select(
                offset.cmplt(IVec3::ZERO),
                inside,
                Vec3::select(offset.cmpgt(IVec3::ZERO), 1.0 - inside, Vec3::ZERO),
            );
            if gap.length_squared() >= span {
                continue;
            }
            let mut index = self.slots.0[self.slot_index(cell + offset)].head;
            while index != EMPTY {
                let (other, next) = self.points[index as usize];
                if other.distance_squared(point) < limit {
                    return false;
                }
                index = next;
            }
        }
        true
    }

    fn cell_of(&self, point: Vec3) -> IVec3 {
        (point / self.radius).floor().as_ivec3()
    }

    fn slot_index(&self, cell: IVec3) -> usize {
        let mask = self.slots.0.len() - 1;
        let mut index = hash_cell(cell) & mask;
        loop {
            let slot = &self.slots.0[index];
            if slot.head == EMPTY || slot.cell == cell {
                return index;
            }
            index = (index + 1) & mask;
        }
    }

    fn grow(&mut self) {
        let capacity = self.slots.0.len() * 2;
        let points = std::mem::take(&mut self.points);
        self.slots.0 = vec![Slot { cell: IVec3::ZERO, head: EMPTY }; capacity];
        self.points.reserve(points.len() * 2);
        for (point, _) in points {
            self.insert(point);
        }
    }
}

/// Index spatial figé, pour les recherches de voisins.
#[derive(Debug)]
pub struct PointGrid<'a> {
    points: &'a [Vec3],
    cell: f32,
    starts: Vec<u32>,
    order: Vec<u32>,
}

impl<'a> PointGrid<'a> {
    pub fn new(points: &'a [Vec3], cell: f32) -> Self {
        let buckets = points.len().next_power_of_two().max(16);
        let bucket_of = |point: &Vec3| hash_cell((point / cell).floor().as_ivec3()) & (buckets - 1);

        let mut starts = vec![0u32; buckets + 1];
        for point in points {
            starts[bucket_of(point) + 1] += 1;
        }
        for index in 1..starts.len() {
            starts[index] += starts[index - 1];
        }
        let mut cursor = starts.clone();
        let mut order = vec![0u32; points.len()];
        for (index, point) in points.iter().enumerate() {
            let bucket = bucket_of(point);
            order[cursor[bucket] as usize] = index as u32;
            cursor[bucket] += 1;
        }
        Self { points, cell, starts, order }
    }

    pub fn for_each_within(&self, centre: Vec3, radius: f32, mut visit: impl FnMut(u32, f32)) {
        let low = ((centre - radius) / self.cell).floor().as_ivec3();
        let high = ((centre + radius) / self.cell).floor().as_ivec3();
        let mask = self.starts.len() - 2;
        for x in low.x..=high.x {
            for y in low.y..=high.y {
                for z in low.z..=high.z {
                    let cell = IVec3::new(x, y, z);
                    let bucket = hash_cell(cell) & mask;
                    let range = self.starts[bucket] as usize..self.starts[bucket + 1] as usize;
                    for &index in &self.order[range] {
                        let point = self.points[index as usize];
                        let distance = point.distance_squared(centre);
                        if distance <= radius * radius
                            && (point / self.cell).floor().as_ivec3() == cell
                        {
                            visit(index, distance);
                        }
                    }
                }
            }
        }
    }

    /// Les `count` plus proches voisins, le point lui-même compris, du plus proche au plus
    /// lointain.
    pub fn nearest(&self, centre: Vec3, count: usize, max_radius: f32) -> Vec<(u32, f32)> {
        let mut radius = self.cell;
        loop {
            let mut found = Vec::new();
            self.for_each_within(centre, radius, |index, distance| found.push((index, distance)));
            if found.len() >= count || radius >= max_radius {
                found.sort_unstable_by(|a, b| a.1.total_cmp(&b.1));
                found.truncate(count);
                return found;
            }
            radius *= 2.0;
        }
    }
}
