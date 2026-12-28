use std::cmp::Ordering;
use std::collections::BinaryHeap;

use glam::{Mat3, Vec3};
use rayon::prelude::*;

use crate::grid::PointGrid;
use crate::spacing::SpacingField;

const NEIGHBOURS: usize = 14;

struct Link {
    cost: f32,
    from: u32,
    to: u32,
}

impl PartialEq for Link {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Link {}

impl PartialOrd for Link {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Link {
    fn cmp(&self, other: &Self) -> Ordering {
        other.cost.total_cmp(&self.cost)
    }
}

/// Estime les normales d'un nuage brut, toutes orientées vers l'extérieur de la même surface.
pub fn estimate_normals(points: &[Vec3]) -> Vec<Vec3> {
    let cell = SpacingField::new(points).typical() * 2.0;
    let grid = PointGrid::new(points, cell);
    let around: Vec<Vec<(u32, f32)>> =
        points.par_iter().map(|&point| grid.nearest(point, NEIGHBOURS, cell * 8.0)).collect();
    let mut normals: Vec<Vec3> = around.par_iter().map(|near| plane_normal(points, near)).collect();

    // Un plan n'a pas de côté : on propage l'orientation de proche en proche, en commençant
    // par les liens entre normales presque parallèles.
    let mut by_height: Vec<u32> = (0..points.len() as u32).collect();
    by_height.sort_unstable_by(|&a, &b| points[b as usize].y.total_cmp(&points[a as usize].y));
    let mut settled = vec![false; points.len()];
    let mut heap = BinaryHeap::new();
    for start in by_height {
        if settled[start as usize] {
            continue;
        }
        settled[start as usize] = true;
        if normals[start as usize].y < 0.0 {
            normals[start as usize] *= -1.0;
        }
        let mut current = start;
        loop {
            for &(to, _) in &around[current as usize] {
                if !settled[to as usize] {
                    let agreement = normals[current as usize].dot(normals[to as usize]).abs();
                    heap.push(Link { cost: 1.0 - agreement, from: current, to });
                }
            }
            let Some(link) = std::iter::from_fn(|| heap.pop()).find(|l| !settled[l.to as usize])
            else {
                break;
            };
            settled[link.to as usize] = true;
            if normals[link.from as usize].dot(normals[link.to as usize]) < 0.0 {
                normals[link.to as usize] *= -1.0;
            }
            current = link.to;
        }
    }
    normals
}

fn plane_normal(points: &[Vec3], near: &[(u32, f32)]) -> Vec3 {
    if near.len() < 3 {
        return Vec3::Y;
    }
    let centre = near.iter().map(|&(i, _)| points[i as usize]).sum::<Vec3>() / near.len() as f32;
    let mut covariance = Mat3::ZERO;
    for &(index, _) in near {
        let offset = points[index as usize] - centre;
        covariance += Mat3::from_cols(offset * offset.x, offset * offset.y, offset * offset.z);
    }
    smallest_axis(covariance)
}

/// Vecteur propre de la plus petite valeur propre d'une matrice symétrique (méthode de Jacobi).
fn smallest_axis(matrix: Mat3) -> Vec3 {
    let mut a = matrix.to_cols_array_2d();
    let mut axes = Mat3::IDENTITY.to_cols_array_2d();
    for _ in 0..8 {
        for (p, q) in [(0, 1), (0, 2), (1, 2)] {
            if a[p][q].abs() < 1.0e-20 {
                continue;
            }
            let theta = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
            let t = 1f32.copysign(theta) / (theta.abs() + (theta * theta + 1.0).sqrt());
            let c = (t * t + 1.0).sqrt().recip();
            let s = t * c;
            for row in &mut a {
                (row[p], row[q]) = (c * row[p] - s * row[q], s * row[p] + c * row[q]);
            }
            let (low, high) = (a[p], a[q]);
            for k in 0..3 {
                (a[p][k], a[q][k]) = (c * low[k] - s * high[k], s * low[k] + c * high[k]);
            }
            for k in 0..3 {
                let (low, high) = (axes[p][k], axes[q][k]);
                (axes[p][k], axes[q][k]) = (c * low - s * high, s * low + c * high);
            }
        }
    }
    let smallest = (0..3).min_by(|&i, &j| a[i][i].total_cmp(&a[j][j])).unwrap_or(1);
    Vec3::from(axes[smallest]).try_normalize().unwrap_or(Vec3::Y)
}
