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
    let index = PointIndex::new(&positions);
    let directions: [Vec2; DIRECTIONS] = std::array::from_fn(|index| {
        Vec2::from_angle(index as f32 / DIRECTIONS as f32 * std::f32::consts::TAU)
    });
    dots.par_iter()
        .zip(&positions)
        .map(|(dot, place)| {
            let radius = dot.size * 0.5;
            let Some(normal) = dot.normal().map(Vec3::from) else {
                return radius;
            };
            let (across, along) = normal.any_orthonormal_pair();
            let mut reach = [radius; DIRECTIONS];
            for (other, square) in index.nearest(*place, NEIGHBOURS, dot.size) {
                let neighbour = &dots[other as usize];
                let Some(facing) = neighbour.normal().map(Vec3::from) else {
                    continue;
                };
                if square == 0.0 || neighbour.group != dot.group {
                    continue;
                }
                let offset = positions[other as usize] - place;
                let is_same = same_surface(normal, facing);
                for (direction, reach) in directions.iter().zip(&mut reach) {
                    let direction = across * direction.x + along * direction.y;
                    let limit = if is_same {
                        square / (2.0 * offset.dot(direction))
                    } else {
                        // Une face qui coupe celle-ci l'arrête, à condition d'aller jusque-là.
                        let limit = offset.dot(facing) / facing.dot(direction);
                        let gap = (direction * limit).distance(offset);
                        if gap < neighbour.size { limit } else { f32::INFINITY }
                    };
                    if limit > 0.0 {
                        *reach = reach.min(limit);
                    }
                }
            }
            (reach.iter().copied().fold(0.0, f32::max) * MARGIN).min(radius)
        })
        .collect()
}
