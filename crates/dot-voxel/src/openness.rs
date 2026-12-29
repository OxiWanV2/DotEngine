use dot_core::pack::FACES;
use glam::IVec3;

use crate::chunk::{SIDE, index_of};
use crate::kind::{Kind, Look};
use crate::volume::{FAR, Volume};

/// Longueur d'un pas vers une case voisine, tout droit ou en diagonale.
const STRAIGHT: u16 = 5;
const DIAGONAL: u16 = 7;
/// Un feuillage et une eau retiennent une part du jour, en longueur ajoutée.
const FOLIAGE: u16 = 4;
const LIQUID: u16 = 1;
/// Part du jour gardée à chaque pas, et longueur au-delà de laquelle il n'en reste rien.
const KEPT: f32 = 0.82;
const FARTHEST: u16 = 26 * STRAIGHT;
const WALL: u16 = u16::MAX;
/// Côté le plus long d'une boîte.
const MOST: i32 = 256;

/// Part du ciel que voient les cases d'une boîte.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Openness {
    /// Première case de la boîte.
    pub low: IVec3,
    pub size: IVec3,
    /// De 0 dans le noir à 255 à ciel ouvert, X d'abord, puis Z, puis Y.
    pub values: Vec<u8>,
}

impl Openness {
    /// Valeur d'une case, à ciel ouvert hors de la boîte.
    pub fn get(&self, cell: IVec3) -> u8 {
        let inside = cell - self.low;
        let is_within = inside.cmpge(IVec3::ZERO).all() && inside.cmplt(self.size).all();
        if is_within { self.values[index_in(inside, self.size)] } else { u8::MAX }
    }
}

fn index_in(inside: IVec3, size: IVec3) -> usize {
    (inside.x + (inside.z + inside.y * size.z) * size.x) as usize
}

/// Longueur ajoutée pour traverser une case, ou `WALL`.
fn toll(kind: &Kind) -> u16 {
    match kind.look {
        Look::Liquid { .. } => LIQUID,
        Look::Cube { .. } if kind.is_opaque => WALL,
        Look::Cube { .. } if !kind.joins => FOLIAGE,
        _ => 0,
    }
}

struct Field {
    size: IVec3,
    /// Longueur à traverser dans chaque case, puis longueur parcourue depuis le ciel.
    tolls: Vec<u16>,
    paths: Vec<u16>,
}

impl Field {
    fn get(&self, values: &[u16], inside: IVec3) -> u16 {
        let is_within = inside.cmpge(IVec3::ZERO).all() && inside.cmplt(self.size).all();
        if is_within { values[index_in(inside, self.size)] } else { WALL }
    }

    fn cells(&self) -> impl Iterator<Item = IVec3> + use<> {
        let size = self.size;
        (0..size.y).flat_map(move |y| {
            (0..size.z).flat_map(move |z| (0..size.x).map(move |x| IVec3::new(x, y, z)))
        })
    }

    /// Le jour tombe tout droit jusqu'au premier bloc plein de chaque colonne.
    fn fall(volume: &Volume, low: IVec3, size: IVec3) -> Self {
        let mut tolls = [0; 256];
        volume.kinds().iter().zip(&mut tolls[1..]).for_each(|(kind, slot)| *slot = toll(kind));
        let count = (size.x * size.y * size.z) as usize;
        let mut field = Self { size, tolls: vec![0; count], paths: vec![WALL; count] };
        let high = low + size;
        let chunks = |from: i32, to: i32| from.div_euclid(SIDE)..=(to - 1).div_euclid(SIDE);
        for key_z in chunks(low.z, high.z) {
            for key_x in chunks(low.x, high.x) {
                let corner = IVec3::new(key_x, 0, key_z) * SIDE;
                let from = corner.max(low);
                let to = (corner + SIDE).min(high);
                let mut paths = [0u16; (SIDE * SIDE) as usize];
                for key_y in (low.y.div_euclid(SIDE)..volume.floors().end).rev() {
                    let bottom = (key_y * SIDE).max(low.y);
                    let is_known = key_y >= volume.floors().start;
                    let chunk = is_known.then(|| volume.chunk(IVec3::new(key_x, key_y, key_z)));
                    let is_above = bottom >= high.y;
                    let is_empty = chunk.as_ref().is_none_or(|chunk| chunk.uniform() == Some(0));
                    if is_above && is_empty {
                        continue;
                    }
                    for y in (bottom..(key_y + 1) * SIDE).rev() {
                        for z in from.z..to.z {
                            for x in from.x..to.x {
                                let cell = IVec3::new(x, y, z);
                                let kind = chunk.as_ref().map_or(0, |one| one.read(index_of(cell)));
                                let toll = tolls[usize::from(kind)];
                                let path =
                                    &mut paths[(x - corner.x + (z - corner.z) * SIDE) as usize];
                                *path = path.saturating_add(toll);
                                if y < high.y {
                                    let index = index_in(cell - low, size);
                                    field.tolls[index] = toll;
                                    field.paths[index] = *path;
                                }
                            }
                        }
                    }
                }
            }
        }
        // Au-dessus du monde, rien ne cache le ciel.
        for y in (volume.floors().end * SIDE).max(low.y)..high.y {
            let start = index_in(IVec3::new(0, y - low.y, 0), size);
            field.paths[start..start + (size.x * size.z) as usize].fill(0);
        }
        field
    }

    /// Le jour entre ensuite sous les toits et dans les galeries, par le plus court chemin.
    fn spread(&mut self) {
        let mut waiting: Vec<Vec<IVec3>> = vec![Vec::new(); usize::from(FARTHEST) + 1];
        for cell in self.cells() {
            let path = self.get(&self.paths, cell);
            if path > FARTHEST {
                continue;
            }
            let reaches = |face: &IVec3| {
                let next = cell + *face;
                let toll = self.get(&self.tolls, next);
                toll != WALL && self.get(&self.paths, next) > path + STRAIGHT + toll
            };
            if FACES.iter().any(reaches) {
                waiting[usize::from(path)].push(cell);
            }
        }
        let diagonals: Vec<IVec3> = (0..27)
            .map(|index| IVec3::new(index % 3, index / 3 % 3, index / 9) - 1)
            .filter(|step| step.length_squared() == 2)
            .collect();
        for path in 0..=FARTHEST {
            while let Some(cell) = waiting[usize::from(path)].pop() {
                if self.get(&self.paths, cell) != path {
                    continue;
                }
                for step in FACES {
                    self.reach(cell + step, path + STRAIGHT, &mut waiting);
                }
                for step in &diagonals {
                    // Le jour ne passe pas entre deux blocs qui se touchent par une arête.
                    let sides = IVec3::AXES.map(|axis| *step * axis).into_iter();
                    let mut sides = sides.filter(|side| *side != IVec3::ZERO);
                    if sides.all(|side| self.get(&self.tolls, cell + side) != WALL) {
                        self.reach(cell + *step, path + DIAGONAL, &mut waiting);
                    }
                }
            }
        }
    }

    fn reach(&mut self, cell: IVec3, path: u16, waiting: &mut [Vec<IVec3>]) {
        let toll = self.get(&self.tolls, cell);
        let path = path.saturating_add(toll);
        if toll != WALL && path <= FARTHEST && path < self.get(&self.paths, cell) {
            self.paths[index_in(cell, self.size)] = path;
            waiting[usize::from(path)].push(cell);
        }
    }

    /// Un bloc plein prend la moitié de sa voisine la plus sombre : les recoins s'assombrissent sans
    /// que le jour ne traverse les murs.
    fn values(&self) -> Vec<u8> {
        let shares: Vec<u8> = (0..=FARTHEST)
            .map(|path| (255.0 * KEPT.powf(f32::from(path) / f32::from(STRAIGHT))).round() as u8)
            .collect();
        let share = |path: u16| shares.get(usize::from(path)).copied().unwrap_or(0);
        let value = |cell: IVec3| {
            if self.get(&self.tolls, cell) != WALL {
                return share(self.get(&self.paths, cell));
            }
            let open = FACES.iter().map(|face| cell + *face);
            let open = open.filter(|next| self.get(&self.tolls, *next) != WALL);
            open.map(|next| share(self.get(&self.paths, next))).min().unwrap_or(0) / 2
        };
        self.cells().map(value).collect()
    }
}

impl Volume {
    /// Mesure la part du ciel que voit chaque case d'une boîte, de `low` compris à `low + size` non
    /// compris. Ses morceaux sont fabriqués au besoin.
    pub fn openness(&self, low: IVec3, size: IVec3) -> Openness {
        let size = size.clamp(IVec3::ZERO, IVec3::splat(MOST));
        let low = low.clamp(IVec3::splat(-FAR), IVec3::splat(FAR));
        let mut field = Field::fall(self, low, size);
        field.spread();
        Openness { low, size, values: field.values() }
    }
}
