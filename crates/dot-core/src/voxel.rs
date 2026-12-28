use std::collections::HashSet;

use dot_format::{Dot, Grid, Model, Shape};
use glam::{IVec3, Vec3};

use crate::grid::cell_at;

/// Cases occupées d'un modèle sur grille.
#[derive(Clone, Debug)]
pub struct Occupancy {
    origin: Vec3,
    cell: f32,
    filled: HashSet<IVec3>,
}

impl Occupancy {
    pub fn new(grid: Grid) -> Self {
        Self { origin: grid.origin.into(), cell: grid.cell, filled: HashSet::new() }
    }

    pub fn of(model: &Model, grid: Grid) -> Self {
        let mut occupancy = Self::new(grid);
        let cells: HashSet<IVec3> =
            model.dots.iter().map(|dot| occupancy.cell_of(dot.position.into())).collect();
        occupancy.filled = cells;
        occupancy
    }

    pub fn cell_of(&self, point: Vec3) -> IVec3 {
        cell_at((point - self.origin) / self.cell)
    }

    pub fn centre_of(&self, cell: IVec3) -> Vec3 {
        self.origin + (cell.as_vec3() + 0.5) * self.cell
    }

    pub fn contains(&self, cell: IVec3) -> bool {
        self.filled.contains(&cell)
    }

    pub fn insert(&mut self, cell: IVec3) -> bool {
        self.filled.insert(cell)
    }

    pub fn remove(&mut self, cell: IVec3) -> bool {
        self.filled.remove(&cell)
    }

    /// Direction moyenne des voisines vides. `None` quand la case est enterrée ou que les
    /// côtés dégagés s'annulent.
    pub fn exposure(&self, cell: IVec3) -> Option<Vec3> {
        let mut open = Vec3::ZERO;
        for index in 0..27 {
            let offset = IVec3::new(index % 3 - 1, index / 3 % 3 - 1, index / 9 - 1);
            if offset != IVec3::ZERO && !self.contains(cell + offset) {
                open += offset.as_vec3().normalize();
            }
        }
        (open.length_squared() > 1.0e-4).then(|| open.normalize())
    }

    pub fn is_buried(&self, cell: IVec3) -> bool {
        [IVec3::X, IVec3::Y, IVec3::Z]
            .into_iter()
            .all(|axis| self.contains(cell + axis) && self.contains(cell - axis))
    }
}

/// Construit un modèle voxel : une case par entrée, police cube, normales déduites du vide
/// environnant.
pub fn voxel_model(cell: f32, voxels: impl IntoIterator<Item = (IVec3, [u8; 4], u8)>) -> Model {
    let grid = Grid { origin: [0.0; 3], cell };
    let mut occupancy = Occupancy::new(grid);
    let voxels: Vec<_> =
        voxels.into_iter().filter(|&(position, ..)| occupancy.insert(position)).collect();
    let dots = voxels
        .iter()
        .map(|&(position, color, material)| {
            let centre = occupancy.centre_of(position);
            let mut dot = Dot::new(centre.into(), cell, color)
                .with_shape(Shape::Cube)
                .with_material(material);
            if let Some(normal) = occupancy.exposure(position) {
                dot = dot.with_normal(normal.into());
            }
            dot
        })
        .collect();
    Model { grid: Some(grid), ..Model::from_dots(dots) }
}
