use dot_format::Dot;
use glam::{Vec2, Vec3};
use rayon::prelude::*;

use crate::grid::same_surface;
use crate::neighbours::PointIndex;

/// Les voisins suivants ne touchent plus la cellule, sauf répartition très irrégulière.
const NEIGHBOURS: usize = 24;
const DIRECTIONS: usize = 16;
/// Compense l'écart entre les directions essayées.
const MARGIN: f32 = 1.1;

/// Rayon de la cellule de chaque point : le disque de ce rayon contient tout ce qui, sur la
/// surface, est plus proche de lui que de ses voisins. Il ne dépasse jamais celui du point.
pub fn cell_radii(dots: &[Dot]) -> Vec<f32> {
    let positions: Vec<Vec3> = dots.iter().map(|dot| dot.position.into()).collect();
    let normals: Vec<Option<Vec3>> = dots.iter().map(|dot| dot.normal().map(Vec3::from)).collect();
    let index = PointIndex::new(&positions);
    let directions: [Vec2; DIRECTIONS] = std::array::from_fn(|index| {
        Vec2::from_angle(index as f32 / DIRECTIONS as f32 * std::f32::consts::TAU)
    });
    dots.par_iter()
        .zip(&positions)
        .zip(&normals)
        .map(|((dot, place), normal)| {
            let radius = dot.size * 0.5;
            let Some(normal) = *normal else {
                return radius;
            };
            let (across, along) = normal.any_orthonormal_pair();
            let mut reach = [radius; DIRECTIONS];
            for (other, square) in index.nearest(*place, NEIGHBOURS, dot.size) {
                let neighbour = &dots[other as usize];
                let Some(facing) = normals[other as usize] else {
                    continue;
                };
                if square == 0.0 || neighbour.group != dot.group {
                    continue;
                }
                let offset = positions[other as usize] - place;
                if same_surface(normal, facing) {
                    if square * 0.25 >= widest(&reach).powi(2) {
                        continue;
                    }
                    let (x, y) = (offset.dot(across), offset.dot(along));
                    for (reach, direction) in reach.iter_mut().zip(&directions) {
                        let limit = square * 0.5 / (x * direction.x + y * direction.y);
                        *reach = if limit > 0.0 && limit < *reach { limit } else { *reach };
                    }
                    continue;
                }
                for (reach, direction) in reach.iter_mut().zip(&directions) {
                    // Une face qui coupe celle-ci l'arrête, à condition d'aller jusque-là.
                    let direction = across * direction.x + along * direction.y;
                    let limit = offset.dot(facing) / facing.dot(direction);
                    let gap = (direction * limit).distance(offset);
                    if gap < neighbour.size && limit > 0.0 {
                        *reach = reach.min(limit);
                    }
                }
            }
            (widest(&reach) * MARGIN).min(radius)
        })
        .collect()
}

fn widest(reach: &[f32; DIRECTIONS]) -> f32 {
    reach.iter().copied().fold(0.0, f32::max)
}
