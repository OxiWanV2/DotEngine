use glam::Vec3;

use crate::grid::PointGrid;
use crate::rng::Rng;

const NEIGHBOURS: usize = 8;

/// Un semis de Poisson de rayon `r` compte environ `0.7 / r²` points par unité de surface.
/// Le disque atteignant le k-ième voisin en contient k : on en déduit le rayon équivalent.
fn poisson_radius(distance: f32, neighbours: usize) -> f32 {
    distance * (0.7 * std::f32::consts::PI / neighbours as f32).sqrt()
}

fn local_spacing(grid: &PointGrid, point: Vec3, reach: f32) -> Option<f32> {
    let found = grid.nearest(point, NEIGHBOURS + 1, reach);
    let (_, farthest) = *found.last()?;
    let neighbours = found.len() - 1;
    (neighbours > 0 && farthest > 0.0).then(|| poisson_radius(farthest.sqrt(), neighbours))
}

fn median(values: &mut [f32]) -> Option<f32> {
    let middle = values.len() / 2;
    (!values.is_empty()).then(|| *values.select_nth_unstable_by(middle, f32::total_cmp).1)
}

/// Mesure l'espacement local des points.
#[derive(Debug)]
pub struct SpacingField<'a> {
    points: &'a [Vec3],
    grid: PointGrid<'a>,
    typical: f32,
}

impl<'a> SpacingField<'a> {
    pub fn new(points: &'a [Vec3]) -> Self {
        let (min, max) = extent(points);
        let sides = (max - min).max(Vec3::splat(1.0e-6));
        let area = 2.0 * (sides.x * sides.y + sides.y * sides.z + sides.z * sides.x);
        let mut cell = (area / points.len().max(1) as f32).sqrt().max(1.0e-5);
        let mut rng = Rng::new(points.len() as u64);

        // L'aire de la boîte n'est qu'une première estimation : on l'affine sur un échantillon.
        for _ in 0..4 {
            let grid = PointGrid::new(points, cell);
            let mut sample: Vec<f32> = (0..points.len().min(512))
                .filter_map(|_| {
                    let point = points[rng.below(points.len() as u32) as usize];
                    local_spacing(&grid, point, cell * 8.0)
                })
                .collect();
            let typical = median(&mut sample).unwrap_or(cell);
            let settled = (0.25..=1.5).contains(&(typical / cell));
            if settled {
                return Self { points, grid, typical };
            }
            cell = (typical * 1.5).max(1.0e-6);
        }
        Self { points, grid: PointGrid::new(points, cell), typical: cell }
    }

    pub fn typical(&self) -> f32 {
        self.typical
    }

    /// Espacement médian autour de quelques-uns des points désignés.
    pub fn around(&self, indices: &[u32]) -> f32 {
        let step = (indices.len() / 24).max(1);
        let mut sample: Vec<f32> = indices
            .iter()
            .step_by(step)
            .filter_map(|&index| {
                local_spacing(&self.grid, self.points[index as usize], self.typical * 8.0)
            })
            .collect();
        median(&mut sample).unwrap_or(self.typical)
    }
}

pub fn extent(points: &[Vec3]) -> (Vec3, Vec3) {
    let Some(&first) = points.first() else {
        return (Vec3::ZERO, Vec3::ZERO);
    };
    points.iter().fold((first, first), |(min, max), &point| (min.min(point), max.max(point)))
}
