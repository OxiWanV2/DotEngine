use glam::IVec3;

/// Côté d'un morceau, en cases.
pub const SIDE: i32 = 32;
pub(crate) const CELLS: usize = (SIDE * SIDE * SIDE) as usize;
/// Numéro d'une case vide. Les sortes de blocs sont numérotées à partir de un.
pub const AIR: u8 = 0;

/// Morceau d'un monde en blocs, désigné par sa place dans la grille des morceaux.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chunk {
    key: IVec3,
    cells: Cells,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Cells {
    /// Une seule sorte partout : le cas du ciel et des profondeurs.
    Uniform(u8),
    Mixed(Box<[u8; CELLS]>),
}

/// Morceau qui contient une case.
pub fn key_of(cell: IVec3) -> IVec3 {
    cell.div_euclid(IVec3::splat(SIDE))
}

pub(crate) fn index_of(cell: IVec3) -> usize {
    let inside = cell.rem_euclid(IVec3::splat(SIDE));
    (inside.x + inside.z * SIDE + inside.y * SIDE * SIDE) as usize
}

pub(crate) fn place_of(index: usize) -> IVec3 {
    let index = index as i32;
    IVec3::new(index % SIDE, index / SIDE / SIDE, index / SIDE % SIDE)
}

impl Chunk {
    pub fn new(key: IVec3) -> Self {
        Self { key, cells: Cells::Uniform(AIR) }
    }

    pub fn key(&self) -> IVec3 {
        self.key
    }

    /// Première case du morceau.
    pub fn low(&self) -> IVec3 {
        self.key * SIDE
    }

    /// Cases du morceau, à leur place dans le monde, couche par couche en partant du bas.
    pub fn cells(&self) -> impl Iterator<Item = IVec3> + use<> {
        let low = self.low();
        (0..CELLS).map(move |index| low + place_of(index))
    }

    /// Colonnes du morceau, à leur place dans le plan XZ du monde.
    pub fn columns(&self) -> impl Iterator<Item = (i32, i32)> + use<> {
        let low = self.low();
        (0..SIDE * SIDE).map(move |index| (low.x + index % SIDE, low.z + index / SIDE))
    }

    pub fn contains(&self, cell: IVec3) -> bool {
        key_of(cell) == self.key
    }

    /// Sorte d'une case du monde, vide si elle est ailleurs.
    pub fn get(&self, cell: IVec3) -> u8 {
        if !self.contains(cell) {
            return AIR;
        }
        match &self.cells {
            Cells::Uniform(kind) => *kind,
            Cells::Mixed(cells) => cells[index_of(cell)],
        }
    }

    /// Change une case du monde, sans effet si elle est ailleurs : un arbre peut se poser à cheval
    /// sur plusieurs morceaux, chacun n'en garde que sa part.
    pub fn set(&mut self, cell: IVec3, kind: u8) {
        if self.contains(cell) {
            self.write(index_of(cell), kind);
        }
    }

    /// Comme `set`, seulement si la case est vide.
    pub fn put(&mut self, cell: IVec3, kind: u8) {
        if self.contains(cell) && self.get(cell) == AIR {
            self.write(index_of(cell), kind);
        }
    }

    /// Remplit une colonne, de la hauteur `from` comprise à la hauteur `to` non comprise.
    pub fn fill_column(&mut self, x: i32, z: i32, from: i32, to: i32, kind: u8) {
        let low = self.low();
        for y in from.max(low.y)..to.min(low.y + SIDE) {
            self.set(IVec3::new(x, y, z), kind);
        }
    }

    pub fn fill(&mut self, kind: u8) {
        self.cells = Cells::Uniform(kind);
    }

    /// Sorte de toutes les cases, si elles ont la même.
    pub fn uniform(&self) -> Option<u8> {
        match self.cells {
            Cells::Uniform(kind) => Some(kind),
            Cells::Mixed(_) => None,
        }
    }

    pub(crate) fn write(&mut self, index: usize, kind: u8) {
        if let Cells::Uniform(all) = self.cells {
            if all == kind {
                return;
            }
            self.cells = Cells::Mixed(Box::new([all; CELLS]));
        }
        if let Cells::Mixed(cells) = &mut self.cells {
            cells[index] = kind;
        }
    }

    pub(crate) fn read(&self, index: usize) -> u8 {
        match &self.cells {
            Cells::Uniform(kind) => *kind,
            Cells::Mixed(cells) => cells[index],
        }
    }

    /// Libère la mémoire d'un morceau resté uniforme, et vide les cases d'une sorte inconnue.
    pub(crate) fn tidy(&mut self, kinds: usize) {
        let is_known = |kind: u8| usize::from(kind) <= kinds;
        match &mut self.cells {
            Cells::Uniform(kind) if !is_known(*kind) => *kind = AIR,
            Cells::Uniform(_) => {}
            Cells::Mixed(cells) => {
                cells.iter_mut().filter(|kind| !is_known(**kind)).for_each(|kind| *kind = AIR);
                let first = cells[0];
                if cells.iter().all(|kind| *kind == first) {
                    self.cells = Cells::Uniform(first);
                }
            }
        }
    }
}
