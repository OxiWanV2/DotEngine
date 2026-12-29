use std::sync::LazyLock;

use dot_core::rng::hash;
use glam::{Mat3, Vec2, Vec3};

use crate::manifold::Meeting;
use crate::probe::Contact;

/// Deux directions plus proches que cet écart n'en font qu'une, et deux faces moins inclinées que
/// le suivant ne forment pas une arête vive.
const ALIKE: f32 = 0.985;
pub(crate) const SHARP: f32 = 0.8;
/// Irrégularité permise, en part de la taille.
const GRAIN: f32 = 0.02;
/// Avantage donné à la direction du pas précédent, puis aux faces sur les arêtes, en part de
/// l'épaisseur : deux directions qui se valent ne doivent pas alterner.
const HABIT: f32 = 0.01;
const FACES_FIRST: f32 = 0.02;
/// Repère d'un contact entre deux arêtes, puis d'une face du premier solide.
const EDGES: u32 = 1 << 20;
const FIRST: u32 = 1 << 21;

static CUBE: LazyLock<Hull> = LazyLock::new(|| {
    let corner = |index: usize| {
        let sign = |axis: usize| if index >> axis & 1 == 1 { 1.0 } else { -1.0 };
        Vec3::new(sign(0), sign(1), sign(2))
    };
    let mut hull = Hull {
        spots: (0..8).map(corner).collect(),
        centre: Vec3::ZERO,
        radius: 0.0,
        grain: 1.0e-4,
        faces: Vec::new(),
        edges: Vec::new(),
        ways: Vec::new(),
    };
    for normal in [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y, Vec3::Z, Vec3::NEG_Z] {
        hull.faces.push(Face { normal, ring: hull.ring(normal) });
    }
    hull.find_edges();
    hull
});

/// Enveloppe d'une forme sans creux.
#[derive(Clone, Debug)]
pub(crate) struct Hull {
    spots: Vec<Vec3>,
    centre: Vec3,
    /// Arrondi des coins, compté au-delà des sommets.
    radius: f32,
    /// Irrégularité des sommets d'une même face.
    grain: f32,
    faces: Vec<Face>,
    edges: Vec<(Vec3, Vec3)>,
    /// Directions des arêtes, sans doublon.
    ways: Vec<Vec3>,
}

#[derive(Clone, Debug)]
struct Face {
    normal: Vec3,
    /// Sommets de la face, en tournant autour de la normale.
    ring: Vec<usize>,
}

/// Enveloppe placée par rapport au centre du premier corps.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Placed<'a> {
    hull: &'a Hull,
    origin: Vec3,
    axes: Mat3,
    /// Axes multipliés par la taille.
    turn: Mat3,
    radius: f32,
    girth: f32,
}

#[derive(Clone, Copy)]
struct Corner {
    spot: Vec3,
    mark: u32,
}

#[derive(Clone, Copy)]
enum Source {
    OfFirst(usize),
    OfSecond(usize),
    Edges(Vec3, Vec3),
}

impl Hull {
    /// Enveloppe de quelques points. Rend rien s'ils n'enferment aucun volume.
    pub fn of(spots: Vec<Vec3>, radius: f32) -> Option<Self> {
        let centre = spots.iter().sum::<Vec3>() / spots.len().max(1) as f32;
        let size = spots.iter().map(|spot| spot.distance(centre)).fold(0.0, f32::max);
        let grain = radius.max(size * GRAIN);
        let slack = grain * 0.1;
        let mut planes: Vec<(f32, Vec3)> = Vec::new();
        for (i, a) in spots.iter().enumerate() {
            for (j, b) in spots.iter().enumerate().skip(i + 1) {
                for c in &spots[j + 1..] {
                    let cross = (b - a).cross(c - a);
                    let area = cross.length();
                    if area < size * size * 1.0e-3 {
                        continue;
                    }
                    let normal = cross / area;
                    let normal = normal * 1f32.copysign(normal.dot(*a - centre));
                    if spots.iter().all(|spot| (spot - a).dot(normal) <= slack) {
                        planes.push((area, normal));
                    }
                }
            }
        }
        planes.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut hull = Self {
            spots,
            centre,
            radius,
            grain,
            faces: Vec::new(),
            edges: Vec::new(),
            ways: Vec::new(),
        };
        for (_, normal) in planes {
            if hull.faces.iter().all(|face| face.normal.dot(normal) < ALIKE) {
                let ring = hull.ring(normal);
                hull.faces.push(Face { normal, ring });
            }
        }
        hull.faces.retain(|face| face.ring.len() > 2);
        let is_closed = hull.faces.len() > 3;
        hull.find_edges();
        is_closed.then_some(hull)
    }

    /// Ne garde que les arêtes vives : sur une forme ronde, les faces suffisent.
    fn find_edges(&mut self) {
        let sides = self.faces.iter().flat_map(|face| {
            let next = face.ring.iter().cycle().skip(1);
            let pairs = face.ring.iter().zip(next);
            pairs.map(|(from, to)| ((*from.min(to), *to.max(from)), face.normal))
        });
        let mut sides: Vec<((usize, usize), Vec3)> = sides.collect();
        sides.sort_by_key(|side| side.0);
        for shared in sides.chunk_by(|a, b| a.0 == b.0) {
            let is_sharp = shared.len() < 2 || shared[0].1.dot(shared[1].1) < SHARP;
            let (from, to) = (self.spots[shared[0].0.0], self.spots[shared[0].0.1]);
            if is_sharp && let Some(way) = (to - from).try_normalize() {
                self.edges.push((from, to));
                if self.ways.iter().all(|known| known.dot(way).abs() < ALIKE) {
                    self.ways.push(way);
                }
            }
        }
    }

    /// Distance d'un point intérieur à la surface de l'enveloppe.
    pub fn depth(&self, point: Vec3) -> f32 {
        let gaps = self.faces.iter().map(|face| self.reach(face.normal) - point.dot(face.normal));
        gaps.fold(f32::INFINITY, f32::min)
    }

    pub fn reach(&self, way: Vec3) -> f32 {
        self.spots.iter().map(|spot| spot.dot(way)).fold(f32::NEG_INFINITY, f32::max) + self.radius
    }

    /// Contour des sommets les plus avancés dans une direction.
    fn ring(&self, way: Vec3) -> Vec<usize> {
        let limit = self.reach(way) - self.radius - self.grain;
        let (u, v) = way.any_orthonormal_pair();
        let mut flat: Vec<(Vec2, usize)> = self
            .spots
            .iter()
            .enumerate()
            .filter(|(_, spot)| spot.dot(way) >= limit)
            .map(|(index, spot)| (Vec2::new(spot.dot(u), spot.dot(v)), index))
            .collect();
        flat.sort_by(|a, b| a.0.x.total_cmp(&b.0.x).then(a.0.y.total_cmp(&b.0.y)));
        if flat.len() < 3 {
            return flat.into_iter().map(|(_, index)| index).collect();
        }
        let slack = self.grain * 0.2;
        let half = |points: &mut dyn Iterator<Item = &(Vec2, usize)>| {
            let mut chain: Vec<(Vec2, usize)> = Vec::new();
            for point in points {
                while let [.., a, b] = chain[..]
                    && (b.0 - a.0).perp_dot(point.0 - a.0) <= slack * (point.0 - a.0).length()
                {
                    chain.pop();
                }
                chain.push(*point);
            }
            chain.pop();
            chain
        };
        let mut ring = half(&mut flat.iter());
        ring.extend(half(&mut flat.iter().rev()));
        ring.into_iter().map(|(_, index)| index).collect()
    }
}

impl<'a> Placed<'a> {
    pub fn new(hull: &'a Hull, origin: Vec3, axes: Mat3, scale: f32, girth: f32) -> Self {
        let radius = hull.radius * scale;
        Self { hull, origin, axes, turn: axes * scale, radius, girth: girth * scale }
    }

    pub fn cuboid(centre: Vec3, axes: Mat3, half: Vec3) -> Self {
        let turn = axes * Mat3::from_diagonal(half);
        Self { hull: &CUBE, origin: centre, axes, turn, radius: 0.0, girth: half.min_element() }
    }

    /// Point le plus avancé dans une direction, mesuré le long d'elle.
    fn reach(&self, way: Vec3) -> f32 {
        let local = self.turn.transpose() * way;
        let far = self.hull.spots.iter().map(|spot| spot.dot(local));
        self.origin.dot(way) + far.fold(f32::NEG_INFINITY, f32::max) + self.radius
    }

    fn at(&self, spot: Vec3) -> Vec3 {
        self.origin + self.turn * spot
    }

    /// Face la plus tournée vers une direction.
    fn facing(&self, way: Vec3) -> usize {
        let local = self.axes.transpose() * way;
        let turned = self.hull.faces.iter().map(|face| face.normal.dot(local));
        turned.enumerate().max_by(|a, b| a.1.total_cmp(&b.1)).map_or(0, |(index, _)| index)
    }

    fn ring(&self, face: usize) -> Vec<Corner> {
        let Some(face) = self.hull.faces.get(face) else {
            return Vec::new();
        };
        let corner =
            |index: &usize| Corner { spot: self.at(self.hull.spots[*index]), mark: *index as u32 };
        face.ring.iter().map(corner).collect()
    }

    /// Arête parallèle à `along` la plus avancée dans une direction.
    fn edge(&self, along: Vec3, way: Vec3) -> Option<(usize, Vec3, Vec3)> {
        let placed = self.hull.edges.iter().map(|(a, b)| (self.at(*a), self.at(*b))).enumerate();
        placed
            .filter(|(_, (a, b))| (b - a).normalize_or_zero().dot(along).abs() > 0.98)
            .max_by(|(_, x), (_, y)| (x.0 + x.1).dot(way).total_cmp(&(y.0 + y.1).dot(way)))
            .map(|(index, (a, b))| (index, a, b))
    }
}

/// Contacts entre deux enveloppes, dans la direction où elles se séparent le mieux. `last` est
/// celle du pas précédent.
pub(crate) fn meet_hulls(
    a: &Placed,
    b: &Placed,
    margin: f32,
    last: Option<Vec3>,
    found: &mut Vec<Meeting>,
) {
    // Les directions vont du second vers le premier.
    let apart = |way: Vec3| -a.reach(-way) - b.reach(way);
    let girth = a.girth.min(b.girth);
    let habit = |way: Vec3| {
        if last.is_some_and(|last| last.dot(way) > 0.995) { girth * HABIT } else { 0.0 }
    };
    let mut best: Option<(f32, f32, Vec3, Source)> = None;
    let mut consider = |way: Vec3, handicap: f32, source: Source| {
        let gap = apart(way);
        let score = gap + habit(way) - handicap;
        if best.is_none_or(|best| score > best.0 + 1.0e-5) {
            best = Some((score, gap, way, source));
        }
        gap > margin
    };
    for (index, face) in b.hull.faces.iter().enumerate() {
        if consider(b.axes * face.normal, 0.0, Source::OfSecond(index)) {
            return;
        }
    }
    for (index, face) in a.hull.faces.iter().enumerate() {
        if consider(a.axes * -face.normal, 0.0, Source::OfFirst(index)) {
            return;
        }
    }
    let between = a.at(a.hull.centre) - b.at(b.hull.centre);
    for along_a in &a.hull.ways {
        for along_b in &b.hull.ways {
            let (along_a, along_b) = (a.axes * *along_a, b.axes * *along_b);
            let way = along_a.cross(along_b);
            // Deux arêtes presque parallèles ne donnent pas de direction fiable.
            if way.length_squared() < 0.01 {
                continue;
            }
            let way = way.normalize() * 1f32.copysign(way.dot(between));
            if consider(way, girth * FACES_FIRST, Source::Edges(along_a, along_b)) {
                return;
            }
        }
    }
    let Some((_, gap, normal, source)) = best else {
        return;
    };
    if let Source::Edges(along_a, along_b) = source {
        let (Some(on_a), Some(on_b)) = (a.edge(along_a, -normal), b.edge(along_b, normal)) else {
            return;
        };
        let mark = EDGES | (on_a.0 as u32) << 8 | on_b.0 as u32;
        let point = nearest((on_a.1, on_a.2), (on_b.1, on_b.2));
        let contact = Contact { point, normal, depth: -gap, is_face: false };
        found.push(Meeting::new(&contact, mark, a.radius));
        return;
    }
    let (face_a, face_b) = match source {
        Source::OfFirst(index) => (index, b.facing(normal)),
        Source::OfSecond(index) => (a.facing(-normal), index),
        Source::Edges(..) => return,
    };
    let (ring_a, ring_b) = (a.ring(face_a), b.ring(face_b));
    let is_first = match source {
        Source::OfFirst(_) => ring_a.len() > 2 || ring_b.len() < 3,
        _ => ring_b.len() < 3 && ring_a.len() > 2,
    };
    let (holder, base, mut ring, outward, side) =
        if is_first { (a, ring_a, ring_b, -normal, FIRST) } else { (b, ring_b, ring_a, normal, 0) };
    let other = if is_first { b } else { a };
    if base.len() > 2 {
        for (index, corner) in base.iter().enumerate() {
            let next = &base[(index + 1) % base.len()];
            let way = (next.spot - corner.spot).cross(outward).normalize_or_zero();
            ring = clip(&ring, way, corner.spot.dot(way) + holder.radius, index as u32 + 1);
        }
    }
    // Un appui ponctuel ou linéaire des deux côtés : un seul point, au plus près.
    if base.len() < 3 && ring.len() < 3 {
        let ends = |ring: &[Corner]| Some((ring.first()?.spot, ring.last()?.spot));
        if let (Some(from), Some(to)) = (ends(&ring), ends(&base)) {
            ring = vec![Corner { spot: nearest(from, to), mark: 0 }];
        }
    }
    let height = holder.reach(outward);
    for corner in ring {
        let depth = height - (corner.spot.dot(outward) - other.radius);
        if depth > -margin {
            let point = corner.spot + outward * (depth * 0.5 - other.radius);
            let contact = Contact { point, normal, depth, is_face: true };
            found.push(Meeting::new(&contact, side | corner.mark, other.radius));
        }
    }
}

/// Coupe un contour par un plan.
fn clip(ring: &[Corner], way: Vec3, limit: f32, plane: u32) -> Vec<Corner> {
    let mut kept = Vec::with_capacity(ring.len() + 1);
    for (index, corner) in ring.iter().enumerate() {
        let next = &ring[(index + 1) % ring.len()];
        let (here, there) = (corner.spot.dot(way) - limit, next.spot.dot(way) - limit);
        if here <= 0.0 {
            kept.push(*corner);
        }
        // Le contour d'un segment n'a qu'un côté.
        let is_side = ring.len() > 2 || index == 0;
        if is_side && ((here < 0.0 && there > 0.0) || (here > 0.0 && there < 0.0)) {
            let spot = corner.spot.lerp(next.spot, here / (here - there));
            let (low, high) = (corner.mark.min(next.mark), corner.mark.max(next.mark));
            kept.push(Corner { spot, mark: hash(plane ^ hash(low ^ hash(high))) % EDGES });
        }
    }
    kept
}

/// Milieu des points les plus proches de deux segments.
fn nearest(a: (Vec3, Vec3), b: (Vec3, Vec3)) -> Vec3 {
    let project = |point: Vec3, (from, to): (Vec3, Vec3)| {
        let along = to - from;
        let share = (point - from).dot(along) / along.length_squared().max(1.0e-12);
        from + along * share.clamp(0.0, 1.0)
    };
    let mut on_a = (a.0 + a.1) * 0.5;
    let mut on_b = project(on_a, b);
    let (along_a, along_b, gap) = (a.1 - a.0, b.1 - b.0, a.0 - b.0);
    let (aa, bb, ab) = (along_a.length_squared(), along_b.length_squared(), along_a.dot(along_b));
    let flat = aa * bb - ab * ab;
    if flat > 1.0e-6 * aa * bb {
        let share = (ab * along_b.dot(gap) - bb * along_a.dot(gap)) / flat;
        on_a = a.0 + along_a * share.clamp(0.0, 1.0);
        on_b = project(on_a, b);
        on_a = project(on_b, a);
    }
    (on_a + on_b) * 0.5
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use dot_core::rng::Rng;
    use glam::{Mat3, Quat, Vec3};

    use super::{Hull, Placed, meet_hulls};
    use crate::manifold::Meeting;

    fn meet(a: &Placed, b: &Placed) -> Vec<Meeting> {
        let mut found = Vec::new();
        meet_hulls(a, b, 0.0, None, &mut found);
        found
    }

    #[test]
    fn deux_boites_posees_se_touchent_par_quatre_coins() {
        let base = Placed::cuboid(Vec3::ZERO, Mat3::IDENTITY, Vec3::ONE);
        let top = Placed::cuboid(Vec3::new(0.3, 1.99, 0.2), Mat3::IDENTITY, Vec3::ONE);
        let found = meet(&top, &base);
        assert_eq!(found.len(), 4);
        for meeting in &found {
            assert!((meeting.depth - 0.01).abs() < 1.0e-5 && meeting.normal == Vec3::Y);
            assert!((meeting.point.y - 0.995).abs() < 1.0e-5, "{meeting:?}");
        }
        let mut marks: Vec<u32> = found.iter().map(|meeting| meeting.mark).collect();
        marks.sort_unstable();
        marks.dedup();
        assert_eq!(marks.len(), 4);
    }

    #[test]
    fn un_tonneau_couche_repose_sur_deux_points() {
        let round = |index: u32| {
            let turn = (index % 16) as f32 / 16.0 * std::f32::consts::TAU;
            Vec3::new(if index < 16 { -0.6 } else { 0.6 }, turn.cos() * 0.4, turn.sin() * 0.4)
        };
        let barrel = Hull::of((0..32).map(round).collect(), 0.05).unwrap();
        assert_eq!((barrel.faces.len(), barrel.edges.len()), (18, 32));
        let axes = Mat3::from_rotation_y(0.3);
        let barrel = Placed::new(&barrel, Vec3::new(0.0, 0.44, 0.0), axes, 1.0, 0.4);
        let floor = Placed::cuboid(Vec3::NEG_Y, Mat3::IDENTITY, Vec3::new(5.0, 1.0, 5.0));
        let found = meet(&barrel, &floor);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found.iter().all(|meeting| (meeting.depth - 0.01).abs() < 1.0e-4));
        assert!((found[0].point.distance(found[1].point) - 1.2).abs() < 1.0e-3);
    }

    /// Écarter les boîtes de la profondeur annoncée doit suffire à les séparer, et chaque point
    /// doit être au bord des deux.
    #[test]
    fn la_profondeur_annoncee_separe_les_boites() {
        let mut rng = Rng::new(4);
        let mut touching = 0;
        for _ in 0..5000 {
            let mut half =
                || Vec3::new(rng.range(0.2, 1.0), rng.range(0.2, 1.0), rng.range(0.2, 1.0));
            let (ha, hb) = (half(), half());
            let mut axes = || Mat3::from_quat(Quat::from_scaled_axis(rng.direction() * 2.0));
            let (turn_a, turn_b) = (axes(), axes());
            let (a, away) = (Vec3::ZERO, rng.direction() * rng.range(0.3, 1.8));
            let b = Placed::cuboid(away, turn_b, hb);
            let found = meet(&Placed::cuboid(a, turn_a, ha), &b);
            let Some(deepest) = found.iter().max_by(|x, y| x.depth.total_cmp(&y.depth)) else {
                continue;
            };
            touching += 1;
            assert!(deepest.normal.dot(a - away) >= 0.0);
            // Les faces sont préférées aux arêtes tant qu'elles séparent presque aussi bien.
            let slack = 0.03;
            let moved = a + deepest.normal * (deepest.depth + slack);
            let after = meet(&Placed::cuboid(moved, turn_a, ha), &b);
            assert!(after.iter().all(|meeting| meeting.depth < 1.0e-3), "{found:?} {after:?}");
            for meeting in &found {
                let outside = |centre: Vec3, axes: Mat3, half: Vec3| {
                    ((axes.transpose() * (meeting.point - centre)).abs() - half).max_element()
                };
                let slack = meeting.depth * 0.5 + 0.01;
                assert!(outside(a, turn_a, ha) < slack, "{meeting:?}");
                assert!(outside(away, turn_b, hb) < slack, "{meeting:?}");
            }
        }
        assert!(touching > 1000);
    }
}
