use std::collections::HashMap;
use std::ops::Range;

use glam::{IVec3, Vec3};
use rayon::prelude::*;

use crate::grid::{cell_at, same_surface};

/// Un point n'est jamais réduit davantage, même au bord d'une surface très étroite.
const LEAST: f32 = 0.35;
/// Un point peut empiéter un peu sur la bande réservée à une rangée.
const SLACK: f32 = 0.97;
/// Pas des essais, en écarts, pour trouver où commence une rangée.
const PROBE: f32 = 0.1;
const NONE: u32 = u32::MAX;

/// Bord d'une surface : une arête vive ou ouverte, vue depuis une des faces qu'elle limite.
#[derive(Clone, Debug)]
struct Side {
    face: u32,
    ends: [u32; 2],
    start: Vec3,
    along: Vec3,
    inward: Vec3,
    normal: Vec3,
    length: f32,
    /// Retrait de la rangée, à intervalles réguliers d'un bout à l'autre : il diminue là où la
    /// surface est étroite.
    insets: Vec<f32>,
    /// Retrait sous lequel la rangée s'arrête, à l'approche d'une pointe.
    least: f32,
    /// Partie de l'arête où une rangée tient sans dépasser des arêtes voisines.
    row: Range<f32>,
}

/// Point posé au bord d'une surface.
#[derive(Clone, Copy, Debug)]
pub(crate) struct EdgeDot {
    pub face: u32,
    pub position: Vec3,
    /// Taille, en part de celle des autres points.
    pub share: f32,
}

/// Arêtes d'un maillage le long desquelles une surface s'arrête.
#[derive(Debug)]
pub(crate) struct Edges<'a> {
    triangles: &'a [[Vec3; 3]],
    normals: Vec<Vec3>,
    /// Sommets confondus, pour chaque coin de chaque face.
    corners: Vec<[u32; 3]>,
    sides: Vec<Side>,
    cells: HashMap<IVec3, Vec<u32>>,
    /// Retrait normal d'une rangée.
    inset: f32,
}

impl Side {
    /// Place d'un point par rapport à l'arête : le long, vers l'intérieur, et au-dessus.
    fn local(&self, place: Vec3) -> Vec3 {
        let away = place - self.start;
        Vec3::new(away.dot(self.along), away.dot(self.inward), away.dot(self.normal))
    }

    fn at(&self, along: f32, inward: f32) -> Vec3 {
        self.start + self.along * along + self.inward * inward
    }

    fn inset_at(&self, along: f32) -> f32 {
        let last = self.insets.len().saturating_sub(1);
        let place = (along / self.length * last as f32).clamp(0.0, last as f32);
        let (low, high) = (place.floor() as usize, place.ceil() as usize);
        match (self.insets.get(low), self.insets.get(high)) {
            (Some(low), Some(high)) => low.min(*high),
            _ => 0.0,
        }
    }
}

impl<'a> Edges<'a> {
    pub fn new(triangles: &'a [[Vec3; 3]], inset: f32) -> Self {
        let mut names: HashMap<[u32; 3], u32> = HashMap::new();
        let corners = triangles
            .iter()
            .map(|triangle| {
                triangle.map(|corner| {
                    let next = names.len() as u32;
                    // Ajouter zéro confond les deux zéros.
                    *names.entry((corner + 0.0).to_array().map(f32::to_bits)).or_insert(next)
                })
            })
            .collect();
        let flat = |[a, b, c]: &[Vec3; 3]| (*b - *a).cross(*c - *a).normalize_or_zero();
        let mut edges = Self {
            triangles,
            normals: triangles.par_iter().map(flat).collect(),
            corners,
            sides: Vec::new(),
            cells: HashMap::new(),
            inset,
        };
        edges.sides = edges.find_sides();
        edges.sort_cells();
        let insets: Vec<Vec<f32>> = (edges.sides.par_iter())
            .map(|side| {
                let parts = (side.length / inset).ceil().clamp(1.0, 1.0e6) as u32;
                let at = |part| side.at(side.length * part as f32 / parts as f32, 0.0);
                (0..=parts).map(|part| edges.width(side, at(part))).collect()
            })
            .collect();
        for (side, insets) in edges.sides.iter_mut().zip(insets) {
            let widest = insets.iter().copied().fold(0.0, f32::max);
            side.least = widest.min(inset * LEAST) * 0.8;
            side.insets = insets;
        }
        let rows: Vec<Range<f32>> =
            edges.sides.par_iter().map(|side| edges.find_row(side)).collect();
        for (side, row) in edges.sides.iter_mut().zip(rows) {
            side.row = row;
        }
        edges
    }

    fn find_sides(&self) -> Vec<Side> {
        let mut shared: Vec<([u32; 2], u32, u8)> = (self.corners.par_iter().enumerate())
            .filter(|(face, _)| self.normals[*face] != Vec3::ZERO)
            .flat_map_iter(|(face, corners)| {
                (0..3).map(move |first| {
                    let [a, b] = [corners[first], corners[(first + 1) % 3]];
                    ([a.min(b), a.max(b)], face as u32, first as u8)
                })
            })
            .collect();
        shared.par_sort_unstable();
        let runs: Vec<_> = shared.chunk_by(|a, b| a.0 == b.0).collect();
        runs.into_par_iter()
            .flat_map_iter(|run| {
                let goes_on = |face: u32| {
                    let normal = self.normals[face as usize];
                    let others = run.iter().filter(|(_, other, _)| *other != face);
                    others
                        .into_iter()
                        .any(|(_, other, _)| same_surface(normal, self.normals[*other as usize]))
                };
                run.iter()
                    .filter(move |(_, face, _)| !goes_on(*face))
                    .filter_map(|(_, face, first)| self.side(*face, usize::from(*first)))
            })
            .collect()
    }

    fn side(&self, face: u32, first: usize) -> Option<Side> {
        let (triangle, corners) = (self.triangles[face as usize], self.corners[face as usize]);
        let next = (first + 1) % 3;
        let (start, end) = (triangle[first], triangle[next]);
        let along = (end - start).try_normalize()?;
        let normal = self.normals[face as usize];
        Some(Side {
            face,
            ends: [corners[first], corners[next]],
            start,
            along,
            inward: normal.cross(along),
            normal,
            length: start.distance(end),
            insets: Vec::new(),
            least: 0.0,
            row: 0.0..0.0,
        })
    }

    /// Range chaque arête dans toutes les cases d'où l'on peut avoir à la consulter.
    fn sort_cells(&mut self) {
        let (cell, reach) = (self.inset * 4.0, Vec3::splat(self.inset * 2.0));
        for (index, side) in (0..).zip(&self.sides) {
            let parts = (side.length / cell).ceil().clamp(1.0, 1.0e6) as u32;
            for part in 0..parts {
                let at = |part| side.at(side.length * part as f32 / parts as f32, 0.0);
                let (a, b) = (at(part), at(part + 1));
                let low = cell_at((a.min(b) - reach) / cell);
                let high = cell_at((a.max(b) + reach) / cell);
                for x in low.x..=high.x {
                    for y in low.y..=high.y {
                        for z in low.z..=high.z {
                            let known = self.cells.entry(IVec3::new(x, y, z)).or_default();
                            if known.last() != Some(&index) {
                                known.push(index);
                            }
                        }
                    }
                }
            }
        }
    }

    fn around(&self, place: Vec3, normal: Vec3) -> impl Iterator<Item = &Side> {
        let known = self.cells.get(&cell_at(place / (self.inset * 4.0)));
        let sides = known.into_iter().flatten().map(|index| &self.sides[*index as usize]);
        sides.filter(move |side| same_surface(side.normal, normal))
    }

    /// Retrait possible en un point d'une arête : la moitié de la surface, si elle est étroite.
    fn width(&self, side: &Side, place: Vec3) -> f32 {
        let mut width = self.inset * 2.0;
        for other in self.around(place, side.normal) {
            let ends = [other.start, other.at(other.length, 0.0)];
            let [a, b] = ends.map(|end| {
                let away = end - place;
                Vec3::new(away.dot(side.along), away.dot(side.inward), away.dot(side.normal))
            });
            let gap = b.x - a.x;
            if a.x * b.x > 0.0 || gap.abs() < self.inset * 1.0e-3 {
                continue;
            }
            let crossing = a + (b - a) * (-a.x / gap);
            if crossing.y > self.inset * 1.0e-3 && crossing.z.abs() < self.inset {
                width = width.min(crossing.y);
            }
        }
        width * 0.5
    }

    /// Vrai si un point placé là déborderait d'une arête. Seul compte ce que les rangées couvrent.
    pub fn refuses(&self, place: Vec3, normal: Vec3) -> bool {
        self.around(place, normal).any(|side| {
            let local = side.local(place);
            let is_along = (0.0..=side.length).contains(&local.x);
            let is_beside = local.y >= 0.0 && local.z.abs() < self.inset;
            is_along
                && is_beside
                && !side.row.is_empty()
                && local.y < side.inset_at(local.x) * SLACK
        })
    }

    /// Place d'un point de la rangée, si aucune autre arête n'en est trop proche.
    fn spot(&self, side: &Side, along: f32) -> Option<Vec3> {
        let inset = side.inset_at(along);
        let place = side.at(along, inset);
        let is_clear = self.around(place, side.normal).all(|other| {
            let local = other.local(place);
            let is_beside = local.x >= 0.0 && local.x <= other.length;
            // Au-delà d'une arête voisine, la place est hors de la surface.
            let is_close = (-inset * 0.98..inset * 0.98).contains(&local.y);
            !is_beside || local.z.abs() > self.inset || !is_close
        });
        (is_clear && inset >= side.least).then_some(place)
    }

    fn find_row(&self, side: &Side) -> Range<f32> {
        let step = self.inset * PROBE;
        let probes = (self.inset * 4.0 / step) as u32;
        let first = (0..=probes)
            .map(|probe| probe as f32 * step)
            .take_while(|along| *along <= side.length)
            .find(|along| self.spot(side, *along).is_some());
        let last = (0..=probes)
            .map(|probe| side.length - probe as f32 * step)
            .take_while(|along| *along >= 0.0)
            .find(|along| self.spot(side, *along).is_some());
        match (first, last) {
            // Une seule place suffit à une arête très courte.
            (Some(first), Some(last)) => first.min(last)..last.max(first + f32::EPSILON),
            _ => 0.0..0.0,
        }
    }

    /// Points alignés le long de chaque arête, à la distance donnée les uns des autres.
    pub fn rows(&self, spacing: f32) -> Vec<EdgeDot> {
        let faces = self.faces_around();
        let row = |side: &Side| {
            let mut dots = Vec::new();
            if side.row.is_empty() {
                return dots;
            }
            let length = side.row.end - side.row.start;
            let mut along = side.row.start;
            loop {
                let share = (side.inset_at(along) / self.inset).clamp(LEAST, 1.0);
                if let Some(position) = self.spot(side, along) {
                    let face = self.face_under(side, position, &faces);
                    dots.push(EdgeDot { face, position, share });
                }
                if along >= side.row.end {
                    return dots;
                }
                // Un nombre entier de pas, pour finir juste au bout.
                let step = spacing * share;
                let left = side.row.end - along;
                let parts = (left / step).ceil().max(1.0);
                let next = along + left / parts;
                along = if parts <= 1.0 || length <= f32::EPSILON { side.row.end } else { next };
            }
        };
        self.sides.par_iter().flat_map_iter(row).collect()
    }

    /// Petits points au creux de chaque angle, que les rangées laissent vide.
    pub fn tips(&self, share: f32) -> Vec<EdgeDot> {
        let mut starts: Vec<(u32, u32)> = Vec::new();
        for (index, side) in (0..).zip(&self.sides) {
            starts.extend(side.ends.map(|end| (end, index)));
        }
        starts.par_sort_unstable();
        let inset = self.inset * share;
        let tip = |a: &Side, b: &Side, vertex: u32| {
            let away = |side: &Side| if side.ends[0] == vertex { side.along } else { -side.along };
            // Un angle rentrant n'a pas de creux.
            if !same_surface(a.normal, b.normal) || away(b).dot(a.inward) < 0.3 {
                return None;
            }
            let start = if a.ends[0] == vertex { a.start } else { a.at(a.length, 0.0) };
            let middle = (a.inward + b.inward).try_normalize()?;
            let position = start + middle * (inset / middle.dot(a.inward));
            (a.length > inset && b.length > inset).then_some(EdgeDot {
                face: a.face,
                position,
                share,
            })
        };
        let mut tips = Vec::new();
        for run in starts.chunk_by(|a, b| a.0 == b.0) {
            for (rank, (vertex, first)) in run.iter().enumerate() {
                let first = &self.sides[*first as usize];
                let others = run[rank + 1..].iter().map(|(_, other)| &self.sides[*other as usize]);
                tips.extend(others.filter_map(|other| tip(first, other, *vertex)).take(1));
            }
        }
        tips
    }

    /// Faces qui touchent chaque sommet : le début de chaque liste, puis les listes.
    fn faces_around(&self) -> (Vec<u32>, Vec<u32>) {
        let count = self.corners.iter().flatten().max().map_or(0, |last| *last as usize + 1);
        let mut starts = vec![0u32; count + 1];
        for corner in self.corners.iter().flatten() {
            starts[*corner as usize + 1] += 1;
        }
        for index in 0..count {
            starts[index + 1] += starts[index];
        }
        let mut next = starts.clone();
        let mut faces = vec![NONE; self.corners.len() * 3];
        for (face, corners) in (0..).zip(&self.corners) {
            for corner in corners {
                let slot = &mut next[*corner as usize];
                faces[*slot as usize] = face;
                *slot += 1;
            }
        }
        (starts, faces)
    }

    /// Face de la même surface où tombe un point de la rangée d'une arête.
    fn face_under(&self, side: &Side, place: Vec3, faces: &(Vec<u32>, Vec<u32>)) -> u32 {
        let holds = |face: &u32| {
            let triangle = &self.triangles[*face as usize];
            let is_inside = weights_at(triangle, place).cmpge(Vec3::splat(-1.0e-3)).all();
            is_inside && same_surface(self.normals[*face as usize], side.normal)
        };
        if holds(&side.face) {
            return side.face;
        }
        let near = side.ends.into_iter().flat_map(|end| {
            let end = end as usize;
            faces.1[faces.0[end] as usize..faces.0[end + 1] as usize].iter()
        });
        near.copied().find(holds).unwrap_or(side.face)
    }
}

/// Coordonnées barycentriques d'un point ramené dans le plan d'un triangle.
pub(crate) fn weights_at([a, b, c]: &[Vec3; 3], place: Vec3) -> Vec3 {
    let (u, v, w) = (*b - *a, *c - *a, place - *a);
    let (uu, uv, vv) = (u.dot(u), u.dot(v), v.dot(v));
    let scale = uu * vv - uv * uv;
    let second = (vv * w.dot(u) - uv * w.dot(v)) / scale;
    let third = (uu * w.dot(v) - uv * w.dot(u)) / scale;
    let weights = Vec3::new(1.0 - second - third, second, third);
    if weights.is_finite() { weights } else { Vec3::X }
}
