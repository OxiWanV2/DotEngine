use std::sync::Arc;

use dot_core::pack::FACES;
use dot_core::rng::Rng;
use dot_format::{Dot, FIRST_CUSTOM_SHAPE, Grid, MAX_DOT_SIZE, Material, Model};
use glam::{DVec3, IVec3, Quat, Vec3, Vec3Swizzles};

use crate::chunk::{AIR, CELLS, Chunk, SIDE, index_of, place_of};
use crate::kind::{Glow, Kind, Look};
use crate::volume::Volume;

/// Fond du monde, sous lequel personne ne regarde.
const WALL: u8 = u8::MAX;
const WIDE: i32 = SIDE + 2;
/// Morceaux au bout desquels les motifs des matières se répètent : la simple précision suffit
/// partout, et deux morceaux voisins se raccordent.
const LOOP: i32 = 64;
/// Hauteur d'une surface liquide dans sa case, et points posés le long d'un côté.
const SURFACE: f32 = 0.88;
const DROPS: i32 = 2;
/// Diamètre d'un point liquide, en écarts avec son voisin.
const COVER: f32 = 1.55;
/// Profondeur au-delà de laquelle un liquide ne s'assombrit plus.
const DEEPEST: i32 = 12;

/// Points visibles d'un morceau de monde.
#[derive(Clone, Debug)]
pub struct Patch {
    pub model: Model,
    /// Place de l'origine du modèle dans le monde.
    pub origin: DVec3,
    pub lamps: Vec<(DVec3, Glow)>,
    around: Around,
    base: IVec3,
}

/// Cases d'un morceau, entourées d'une couche de leurs voisines.
#[derive(Clone)]
struct Around {
    cells: Box<[u8]>,
    /// Sortes qui cachent ce qui les touche, et sortes sans face entre elles.
    opaque: [bool; 256],
    joined: [bool; 256],
}

impl std::fmt::Debug for Around {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} cases", self.cells.len())
    }
}

fn wide_index(inside: IVec3) -> usize {
    let place = inside + 1;
    (place.x + place.z * WIDE + place.y * WIDE * WIDE) as usize
}

impl Around {
    fn new(volume: &Volume, chunk: &Chunk) -> Self {
        let mut cells = vec![AIR; (WIDE * WIDE * WIDE) as usize].into_boxed_slice();
        for index in 0..CELLS {
            cells[wide_index(place_of(index))] = chunk.read(index);
        }
        for face in FACES {
            let key = chunk.key() + face;
            let next: Option<Arc<Chunk>> =
                volume.floors().contains(&key.y).then(|| volume.chunk(key));
            let outside = if key.y < volume.floors().start { WALL } else { AIR };
            let (across, along) = (face.yzx().abs(), face.zxy().abs());
            let start = face.max(IVec3::ZERO) * SIDE + face.min(IVec3::ZERO);
            for index in 0..SIDE * SIDE {
                let place = start + across * (index % SIDE) + along * (index / SIDE);
                cells[wide_index(place)] =
                    next.as_ref().map_or(outside, |next| next.read(index_of(place)));
            }
        }
        let table = |test: &dyn Fn(&Kind) -> bool| {
            let mut table = [false; 256];
            let kinds = volume.kinds().iter().zip(&mut table[1..]);
            kinds.for_each(|(kind, slot)| *slot = test(kind));
            table
        };
        let mut opaque = table(&|kind| kind.is_opaque && matches!(kind.look, Look::Cube { .. }));
        opaque[usize::from(WALL)] = true;
        Self { cells, opaque, joined: table(&|kind| kind.joins) }
    }

    fn get(&self, inside: IVec3) -> u8 {
        self.cells[wide_index(inside)]
    }

    /// Vrai si la face entre une case et sa voisine ne se voit pas.
    fn hides(&self, inside: IVec3, next: IVec3) -> bool {
        let (own, other) = (self.get(inside), self.get(next));
        self.opaque[usize::from(other)] || own == other && self.joined[usize::from(own)]
    }
}

impl Patch {
    /// Vrai si la face entre une case du modèle et sa voisine ne se voit pas. Les cases sont
    /// celles de la grille du modèle.
    pub fn hides(&self, cell: IVec3, next: IVec3) -> bool {
        let (inside, next) = (cell - self.base, next - self.base);
        let is_near = |place: IVec3| {
            place.cmpge(IVec3::NEG_ONE).all() && place.cmple(IVec3::splat(SIDE)).all()
        };
        is_near(inside) && is_near(next) && self.around.hides(inside, next)
    }
}

/// Matières et polices des sortes déjà rencontrées dans un morceau.
struct Wardrobe {
    /// Première matière et première police de chaque sorte.
    first: [Option<(u8, u8)>; 256],
    materials: Vec<Material>,
    shapes: Vec<dot_format::CustomShape>,
}

impl Wardrobe {
    fn dress(&mut self, id: u8, kind: &Kind) -> (u8, u8) {
        if let Some(known) = self.first[usize::from(id)] {
            return known;
        }
        let first = (self.materials.len() as u8, self.shapes.len() as u8);
        match &kind.look {
            Look::Cube { material, .. } | Look::Liquid { material, .. } => {
                self.materials.push(material.clone());
            }
            Look::Model { model, .. } => {
                self.materials.extend_from_slice(&model.materials);
                self.shapes.extend_from_slice(&model.shapes);
            }
        }
        self.first[usize::from(id)] = Some(first);
        first
    }
}

impl Volume {
    /// Points visibles d'un morceau, ou rien s'il n'en a aucun.
    pub fn patch(&self, key: IVec3) -> Option<Patch> {
        if !self.floors().contains(&key.y) {
            return None;
        }
        let chunk = self.chunk(key);
        if chunk.uniform() == Some(AIR) {
            return None;
        }
        let around = Around::new(self, &chunk);
        let base = key.rem_euclid(IVec3::splat(LOOP)) * SIDE;
        let mut wardrobe =
            Wardrobe { first: [None; 256], materials: Vec::new(), shapes: Vec::new() };
        let mut dots = Vec::new();
        let mut lamps = Vec::new();
        for index in 0..CELLS {
            let id = chunk.read(index);
            let Some(kind) = self.kind(id) else { continue };
            let inside = place_of(index);
            if let Some(glow) = kind.glow {
                lamps.push((self.centre_of(chunk.low() + inside), glow));
            }
            let place = (base + inside).as_vec3();
            match &kind.look {
                Look::Cube { color, .. } => {
                    let open = |face: &&IVec3| !around.hides(inside, inside + **face);
                    let mut faces = FACES.iter().filter(open).peekable();
                    if faces.peek().is_none() {
                        continue;
                    }
                    let outward: Vec3 = faces.map(|face| face.as_vec3()).sum();
                    let (material, _) = wardrobe.dress(id, kind);
                    let centre = (place + 0.5) * self.cell();
                    let dot = Dot::new(centre.into(), self.cell(), *color)
                        .with_shape(dot_format::Shape::Cube)
                        .with_material(material);
                    dots.push(match outward.try_normalize() {
                        Some(normal) => dot.with_normal(normal.into()),
                        None => dot,
                    });
                }
                Look::Liquid { shallow, deep, clarity, .. } => {
                    if around.hides(inside, inside + IVec3::Y) {
                        continue;
                    }
                    let depth = (1..DEEPEST)
                        .take_while(|depth| {
                            self.get(chunk.low() + inside - IVec3::Y * *depth) == id
                        })
                        .count() as f32;
                    let murk = |clarity: f32| 1.0 - (-(depth + SURFACE) / clarity.max(0.01)).exp();
                    // La couleur du large arrive bien après que l'on a cessé de voir le fond.
                    let tone = murk(clarity * 3.0);
                    let mix =
                        |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * tone) as u8;
                    let [red, green, blue] = [0, 1, 2].map(|part| mix(shallow[part], deep[part]));
                    let color = [red, green, blue, ((0.6 + 0.4 * murk(*clarity)) * 255.0) as u8];
                    let (material, _) = wardrobe.dress(id, kind);
                    let gap = 1.0 / DROPS as f32;
                    for drop in 0..DROPS * DROPS {
                        let spot = IVec3::new(drop % DROPS, 0, drop / DROPS).as_vec3() + 0.5;
                        let spot = place + Vec3::new(spot.x * gap, SURFACE, spot.z * gap);
                        let dot =
                            Dot::new((spot * self.cell()).into(), gap * COVER * self.cell(), color);
                        dots.push(dot.with_normal(Vec3::Y.into()).with_material(material));
                    }
                }
                Look::Model { model, is_scattered } => {
                    let first = wardrobe.dress(id, kind);
                    let foot = place + Vec3::new(0.5, 0.0, 0.5);
                    let cell = chunk.low() + inside;
                    dots.extend(self.lay(model, first, foot, is_scattered.then_some(cell)));
                }
            }
        }
        if dots.is_empty() {
            return None;
        }
        let Wardrobe { materials, shapes, .. } = wardrobe;
        let grid = Some(Grid { origin: [0.0; 3], cell: self.cell() });
        Some(Patch {
            model: Model { materials, shapes, grid, ..Model::from_dots(dots) },
            origin: (chunk.low() - base).as_dvec3() * f64::from(self.cell()),
            lamps,
            around,
            base,
        })
    }

    /// Points d'un petit modèle posé dans une case. `scattered` est la case dont dépend son
    /// léger désordre.
    fn lay<'a>(
        &'a self,
        model: &'a Model,
        (material, shape): (u8, u8),
        foot: Vec3,
        scattered: Option<IVec3>,
    ) -> impl Iterator<Item = Dot> + 'a {
        let (mut turn, mut scale, mut shift) = (Quat::IDENTITY, 1.0, Vec3::ZERO);
        if let Some(IVec3 { x, y, z }) = scattered {
            let seed = [x, y, z].iter().fold(0u64, |seed, part| {
                (seed ^ u64::from(*part as u32)).wrapping_mul(0x9e37_79b9_7f4a_7c15)
            });
            let mut rng = Rng::new(seed);
            turn = Quat::from_rotation_y(rng.range(0.0, std::f32::consts::TAU));
            scale = rng.range(0.8, 1.1);
            shift = Vec3::new(rng.range(-0.2, 0.2), 0.0, rng.range(-0.2, 0.2));
        }
        model.dots.iter().map(move |dot| {
            let place = foot + shift + turn * Vec3::from(dot.position) * scale;
            let mut laid = Dot {
                position: (place * self.cell()).into(),
                size: (dot.size * scale * self.cell()).min(MAX_DOT_SIZE),
                group: 0,
                material: dot.material + material,
                ..*dot
            };
            if let Some(custom) = dot.shape.checked_sub(FIRST_CUSTOM_SHAPE) {
                laid.shape = FIRST_CUSTOM_SHAPE + custom + shape;
            }
            match dot.normal() {
                Some(normal) => laid.with_normal((turn * Vec3::from(normal)).into()),
                None => laid,
            }
        })
    }
}
