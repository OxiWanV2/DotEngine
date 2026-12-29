//! Plantes et rochers. Chaque graine donne un individu différent, toujours le même.

use std::f32::consts::{PI, TAU};

use dot_core::rng::Rng;
use dot_core::{COVER, Primitive, noise};
use dot_format::{Dot, FIRST_CUSTOM_SHAPE, Facing, Material, Model, Motion};
use glam::{Quat, Vec3};

use crate::glyphs;

const BARK: &str = "
let q = vec(p.x * 11, p.y * 2.2, p.z * 11)
let ridge = ridges(warp(q, 0.3), 3)
let fine = noise(vec(p.x * 46, p.y * 11, p.z * 46), 2)
color = base * (0.45 + 0.75 * ridge) * (0.85 + 0.3 * fine)
height = 0.018 * ridge + 0.004 * fine
roughness = 0.95
layer smoothstep(0.62, 0.74, noise(p * 1.9 + 3, 3)) * 0.7 {
    color = mix(color, #5f7538, 0.8)
}";

const STONE: &str = "
let grain = noise(warp(p * 2.1, 0.3), 5)
let crack = smoothstep(0.0, 0.08, edges(warp(p * 1.3, 0.25)))
let fine = noise(p * 17, 3)
color = base * (0.62 + 0.6 * grain) * (0.75 + 0.25 * crack) * (0.85 + 0.3 * fine)
height = 0.05 * (grain - 0.5) - 0.02 * (1 - crack) + 0.008 * fine
roughness = 0.93
layer smoothstep(0.35, 0.12, slope + 0.35 * noise(p * 3, 3)) {
    color = ramp(noise(p * 21, 2), #46592a, #7d9147)
    height = height + 0.02 * noise(p * 30, 2)
    translucency = 0.2
}";

/// Partie d'une branche : son axe et son rayon le long du chemin.
struct Limb {
    path: Vec<(Vec3, f32)>,
}

impl Limb {
    /// Point du chemin, à une part de sa longueur.
    fn at(&self, share: f32) -> (Vec3, f32) {
        let place = share.clamp(0.0, 1.0) * (self.path.len() - 1) as f32;
        let index = (place as usize).min(self.path.len() - 2);
        let ((a, ra), (b, rb)) = (self.path[index], self.path[index + 1]);
        let part = place - index as f32;
        (a.lerp(b, part), ra + (rb - ra) * part)
    }

    fn heading(&self, share: f32) -> Vec3 {
        (self.at(share + 0.05).0 - self.at(share - 0.05).0).normalize_or(Vec3::Y)
    }

    /// Recouvre la branche d'anneaux de points.
    fn wrap(&self, spacing: f32, color: [u8; 3], rng: &mut Rng, dots: &mut Vec<Dot>) {
        let length: f32 = self.path.windows(2).map(|pair| pair[0].0.distance(pair[1].0)).sum();
        // Une branche plus fine qu'un point se contente d'un trait de points.
        let step = |radius: f32| spacing.min(radius * 1.6).max(spacing * 0.3);
        let mut along = 0.0;
        let mut guide = self.heading(0.0).any_orthonormal_vector();
        while along < length {
            let share = along / length;
            let ((centre, radius), axis) = (self.at(share), self.heading(share));
            let step = step(radius);
            guide = (guide - axis * guide.dot(axis)).normalize_or(axis.any_orthonormal_vector());
            let side = axis.cross(guide);
            let count = (TAU * radius / step).round().max(3.0);
            let start = rng.unit();
            for index in 0..count as u32 {
                let turn = (index as f32 + start + rng.range(-0.25, 0.25)) / count * TAU;
                let normal = guide * turn.cos() + side * turn.sin();
                let shift = axis * rng.range(-0.3, 0.3) * step;
                let shade = rng.range(0.88, 1.1);
                let color = color.map(|part| (f32::from(part) * shade).min(255.0) as u8);
                let place = centre + normal * radius + shift;
                let dot = Dot::new(place.into(), step * COVER, [color[0], color[1], color[2], 255]);
                dots.push(dot.with_normal(normal.into()));
            }
            along += step * 0.87;
        }
    }
}

/// Fait pousser une branche et celles qu'elle porte.
fn grow(rng: &mut Rng, foot: Vec3, heading: Vec3, size: (f32, f32), depth: u32) -> Vec<Limb> {
    let (length, radius) = size;
    let steps = 7;
    let mut path = vec![(foot, radius)];
    let (mut place, mut way) = (foot, heading);
    for step in 1..=steps {
        let share = step as f32 / steps as f32;
        let lift = if depth == 0 { 0.02 } else { 0.1 };
        way = (way + rng.direction() * 0.14 + Vec3::Y * lift).normalize_or(Vec3::Y);
        place += way * length / steps as f32;
        path.push((place, radius * (1.0 - 0.72 * share)));
    }
    let limb = Limb { path };
    let mut limbs = Vec::new();
    if depth < 3 {
        let count = [6, 5, 4][depth as usize];
        let first = if depth == 0 { 0.42 } else { 0.3 };
        let turn = rng.range(0.0, TAU);
        for index in 0..count {
            let share = first + (1.0 - first) * (index as f32 + rng.unit() * 0.6) / count as f32;
            let ((from, thick), axis) = (limb.at(share), limb.heading(share));
            let around = Quat::from_axis_angle(axis, turn + index as f32 * 2.399);
            let away = around * axis.any_orthonormal_vector();
            let spread = rng.range(0.75, 1.25) * if depth == 0 { 1.1 } else { 0.9 };
            let heading = (axis * 0.75 + away * spread).normalize();
            let size = (length * rng.range(0.5, 0.68), thick * rng.range(0.55, 0.72));
            limbs.extend(grow(rng, from, heading, size, depth + 1));
        }
    }
    limbs.push(limb);
    limbs
}

fn shade(color: Vec3, light: f32) -> [u8; 4] {
    let [r, g, b] = (color * light).to_array().map(|part| part.clamp(0.0, 255.0) as u8);
    [r, g, b, 255]
}

fn bark(name: &str) -> Material {
    Material { roughness: 0.95, rule: Some(BARK.into()), ..Material::new(name) }
}

fn foliage(name: &str, sway: f32) -> Material {
    Material {
        roughness: 0.72,
        translucency: 0.5,
        motion: Motion::Sway,
        motion_strength: sway,
        solid: false,
        ..Material::new(name)
    }
}

const LEAF_SHAPES: u8 = 3;

/// Arbre feuillu d'environ `height` mètres. `leaves` est la couleur moyenne de ses feuilles.
pub fn broadleaf(height: f32, leaves: [u8; 3], seed: u64) -> Model {
    let mut rng = Rng::new(seed);
    let trunk = (height * rng.range(0.52, 0.6), height * rng.range(0.026, 0.034));
    let lean = Vec3::new(rng.range(-0.08, 0.08), 1.0, rng.range(-0.08, 0.08)).normalize();
    let limbs = grow(&mut rng, Vec3::NEG_Y * 0.15, lean, trunk, 0);

    let mut model = Model {
        materials: vec![bark("écorce"), foliage("feuilles", 0.07)],
        shapes: (0..LEAF_SHAPES).map(|index| glyphs::sprig(13, 11 + u64::from(index))).collect(),
        ..Model::new()
    };
    for limb in &limbs {
        limb.wrap(height * 0.0055, [128, 104, 82], &mut rng, &mut model.dots);
    }
    // Le pied s'évase en racines.
    for dot in &mut model.dots {
        let low = (1.0 - dot.position[1] / (height * 0.09)).clamp(0.0, 1.0);
        let turn = dot.position[2].atan2(dot.position[0]);
        let flare = 1.0 + low * low * (0.55 + 0.5 * (turn * 5.0 + seed as f32).sin().max(0.0));
        dot.position[0] *= flare;
        dot.position[2] *= flare;
    }

    let twigs = limbs.iter().filter(|limb| limb.path[0].1 < trunk.1 * 0.42);
    let clumps: Vec<(Vec3, f32)> =
        twigs.map(|limb| (limb.at(0.85).0, height * rng.range(0.055, 0.095))).collect();
    let centre = clumps.iter().map(|clump| clump.0).sum::<Vec3>() / clumps.len().max(1) as f32;
    let crown = clumps.iter().map(|clump| clump.0.distance(centre)).fold(0.1, f32::max);
    let color = Vec3::from(leaves.map(f32::from));
    for (index, (middle, radius)) in clumps.into_iter().enumerate() {
        let tone = rng.range(0.85, 1.12);
        for _ in 0..46 {
            let outward = rng.direction();
            let place = middle + outward * Vec3::new(1.0, 0.72, 1.0) * radius * rng.unit().sqrt();
            let from_centre = (place - centre) / crown;
            let normal = (outward * 0.7 + from_centre * 1.1 + Vec3::Y * 0.35).normalize_or(outward);
            // Au cœur du houppier et sous les touffes, la lumière du ciel n'arrive presque plus.
            let depth = from_centre.length().clamp(0.25, 1.0);
            let light = tone * (0.45 + 0.6 * depth) * (0.9 + 0.12 * outward.y);
            let warm = Vec3::new(rng.range(0.9, 1.2), 1.0, rng.range(0.75, 1.05));
            let size = height * rng.range(0.032, 0.046);
            let mut dot = Dot::new(place.into(), size, shade(color * warm, light))
                .with_normal(normal.into())
                .with_material(1);
            dot.shape = FIRST_CUSTOM_SHAPE + (index as u8 + rng.below(2) as u8) % LEAF_SHAPES;
            model.dots.push(dot);
        }
    }
    model
}

/// Conifère d'environ `height` mètres.
pub fn conifer(height: f32, leaves: [u8; 3], seed: u64) -> Model {
    let mut rng = Rng::new(seed);
    let radius = height * 0.018;
    let path = (0..=8)
        .map(|step| {
            let share = step as f32 / 8.0;
            let sway = Vec3::new(rng.range(-1.0, 1.0), 0.0, rng.range(-1.0, 1.0));
            let place = Vec3::Y * (share * height * 0.97 - 0.15) + sway * height * 0.004;
            (place, radius * (1.0 - 0.93 * share))
        })
        .collect();
    let trunk = Limb { path };
    let mut model = Model {
        materials: vec![bark("écorce"), foliage("aiguilles", 0.05)],
        shapes: (0..LEAF_SHAPES).map(|index| glyphs::needles(10, 5 + u64::from(index))).collect(),
        ..Model::new()
    };
    trunk.wrap(height * 0.0045, [112, 84, 66], &mut rng, &mut model.dots);

    let color = Vec3::from(leaves.map(f32::from));
    let mut rise = rng.range(0.1, 0.16);
    let mut turn = rng.range(0.0, TAU);
    while rise < 0.985 {
        let widest = height * 0.21 * (1.0 - rise).powf(0.85) + height * 0.014;
        let count = (5.0 + 5.0 * (1.0 - rise)) as u32;
        for index in 0..count {
            let angle = turn + (index as f32 + rng.range(-0.3, 0.3)) / count as f32 * TAU;
            let outward = Vec3::new(angle.cos(), 0.0, angle.sin());
            let reach = widest * rng.range(0.75, 1.1);
            let foot = trunk.at(rise + rng.range(-0.01, 0.01)).0;
            let size = height * rng.range(0.042, 0.054);
            let steps = (reach / (size * 0.42)).ceil().max(1.0) as u32;
            for step in 0..steps {
                let share = (step as f32 + 0.6) / steps as f32;
                // Les branches plient sous leur poids puis se redressent.
                let droop = -0.5 * share + 0.24 * share * share;
                let side = outward.cross(Vec3::Y) * reach * (1.0 - share) * 0.34;
                for lane in [-1.0, 0.0, 1.0] {
                    if lane != 0.0 && rng.unit() < share * 0.7 {
                        continue;
                    }
                    let spread = side * lane * rng.range(0.6, 1.2);
                    let place = foot + outward * reach * share + Vec3::Y * droop * reach + spread;
                    let tilt = outward * (0.6 + 0.6 * share) + rng.direction() * 0.45;
                    let normal = (Vec3::Y * 0.8 + tilt).normalize_or(Vec3::Y);
                    let light = (0.5 + 0.55 * share) * rng.range(0.88, 1.12);
                    let mut dot = Dot::new(place.into(), size, shade(color, light))
                        .with_normal(normal.into())
                        .with_material(1);
                    dot.shape = FIRST_CUSTOM_SHAPE + rng.below(LEAF_SHAPES.into()) as u8;
                    model.dots.push(dot);
                }
            }
        }
        turn += 1.3;
        rise += rng.range(0.021, 0.029);
    }
    model
}

/// Buisson d'environ `size` mètres de large.
pub fn bush(size: f32, leaves: [u8; 3], seed: u64) -> Model {
    let mut rng = Rng::new(seed);
    let mut model = Model {
        materials: vec![foliage("feuilles", 0.05)],
        shapes: (0..LEAF_SHAPES).map(|index| glyphs::sprig(12, 31 + u64::from(index))).collect(),
        ..Model::new()
    };
    let color = Vec3::from(leaves.map(f32::from));
    let lumps: Vec<(Vec3, f32)> = (0..7)
        .map(|index| {
            let turn = index as f32 * 2.399;
            let reach = size * 0.3 * (index as f32 / 7.0).sqrt();
            let rise = size * rng.range(0.16, 0.42) * (1.0 - 0.5 * reach / size);
            (Vec3::new(turn.cos() * reach, rise, turn.sin() * reach), size * rng.range(0.2, 0.3))
        })
        .collect();
    for (centre, radius) in lumps {
        for _ in 0..90 {
            let outward = rng.direction();
            let place = centre + outward * radius * (0.55 + 0.45 * rng.unit());
            if place.y < 0.0 {
                continue;
            }
            let normal = (outward + Vec3::Y * 0.4).normalize_or(Vec3::Y);
            let light = (0.55 + 0.6 * place.y / (size * 0.7)) * rng.range(0.85, 1.15);
            let mut dot = Dot::new(place.into(), size * rng.range(0.1, 0.16), shade(color, light))
                .with_normal(normal.into());
            dot.shape = FIRST_CUSTOM_SHAPE + rng.below(LEAF_SHAPES.into()) as u8;
            model.dots.push(dot);
        }
    }
    model
}

/// Rocher d'environ `size` mètres, posé sur son origine et un peu enfoncé.
pub fn rock(size: f32, color: [u8; 3], seed: u64) -> Model {
    let mut rng = Rng::new(seed);
    let noise_seed = rng.next_u32();
    let shape = Vec3::new(rng.range(0.4, 0.55), rng.range(0.26, 0.42), rng.range(0.32, 0.5));
    // Quelques coupes planes donnent des faces, le bruit use les arêtes.
    let cuts: Vec<(Vec3, f32)> = (0..9).map(|_| (rng.direction(), rng.range(0.62, 0.92))).collect();
    let reach = |way: Vec3| {
        let flat = |(axis, depth): &(Vec3, f32)| {
            let along = way.dot(*axis);
            if along > 0.05 { depth / along } else { f32::MAX }
        };
        let cut = cuts.iter().map(flat).fold(1.0, f32::min);
        cut * (1.0 + 0.14 * noise::fbm(way * 1.7, 4, noise_seed))
    };
    let at = |way: Vec3| way * reach(way) * shape * size;
    let spacing = (size * 0.03).clamp(0.02, 0.12);
    let sphere = Primitive::Sphere { radius: size * 0.45 };
    let tint = Vec3::from(color.map(f32::from));
    let dots = sphere.sample(spacing, [255; 4], seed).into_iter().filter_map(|dot| {
        let way = Vec3::from(dot.position).normalize_or(Vec3::Y);
        let (across, along) = way.any_orthonormal_pair();
        let near = |axis: Vec3| at((way + axis * 0.02).normalize());
        let normal = (near(across) - near(-across)).cross(near(along) - near(-along));
        let place = at(way) + Vec3::Y * shape.y * size * 0.55;
        (place.y > -size * 0.12).then(|| {
            let tone = 1.0 + 0.12 * noise::noise(place * 2.0 / size, noise_seed ^ 5);
            Dot::new(place.into(), spacing * COVER, shade(tint, tone))
                .with_normal(normal.normalize_or(way).into())
        })
    });
    let stone = Material { roughness: 0.93, rule: Some(STONE.into()), ..Material::new("roche") };
    Model { dots: dots.collect(), materials: vec![stone], ..Model::new() }
}

/// Nuage d'environ `size` mètres de long, à base plate.
pub fn cloud(size: f32, seed: u64) -> Model {
    let mut rng = Rng::new(seed);
    let mist = Material {
        roughness: 1.0,
        translucency: 0.75,
        facing: Facing::Camera,
        solid: false,
        ..Material::new("nuage")
    };
    let mut model = Model { materials: vec![mist], ..Model::new() };
    let mut puffs: Vec<(Vec3, f32)> = Vec::new();
    for _ in 0..13 {
        let along = rng.range(-1.0, 1.0);
        let width = (1.0 - along * along).sqrt();
        let radius = size * rng.range(0.09, 0.16) * (0.45 + 0.75 * width);
        let across = rng.range(-0.22, 0.22) * width;
        puffs.push((Vec3::new(along * 0.42 * size, radius * 0.55, across * size), radius));
        // Des bourgeons montent des plus gros.
        for _ in 0..2 {
            let way = (rng.direction() + Vec3::Y * 1.1).normalize_or(Vec3::Y);
            let (from, wide) = puffs[puffs.len() - 1];
            puffs.push((from + way * wide * 0.75, wide * rng.range(0.5, 0.72)));
        }
    }
    let top = puffs.iter().map(|(centre, radius)| centre.y + radius).fold(0.1, f32::max);
    let noise_seed = rng.next_u32();
    for (centre, radius) in puffs {
        let count = (radius * radius * 3400.0 / (size * size) * 6.0) as u32 + 40;
        for _ in 0..count {
            let outward = rng.direction();
            let bump =
                1.0 + 0.35 * noise::fbm((centre + outward * radius) * 7.0 / size, 3, noise_seed);
            let mut place = centre + outward * radius * bump * (0.6 + 0.4 * rng.unit());
            place.y = if place.y < 0.0 { place.y * 0.15 } else { place.y };
            let high = (place.y / top).clamp(0.0, 1.0);
            let normal = (outward + Vec3::Y * (0.6 * high)).normalize_or(Vec3::Y);
            let light = 205.0 + 50.0 * high.sqrt();
            let color = [light as u8, (light + 1.0) as u8, (light + 5.0).min(255.0) as u8, 120];
            let dot = Dot::new(place.into(), size * rng.range(0.05, 0.085), color)
                .with_normal(normal.into())
                .with_shape(dot_format::Shape::Soft);
            model.dots.push(dot);
        }
    }
    model
}

/// Angle au sol qui remet un modèle droit dans le sens de la plus grande pente.
pub(crate) fn settle(normal: Vec3, lean: f32, turn: f32) -> Quat {
    let up = Vec3::Y.lerp(normal, lean).normalize_or(Vec3::Y);
    Quat::from_rotation_arc(Vec3::Y, up) * Quat::from_rotation_y(turn.rem_euclid(2.0 * PI))
}
