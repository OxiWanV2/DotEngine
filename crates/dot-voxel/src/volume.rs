use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::ops::Range;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, RwLock};

use dot_core::pack::FACES;
use glam::{DVec3, IVec3, Vec3};

use crate::chunk::{AIR, Chunk, SIDE, index_of, key_of};
use crate::error::Result;
use crate::kind::{Kind, check};

/// Au-delà, une case sortirait des entiers en changeant de repère.
pub(crate) const FAR: i32 = 1 << 24;
/// Cases qu'un rayon traverse au plus.
const LONGEST: usize = 1 << 14;

type Generator = dyn Fn(&mut Chunk) + Send + Sync;
/// Cases changées par le jeu dans chaque morceau, dans l'ordre pour des sauvegardes identiques.
pub(crate) type Edits = BTreeMap<[i32; 3], BTreeMap<u16, u8>>;

/// Monde en blocs sans bords, fabriqué morceau par morceau dès qu'on le regarde. Il se partage
/// entre les fils.
pub struct Volume {
    kinds: Vec<Kind>,
    cell: f32,
    floors: Range<i32>,
    generator: Box<Generator>,
    chunks: RwLock<HashMap<IVec3, Arc<Slot>>>,
    edits: Mutex<Edits>,
    changed: Mutex<HashSet<IVec3>>,
}

type Slot = OnceLock<RwLock<Arc<Chunk>>>;

/// Bloc touché par un rayon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strike {
    pub cell: IVec3,
    /// Direction de la face touchée, nulle si le rayon part de l'intérieur.
    pub face: IVec3,
    pub kind: u8,
    pub distance: f64,
}

impl fmt::Debug for Volume {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Volume")
            .field("kinds", &self.kinds.len())
            .field("cell", &self.cell)
            .field("heights", &self.heights())
            .finish_non_exhaustive()
    }
}

pub(crate) fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Volume {
    /// `generator` remplit un morceau vide, depuis n'importe quel fil. Il doit toujours donner le
    /// même résultat pour le même morceau. Les sortes de blocs y sont désignées par leur rang dans
    /// `kinds`, à partir de un.
    pub fn new(
        kinds: Vec<Kind>,
        generator: impl Fn(&mut Chunk) + Send + Sync + 'static,
    ) -> Result<Self> {
        check(&kinds)?;
        Ok(Self {
            kinds,
            cell: 1.0,
            floors: -2..4,
            generator: Box::new(generator),
            chunks: RwLock::default(),
            edits: Mutex::default(),
            changed: Mutex::default(),
        })
    }

    /// Côté d'une case, un mètre par défaut.
    pub fn with_cell(self, cell: f32) -> Self {
        Self { cell: if cell.is_finite() { cell.clamp(0.01, 100.0) } else { 1.0 }, ..self }
    }

    /// Hauteurs, en cases, entre lesquelles des blocs peuvent exister. Elles s'arrondissent aux
    /// morceaux. De -64 à 128 par défaut.
    pub fn with_heights(self, heights: Range<i32>) -> Self {
        let low = heights.start.clamp(-FAR, FAR).div_euclid(SIDE);
        let high = (heights.end.clamp(-FAR, FAR) + SIDE - 1).div_euclid(SIDE);
        Self { floors: low..high.max(low + 1), ..self }
    }

    pub fn heights(&self) -> Range<i32> {
        self.floors.start * SIDE..self.floors.end * SIDE
    }

    /// Hauteurs des morceaux.
    pub fn floors(&self) -> Range<i32> {
        self.floors.clone()
    }

    pub fn cell(&self) -> f32 {
        self.cell
    }

    pub fn kinds(&self) -> &[Kind] {
        &self.kinds
    }

    pub fn kind(&self, id: u8) -> Option<&Kind> {
        self.kinds.get(usize::from(id).checked_sub(1)?)
    }

    /// Numéro d'une sorte de bloc, d'après son nom.
    pub fn id(&self, name: &str) -> Option<u8> {
        self.kinds.iter().position(|kind| kind.name == name).map(|index| index as u8 + 1)
    }

    pub fn cell_at(&self, place: DVec3) -> IVec3 {
        let far = DVec3::splat(f64::from(FAR));
        (place / f64::from(self.cell)).floor().clamp(-far, far).as_ivec3()
    }

    pub fn centre_of(&self, cell: IVec3) -> DVec3 {
        (cell.as_dvec3() + 0.5) * f64::from(self.cell)
    }

    /// Bloc d'une case. Son morceau est fabriqué sur place s'il ne l'était pas encore.
    pub fn get(&self, cell: IVec3) -> u8 {
        let key = key_of(cell);
        if self.floors.contains(&key.y) { self.chunk(key).read(index_of(cell)) } else { AIR }
    }

    pub fn is_solid(&self, cell: IVec3) -> bool {
        self.kind(self.get(cell)).is_some_and(|kind| kind.is_solid)
    }

    /// Pose un bloc, ou en retire un avec [`AIR`]. Rend faux si rien n'a changé.
    pub fn set(&self, cell: IVec3, kind: u8) -> bool {
        let key = key_of(cell);
        let is_known = kind == AIR || self.kind(kind).is_some();
        let is_near = cell.clamp(IVec3::splat(-FAR), IVec3::splat(FAR)) == cell;
        let is_within = is_near && self.floors.contains(&key.y);
        if !is_known || !is_within {
            return false;
        }
        let index = index_of(cell);
        let slot = self.slot(key);
        {
            let made = slot.get_or_init(|| self.make(key));
            let mut chunk = made.write().unwrap_or_else(PoisonError::into_inner);
            if chunk.read(index) == kind {
                return false;
            }
            Arc::make_mut(&mut chunk).write(index, kind);
        }
        lock(&self.edits).entry(key.to_array()).or_default().insert(index as u16, kind);
        let mut changed = lock(&self.changed);
        changed.insert(key);
        changed.extend(FACES.iter().map(|face| key_of(cell + face)));
        true
    }

    /// Morceaux dont l'aspect a changé depuis le dernier appel.
    pub fn take_changed(&self) -> Vec<IVec3> {
        lock(&self.changed).drain().collect()
    }

    /// État actuel d'un morceau, fabriqué au besoin.
    pub fn chunk(&self, key: IVec3) -> Arc<Chunk> {
        let slot = self.slot(key);
        let made = slot.get_or_init(|| self.make(key));
        made.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn slot(&self, key: IVec3) -> Arc<Slot> {
        let known = self.chunks.read().unwrap_or_else(PoisonError::into_inner).get(&key).cloned();
        known.unwrap_or_else(|| {
            let mut chunks = self.chunks.write().unwrap_or_else(PoisonError::into_inner);
            chunks.entry(key).or_default().clone()
        })
    }

    fn make(&self, key: IVec3) -> RwLock<Arc<Chunk>> {
        let mut chunk = Chunk::new(key);
        if self.floors.contains(&key.y) {
            (self.generator)(&mut chunk);
            if let Some(edits) = lock(&self.edits).get(&key.to_array()) {
                edits.iter().for_each(|(index, kind)| chunk.write(usize::from(*index), *kind));
            }
            chunk.tidy(self.kinds.len());
        }
        RwLock::new(Arc::new(chunk))
    }

    /// Oublie les morceaux devenus inutiles. Ce que le jeu y a changé reste en mémoire.
    pub fn keep(&self, is_useful: impl Fn(IVec3) -> bool) {
        let mut chunks = self.chunks.write().unwrap_or_else(PoisonError::into_inner);
        chunks.retain(|key, _| is_useful(*key));
    }

    /// Morceaux gardés en mémoire.
    pub fn chunk_count(&self) -> usize {
        self.chunks.read().unwrap_or_else(PoisonError::into_inner).len()
    }

    /// Nombre de cases changées par le jeu.
    pub fn edit_count(&self) -> usize {
        lock(&self.edits).values().map(BTreeMap::len).sum()
    }

    pub(crate) fn edits(&self) -> MutexGuard<'_, Edits> {
        lock(&self.edits)
    }

    /// Remplace toutes les cases changées par le jeu.
    pub(crate) fn replace_edits(&self, edits: Edits) {
        let touched = {
            let mut known = lock(&self.edits);
            let touched: HashSet<[i32; 3]> = known.keys().chain(edits.keys()).copied().collect();
            *known = edits;
            touched
        };
        let is_touched = |key: IVec3| touched.contains(&key.to_array());
        self.keep(|key| !is_touched(key));
        let mut changed = lock(&self.changed);
        for key in touched.iter().copied().map(IVec3::from_array) {
            changed.insert(key);
            changed.extend(FACES.iter().map(|face| key + face));
        }
    }

    /// Premier bloc retenu par `is_hit` sur le chemin d'un rayon.
    pub fn raycast(
        &self,
        origin: DVec3,
        direction: Vec3,
        reach: f32,
        is_hit: impl Fn(&Kind) -> bool,
    ) -> Option<Strike> {
        let direction = direction.as_dvec3().try_normalize()?;
        let side = f64::from(self.cell);
        let mut cell = self.cell_at(origin);
        let step = direction.signum().as_ivec3();
        let mut face = IVec3::ZERO;
        let mut distance = 0.0;
        for _ in 0..LONGEST {
            let kind = self.get(cell);
            if self.kind(kind).is_some_and(&is_hit) {
                return Some(Strike { cell, face, kind, distance });
            }
            let ahead = (cell + step.max(IVec3::ZERO)).as_dvec3() * side;
            let exits = (0..3).map(|axis| match direction[axis] {
                0.0 => f64::INFINITY,
                slope => (ahead[axis] - origin[axis]) / slope,
            });
            let (axis, exit) = exits.enumerate().min_by(|a, b| a.1.total_cmp(&b.1))?;
            if exit > f64::from(reach) || cell[axis].abs() > FAR {
                return None;
            }
            distance = exit.max(distance);
            cell[axis] += step[axis];
            face = -IVec3::AXES[axis] * step[axis];
        }
        None
    }
}
