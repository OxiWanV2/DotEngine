use std::collections::BTreeMap;

use glam::{IVec3, Vec3};
use rayon::prelude::*;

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

/// Côté d'un carreau, en rayons.
const TILE: f32 = 20.0;

/// Points d'un même carreau : sa case, et leur numéro.
type Run<'a> = &'a [([i32; 3], u32)];

/// Place proposée, et distance à laisser autour d'elle.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Spot {
    pub position: Vec3,
    pub normal: Vec3,
    pub reach: f32,
}

/// Le même ensemble rangé par carreaux, pour examiner beaucoup de points à la fois.
pub(crate) struct TiledSet {
    radius: f32,
    tiles: BTreeMap<[i32; 3], PoissonSet>,
}

impl TiledSet {
    pub fn new(radius: f32) -> Self {
        Self { radius, tiles: BTreeMap::new() }
    }

    pub fn adopt(&mut self, known: &PoissonSet) {
        for placed in &known.points {
            let tile = self.tiles.entry(self.tile_of(placed.point).to_array());
            tile.or_insert_with(|| PoissonSet::new(self.radius, 256))
                .insert(placed.point, placed.normal);
        }
    }

    fn tile_of(&self, point: Vec3) -> IVec3 {
        cell_at(point / (self.radius * TILE))
    }

    /// Garde les places assez loin de toutes les précédentes. `dress` reçoit le rang de chacune et
    /// rend ce qu'on y met, ou rien pour la laisser vide.
    pub fn extend<T: Send>(
        &mut self,
        spots: &[Spot],
        dress: impl Fn(usize) -> Option<T> + Sync,
    ) -> Vec<T> {
        let mut sorted: Vec<([i32; 3], u32)> = spots
            .par_iter()
            .zip(0u32..spots.len() as u32)
            .map(|(spot, index)| (self.tile_of(spot.position).to_array(), index))
            .collect();
        sorted.par_sort_unstable();
        let runs: Vec<Run<'_>> = sorted.chunk_by(|a, b| a.0 == b.0).collect();

        let mut kept = Vec::new();
        // Deux carreaux du même tour ne se touchent jamais : chacun voit ses voisins figés.
        for turn in 0..8 {
            let is_due = |run: &&Run<'_>| {
                let [x, y, z] = run[0].0.map(|value| value & 1);
                x | y << 1 | z << 2 == turn
            };
            let mut due: Vec<(Run<'_>, PoissonSet)> = runs
                .iter()
                .filter(is_due)
                .map(|run| {
                    let own = self.tiles.remove(&run[0].0);
                    (*run, own.unwrap_or_else(|| PoissonSet::new(self.radius, 256)))
                })
                .collect();
            let fresh: Vec<Vec<T>> = due
                .par_iter_mut()
                .map(|(run, own)| {
                    let mut fresh = Vec::new();
                    let around = self.around(run[0].0.into());
                    for (_, index) in run.iter() {
                        let Spot { position: place, normal, reach } = spots[*index as usize];
                        let is_free = own.is_free(place, normal, reach)
                            && around.iter().all(|(low, high, set)| {
                                let gap = place.clamp(*low, *high).distance_squared(place);
                                gap >= reach * reach || set.is_free(place, normal, reach)
                            });
                        if is_free && let Some(made) = dress(*index as usize) {
                            own.insert(place, normal);
                            fresh.push(made);
                        }
                    }
                    fresh
                })
                .collect();
            self.tiles.extend(due.into_iter().map(|(run, own)| (run[0].0, own)));
            kept.extend(fresh.into_iter().flatten());
        }
        kept
    }

    /// Carreaux voisins déjà occupés, avec leurs bornes.
    fn around(&self, tile: IVec3) -> Vec<(Vec3, Vec3, &PoissonSet)> {
        let side = self.radius * TILE;
        let others = neighbours().filter(|offset| *offset != IVec3::ZERO);
        others
            .filter_map(|offset| {
                let other = tile + offset;
                let low = other.as_vec3() * side;
                Some((low, low + side, self.tiles.get(&other.to_array())?))
            })
            .collect()
    }
}
