use dot_format::Dot;
use glam::Vec3;
use rayon::prelude::*;

use crate::edges::{EdgeDot, Edges, weights_at};
use crate::grid::{Spot, TiledSet};
use crate::rng::{Rng, hash};
use crate::surface::{CANDIDATES, CORNER, COVER, INSET, PASSES, fold, spread};

/// Candidats examinés ensemble.
const BATCH: u64 = 1 << 18;
/// Candidats proposés par tâche.
const CHUNK: u32 = 1 << 12;
/// Deux points d'une même rangée sont au moins aussi éloignés, en part de l'écart demandé.
const CLOSEST: f32 = 0.7;

/// Place trouvée pour un point sur un maillage.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    /// Rang du triangle.
    pub face: usize,
    /// Coordonnées barycentriques dans ce triangle.
    pub weights: Vec3,
    pub position: Vec3,
    pub normal: Vec3,
    pub size: f32,
}

impl Place {
    pub fn dot(&self, color: [u8; 4]) -> Dot {
        Dot::new(self.position.into(), self.size, color).with_normal(self.normal.into())
    }
}

/// Candidats d'un triangle, ou d'une partie d'un grand triangle.
struct Task {
    face: usize,
    first: u32,
    count: u32,
}

/// Couvre des triangles de points à une distance régulière. Le long des arêtes vives et des bords,
/// ils s'alignent sans déborder, plus petits là où la surface est étroite.
///
/// `normal` donne la normale d'un triangle en un point de coordonnées barycentriques données.
/// `dress` n'est appelé que pour les places libres : il rend le point, ou rien là où la surface est
/// percée. Suivre les arêtes coûte en proportion de leur longueur, même si la surface est nulle :
/// `is_aligned` permet d'y renoncer.
pub fn cover_triangles<T: Send>(
    triangles: &[[Vec3; 3]],
    spacing: f32,
    seed: u64,
    is_aligned: bool,
    normal: impl Fn(usize, Vec3) -> Vec3 + Sync,
    dress: impl Fn(&Place) -> Option<T> + Sync,
) -> Vec<T> {
    let size = spacing * COVER;
    let edges = Edges::new(if is_aligned { triangles } else { &[] }, size * 0.5 * INSET);
    let mut set = TiledSet::new(spacing);
    let mut dots = Vec::new();

    let on_edge = |dot: &EdgeDot| {
        let face = dot.face as usize;
        let weights = weights_at(&triangles[face], dot.position).max(Vec3::ZERO);
        let weights = weights / weights.element_sum();
        let normal = normal(face, weights);
        Place { face, weights, position: dot.position, normal, size: size * dot.share }
    };
    let row: Vec<Place> = edges.rows(spacing).par_iter().map(on_edge).collect();
    let spots: Vec<Spot> = (row.iter())
        .map(|place| Spot {
            position: place.position,
            normal: place.normal,
            reach: spacing * CLOSEST * place.size / size,
        })
        .collect();
    dots.append(&mut set.extend(&spots, |index| dress(&row[index])));
    dots.par_extend(edges.tips(CORNER).par_iter().filter_map(|tip| dress(&on_edge(tip))));

    for (pass, tightness) in (0u32..).zip(PASSES) {
        // Chaque triangle a son propre tirage : le résultat ne dépend pas du nombre de cœurs.
        let draw = |face: usize| Rng::new(seed ^ u64::from(hash(face as u32 ^ hash(pass))) << 20);
        let count = |(face, [a, b, c]): (usize, &[Vec3; 3])| {
            let area = (*b - *a).cross(*c - *a).length() * 0.5 / (spacing * spacing);
            let wanted = area * CANDIDATES + draw(face).unit();
            if wanted.is_finite() { wanted.min(4.0e9) as u32 } else { 0 }
        };
        let counts: Vec<u32> = triangles.par_iter().enumerate().map(count).collect();
        let tasks = counts.iter().enumerate().flat_map(|(face, count)| {
            (0..*count).step_by(CHUNK as usize).map(move |first| Task {
                face,
                first,
                count: CHUNK.min(count - first),
            })
        });
        let offer = |task: &Task| {
            let (face, first) = (task.face, task.first);
            let [a, b, c] = triangles[face];
            let mut rng = draw(face);
            let start = glam::Vec2::new(rng.unit(), rng.unit());
            let edges = &edges;
            let normal = &normal;
            (first..first + task.count).filter_map(move |index| {
                let weights = fold(spread(start, index));
                let position = a * weights.x + b * weights.y + c * weights.z;
                let normal = normal(face, weights);
                let place = Place { face, weights, position, normal, size };
                (!edges.refuses(position, normal)).then_some(place)
            })
        };
        let mut waiting: Vec<Task> = Vec::new();
        let mut held = 0;
        let mut settle = |waiting: &mut Vec<Task>| {
            let places: Vec<Place> = waiting.par_iter().flat_map_iter(offer).collect();
            let reach = spacing * tightness;
            let spots: Vec<Spot> = (places.par_iter())
                .map(|place| Spot { position: place.position, normal: place.normal, reach })
                .collect();
            dots.append(&mut set.extend(&spots, |index| dress(&places[index])));
            waiting.clear();
        };
        for task in tasks {
            held += u64::from(task.count);
            waiting.push(task);
            if held >= BATCH {
                settle(&mut waiting);
                held = 0;
            }
        }
        settle(&mut waiting);
    }
    dots
}
