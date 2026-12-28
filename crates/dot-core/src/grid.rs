use glam::{IVec3, Vec3};

const EMPTY: u32 = u32::MAX;
/// Produit scalaire des normales à partir duquel deux points couvrent la même surface.
const SAME_SURFACE: f32 = 0.5;

/// Les deux faces d'une arête vive se couvrent séparément. Une normale nulle va avec toutes.
pub(crate) fn same_surface(a: Vec3, b: Vec3) -> bool {
    a.dot(b) >= SAME_SURFACE * a.length() * b.length()
}

/// Case d'un point exprimé en nombre de cases, assez loin des bornes des entiers pour que ses
/// voisines existent toujours.
pub(crate) fn cell_at(point: Vec3) -> IVec3 {
    point.floor().clamp(Vec3::splat(-1.0e9), Vec3::splat(1.0e9)).as_ivec3()
}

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

/// Ensemble de points deux à deux distants d'au moins un rayon donné, face par face.
#[derive(Debug)]
pub struct PoissonSet {
    radius: f32,
    slots: Slots,
    points: Vec<Placed>,
}

#[derive(Clone, Copy, Debug)]
struct Placed {
    point: Vec3,
    normal: Vec3,
    next: u32,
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

    pub fn insert(&mut self, point: Vec3, normal: Vec3) {
        if self.points.len() * 2 >= self.slots.0.len() {
            self.grow();
        }
        let index = self.points.len() as u32;
        let slot = self.slot_index(self.cell_of(point));
        let previous = self.slots.0[slot].head;
        self.slots.0[slot] = Slot { cell: self.cell_of(point), head: index };
        self.points.push(Placed { point, normal, next: previous });
    }

    /// Vrai si aucun point de la même surface n'est plus proche que `reach`, au plus le rayon de
    /// l'ensemble.
    pub fn is_free(&self, point: Vec3, normal: Vec3, reach: f32) -> bool {
        let scaled = point / self.radius;
        let inside = scaled - scaled.floor();
        let cell = cell_at(scaled);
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
                let other = self.points[index as usize];
                if other.point.distance_squared(point) < limit && same_surface(other.normal, normal)
                {
                    return false;
                }
                index = other.next;
            }
        }
        true
    }

    fn cell_of(&self, point: Vec3) -> IVec3 {
        cell_at(point / self.radius)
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
        for Placed { point, normal, .. } in points {
            self.insert(point, normal);
        }
    }
}
