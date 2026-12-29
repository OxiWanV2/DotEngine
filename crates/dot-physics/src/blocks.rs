use std::collections::HashMap;
use std::fmt;
use std::ops::Range;
use std::sync::Arc;

use dot_core::rng::hash;
use dot_format::{Grid, Model};
use glam::{DVec3, IVec3, Mat3, Vec3};

use crate::field::Field;
use crate::manifold::weigh_cells;
use crate::probe::{Contact, Feeler, Probe};
use crate::tree::{Aabb, Ray};

/// Côté d'un paquet de cases.
const SIDE: i32 = 8;
/// Finesse du champ de distance, en mesures le long du plus grand côté.
const FINEST: f32 = 40.0;
/// Cases autour d'un point où le bord est cherché.
const SEARCH: i32 = 4;
/// Arrondi des arêtes, en part d'une case.
const ROUNDING: f32 = 0.1;
const FACES: [IVec3; 6] = [IVec3::X, IVec3::NEG_X, IVec3::Y, IVec3::NEG_Y, IVec3::Z, IVec3::NEG_Z];

/// Limite d'un monde sans bords, et chemin d'un rayon qui n'y rencontre rien.
const FAR: i32 = 1_000_000_000;
const LONGEST: f32 = 4096.0;
/// Cases d'un monde sans bords parcourues au plus autour d'un objet.
const MOST_FELT: f64 = 65536.0;

/// Cases pleines d'un monde en grille, modifiables à tout moment.
#[derive(Clone, Debug)]
pub struct Blocks {
    origin: Vec3,
    cell: f32,
    cells: Cells,
    low: IVec3,
    high: IVec3,
}

#[derive(Clone)]
enum Cells {
    Stored(HashMap<IVec3, [u64; 8], Mixer>),
    /// Cases tenues par le jeu, comptées depuis `from`.
    Live {
        is_filled: Arc<dyn Fn(IVec3) -> bool + Send + Sync>,
        from: IVec3,
    },
}

impl fmt::Debug for Cells {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stored(chunks) => write!(f, "{} paquets", chunks.len()),
            Self::Live { from, .. } => write!(f, "cases du jeu depuis {from}"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Mixer;

#[derive(Debug, Default)]
struct Mix(u32);

impl std::hash::BuildHasher for Mixer {
    type Hasher = Mix;

    fn build_hasher(&self) -> Mix {
        Mix::default()
    }
}

impl std::hash::Hasher for Mix {
    fn finish(&self) -> u64 {
        u64::from(self.0) << 32 | u64::from(self.0)
    }

    fn write(&mut self, bytes: &[u8]) {
        bytes.iter().for_each(|byte| self.write_i32(i32::from(*byte)));
    }

    fn write_i32(&mut self, value: i32) {
        self.0 = hash(self.0 ^ value as u32);
    }
}

fn split(cell: IVec3) -> (IVec3, usize, u32) {
    let inside = cell.rem_euclid(IVec3::splat(SIDE));
    (cell.div_euclid(IVec3::splat(SIDE)), inside.z as usize, (inside.x + inside.y * SIDE) as u32)
}

impl Blocks {
    pub fn new(grid: Grid) -> Self {
        Self {
            origin: grid.origin.into(),
            cell: grid.cell,
            cells: Cells::Stored(HashMap::default()),
            low: IVec3::MAX,
            high: IVec3::MIN,
        }
    }

    /// Monde sans bords dont le jeu tient lui-même les cases : `is_filled` est interrogée à chaque
    /// contact. `heights` borne les cases qui peuvent être pleines. Pour un décor immobile.
    pub fn live(
        cell: f32,
        heights: Range<i32>,
        is_filled: impl Fn(IVec3) -> bool + Send + Sync + 'static,
    ) -> Self {
        let (low, high) = (heights.start.max(-FAR), heights.end.min(FAR) - 1);
        Self {
            origin: Vec3::ZERO,
            cell: cell.max(1.0e-3),
            cells: Cells::Live { is_filled: Arc::new(is_filled), from: IVec3::ZERO },
            low: IVec3::new(-FAR, low, -FAR),
            high: IVec3::new(FAR, high.max(low), FAR),
        }
    }

    pub(crate) fn is_live(&self) -> bool {
        matches!(self.cells, Cells::Live { .. })
    }

    /// Le même monde, vu depuis une case proche de `place` : la simple précision y suffit partout.
    /// Rend aussi la place dans ce repère.
    pub(crate) fn around(&self, place: DVec3) -> Option<(Self, DVec3)> {
        let Cells::Live { is_filled, from } = &self.cells else { return None };
        let limit = f64::from(FAR / 2);
        let step = (place / f64::from(self.cell)).floor();
        let step = step.clamp(DVec3::splat(-limit), DVec3::splat(limit)).as_ivec3();
        let near = Self {
            cells: Cells::Live { is_filled: is_filled.clone(), from: from + step },
            low: self.low.saturating_sub(step),
            high: self.high.saturating_sub(step),
            ..*self
        };
        Some((near, place - step.as_dvec3() * f64::from(self.cell)))
    }

    /// Cases occupées par les points d'un modèle posé sur une grille.
    pub fn of(model: &Model, grid: Grid) -> Self {
        let mut blocks = Self::new(grid);
        for dot in &model.dots {
            if model.materials[usize::from(dot.material)].solid {
                blocks.set(blocks.cell_of(dot.position.into()), true);
            }
        }
        blocks
    }

    pub fn cell_of(&self, point: Vec3) -> IVec3 {
        let cell = ((point - self.origin) / self.cell).floor();
        cell.clamp(Vec3::splat(-1.0e9), Vec3::splat(1.0e9)).as_ivec3()
    }

    pub fn centre_of(&self, cell: IVec3) -> Vec3 {
        self.origin + (cell.as_vec3() + 0.5) * self.cell
    }

    pub fn is_filled(&self, cell: IVec3) -> bool {
        let chunks = match &self.cells {
            Cells::Stored(chunks) => chunks,
            Cells::Live { is_filled, from } => {
                let is_within = cell.cmpge(self.low).all() && cell.cmple(self.high).all();
                return is_within && is_filled(cell.saturating_add(*from));
            }
        };
        let (chunk, layer, bit) = split(cell);
        chunks.get(&chunk).is_some_and(|bits| bits[layer] >> bit & 1 == 1)
    }

    /// Sans effet sur un monde dont le jeu tient les cases.
    pub fn set(&mut self, cell: IVec3, filled: bool) {
        let Cells::Stored(chunks) = &mut self.cells else { return };
        let (chunk, layer, bit) = split(cell);
        if filled {
            chunks.entry(chunk).or_default()[layer] |= 1 << bit;
            self.low = self.low.min(cell);
            self.high = self.high.max(cell);
        } else if let Some(bits) = chunks.get_mut(&chunk) {
            bits[layer] &= !(1 << bit);
            if bits.iter().all(|layer| *layer == 0) {
                chunks.remove(&chunk);
            }
        }
    }

    pub(crate) fn bounds(&self) -> Option<Aabb> {
        let edge = |cell: IVec3| self.origin + cell.as_vec3() * self.cell;
        let bounds = Aabb { low: edge(self.low), high: edge(self.high + IVec3::ONE) };
        match &self.cells {
            Cells::Stored(chunks) => (!chunks.is_empty()).then_some(bounds),
            Cells::Live { .. } => Some(bounds),
        }
    }

    /// Centre de gravité et inertie, pour une masse de un.
    pub(crate) fn weigh(&self) -> Option<(Vec3, Mat3)> {
        if self.is_live() {
            return None;
        }
        weigh_cells(self.cells().map(|cell| self.centre_of(cell)), self.cell)
    }

    /// Vrai si les cases pleines forment une boîte, à quelques-unes près.
    pub(crate) fn is_box(&self) -> bool {
        if self.is_live() {
            return false;
        }
        let whole = (self.high - self.low + 1).max(IVec3::ZERO).as_i64vec3().element_product();
        self.cells().count() as i64 * 100 >= whole * 97
    }

    pub(crate) fn field(&self) -> Option<Field> {
        if self.is_live() {
            return None;
        }
        let cells = (self.high - self.low + 1).max_element() as f32;
        // Des mesures alignées sur les cases gardent leurs faces bien planes.
        let longest = if cells * 2.0 <= FINEST { cells * 2.0 } else { cells.min(FINEST) };
        let field = Field::new(&self.bounds()?, longest, |point| self.distance(point));
        field.is_solid().then_some(field)
    }

    /// Distance signée au bord de la matière, bornée à quelques cases.
    fn distance(&self, point: Vec3) -> f32 {
        let cell = self.cell_of(point);
        let is_inside = self.is_filled(cell);
        let mut nearest = SEARCH as f32 * self.cell;
        for ring in 1..=SEARCH {
            for index in 0..(ring * 2 + 1).pow(3) {
                let side = ring * 2 + 1;
                let offset = IVec3::new(index % side, index / side % side, index / side / side);
                let offset = offset - ring;
                if offset.abs().max_element() == ring && self.is_filled(cell + offset) != is_inside
                {
                    let centre = self.centre_of(cell + offset);
                    let out = ((point - centre).abs() - self.cell * 0.5).max(Vec3::ZERO);
                    nearest = nearest.min(out.length());
                }
            }
            if nearest <= (ring - 1) as f32 * self.cell {
                break;
            }
        }
        if is_inside { -nearest } else { nearest }
    }

    fn cells(&self) -> impl Iterator<Item = IVec3> {
        let stored = match &self.cells {
            Cells::Stored(chunks) => Some(chunks),
            Cells::Live { .. } => None,
        };
        let mut chunks: Vec<_> = stored.into_iter().flatten().collect();
        // L'ordre d'une table de hachage change à chaque lancement, pas celui des collisions.
        chunks.sort_unstable_by_key(|(chunk, _)| chunk.to_array());
        chunks.into_iter().flat_map(move |(chunk, bits)| {
            (0..SIDE * SIDE * SIDE).filter_map(move |index| {
                let inside = IVec3::new(index % SIDE, index / SIDE % SIDE, index / SIDE / SIDE);
                let bit = inside.x + inside.y * SIDE;
                let is_filled = bits[inside.z as usize] >> bit & 1 == 1;
                is_filled.then_some(chunk * SIDE + inside)
            })
        })
    }

    /// Arêtes saillantes des cases d'une zone, réunies en segments, et leurs bouts.
    pub(crate) fn feelers(&self, area: &Aabb, visit: &mut dyn FnMut(Feeler)) {
        let low = self.cell_of(area.low).max(self.low);
        let high = self.cell_of(area.high).min(self.high);
        let mut edges: Vec<(usize, i32, i32, i32)> = Vec::new();
        let mut see = |cell: IVec3| {
            let free = FACES.map(|face| !self.is_filled(cell + face));
            for axis in 0..3 {
                let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                for corner in 0..4 {
                    if free[u * 2 + corner % 2] && free[v * 2 + corner / 2] {
                        edges.push((axis * 4 + corner, cell[u], cell[v], cell[axis]));
                    }
                }
            }
        };
        let is_near = |cell: &IVec3| cell.cmpge(low).all() && cell.cmple(high).all();
        let size = (high.as_dvec3() - low.as_dvec3() + 1.0).max(DVec3::ZERO).element_product();
        let most = match &self.cells {
            Cells::Stored(chunks) => chunks.len() as f64 * f64::from(SIDE * SIDE * SIDE),
            Cells::Live { .. } => MOST_FELT,
        };
        if size > most {
            self.cells().filter(is_near).for_each(see);
        } else {
            for z in low.z..=high.z {
                for y in low.y..=high.y {
                    let row = (low.x..=high.x).map(|x| IVec3::new(x, y, z));
                    row.filter(|cell| self.is_filled(*cell)).for_each(&mut see);
                }
            }
        }
        edges.sort_unstable();
        let is_next = |a: &(usize, i32, i32, i32), b: &(usize, i32, i32, i32)| {
            (a.0, a.1, a.2, a.3 + 1) == (b.0, b.1, b.2, b.3)
        };
        for run in edges.chunk_by(is_next) {
            let (side, across, over, start) = run[0];
            let (axis, corner) = (side / 4, side % 4);
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            let radius = self.cell * ROUNDING;
            let inner = self.cell * 0.5 - radius;
            let end = |along: i32, way: f32| {
                let mut cell = IVec3::ZERO;
                (cell[u], cell[v], cell[axis]) = (across, over, along);
                let mut offset = Vec3::ZERO;
                (offset[u], offset[v], offset[axis]) = (
                    if corner % 2 == 0 { inner } else { -inner },
                    if corner / 2 == 0 { inner } else { -inner },
                    way * inner,
                );
                self.centre_of(cell) + offset
            };
            let (a, b) = (end(start, -1.0), end(start + run.len() as i32 - 1, 1.0));
            let line = hash(side as u32 ^ hash(across as u32 ^ hash(over as u32)));
            let marks = [hash(line ^ start as u32), hash(line ^ (start + run.len() as i32) as u32)];
            for (a, b, mark) in [(a, a, marks[0]), (b, b, marks[1]), (a, b, line)] {
                let probe = Probe { a, b, radius };
                visit(Feeler { probe, mark: mark >> 1, is_tip: true });
            }
        }
    }

    pub(crate) fn touch(&self, probe: &Probe, margin: f32, visit: &mut dyn FnMut(Contact)) {
        let Some(bounds) = self.bounds() else {
            return;
        };
        let area = probe.bounds(margin);
        if !bounds.overlaps(&area) {
            return;
        }
        let low = self.cell_of(area.low).max(self.low);
        let high = self.cell_of(area.high).min(self.high);
        for z in low.z..=high.z {
            for y in low.y..=high.y {
                for x in low.x..=high.x {
                    let cell = IVec3::new(x, y, z);
                    if self.is_filled(cell)
                        && let Some(contact) = self.touch_cell(cell, probe)
                        && contact.depth > -margin
                    {
                        visit(contact);
                    }
                }
            }
        }
    }

    fn touch_cell(&self, cell: IVec3, probe: &Probe) -> Option<Contact> {
        let centre = self.centre_of(cell);
        let half = self.cell * 0.5;
        let block = Aabb::around(centre, Vec3::splat(half));
        let nearest = |point: Vec3| point.clamp(block.low, block.high);
        let (on_axis, on_block) = probe.approach(centre, nearest);
        if on_axis != on_block {
            let is_face = (on_axis - on_block).abs().cmpgt(Vec3::ZERO).bitmask().count_ones() == 1;
            let contact = probe.against(on_axis, on_block);
            return contact.map(|contact| Contact { is_face, ..contact });
        }
        // Axe dans la case : on en sort par la face libre la plus proche.
        let inside = on_axis - centre;
        FACES
            .into_iter()
            .filter(|face| !self.is_filled(cell + face))
            .map(|face| (half - inside.dot(face.as_vec3()), face.as_vec3()))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(gap, normal)| Contact {
                point: on_axis + normal * gap,
                normal,
                depth: probe.radius + gap,
                is_face: true,
            })
    }

    /// Première case pleine sur le chemin d'un rayon, avec la face touchée.
    pub fn first_along(
        &self,
        origin: Vec3,
        direction: Vec3,
        reach: f32,
    ) -> Option<(IVec3, IVec3, f32)> {
        let ray = Ray::new(origin, direction);
        let start = self.bounds()?.entry(&ray).filter(|start| *start <= reach)?;
        let reach = if self.is_live() { reach.min(start + LONGEST * self.cell) } else { reach };
        let mut cell = self.cell_of(origin + direction * start).clamp(self.low, self.high);
        let step =
            IVec3::from_array(direction.to_array().map(|value| if value < 0.0 { -1 } else { 1 }));
        let ahead = step.max(IVec3::ZERO);
        let edge = |cell: IVec3| self.origin + (cell + ahead).as_vec3() * self.cell;
        let mut distance = start;
        let mut face = {
            // Face de la boîte englobante par laquelle le rayon est entré.
            let entry = (edge(cell - step) - origin) * ray.inverse;
            let axis = entry.max_position();
            -IVec3::AXES[axis] * step[axis]
        };
        while distance <= reach {
            if self.is_filled(cell) {
                return Some((cell, face, distance));
            }
            let exits = (edge(cell) - origin) * ray.inverse;
            let axis = exits.min_position();
            cell[axis] += step[axis];
            if cell[axis] < self.low[axis] || cell[axis] > self.high[axis] {
                return None;
            }
            distance = exits[axis].max(distance);
            face = -IVec3::AXES[axis] * step[axis];
        }
        None
    }

    pub(crate) fn cast(&self, ray: &Ray, reach: f32) -> Option<(f32, Vec3)> {
        self.first_along(ray.origin, ray.direction, reach)
            .map(|(_, face, distance)| (distance, face.as_vec3()))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use dot_core::rng::Rng;
    use dot_format::Grid;
    use glam::{IVec3, Vec3};

    use super::Blocks;
    use crate::probe::Probe;
    use crate::tree::{Aabb, Ray};

    fn blocks(cells: impl IntoIterator<Item = IVec3>) -> Blocks {
        let mut blocks = Blocks::new(Grid { origin: [0.5, 0.0, -0.25], cell: 0.5 });
        cells.into_iter().for_each(|cell| blocks.set(cell, true));
        blocks
    }

    #[test]
    fn les_cases_se_remplissent_et_se_vident() {
        let cells = [IVec3::ZERO, IVec3::new(-1, -9, 200), IVec3::new(7, 8, -8)];
        let mut blocks = blocks(cells);
        assert!(cells.iter().all(|cell| blocks.is_filled(*cell)));
        assert!(!blocks.is_filled(IVec3::X));
        assert_eq!(blocks.cell_of(blocks.centre_of(cells[1])), cells[1]);
        cells.iter().for_each(|cell| blocks.set(*cell, false));
        assert!(blocks.cells().next().is_none() && blocks.bounds().is_none());
    }

    #[test]
    fn un_rayon_trouve_la_meme_case_qu_une_recherche_complete() {
        let mut rng = Rng::new(4);
        let mut pick = || (rng.unit() * 12.0) as i32;
        let cells: Vec<IVec3> =
            (0..150).map(|_| IVec3::new(pick(), pick(), pick()) - IVec3::splat(6)).collect();
        let blocks = blocks(cells.iter().copied());
        let mut hits = 0;
        for _ in 0..3000 {
            let ray = Ray::new(rng.direction() * 8.0, rng.direction());
            let entry =
                |cell: &IVec3| Aabb::around(blocks.centre_of(*cell), Vec3::splat(0.25)).entry(&ray);
            let expected = cells.iter().filter_map(entry).fold(f32::INFINITY, f32::min);
            match blocks.first_along(ray.origin, ray.direction, 30.0) {
                Some((cell, face, distance)) => {
                    hits += 1;
                    assert!((distance - expected).abs() < 1.0e-3, "{distance} et {expected}");
                    assert!(face.as_vec3().dot(ray.direction) < 0.0);
                    assert!(!blocks.is_filled(cell + face) || distance == 0.0);
                }
                None => assert!(expected.is_infinite(), "{expected}"),
            }
        }
        assert!(hits > 100, "{hits}");
    }

    #[test]
    fn on_sort_d_un_mur_par_sa_face_libre() {
        let wall = (0..10).flat_map(|y| (0..10).map(move |z| IVec3::new(0, y, z)));
        let blocks = blocks(wall);
        let centre = blocks.centre_of(IVec3::new(0, 5, 5)) + Vec3::new(0.1, 0.2, 0.0);
        let mut found = Vec::new();
        blocks.touch(&Probe::ball(centre, 0.1), 0.0, &mut |contact| found.push(contact));
        let deepest = found.iter().max_by(|a, b| a.depth.total_cmp(&b.depth)).unwrap();
        assert_eq!(deepest.normal, Vec3::X);
        assert!((deepest.depth - 0.25).abs() < 1.0e-5);
    }
}
