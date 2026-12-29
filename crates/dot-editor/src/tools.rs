//! Effet des outils sur le document, sans rien savoir de l'écran.

use std::collections::{HashMap, HashSet};
use std::f32::consts::PI;

use dot_core::grid::PoissonSet;
use dot_core::rng::Rng;
use dot_core::{COVER, PointIndex, Primitive};
use dot_format::{Dot, Grid, Shape};
use glam::{Affine3A, IVec3, Quat, Vec2, Vec3};
use rayon::prelude::*;

use crate::document::{Document, Fate, State, cell_of};

/// Essais par point espéré, pour couvrir un disque sans laisser de trou.
const TRIES: f32 = 8.0;
/// Points que ce qui est ajouté d'un seul coup ne dépasse pas.
pub const MOST_DOTS: f32 = 4.0e6;

/// Ce qui est donné aux points posés.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ink {
    pub color: [u8; 3],
    pub size: f32,
    pub shape: u8,
    pub material: u8,
    pub group: u16,
}

impl Ink {
    fn dot(&self, place: Vec3, normal: Vec3) -> Dot {
        let [red, green, blue] = self.color;
        let mut dot = Dot::new(place.into(), self.size, [red, green, blue, 255]);
        (dot.shape, dot.material, dot.group) = (self.shape, self.material, self.group);
        dot.with_normal(normal.into())
    }

    /// Écart entre deux points voisins qui se recouvrent assez pour fermer une surface.
    pub fn spacing(&self) -> f32 {
        self.size / COVER
    }
}

/// Coup de pinceau : une boule autour d'un endroit de la surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Touch {
    pub place: Vec3,
    pub normal: Vec3,
    pub radius: f32,
    /// Part du rayon où l'effet est entier.
    pub hardness: f32,
}

impl Touch {
    /// Symétrique par rapport aux plans demandés, du coup d'origine à tous ses reflets.
    pub fn mirrored(self, axes: [bool; 3]) -> Vec<Self> {
        let mut touches = vec![self];
        for axis in (0..3).filter(|axis| axes[*axis]) {
            for index in 0..touches.len() {
                let mut twin = touches[index];
                twin.place[axis] *= -1.0;
                twin.normal[axis] *= -1.0;
                touches.push(twin);
            }
        }
        touches
    }

    fn within(&self, pose: &Affine3A) -> Self {
        let inverse = pose.inverse();
        Self {
            place: inverse.transform_point3(self.place),
            normal: inverse.transform_vector3(self.normal).normalize_or(Vec3::Y),
            radius: self.radius / pose.matrix3.x_axis.length(),
            hardness: self.hardness,
        }
    }

    /// Force de l'effet en un endroit, de zéro au bord à un au centre.
    fn share(&self, place: Vec3) -> f32 {
        let away = place.distance(self.place) / self.radius.max(1.0e-9);
        let fade = ((1.0 - away) / (1.0 - self.hardness).max(1.0e-3)).clamp(0.0, 1.0);
        fade * fade * (3.0 - 2.0 * fade)
    }

    fn reaches(&self, dot: &Dot) -> bool {
        self.place.distance_squared(dot.position.into()) <= self.radius * self.radius
    }
}

/// Visite les points atteints dans chaque groupe visible, chacun dans son repère.
fn sweep(
    document: &mut Document,
    poses: &[Affine3A],
    touch: &Touch,
    mut change: impl FnMut(&Touch, &mut Dot, &mut bool) -> Fate,
) -> usize {
    let mut changed = 0;
    for (group, pose) in (0u16..).zip(poses) {
        if !document.state().is_shown(group) {
            continue;
        }
        let local = touch.within(pose);
        changed += document.edit(
            |key, chunk| key.0 == group && chunk.meets(local.place, local.radius),
            |dot, chosen| match local.reaches(dot) {
                true => change(&local, dot, chosen),
                false => Fate::Keep,
            },
        );
    }
    changed
}

fn near(state: &State, group: u16, centre: Vec3, radius: f32) -> Vec<Dot> {
    let chunks = state.chunks.iter().filter(|(key, _)| key.0 == group);
    let met = chunks.filter(|(_, chunk)| chunk.meets(centre, radius));
    let dots = met.flat_map(|(_, chunk)| &chunk.dots);
    dots.filter(|dot| Vec3::from(dot.position).distance_squared(centre) <= radius * radius)
        .copied()
        .collect()
}

/// Couvre un disque de points, sans doubler ceux qui y sont déjà. `rise` les pose au-dessus de la
/// surface touchée.
pub fn lay(
    document: &mut Document,
    pose: &Affine3A,
    touch: &Touch,
    ink: &Ink,
    rise: f32,
    seed: u64,
) -> usize {
    let local = touch.within(pose);
    let spacing = ink.spacing().max(1.0e-5);
    let known = near(document.before(), ink.group, local.place, local.radius * 1.5 + spacing);
    let places: Vec<Vec3> = known.iter().map(|dot| dot.position.into()).collect();
    let index = (!places.is_empty()).then(|| PointIndex::new(&places));

    let expected = PI * (local.radius / spacing).powi(2);
    let mut taken = PoissonSet::new(spacing, expected.min(MOST_DOTS) as usize);
    for dot in near(document.state(), ink.group, local.place, local.radius + spacing) {
        taken.insert(dot.position.into(), dot.normal().map_or(local.normal, Vec3::from));
    }
    let (across, along) = local.normal.any_orthonormal_pair();
    let mut rng = Rng::new(seed);
    let mut dots = Vec::new();
    let tries = (expected * TRIES).clamp(8.0, MOST_DOTS) as u32;
    for attempt in 0..tries {
        let (turn, reach) = (rng.unit() * 2.0 * PI, rng.unit().sqrt() * local.radius);
        // Le premier essai vise le centre : un petit pinceau pose toujours son point.
        let reach = if attempt == 0 { 0.0 } else { reach };
        let mut place = local.place + (across * turn.cos() + along * turn.sin()) * reach;
        let mut normal = local.normal;
        // La surface déjà là n'est pas plate : on suit celle du plus proche voisin.
        let nearest =
            index.as_ref().and_then(|i| i.nearest(place, 1, local.radius).first().copied());
        if let Some((nearest, _)) = nearest {
            let dot = &known[nearest as usize];
            if let Some(face) = dot.normal().map(Vec3::from) {
                place -= face * (place - Vec3::from(dot.position)).dot(face);
                normal = face;
            }
        }
        place += normal * rise;
        if taken.is_free(place, normal, spacing) {
            taken.insert(place, normal);
            dots.push((ink.dot(place, normal), false));
        }
    }
    let count = dots.len();
    document.insert(dots);
    count
}

pub fn erase(document: &mut Document, poses: &[Affine3A], touch: &Touch) -> usize {
    sweep(document, poses, touch, |_, _, _| Fate::Remove)
}

/// Mélange une couleur à celle des points, en lumière pour éviter les teintes ternes.
pub fn paint(
    document: &mut Document,
    poses: &[Affine3A],
    touch: &Touch,
    color: [u8; 3],
    strength: f32,
) -> usize {
    sweep(document, poses, touch, |touch, dot, _| {
        let share = touch.share(dot.position.into()) * strength;
        for (old, new) in dot.color.iter_mut().zip(color) {
            let [from, to] = [*old, new].map(|value| (f32::from(value) / 255.0).powi(2));
            *old = ((from + (to - from) * share).sqrt() * 255.0).round() as u8;
        }
        Fate::Keep
    })
}

/// Aspects que le pinceau de matière remplace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dressing {
    pub material: bool,
    pub shape: bool,
    pub size: bool,
}

pub fn dress(
    document: &mut Document,
    poses: &[Affine3A],
    touch: &Touch,
    ink: &Ink,
    what: Dressing,
) -> usize {
    sweep(document, poses, touch, |_, dot, _| {
        if what.material {
            dot.material = ink.material;
        }
        if what.shape {
            dot.shape = ink.shape;
        }
        if what.size {
            dot.size = ink.size;
        }
        Fate::Keep
    })
}

pub fn choose(document: &mut Document, poses: &[Affine3A], touch: &Touch, value: bool) -> usize {
    sweep(document, poses, touch, |_, _, chosen| {
        *chosen = value;
        Fate::Keep
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relief {
    Raise,
    Dig,
    Smooth,
    Flatten,
}

/// Déforme la surface, réoriente ses points et comble les écarts qui s'ouvrent.
pub fn sculpt(
    document: &mut Document,
    poses: &[Affine3A],
    touch: &Touch,
    kind: Relief,
    strength: f32,
) -> usize {
    let state = document.state();
    let shown: Vec<(u16, Touch)> = (0u16..)
        .zip(poses)
        .filter(|(group, _)| state.is_shown(*group))
        .map(|(group, pose)| (group, touch.within(pose)))
        .collect();
    let reliefs: Vec<(u16, Touch, Moved)> = shown
        .into_par_iter()
        .filter_map(|(group, touch)| {
            reshape(state, group, &touch, kind, strength).map(|moved| (group, touch, moved))
        })
        .collect();

    let mut changed = 0;
    for (group, touch, moved) in reliefs {
        changed += document.edit(
            |key, chunk| key.0 == group && chunk.meets(touch.place, touch.radius),
            |dot, _| {
                if let Some(new) = moved.dots.get(&bits_of(dot)) {
                    (dot.position, dot.normal) = (new.position, new.normal);
                }
                Fate::Keep
            },
        );
        document.insert(moved.fillers.into_iter().map(|dot| (dot, false)));
    }
    changed
}

/// Ce que devient une surface sculptée : ses points, par leur ancienne place, et ceux à ajouter.
struct Moved {
    dots: HashMap<[u32; 3], Dot>,
    fillers: Vec<Dot>,
}

fn reshape(state: &State, group: u16, touch: &Touch, kind: Relief, strength: f32) -> Option<Moved> {
    let around = near(state, group, touch.place, touch.radius * 1.4);
    let facing: Vec<Dot> = around
        .into_iter()
        .filter(|dot| dot.normal().is_none_or(|n| Vec3::from(n).dot(touch.normal) > -0.2))
        .collect();
    if facing.is_empty() {
        return None;
    }
    let places: Vec<Vec3> = facing.iter().map(|dot| dot.position.into()).collect();
    let moved = displace(&facing, &places, touch, kind, strength);
    let index = PointIndex::new(&moved);
    let renewed: Vec<Dot> = facing
        .par_iter()
        .zip(&moved)
        .zip(&places)
        .map(|((old, place), before)| {
            let new = Dot { position: (*place).into(), ..*old };
            let normal = old.normal().filter(|_| touch.share(*before) > 0.0);
            let Some(normal) = normal.map(Vec3::from) else { return new };
            let near = index.nearest(*place, 28, old.size * 3.0);
            let found: Vec<Vec3> = near.iter().map(|(other, _)| moved[*other as usize]).collect();
            new.with_normal(plane_of(&found, normal).into())
        })
        .collect();
    let fillers = fill(&renewed, &moved, &places, &index, touch);

    let changed = facing.iter().zip(renewed).zip(&places);
    let dots = changed
        .filter(|(_, before)| touch.share(**before) > 0.0)
        .map(|((old, new), _)| (bits_of(old), new))
        .collect();
    Some(Moved { dots, fillers })
}

fn bits_of(dot: &Dot) -> [u32; 3] {
    dot.position.map(f32::to_bits)
}

/// Endroit où le coup envoie chaque point.
fn displace(
    dots: &[Dot],
    places: &[Vec3],
    touch: &Touch,
    kind: Relief,
    strength: f32,
) -> Vec<Vec3> {
    let inside = || places.iter().filter(|place| touch.share(**place) > 0.0);
    let mean = inside().copied().sum::<Vec3>() / inside().count().max(1) as f32;
    let index = (kind == Relief::Smooth).then(|| PointIndex::new(places));
    let step = touch.normal * touch.radius * 0.12 * strength;
    let shift = |place: Vec3, dot: &Dot| {
        let share = touch.share(place);
        match (kind, &index) {
            _ if share <= 0.0 => Vec3::ZERO,
            (Relief::Dig, _) => -step * share,
            (Relief::Flatten, _) => {
                touch.normal * (mean - place).dot(touch.normal) * share * strength * 0.5
            }
            (Relief::Smooth, Some(index)) => {
                let normal = dot.normal().map_or(touch.normal, Vec3::from);
                let near = index.nearest(place, 16, dot.size * 2.0);
                let total: Vec3 = near.iter().map(|(other, _)| places[*other as usize]).sum();
                let middle = total / near.len().max(1) as f32;
                normal * (middle - place).dot(normal) * share * strength
            }
            _ => step * share,
        }
    };
    places.par_iter().zip(dots).map(|(place, dot)| *place + shift(*place, dot)).collect()
}

/// Ajoute un point au milieu de deux voisins que le coup a trop écartés.
fn fill(
    dots: &[Dot],
    places: &[Vec3],
    before: &[Vec3],
    index: &PointIndex,
    touch: &Touch,
) -> Vec<Dot> {
    let normal_of = |dot: &Dot| dot.normal().map_or(Vec3::Y, Vec3::from);
    let mut gaps: Vec<Dot> = dots
        .par_iter()
        .zip(places)
        .zip(before)
        .filter(|(_, before)| touch.share(**before) > 0.0)
        .flat_map_iter(|((dot, place), _)| {
            let spacing = dot.size / COVER;
            let near = index.nearest(*place, 9, spacing * 4.0).into_iter();
            let far = near.filter(move |(_, square)| square.sqrt() >= spacing * 1.7);
            far.filter_map(move |(other, _)| {
                let (a, b) = (normal_of(dot), normal_of(&dots[other as usize]));
                let middle = (*place + places[other as usize]) * 0.5;
                let normal = (a + b).normalize_or(a);
                let is_near =
                    |(other, _): &(u32, f32)| normal_of(&dots[*other as usize]).dot(normal) > 0.3;
                let is_open = || !index.nearest(middle, 6, spacing * 0.8).iter().any(is_near);
                let new = Dot { position: middle.into(), ..*dot }.with_normal(normal.into());
                (a.dot(b) >= 0.3 && is_open()).then_some(new)
            })
        })
        .collect();
    let Some(largest) = gaps.iter().map(|dot| dot.size).max_by(f32::total_cmp) else {
        return Vec::new();
    };
    let mut taken = PoissonSet::new(largest / COVER, gaps.len());
    gaps.retain(|dot| {
        let (middle, normal) = (dot.position.into(), normal_of(dot));
        let is_free = taken.is_free(middle, normal, dot.size / COVER * 0.8);
        if is_free {
            taken.insert(middle, normal);
        }
        is_free
    });
    gaps
}

/// Normale du plan qui passe au mieux par des points, du même côté que `facing`.
fn plane_of(points: &[Vec3], facing: Vec3) -> Vec3 {
    if points.len() < 4 {
        return facing;
    }
    let mean = points.iter().copied().sum::<Vec3>() / points.len() as f32;
    let (across, along) = facing.any_orthonormal_pair();
    // Hauteur en fonction des deux autres axes, aux moindres carrés.
    let (mut xx, mut xy, mut yy, mut xz, mut yz) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for point in points {
        let gap = *point - mean;
        let (x, y, z) = (gap.dot(across), gap.dot(along), gap.dot(facing));
        (xx, xy, yy) = (xx + x * x, xy + x * y, yy + y * y);
        (xz, yz) = (xz + x * z, yz + y * z);
    }
    let scale = xx * yy - xy * xy;
    if scale <= 1.0e-9 * (xx + yy).powi(2) {
        return facing;
    }
    let slope = Vec2::new(xz * yy - yz * xy, yz * xx - xz * xy) / scale;
    (facing - across * slope.x - along * slope.y).normalize_or(facing)
}

/// Pose un volume de base, tourné vers `normal`. `sunk` est la part de sa hauteur enfouie.
pub fn build(primitive: Primitive, place: Vec3, normal: Vec3, ink: &Ink, sunk: f32) -> Vec<Dot> {
    let turn = Quat::from_rotation_arc(Vec3::Y, normal.normalize_or(Vec3::Y));
    let rise = height_of(&primitive) * (0.5 - sunk);
    let [red, green, blue] = ink.color;
    let spacing = ink.spacing().max((area_of(&primitive) / MOST_DOTS).sqrt());
    let dots = primitive.sample(spacing, [red, green, blue, 255], 1);
    dots.into_iter()
        .map(|dot| {
            let local = Vec3::from(dot.position) + Vec3::Y * rise;
            let normal = dot.normal().map_or(Vec3::Y, Vec3::from);
            let mut new = Dot { position: (place + turn * local).into(), ..dot };
            (new.shape, new.material, new.group) = (ink.shape, ink.material, ink.group);
            new.with_normal((turn * normal).into())
        })
        .collect()
}

fn height_of(primitive: &Primitive) -> f32 {
    match *primitive {
        Primitive::Plane { .. } => 0.0,
        Primitive::Cuboid { size } => size.y,
        Primitive::Sphere { radius } => radius * 2.0,
        Primitive::Cylinder { height, .. } | Primitive::Cone { height, .. } => height,
        Primitive::Capsule { radius, height } => height + radius * 2.0,
        Primitive::Torus { tube, .. } => tube * 2.0,
    }
}

/// Aire approchée, pour limiter le nombre de points.
pub fn area_of(primitive: &Primitive) -> f32 {
    match *primitive {
        Primitive::Plane { size } => size.x * size.y,
        Primitive::Cuboid { size } => 2.0 * (size.x * size.y + size.y * size.z + size.z * size.x),
        Primitive::Sphere { radius } => 4.0 * PI * radius * radius,
        Primitive::Cylinder { radius, height } => 2.0 * PI * radius * (radius + height),
        Primitive::Cone { radius, height } => PI * radius * (radius + radius.hypot(height)),
        Primitive::Capsule { radius, height } => 2.0 * PI * radius * (2.0 * radius + height),
        Primitive::Torus { radius, tube } => 4.0 * PI * PI * radius * tube,
    }
}

/// Grille des cubes, créée au premier usage.
pub fn grid(document: &mut Document, cell: f32) -> Grid {
    if document.frame().grid.is_none() {
        document.edit_frame(|frame| frame.grid = Some(Grid { origin: [0.0; 3], cell }));
    }
    document.frame().grid.unwrap_or(Grid { origin: [0.0; 3], cell })
}

/// Pose ou recolore les cubes désignés.
pub fn put_cubes(document: &mut Document, grid: &Grid, cells: &[IVec3], ink: &Ink) -> usize {
    let origin = Vec3::from(grid.origin);
    let ink = Ink { size: grid.cell, shape: Shape::Cube.id(), ..*ink };
    take_cubes(document, grid, cells, ink.group);
    let dots = cells.iter().map(|cell| {
        let centre = origin + (cell.as_vec3() + 0.5) * grid.cell;
        (ink.dot(centre, Vec3::ZERO), false)
    });
    document.insert(dots);
    orient_cubes(document, grid, cells, ink.group);
    cells.len()
}

pub fn remove_cubes(document: &mut Document, grid: &Grid, cells: &[IVec3], group: u16) -> usize {
    let taken = take_cubes(document, grid, cells, group);
    orient_cubes(document, grid, cells, group);
    taken
}

fn take_cubes(document: &mut Document, grid: &Grid, cells: &[IVec3], group: u16) -> usize {
    let wanted: HashSet<IVec3> = cells.iter().copied().collect();
    let (low, high) = span(grid, cells);
    let origin = Vec3::from(grid.origin);
    document.edit(
        |key, chunk| key.0 == group && chunk.low.cmple(high).all() && chunk.high.cmpge(low).all(),
        |dot, _| {
            let is_taken = dot.shape == Shape::Cube.id()
                && wanted.contains(&cell_of(dot.position.into(), origin, grid.cell));
            if is_taken { Fate::Remove } else { Fate::Keep }
        },
    )
}

fn span(grid: &Grid, cells: &[IVec3]) -> (Vec3, Vec3) {
    let (mut low, mut high) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    for cell in cells {
        let corner = Vec3::from(grid.origin) + cell.as_vec3() * grid.cell;
        (low, high) = (low.min(corner), high.max(corner + grid.cell));
    }
    (low, high)
}

/// La normale d'un cube désigne le côté dégagé : elle dépend de ses voisins.
fn orient_cubes(document: &mut Document, grid: &Grid, cells: &[IVec3], group: u16) {
    let (low, high) = span(grid, cells);
    let reach = Vec3::splat(grid.cell * 2.0);
    let (low, high) = (low - reach, high + reach);
    let mut filled = dot_core::voxel::Occupancy::new(*grid);
    let is_near = |dot: &Dot| {
        let place = Vec3::from(dot.position);
        dot.shape == Shape::Cube.id() && place.cmpge(low).all() && place.cmple(high).all()
    };
    for (key, chunk) in &document.state().chunks {
        if key.0 == group {
            for dot in chunk.dots.iter().filter(|dot| is_near(dot)) {
                filled.insert(filled.cell_of(dot.position.into()));
            }
        }
    }
    let inner = (low + grid.cell, high - grid.cell);
    document.edit(
        |key, chunk| key.0 == group && chunk.low.cmple(high).all() && chunk.high.cmpge(low).all(),
        |dot, _| {
            let place = Vec3::from(dot.position);
            if is_near(dot) && place.cmpge(inner.0).all() && place.cmple(inner.1).all() {
                let open = filled.exposure(filled.cell_of(place)).unwrap_or(Vec3::ZERO);
                *dot = dot.with_normal(open.into());
            }
            Fate::Keep
        },
    );
}

/// Centre de la sélection dans le monde.
pub fn chosen_centre(state: &State, poses: &[Affine3A]) -> Option<Vec3> {
    let (mut low, mut high) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    for (key, chunk) in &state.chunks {
        let pose = &poses[usize::from(key.0)];
        for (dot, _) in chunk.iter().filter(|(_, chosen)| *chosen) {
            let place = pose.transform_point3(dot.position.into());
            (low, high) = (low.min(place), high.max(place));
        }
    }
    (low.x <= high.x).then(|| (low + high) * 0.5)
}

/// Déplacement, rotation et agrandissement dans le monde, autour d'un centre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shift {
    pub centre: Vec3,
    pub offset: Vec3,
    pub turn: Quat,
    pub scale: f32,
}

impl Shift {
    pub fn by(offset: Vec3) -> Self {
        Self { centre: Vec3::ZERO, offset, turn: Quat::IDENTITY, scale: 1.0 }
    }

    pub fn turned(centre: Vec3, turn: Quat) -> Self {
        Self { centre, offset: Vec3::ZERO, turn, scale: 1.0 }
    }

    pub fn scaled(centre: Vec3, scale: f32) -> Self {
        Self { centre, offset: Vec3::ZERO, turn: Quat::IDENTITY, scale }
    }
}

pub fn shift_chosen(document: &mut Document, poses: &[Affine3A], shift: &Shift) -> usize {
    let poses: Vec<(Affine3A, Affine3A)> = poses.iter().map(|p| (*p, p.inverse())).collect();
    document.edit(
        |_, chunk| chunk.chosen.contains(&true),
        |dot, chosen| {
            if *chosen {
                let (pose, inverse) = &poses[usize::from(dot.group)];
                let place = pose.transform_point3(dot.position.into());
                let place =
                    shift.centre + shift.turn * (place - shift.centre) * shift.scale + shift.offset;
                dot.position = inverse.transform_point3(place).into();
                dot.size *= shift.scale;
                if let Some(normal) = dot.normal() {
                    let normal = shift.turn * pose.transform_vector3(normal.into());
                    *dot = dot.with_normal(inverse.transform_vector3(normal).into());
                }
            }
            Fate::Keep
        },
    )
}

pub fn choose_all(document: &mut Document, value: bool) -> usize {
    let shown: Vec<bool> =
        (0..document.frame().groups.len() as u16).map(|g| document.state().is_shown(g)).collect();
    document.edit(
        |key, _| shown[usize::from(key.0)] || !value,
        |_, chosen| {
            *chosen = value;
            Fate::Keep
        },
    )
}

pub fn invert_chosen(document: &mut Document) -> usize {
    document.edit_all(|_, chosen| {
        *chosen = !*chosen;
        Fate::Keep
    })
}

pub fn remove_chosen(document: &mut Document) -> usize {
    document.edit(
        |_, chunk| chunk.chosen.contains(&true),
        |_, chosen| if *chosen { Fate::Remove } else { Fate::Keep },
    )
}

pub fn chosen_dots(state: &State) -> Vec<Dot> {
    state.dots().filter(|(_, chosen)| *chosen).map(|(dot, _)| *dot).collect()
}

/// Double la sélection sur place. La copie devient la sélection.
pub fn duplicate_chosen(document: &mut Document) -> usize {
    let copies = chosen_dots(document.state());
    choose_all(document, false);
    let count = copies.len();
    document.insert(copies.into_iter().map(|dot| (dot, true)));
    count
}

/// Ajoute le reflet de la sélection, ou de tout le modèle sans sélection, de l'autre côté d'un plan.
pub fn mirror_copy(document: &mut Document, poses: &[Affine3A], axis: usize) -> usize {
    let has_chosen = document.state().chosen() > 0;
    let sources: Vec<(Dot, bool)> = document
        .state()
        .dots()
        .filter(|(dot, chosen)| {
            let world = poses[usize::from(dot.group)].transform_point3(dot.position.into());
            // Un point posé sur le plan est son propre reflet.
            (*chosen || !has_chosen) && world[axis].abs() > dot.size * 0.05
        })
        .map(|(dot, chosen)| (*dot, chosen))
        .collect();
    let copies: Vec<(Dot, bool)> = sources
        .into_iter()
        .map(|(dot, chosen)| {
            let pose = &poses[usize::from(dot.group)];
            let inverse = pose.inverse();
            let mut place = pose.transform_point3(dot.position.into());
            place[axis] *= -1.0;
            let mut twin = Dot { position: inverse.transform_point3(place).into(), ..dot };
            if let Some(normal) = dot.normal() {
                let mut normal = pose.transform_vector3(normal.into());
                normal[axis] *= -1.0;
                twin = twin.with_normal(inverse.transform_vector3(normal).into());
            }
            (twin, chosen)
        })
        .collect();
    let count = copies.len();
    document.insert(copies);
    count
}

/// Étend la sélection aux points qui la touchent, de proche en proche.
pub fn choose_linked(document: &mut Document) -> usize {
    let dots: Vec<(Dot, bool)> = document.state().dots().map(|(d, c)| (*d, c)).collect();
    let places: Vec<Vec3> = dots.iter().map(|(dot, _)| dot.position.into()).collect();
    if places.is_empty() {
        return 0;
    }
    let index = PointIndex::new(&places);
    let mut reached: Vec<bool> = dots.iter().map(|(_, chosen)| *chosen).collect();
    let mut front: Vec<usize> = (0..dots.len()).filter(|index| reached[*index]).collect();
    while let Some(from) = front.pop() {
        let (dot, _) = &dots[from];
        for (other, _) in index.nearest(places[from], 24, dot.size * 1.05) {
            let other = other as usize;
            if !reached[other] && dots[other].0.group == dot.group {
                reached[other] = true;
                front.push(other);
            }
        }
    }
    let mut rank = 0;
    document.edit_all(|_, chosen| {
        *chosen = reached[rank];
        rank += 1;
        Fate::Keep
    })
}

/// Modifie la couleur, la matière ou la taille de la sélection.
pub fn restyle_chosen(document: &mut Document, change: impl Fn(&mut Dot)) -> usize {
    document.edit(
        |_, chunk| chunk.chosen.contains(&true),
        |dot, chosen| {
            if *chosen {
                change(dot);
            }
            Fate::Keep
        },
    )
}

/// Passe la sélection dans un autre groupe sans qu'elle bouge à l'écran.
pub fn regroup_chosen(document: &mut Document, poses: &[Affine3A], group: u16) -> usize {
    let Some(target) = poses.get(usize::from(group)).map(Affine3A::inverse) else {
        return 0;
    };
    document.edit(
        |_, chunk| chunk.chosen.contains(&true),
        |dot, chosen| {
            if *chosen && dot.group != group {
                let change = target * poses[usize::from(dot.group)];
                dot.position = change.transform_point3(dot.position.into()).into();
                dot.size *= change.matrix3.x_axis.length();
                if let Some(normal) = dot.normal() {
                    *dot = dot.with_normal(change.transform_vector3(normal.into()).into());
                }
                dot.group = group;
            }
            Fate::Keep
        },
    )
}
