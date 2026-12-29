//! La carte de la clairière, lue dans un texte où chaque lettre est une case.

use dot_engine::format::Grid;
use dot_engine::physics;
use dot_engine::prelude::*;

const MAP: &str = include_str!("carte.txt");

/// Radeaux : place de départ, place d'arrivée, et durée d'un aller-retour.
pub const RAFTS: [(Vec2, Vec2, f32); 2] = [
    (Vec2::new(72.6, 11.7), Vec2::new(78.8, 11.7), 7.0),
    (Vec2::new(137.5, 5.8), Vec2::new(137.5, 14.7), 9.0),
];
pub const RAFT: Vec3 = Vec3::new(2.4, 0.4, 1.0);

pub struct Level {
    rows: Vec<Vec<char>>,
    pub width: i32,
    pub height: i32,
}

impl Level {
    pub fn read() -> Self {
        let mut rows: Vec<Vec<char>> = MAP.lines().map(|row| row.chars().collect()).collect();
        rows.reverse();
        let width = rows.iter().map(Vec::len).max().unwrap_or(0) as i32;
        Self { width, height: rows.len() as i32, rows }
    }

    pub fn at(&self, x: i32, y: i32) -> char {
        let row = usize::try_from(y).ok().and_then(|y| self.rows.get(y));
        let cell = row.zip(usize::try_from(x).ok()).and_then(|(row, x)| row.get(x));
        *cell.unwrap_or(&' ')
    }

    /// Terre, y compris sous la carte et de part et d'autre.
    pub fn is_earth(&self, x: i32, y: i32) -> bool {
        y < 0 || self.at(x.clamp(0, self.width - 1), y) == '#'
    }

    /// Vrai sous un plafond : on y voit le fond de la grotte, pas le ciel.
    pub fn is_covered(&self, x: i32, y: i32) -> bool {
        !self.is_earth(x, y) && (y + 1..self.height).any(|above| self.is_earth(x, above))
    }

    /// Milieu du bas de chaque case marquée d'une lettre.
    pub fn places(&self, letter: char) -> Vec<DVec3> {
        let mut places = Vec::new();
        for (y, row) in self.rows.iter().enumerate() {
            let marked = row.iter().enumerate().filter(|(_, cell)| **cell == letter);
            places.extend(marked.map(|(x, _)| DVec3::new(x as f64 + 0.5, y as f64, 0.0)));
        }
        places.sort_by(|a, b| a.x.total_cmp(&b.x));
        places
    }

    /// Cases de terre, assez épaisses pour que rien ne passe devant ni derrière.
    pub fn solid(&self) -> Solid {
        let mut blocks = Blocks::new(Grid { origin: [0.0, 0.0, -2.5], cell: 1.0 });
        for y in -3..self.height {
            for x in 0..self.width {
                if self.is_earth(x, y) {
                    (0..5).for_each(|z| blocks.set(IVec3::new(x, y, z), true));
                }
            }
        }
        Solid::new(physics::Shape::Blocks(blocks))
    }
}
