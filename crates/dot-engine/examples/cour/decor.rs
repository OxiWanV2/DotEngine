//! Modèles de la cour, fabriqués sans un seul fichier.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use dot_engine::core::rng::{self, Rng};
use dot_engine::core::{COVER, Sampler, noise};
use dot_engine::prelude::*;
use dot_material::library;
use rayon::prelude::*;

const PLANKS: &str = "
let u = mix(p.x, p.z, step(0.5, abs(n.x)))
let v = mix(p.y, p.z, step(0.5, abs(n.y)))
let plank = floor(u * 9)
let gap = abs(fract(u * 9) - 0.5) * 2
let shift = patches(vec(plank, 0, 3) + 0.5)
let vein = noise(vec(u * 34, v * 2 + shift * 9, shift * 4), 4)
color = ramp(vein, #6d4726, #a87a45, #cfa468) * (0.7 + 0.5 * shift)
height = 0.004 * vein
roughness = 0.75
layer smoothstep(0.88, 0.96, gap) {
    color = #1f140c
    height = -0.008
    roughness = 1
}";

const BEAM: &str = "
let grain = noise(vec(p.x * 9, p.y * 9, p.z * 9), 3)
let vein = noise(vec(p.x * 40, p.y * 40, p.z * 40), 2)
color = ramp(0.6 * grain + 0.4 * vein, #4c2f18, #7d5430, #a5784a)
height = 0.003 * vein
roughness = 0.8";

/// Douves d'un tonneau : des cellules le long de la circonférence.
const STAVES: &str = "
let q = vec(n.x * 3.2, 0, n.z * 3.2)
let gap = edges(q)
let vein = noise(vec(n.x * 22, p.y * 3, n.z * 22), 4)
color = ramp(vein, #5b3719, #8e5f33, #b88652) * (0.75 + 0.45 * patches(q))
roughness = 0.6
layer smoothstep(0.05, 0.02, gap) {
    color = #22150b
    height = -0.006
}";

const IRON: &str = "
let wear = noise(p * 14, 3)
color = mix(#33363a, #6a6e73, wear)
metallic = 1
roughness = 0.45 + 0.3 * wear";

const SLATE: &str = "
let grain = noise(p * 6, 4)
let layers = noise(vec(p.x * 2, p.y * 40, p.z * 2), 2)
color = ramp(0.6 * grain + 0.4 * layers, #3d4550, #6b7683, #9aa5ae)
height = 0.0015 * layers
roughness = 0.55";

const GLOW: &str = "
color = mix(#ff8a2b, #ffd58a, noise(p * 30, 2))
emission = 14";

pub struct Prop {
    pub name: &'static str,
    pub model: ModelId,
    pub solid: Solid,
    pub mass: f32,
}

impl Prop {
    pub fn at(&self, x: f64, y: f64, z: f64) -> Object {
        Object::new(self.model, Transform::at(DVec3::new(x, y, z)))
            .named(self.name)
            .solid(self.solid.clone())
            .body(Body::with_mass(self.mass))
    }
}

/// Assemble plusieurs volumes en un modèle.
struct Assembly {
    model: Model,
    spacing: f32,
    seed: u64,
}

impl Assembly {
    fn new<const N: usize>(spacing: f32, materials: [Material; N]) -> Self {
        Self { model: Model { materials: materials.into(), ..Model::new() }, spacing, seed: 7 }
    }

    fn put(&mut self, part: Primitive, place: Transform, material: u8) -> &mut Self {
        self.seed += 1;
        let dots = part.sample(self.spacing, [255; 4], self.seed);
        self.model.dots.extend(dots.into_iter().map(|dot| {
            let position = place.apply(Vec3::from(dot.position).as_dvec3()).as_vec3();
            let normal = place.rotation * dot.normal().map_or(Vec3::Y, Vec3::from);
            Dot { position: position.into(), ..dot }
                .with_normal(normal.into())
                .with_material(material)
        }));
        self
    }

    fn cuboid(&mut self, size: Vec3, centre: Vec3, material: u8) -> &mut Self {
        self.put(Primitive::Cuboid { size }, Transform::at(centre.as_dvec3()), material)
    }
}

fn ruled(name: &str, rule: &str) -> Material {
    Material { rule: Some(rule.into()), ..Material::new(name) }
}

fn stock(name: &str) -> Material {
    library::material(name).unwrap_or_else(|| Material::new(name))
}

/// Surface engendrée par un profil tournant autour de l'axe vertical.
fn revolve(spacing: f32, height: f32, radius: impl Fn(f32, f32) -> f32, material: u8) -> Vec<Dot> {
    let mut sampler = Sampler::new(spacing, 11);
    let place = |spot: Vec2| {
        let at = |turn: f32, rise: f32| {
            let (sin, cos) = turn.sin_cos();
            let reach = radius(turn, rise);
            Vec3::new(cos * reach, rise * height, sin * reach)
        };
        let (turn, rise) = (spot.x * TAU, spot.y);
        let (across, along) = (
            at(turn + 1.0e-2, rise) - at(turn - 1.0e-2, rise),
            at(turn, rise + 1.0e-2) - at(turn, rise - 1.0e-2),
        );
        (at(turn, rise), along.cross(across).normalize_or(Vec3::Y))
    };
    let widest = (0..64).map(|step| radius(step as f32, step as f32 / 63.0)).fold(0.0, f32::max);
    sampler.cover(TAU * widest * height, place, |_, position, normal| {
        let dot = Dot::new(position.into(), spacing * COVER, [255; 4]);
        Some(dot.with_normal(normal.into()).with_material(material))
    });
    sampler.into_dots()
}

pub fn crate_model() -> Model {
    let mut assembly = Assembly::new(
        0.008,
        [ruled("planches", PLANKS), ruled("cadre", BEAM), ruled("clous", IRON)],
    );
    let (half, thick) = (0.3, 0.06);
    assembly.cuboid(Vec3::splat(2.0 * half - 0.03), Vec3::ZERO, 0);
    let edge = half - thick * 0.5;
    for axis in 0..3 {
        for corner in 0..4 {
            let mut centre = Vec3::ZERO;
            centre[(axis + 1) % 3] = if corner % 2 == 0 { edge } else { -edge };
            centre[(axis + 2) % 3] = if corner / 2 == 0 { edge } else { -edge };
            // Les trois directions se rejoignent aux coins sans se chevaucher.
            let mut size = Vec3::splat(thick);
            size[axis] = 2.0 * (half - if axis == 1 { 0.0 } else { thick });
            assembly.cuboid(size, centre, 1);
        }
    }
    let model = &mut assembly.model;
    for face in Vec3::AXES.into_iter().flat_map(|axis| [axis, -axis]) {
        let (u, v) = face.any_orthonormal_pair();
        for (x, y) in [(-1.0, -1.0), (-1.0, 1.0), (1.0, -1.0), (1.0, 1.0)] {
            let spot = face * (half + 0.001) + (u * x + v * y) * edge;
            let nail = Dot::new(spot.into(), 0.018, [255; 4]);
            model.dots.push(nail.with_normal(face.into()).with_material(2));
        }
    }
    assembly.model
}

pub fn barrel() -> Model {
    let (height, belly) = (0.86, |rise: f32| 0.25 + 0.06 * (rise * PI).sin());
    let mut assembly = Assembly::new(
        0.008,
        [ruled("douves", STAVES), ruled("cerclage", IRON), ruled("fond", PLANKS)],
    );
    for rise in [0.02, 0.98] {
        let lid = Primitive::Cylinder { radius: belly(rise) - 0.004, height: 0.02 };
        let place = Transform::at(DVec3::Y * f64::from(height * rise * 0.96 + 0.017));
        assembly.put(lid, place, 2);
    }
    let mut model = assembly.model;
    model.dots.extend(revolve(0.008, height, |_, rise| belly(rise), 0));
    for rise in [0.05, 0.27, 0.73, 0.95] {
        let width = 0.045;
        let mut hoop = revolve(0.008, width, |_, _| belly(rise) + 0.006, 1);
        for dot in &mut hoop {
            dot.position[1] += height * rise - width * 0.5;
        }
        model.dots.extend(hoop);
    }
    for dot in &mut model.dots {
        dot.position[1] -= height * 0.5;
    }
    model
}

pub fn ball() -> Model {
    let dots = Primitive::Sphere { radius: 0.22 }.sample(0.007, [255; 4], 5);
    Model { materials: vec![stock("metal")], ..Model::from_dots(dots) }
}

pub fn domino() -> Model {
    let mut assembly = Assembly::new(0.01, [ruled("ardoise", SLATE)]);
    assembly.cuboid(DOMINO, Vec3::ZERO, 0);
    assembly.model
}

pub const DOMINO: Vec3 = Vec3::new(0.6, 1.1, 0.14);
pub const PLANK: Vec3 = Vec3::new(4.4, 0.08, 0.7);
pub const LIFT: Vec3 = Vec3::new(2.4, 0.16, 2.4);
pub const YARD: f32 = 26.0;
pub const WALL: f32 = 3.2;

pub fn plank() -> Model {
    let mut assembly = Assembly::new(0.012, [ruled("planches", PLANKS)]);
    assembly.cuboid(PLANK, Vec3::ZERO, 0);
    assembly.model
}

pub fn log() -> Model {
    let mut assembly = Assembly::new(0.015, [stock("ecorce")]);
    let lying = Transform::IDENTITY.rotated(Quat::from_rotation_x(FRAC_PI_2));
    assembly.put(Primitive::Cylinder { radius: 0.28, height: 1.0 }, lying, 0);
    assembly.model
}

pub fn lift() -> Model {
    let mut assembly = Assembly::new(0.014, [ruled("planches", PLANKS), stock("metal")]);
    assembly.cuboid(LIFT - Vec3::new(0.1, 0.02, 0.1), Vec3::ZERO, 0);
    let (reach, side) = (LIFT.x * 0.5, Vec3::new(LIFT.x, LIFT.y, 0.08));
    for turn in 0..4 {
        let rotation = Quat::from_rotation_y(turn as f32 * FRAC_PI_2);
        let place = Transform::at((rotation * Vec3::Z * (reach - 0.04)).as_dvec3());
        assembly.put(Primitive::Cuboid { size: side }, place.rotated(rotation), 1);
    }
    assembly.model
}

/// Bloc de maçonnerie, couronné de pierre s'il s'agit d'un mur.
pub fn block(size: Vec3, material: &str, has_coping: bool) -> Model {
    let mut assembly = Assembly::new(0.045, [stock(material), stock("roche")]);
    assembly.cuboid(size, Vec3::ZERO, 0);
    if has_coping {
        let coping = Vec3::new(size.x + 0.16, 0.14, size.z + 0.16);
        assembly.cuboid(coping, Vec3::Y * (size.y * 0.5 + 0.07), 1);
    }
    assembly.model
}

pub fn lantern() -> Model {
    let mut assembly =
        Assembly::new(0.012, [ruled("poteau", BEAM), ruled("cage", IRON), ruled("flamme", GLOW)]);
    assembly.cuboid(Vec3::new(0.12, 2.5, 0.12), Vec3::Y * 1.25, 0);
    assembly.cuboid(Vec3::new(0.5, 0.08, 0.08), Vec3::new(0.21, 2.42, 0.0), 0);
    let lamp = Vec3::new(0.4, 2.1, 0.0);
    assembly.cuboid(Vec3::new(0.26, 0.03, 0.26), lamp + Vec3::Y * 0.17, 1);
    assembly.cuboid(Vec3::new(0.22, 0.03, 0.22), lamp - Vec3::Y * 0.17, 1);
    for (x, z) in [(-1.0, -1.0), (-1.0, 1.0), (1.0, -1.0), (1.0, 1.0)] {
        let bar = lamp + Vec3::new(x, 0.0, z) * 0.095;
        assembly.cuboid(Vec3::new(0.016, 0.34, 0.016), bar, 1);
    }
    assembly.put(Primitive::Sphere { radius: 0.06 }, Transform::at(lamp.as_dvec3()), 2);
    assembly.model
}

pub fn tree() -> Model {
    let bark = |turn: f32, rise: f32| {
        let ridge = noise::fbm(Vec3::new(turn.cos() * 2.0, rise * 3.0, turn.sin() * 2.0), 3, 5);
        (0.2 + 0.16 * (1.0 - rise).powi(3)) * (1.0 + 0.35 * ridge)
    };
    let mut leaves = stock("feuillage");
    leaves.solid = false;
    let mut model = Model { materials: vec![stock("ecorce"), leaves], ..Model::new() };
    model.dots = revolve(0.02, 3.4, bark, 0);
    // Des feuilles dans l'épaisseur des touffes, et pas seulement à leur surface.
    let mut rng = Rng::new(9);
    for index in 0..16 {
        let turn = index as f32 * 2.4;
        let reach = 1.7 * (index as f32 / 16.0).sqrt();
        let centre = Vec3::new(turn.cos() * reach, 3.9 + rng.range(-0.6, 1.3), turn.sin() * reach);
        let radius = rng.range(0.7, 1.1);
        for _ in 0..(3400.0 * radius * radius) as u32 {
            let outward = rng.direction();
            let clump = 1.0 + 0.45 * noise::fbm((centre + outward * radius) * 2.2, 3, 3);
            let depth = clump * (1.0 - 0.35 * rng.unit().powi(2));
            let position = centre + outward * Vec3::new(1.0, 0.8, 1.0) * radius * depth;
            let normal = (outward + rng.direction() * 0.7).normalize_or(outward);
            let leaf = Dot::new(position.into(), rng.range(0.1, 0.17), [255; 4]);
            model.dots.push(leaf.with_normal(normal.into()).with_material(1));
        }
    }
    model
}

/// Relief autour de la cour, plat sous elle.
pub fn relief(place: DVec2) -> f64 {
    let far = (place.abs().max_element() - f64::from(YARD) * 0.5 - 2.0).max(0.0);
    let rise = (far / 40.0).min(1.0);
    let hills = noise::fbm((place * 0.035).as_vec2().extend(0.0), 4, 21);
    let bumps = noise::fbm((place * 0.3).as_vec2().extend(4.0), 3, 8);
    rise * rise * 11.0 * f64::from(0.6 + hills) + (far / 6.0).min(1.0) * 0.25 * f64::from(bumps)
        - 0.03
}

/// Une grille aux points légèrement déplacés : bien plus rapide qu'une répartition libre pour
/// des centaines de milliers de points, et la différence ne se voit pas dans l'herbe.
pub fn hills() -> Model {
    let (size, spacing, half) = (150.0, 0.24, YARD * 0.5);
    let side = (size / spacing) as u32;
    let lift = |index: u32| {
        let cell = Vec2::new((index % side) as f32, (index / side) as f32);
        let shift = Vec2::new(rng::unit(rng::hash(index)), rng::unit(rng::hash(!index)));
        let flat = (cell + shift * 0.7) * spacing - size * 0.5;
        let height = |offset: Vec2| relief((flat + offset).as_dvec2()) as f32;
        let slope = |axis: Vec2| (height(axis * 0.2) - height(axis * -0.2)) / 0.4;
        let is_outside = flat.abs().max_element() > half;
        is_outside.then(|| {
            let normal = Vec3::new(-slope(Vec2::X), 1.0, -slope(Vec2::Y)).normalize();
            let position = Vec3::new(flat.x, height(Vec2::ZERO), flat.y);
            Dot::new(position.into(), spacing * 2.6, [255; 4]).with_normal(normal.into())
        })
    };
    let dots = (0..side * side).into_par_iter().filter_map(lift).collect();
    Model { materials: vec![stock("herbe")], ..Model::from_dots(dots) }
}

pub fn paving() -> Model {
    let dots = Primitive::Plane { size: Vec2::splat(YARD) }.sample(0.06, [255; 4], 4);
    Model { materials: vec![stock("paves")], ..Model::from_dots(dots) }
}

/// Envoie un modèle au GPU avec la forme et la masse de ce qu'il représente.
pub fn prop(
    engine: &mut Engine,
    name: &'static str,
    model: &Model,
    solid: Solid,
    mass: f32,
) -> dot_engine::Result<Prop> {
    let model = engine.add_model(model)?;
    Ok(Prop { name, model, solid, mass })
}
