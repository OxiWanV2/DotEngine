use dot_core::Transform;
use glam::{DVec3, Mat3, Vec3};

use crate::field::{Field, weigh};
use crate::hull::{Hull, Placed, meet_hulls};
use crate::probe::{Contact, Feeler, Probe};
use crate::shape::Shape;
use crate::space::Collider;
use crate::tree::Aabb;

/// Endroits d'un corps testés contre les autres : au-delà, un choix est fait entre ses arêtes, ses
/// coins et ses endroits lisses.
const MOST_FEELERS: usize = 64;
const MOST_EDGES: usize = 24;
const MOST_SPOTS: usize = 24;
/// Sommets d'une enveloppe.
const OUTLINE: usize = 48;
/// Endroits du décor testés contre un corps.
const MOST_NEARBY: usize = 256;
/// Contacts gardés entre deux solides.
const MOST_MEETINGS: usize = 16;
/// Repère des contacts trouvés à partir de l'autre solide.
const REVERSED: u32 = 1 << 31;

/// Ce qu'il faut savoir d'une forme pour la faire bouger librement.
#[derive(Clone, Debug)]
pub(crate) struct Build {
    feelers: Vec<Feeler>,
    /// Distance à la surface d'une forme tirée de points.
    field: Option<Field>,
    envelope: Option<Envelope>,
    /// Centre de gravité, et inverse de l'inertie pour une masse de un.
    pub centre: Vec3,
    pub looseness: Mat3,
    /// Rayon d'une boule contenue dans la forme.
    pub core: f32,
    /// Demi-épaisseur intermédiaire, et distance du centre au point le plus éloigné.
    pub girth: f32,
    pub reach: f32,
    /// Enfoncement toléré, qui garde un contact d'un pas à l'autre.
    pub slop: f32,
    /// Une forme de petit rang est décrite exactement par ce qui la palpe.
    pub rank: u32,
}

/// Enveloppe d'une forme sans creux.
#[derive(Clone, Debug)]
enum Envelope {
    Cuboid { centre: Vec3, half: Vec3 },
    Hull(Hull),
}

/// Contact possible entre deux solides, par rapport au centre du premier.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Meeting {
    pub point: Vec3,
    /// Direction qui va du second vers le premier.
    pub normal: Vec3,
    pub depth: f32,
    /// Désigne la partie du solide qui touche, d'un pas à l'autre.
    pub mark: u32,
    /// Rayon de ce qui touche, et vrai s'il fait face à la surface de l'autre.
    pub radius: f32,
    pub is_face: bool,
    /// Vrai si ce contact existait déjà au pas précédent.
    pub is_known: bool,
}

impl Meeting {
    pub fn new(contact: &Contact, mark: u32, radius: f32) -> Self {
        Self {
            point: contact.point,
            normal: contact.normal,
            depth: contact.depth,
            mark,
            radius,
            is_face: contact.is_face,
            is_known: false,
        }
    }

    /// Vrai si le plan d'un contact de face sépare déjà les deux solides à cet endroit.
    fn is_settled_by(&self, face: &Self) -> bool {
        let slack = self.radius * 0.1;
        let height = |point: Vec3| (point - face.point).dot(face.normal);
        let centre = self.point + self.normal * (self.radius - self.depth);
        height(self.point) < slack && height(centre) - self.radius > -face.depth.max(0.0) - slack
    }
}

impl Build {
    pub fn of(shape: &Shape) -> Self {
        let bounds = shape.extent().filter(|bounds| bounds.half().is_finite());
        let (middle, half) = bounds
            .map_or((Vec3::ZERO, Vec3::splat(0.5)), |bounds| (bounds.centre(), bounds.half()));
        let half = half.max(Vec3::splat(1.0e-4));
        let core = half.min_element();
        let field = match shape {
            Shape::Shell(shell) => shell.field(),
            Shape::Blocks(blocks) => blocks.field(),
            _ => None,
        };
        let weighed = match shape {
            Shape::Ball { radius } => {
                Some((middle, Mat3::from_diagonal(Vec3::splat(0.4 * radius * radius))))
            }
            Shape::Blocks(blocks) => blocks.weigh(),
            _ => field.as_ref().and_then(Field::weigh),
        };
        let (centre, inertia) = weighed.unwrap_or_else(|| {
            let square = half * half;
            let slab = Vec3::new(square.y + square.z, square.x + square.z, square.x + square.y);
            (middle, Mat3::from_diagonal(slab / 3.0))
        });
        let mut feelers = Vec::new();
        shape.feelers(&Aabb::EVERYWHERE, &mut |feeler| feelers.push(feeler));
        if feelers.is_empty() {
            feelers.push(Feeler { probe: Probe::ball(middle, core), mark: 0, is_tip: true });
        }
        if matches!(shape, Shape::Shell(_)) || feelers.len() > MOST_FEELERS {
            feelers = select(feelers, centre);
        }
        let round = round(shape, field.as_ref(), middle);
        if let Some(radius) = round {
            feelers = vec![Feeler { probe: Probe::ball(middle, radius), mark: 0, is_tip: true }];
        }
        let envelope = match round {
            Some(_) => None,
            None => envelope(shape, field.as_ref(), middle, half),
        };
        Self {
            feelers,
            field,
            envelope,
            centre,
            looseness: inertia.inverse(),
            core,
            girth: half.element_sum() - core - half.max_element(),
            reach: half.length() + centre.distance(middle),
            slop: (core * 0.02).clamp(1.0e-4, 2.0e-3),
            rank: match shape {
                Shape::Ball { .. } => 0,
                Shape::Shell(_) if round.is_some() => 0,
                Shape::Capsule { .. } => 1,
                Shape::Cuboid { .. } => 2,
                Shape::Shell(_) | Shape::Blocks(_) | Shape::Ground(_) => 3,
            },
        }
    }

    pub fn centre_in(&self, place: &Transform) -> DVec3 {
        place.apply(self.centre.as_dvec3())
    }
}

fn envelope(shape: &Shape, field: Option<&Field>, middle: Vec3, half: Vec3) -> Option<Envelope> {
    let cuboid = Envelope::Cuboid { centre: middle, half };
    let is_box = match shape {
        Shape::Cuboid { .. } => true,
        Shape::Blocks(blocks) => blocks.is_box(),
        Shape::Shell(_) => field?.volume() > 8.0 * half.element_product() * 0.95,
        _ => return None,
    };
    if is_box {
        return Some(cuboid);
    }
    let mut radius = 0.0;
    let mut spots: Vec<Vec3> = Vec::new();
    shape.feelers(&Aabb::EVERYWHERE, &mut |Feeler { probe, .. }| {
        radius = probe.radius;
        spots.extend([probe.a, probe.b]);
    });
    let hull = match shape {
        Shape::Shell(shell) => Hull::of(outline(shell.rim(), half.length()), 0.0)?,
        _ => Hull::of(outline(&spots, half.length()), radius)?,
    };
    // Une forme est sans creux si toute sa surface affleure celle de l'enveloppe.
    let slack = half.min_element() * 0.12 + radius;
    let is_convex = spots.iter().all(|spot| hull.depth(*spot) < slack);
    is_convex.then_some(Envelope::Hull(hull))
}

/// Rayon d'une forme ronde tirée de points, qui doit rouler comme une boule.
fn round(shape: &Shape, field: Option<&Field>, middle: Vec3) -> Option<f32> {
    let (Shape::Shell(shell), Some(_)) = (shape, field) else {
        return None;
    };
    let radii = shell.rim().iter().map(|spot| spot.distance(middle));
    let radius = radii.sum::<f32>() / shell.rim().len() as f32;
    let is_near = |spot: &Vec3, slack: f32| (spot.distance(middle) - radius).abs() < slack;
    let mut is_round = shell.rim().iter().all(|spot| is_near(spot, radius * 0.04));
    shape.feelers(&Aabb::EVERYWHERE, &mut |Feeler { probe, .. }| {
        is_round &= is_near(&probe.a, radius * 0.08 + probe.radius);
    });
    is_round.then_some(radius)
}

/// Quelques points éloignés les uns des autres : peu suffisent à l'enveloppe.
fn outline(spots: &[Vec3], size: f32) -> Vec<Vec3> {
    let mut gaps = vec![f32::INFINITY; spots.len()];
    let mut kept: Vec<Vec3> = Vec::new();
    while kept.len() < OUTLINE {
        let farthest = gaps.iter().zip(spots).max_by(|a, b| a.0.total_cmp(b.0));
        let Some(spot) = farthest.filter(|(gap, _)| **gap > size * 0.05).map(|(_, spot)| *spot)
        else {
            break;
        };
        kept.push(spot);
        gaps.iter_mut().zip(spots).for_each(|(gap, other)| *gap = gap.min(other.distance(spot)));
    }
    kept
}

/// Réunit les morceaux d'arêtes alignés, puis choisit les plus longues, leurs bouts et quelques
/// endroits lisses bien répartis.
fn select(feelers: Vec<Feeler>, centre: Vec3) -> Vec<Feeler> {
    let (mut edges, spots): (Vec<Feeler>, Vec<Feeler>) =
        feelers.into_iter().partition(|feeler| feeler.probe.a != feeler.probe.b);
    let (mut tips, flats): (Vec<Feeler>, Vec<Feeler>) =
        spots.into_iter().partition(|feeler| feeler.is_tip);
    let mut index = 0;
    while index < edges.len() {
        let mut edge = edges[index].probe;
        let count = edges.len();
        let mut place = 0;
        edges.retain(|other| {
            place += 1;
            place - 1 <= index || !join(&mut edge, &other.probe)
        });
        edges[index].probe = edge;
        // Une arête allongée peut en rejoindre d'autres, déjà écartées.
        if edges.len() == count {
            index += 1;
        }
    }
    let length = |feeler: &Feeler| feeler.probe.a.distance(feeler.probe.b);
    edges.sort_by(|a, b| length(b).total_cmp(&length(a)));
    edges.truncate(MOST_EDGES);
    for (edge, number) in edges.iter_mut().zip(0..) {
        let trim = (edge.probe.b - edge.probe.a).normalize_or_zero() * edge.probe.radius;
        if edge.probe.a.distance(edge.probe.b) > edge.probe.radius * 2.0 {
            (edge.probe.a, edge.probe.b) = (edge.probe.a + trim, edge.probe.b - trim);
        }
        for (spot, side) in [(edge.probe.a, 0), (edge.probe.b, 1)] {
            let probe = Probe::ball(spot, edge.probe.radius);
            tips.push(Feeler { probe, mark: 1 << 30 | number << 1 | side, is_tip: true });
        }
    }
    let mut kept = spread(&tips, &[], centre);
    kept.extend(spread(&flats, &kept, centre));
    kept.extend(edges);
    kept
}

/// Allonge une arête d'une autre qui la prolonge ou la double.
fn join(edge: &mut Probe, other: &Probe) -> bool {
    let slack = edge.radius * 2.0;
    let Some(way) = (edge.b - edge.a).try_normalize() else {
        return false;
    };
    let gap = |point: Vec3| point.distance(edge.closest(point));
    let touches =
        gap(other.a).min(gap(other.b)) < slack || edge.a.distance(other.closest(edge.a)) < slack;
    let aside = |point: Vec3| (point - edge.a).reject_from(way).length();
    let lean = way.dot((other.b - other.a).normalize_or_zero()).abs();
    if !touches || lean < 0.97 || aside(other.a).max(aside(other.b)) > edge.radius {
        return false;
    }
    let along = [edge.b, other.a, other.b].map(|point| (point - edge.a).dot(way));
    let (low, high) = along.iter().fold((0f32, 0f32), |(low, high), t| (low.min(*t), high.max(*t)));
    (edge.a, edge.b) = (edge.a + way * low, edge.a + way * high);
    true
}

/// Choisit des endroits éloignés les uns des autres et de ceux qui sont déjà gardés.
fn spread(feelers: &[Feeler], kept: &[Feeler], centre: Vec3) -> Vec<Feeler> {
    let gap = |feeler: &Feeler| {
        let near = kept.iter().map(|known| known.probe.a.distance(feeler.probe.a));
        near.fold(f32::INFINITY, f32::min)
    };
    let mut gaps: Vec<f32> = feelers.iter().map(gap).collect();
    let away = |index: &usize| feelers[*index].probe.a.distance(centre);
    let mut next = (0..feelers.len())
        .max_by(|a, b| gaps[*a].total_cmp(&gaps[*b]).then(away(a).total_cmp(&away(b))));
    let mut chosen: Vec<Feeler> = Vec::new();
    // Les bouts de plusieurs arêtes tombent au même coin.
    let is_apart = |gaps: &[f32], index: usize| gaps[index] > feelers[index].probe.radius * 0.5;
    while let Some(index) =
        next.filter(|index| chosen.len() < MOST_SPOTS && is_apart(&gaps, *index))
    {
        let spot = feelers[index].probe.a;
        chosen.push(feelers[index]);
        for (gap, feeler) in gaps.iter_mut().zip(feelers) {
            *gap = gap.min(feeler.probe.a.distance(spot));
        }
        next = (0..feelers.len()).max_by(|a, b| gaps[*a].total_cmp(&gaps[*b]));
    }
    chosen
}

/// Rencontres d'une sonde placée par rapport à `base`, par le champ de distance s'il existe.
fn touch(
    solid: &Collider,
    build: Option<&Build>,
    base: DVec3,
    probe: &Probe,
    margin: f32,
    visit: &mut dyn FnMut(Contact),
) {
    let Some(field) = build.and_then(|build| build.field.as_ref()) else {
        return solid.touch(base, probe, margin, visit);
    };
    let place = &solid.place;
    let (turn, shrink) = (place.rotation.conjugate(), place.scale.recip());
    let origin = place.inverse_apply(base).as_vec3();
    let into = |spot: Vec3| origin + turn * spot * shrink;
    let local = Probe { a: into(probe.a), b: into(probe.b), radius: probe.radius * shrink };
    if let Some(contact) = field.touch(&local, margin * shrink) {
        visit(Contact {
            point: place.rotation * (contact.point - origin) * place.scale,
            normal: place.rotation * contact.normal,
            depth: contact.depth * place.scale,
            is_face: contact.is_face,
        });
    }
}

fn place_hull<'a>(solid: &Collider, build: Option<&'a Build>, base: DVec3) -> Option<Placed<'a>> {
    let place = &solid.place;
    let axes = Mat3::from_quat(place.rotation);
    let origin = (place.position - base).as_vec3();
    let cuboid = |centre: Vec3, half: Vec3| {
        Placed::cuboid(origin + axes * centre * place.scale, axes, half * place.scale)
    };
    match (&*solid.shape, build) {
        (Shape::Cuboid { half }, _) => Some(cuboid(Vec3::ZERO, *half)),
        (_, Some(build)) => match build.envelope.as_ref()? {
            Envelope::Cuboid { centre, half } => Some(cuboid(*centre, *half)),
            Envelope::Hull(hull) => Some(Placed::new(hull, origin, axes, place.scale, build.girth)),
        },
        _ => None,
    }
}

/// Cherche tous les contacts entre un corps et un autre solide, en palpant chacun avec les coins,
/// les arêtes et les points de l'autre.
pub(crate) fn meet(
    (a, build): (&Collider, &Build),
    centre: DVec3,
    (b, other): (&Collider, Option<&Build>),
    margin: f32,
    last: Option<Vec3>,
    found: &mut Vec<Meeting>,
) {
    if let (Some(a), Some(b)) = (place_hull(a, Some(build), centre), place_hull(b, other, centre)) {
        return meet_hulls(&a, &b, margin, last, found);
    }
    let turn = Mat3::from_quat(a.place.rotation) * a.place.scale;
    let is_ground = matches!(*b.shape, Shape::Ground(_));
    let mut close: Vec<Meeting> = Vec::new();
    for feeler in &build.feelers {
        let probe = &feeler.probe;
        // Un sol ne regarde que les deux bouts d'un segment, déjà couverts par les coins.
        if is_ground && probe.a != probe.b {
            continue;
        }
        let place = |spot: Vec3| turn * (spot - build.centre);
        let radius = probe.radius * a.place.scale;
        let probe = Probe { a: place(probe.a), b: place(probe.b), radius };
        close.clear();
        touch(b, other, centre, &probe, margin, &mut |contact| {
            // Un endroit lisse contre une arête : c'est l'arête qui donnera la bonne direction.
            if contact.is_face || feeler.is_tip {
                close.push(Meeting::new(&contact, feeler.mark, radius));
            }
        });
        flatten(&mut close, radius);
        found.append(&mut close);
    }
    // Une boule ou une capsule est décrite exactement par ce qui la palpe.
    if build.rank < 2 {
        return;
    }
    let Some(area) = a.shape.bounds().map(|bounds| bring(&b.place, &a.place, &bounds, margin))
    else {
        return;
    };
    let mut nearby: Vec<Feeler> = Vec::new();
    match other {
        Some(other) => {
            let is_near = |feeler: &&Feeler| area.overlaps(&feeler.probe.bounds(0.0));
            nearby.extend(other.feelers.iter().filter(is_near));
        }
        None => b.shape.feelers(&area, &mut |feeler| nearby.push(feeler)),
    }
    let stride = nearby.len().div_ceil(MOST_NEARBY).max(1);
    let turn = Mat3::from_quat(b.place.rotation) * b.place.scale;
    let origin = (b.place.position - centre).as_vec3();
    for feeler in nearby.iter().step_by(stride) {
        let radius = feeler.probe.radius * b.place.scale;
        let (from, to) = (origin + turn * feeler.probe.a, origin + turn * feeler.probe.b);
        let probe = Probe { a: from, b: to, radius };
        close.clear();
        touch(a, Some(build), centre, &probe, margin, &mut |contact| {
            if contact.is_face {
                let contact = Contact { normal: -contact.normal, ..contact };
                close.push(Meeting::new(&contact, feeler.mark | REVERSED, radius));
            }
        });
        flatten(&mut close, radius);
        found.append(&mut close);
    }
}

/// Retire les contacts d'une même sonde qui font partie de la surface d'un contact plus profond.
fn flatten(close: &mut Vec<Meeting>, radius: f32) {
    if close.len() < 2 {
        return;
    }
    close.sort_by(|a, b| b.depth.total_cmp(&a.depth));
    let mut kept: Vec<Meeting> = Vec::new();
    for meeting in close.drain(..) {
        let stands_out =
            |known: &Meeting| (meeting.point - known.point).dot(known.normal) > radius * 0.1;
        if kept.iter().all(stands_out) {
            kept.push(meeting);
        }
    }
    *close = kept;
}

/// Garde les contacts qui comptent : pour chaque direction, le plus profond et ceux qui forment
/// autour de lui l'appui le plus large. Un contact déjà connu est préféré, pour ne pas changer
/// d'appui à chaque pas.
pub(crate) fn thin(found: &mut Vec<Meeting>, slop: f32) {
    let faces: Vec<Meeting> =
        found.iter().filter(|meeting| meeting.is_face && meeting.depth > -slop).copied().collect();
    found
        .retain(|meeting| meeting.is_face || !faces.iter().any(|face| meeting.is_settled_by(face)));
    let mut kept: Vec<Meeting> = Vec::new();
    while !found.is_empty() && kept.len() < MOST_MEETINGS {
        let bonus = |meeting: &Meeting| if meeting.is_known { 1.0 } else { 0.0 };
        let best = |score: &dyn Fn(&Meeting) -> f32, from: &[Meeting]| {
            from.iter().copied().max_by(|a, b| score(a).total_cmp(&score(b)))
        };
        let Some(first) = best(&|meeting| meeting.depth + bonus(meeting) * slop, found) else {
            break;
        };
        let is_near = |meeting: &mut Meeting| meeting.normal.dot(first.normal) > 0.95;
        let group: Vec<Meeting> = found.extract_if(.., is_near).collect();
        let favour = |meeting: &Meeting| 1.0 + bonus(meeting) * 0.1;
        let away = |meeting: &Meeting| meeting.point.distance(first.point) * favour(meeting);
        let start = kept.len();
        kept.push(first);
        if let Some(second) = best(&away, &group).filter(|second| away(second) > slop) {
            kept.push(second);
            let side = first.normal.cross(second.point - first.point).normalize_or_zero();
            for way in [side, -side] {
                let aside =
                    |meeting: &Meeting| (meeting.point - first.point).dot(way) * favour(meeting);
                kept.extend(best(&aside, &group).filter(|third| aside(third) > slop));
            }
        }
        // Une même direction pour tout le groupe : de petits écarts feraient trembler un tas.
        let share = |meeting: &Meeting| meeting.normal * (meeting.depth + slop * 4.0).max(0.0);
        let mean = group.iter().map(share).sum::<Vec3>().try_normalize().unwrap_or(first.normal);
        kept[start..].iter_mut().for_each(|meeting| meeting.normal = mean);
    }
    *found = kept;
}

/// Boîte d'une forme placée en `other`, élargie, dans le repère de `place`.
fn bring(place: &Transform, other: &Transform, bounds: &Aabb, margin: f32) -> Aabb {
    let turn = Mat3::from_quat(place.rotation.conjugate() * other.rotation);
    let half = bounds.half() * other.scale / place.scale;
    let reach =
        turn.x_axis.abs() * half.x + turn.y_axis.abs() * half.y + turn.z_axis.abs() * half.z;
    let centre = place.inverse_apply(other.apply(bounds.centre().as_dvec3()));
    Aabb::around(centre.as_vec3(), reach + margin / place.scale)
}

/// Coins d'une boîte, points répartis le long de ses arêtes si elle est longue, puis arêtes.
pub(crate) fn feel_box(half: Vec3, area: &Aabb, visit: &mut dyn FnMut(Feeler)) {
    let radius = Shape::rounding(half);
    let inner = half - radius;
    let thin = half.min_element().max(1.0e-6);
    let mut mark = 0;
    let mut put = |a: Vec3, b: Vec3| {
        let probe = Probe { a, b, radius };
        if area.overlaps(&probe.bounds(0.0)) {
            visit(Feeler { probe, mark, is_tip: true });
        }
        mark += 1;
    };
    for index in 0..8 {
        put(corner(index) * inner, corner(index) * inner);
    }
    for axis in 0..3 {
        let cuts = (half[axis] / (thin * 2.5)).ceil().clamp(1.0, 6.0) as u32;
        for index in (0..8).filter(|index| index >> axis & 1 == 0) {
            let (from, to) = (corner(index) * inner, corner(index | 1 << axis) * inner);
            for cut in 1..cuts {
                let spot = from.lerp(to, cut as f32 / cuts as f32);
                put(spot, spot);
            }
            put(from, to);
        }
    }
}

fn corner(index: u32) -> Vec3 {
    let sign = |axis: u32| if index >> axis & 1 == 1 { 1.0 } else { -1.0 };
    Vec3::new(sign(0), sign(1), sign(2))
}

/// Centre de gravité et inertie de cases pleines de même taille.
pub(crate) fn weigh_cells(cells: impl Iterator<Item = Vec3>, cell: f32) -> Option<(Vec3, Mat3)> {
    weigh(cells.map(|centre| (centre, 1.0)), Vec3::splat(cell))
}

#[cfg(test)]
mod tests {
    use dot_core::Primitive;
    use dot_format::Model;
    use glam::Vec3;

    use super::Build;
    use crate::shape::Shape;
    use crate::shell::Shell;

    #[test]
    fn les_aretes_d_une_boite_en_points_sont_reunies() {
        let size = Vec3::new(1.2, 0.3, 0.5);
        let dots = Primitive::Cuboid { size }.sample(0.02, [255; 4], 2);
        let build = Build::of(&Shape::Shell(Shell::of(&Model::from_dots(dots), 0.1)));
        let edges: Vec<f32> = build
            .feelers
            .iter()
            .map(|feeler| feeler.probe.a.distance(feeler.probe.b))
            .filter(|length| *length > 0.0)
            .collect();
        assert_eq!(edges.len(), 12, "{edges:?}");
        for (length, expected) in
            edges.iter().zip([1.2; 4].into_iter().chain([0.5; 4]).chain([0.3; 4]))
        {
            assert!((length - expected).abs() < 0.08, "{edges:?}");
        }
        assert!(build.feelers.len() < 60);
    }
}
