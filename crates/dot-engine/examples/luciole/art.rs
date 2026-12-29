//! Tout ce qui se voit, dessiné point par point.

use std::f32::consts::{PI, TAU};

use dot_engine::core::noise::fbm;
use dot_engine::core::rng::{Rng, hash, unit};
use dot_engine::format::{FIRST_CUSTOM_SHAPE, Facing, Group, Motion};
use dot_engine::nature::glyphs;
use dot_engine::prelude::*;

use crate::level::{Level, RAFT};

/// Points le long d'une case, et leur écart.
const FINE: i32 = 8;
const GAP: f32 = 1.0 / FINE as f32;
/// Épaisseur de terre éclairée, en points : plus bas, elle se perd dans le noir.
const CRUST: f32 = 14.0;

/// Des points toujours ronds, dont l'inclinaison ne sert qu'à prendre la lumière.
fn matte(name: &str) -> Material {
    Material { solid: false, facing: Facing::Camera, ..Material::new(name) }
}

/// Fond uni glissé derrière des points, pour qu'on ne voie rien entre eux.
fn backed(dots: Vec<Dot>, color: [u8; 3], material: u8) -> Vec<Dot> {
    let behind = |front: &Dot| {
        let place = Vec3::from(front.position) - Vec3::Z * 0.05;
        let back = dot(place, front.size, color, Vec3::Z).with_group(front.group);
        back.with_shape(Shape::Square).with_material(material)
    };
    let backs: Vec<Dot> = dots.iter().map(behind).collect();
    backs.into_iter().chain(dots).collect()
}

fn glowing(name: &str, emission: f32) -> Material {
    Material { emission, lit: false, ..matte(name) }
}

fn mix(from: [u8; 3], to: [u8; 3], share: f32) -> [u8; 3] {
    let share = share.clamp(0.0, 1.0);
    std::array::from_fn(|part| {
        let (from, to) = (f32::from(from[part]), f32::from(to[part]));
        (from + (to - from) * share).round() as u8
    })
}

/// Couleur prise sur un dégradé, parcouru quand `share` va de zéro à un.
fn ramp(colors: &[[u8; 3]], share: f32) -> [u8; 3] {
    let along = share.clamp(0.0, 1.0) * (colors.len() - 1) as f32;
    let index = (along as usize).min(colors.len() - 2);
    mix(colors[index], colors[index + 1], along - index as f32)
}

fn dot(place: Vec3, size: f32, [r, g, b]: [u8; 3], normal: Vec3) -> Dot {
    Dot::new(place.into(), size, [r, g, b, 255]).with_normal(normal.normalize_or(Vec3::Z).into())
}

fn model(materials: Vec<Material>, dots: Vec<Dot>) -> Model {
    Model { materials, ..Model::from_dots(dots) }
}

/// Distance de chaque point de terre à l'air le plus proche, comptée en points.
struct Crust {
    width: i32,
    height: i32,
    depths: Vec<f32>,
}

impl Crust {
    fn new(level: &Level) -> Self {
        let (width, height) = (level.width * FINE, level.height * FINE);
        let earth = (0..width * height).map(|index| {
            let (x, y) = (index % width, index / width);
            if level.is_earth(x / FINE, y / FINE) { CRUST } else { 0.0 }
        });
        let mut crust = Self { width, height, depths: earth.collect() };
        // Deux passages, l'un depuis le bas à gauche, l'autre depuis le haut à droite.
        let near = [(-1, 0, 1.0), (0, -1, 1.0), (-1, -1, 1.414), (1, -1, 1.414)];
        for index in 0..width * height {
            crust.relax(index, &near);
        }
        for index in (0..width * height).rev() {
            crust.relax(index, &near.map(|(x, y, far)| (-x, -y, far)));
        }
        crust
    }

    fn relax(&mut self, index: i32, near: &[(i32, i32, f32)]) {
        let (x, y) = (index % self.width, index / self.width);
        let depth = near.iter().map(|(dx, dy, far)| self.at(x + dx, y + dy) + far);
        let depth = depth.fold(self.depths[index as usize], f32::min);
        self.depths[index as usize] = depth;
    }

    fn at(&self, x: i32, y: i32) -> f32 {
        let is_inside = (0..self.width).contains(&x) && (0..self.height).contains(&y);
        if is_inside { self.depths[(x + y * self.width) as usize] } else { CRUST }
    }

    /// Direction de l'air, d'autant plus longue qu'il est proche.
    fn outward(&self, x: i32, y: i32) -> Vec2 {
        let slope = |dx, dy| self.at(x - dx, y - dy) - self.at(x + dx, y + dy);
        let near = (1.0 - self.at(x, y) / 5.0).max(0.0);
        Vec2::new(slope(1, 0), slope(0, 1)) * 0.5 * near
    }
}

const EARTH: [[u8; 3]; 4] = [[24, 28, 52], [44, 48, 82], [84, 78, 112], [134, 112, 128]];
const MOSS: [[u8; 3]; 3] = [[30, 92, 88], [62, 158, 116], [168, 226, 140]];
const SHADOW: [u8; 3] = [10, 11, 26];
const CAVERN: [[u8; 3]; 3] = [[18, 22, 44], [34, 40, 72], [62, 66, 104]];

/// La terre : une croûte de mousse, puis des points qui rapetissent en s'enfonçant.
pub fn earth(level: &Level) -> Model {
    let crust = Crust::new(level);
    let mut dots = Vec::new();
    for y in 0..crust.height {
        for x in 0..crust.width {
            let depth = crust.at(x, y);
            let place = Vec3::new(x as f32 + 0.5, y as f32 + 0.5, 0.0) * GAP;
            let grain = unit(hash(x as u32 ^ hash(y as u32)));
            if depth <= 0.0 {
                if level.is_covered(x / FINE, y / FINE) {
                    dots.push(cavern(place, grain));
                    let back = dot(place - Vec3::Z * 1.5, GAP * 1.1, SHADOW, Vec3::Z);
                    dots.push(back.with_shape(Shape::Square).with_material(1));
                }
                continue;
            }
            let share = ((depth - 1.0) / (CRUST - 1.0)).clamp(0.0, 1.0);
            let vein = fbm(place * 0.9, 3, 5) * 0.5 + 0.5;
            let up = (1..=4).find(|up| crust.at(x, y + up) <= 0.0).unwrap_or(9) as f32;
            let fringe = 2.0 + 2.2 * unit(hash(x as u32 / 2 + 77));
            let outward = crust.outward(x, y);
            let color = if up <= fringe && outward.y > 0.0 {
                ramp(&MOSS, 1.05 - up / 5.0 + 0.3 * (grain - 0.5))
            } else {
                ramp(&EARTH, (1.0 - share) * 0.75 + 0.5 * (vein - 0.5) + 0.22 * (grain - 0.5))
            };
            let size = GAP * (1.06 - 0.72 * share * share) * (0.92 + 0.16 * grain);
            dots.push(dot(place, size, color, (outward * 1.3).extend(1.0)));
            // Un fond uni : entre les points, on ne voit pas la forêt derrière la terre.
            let width = GAP * if depth > 1.5 { 1.1 } else { 0.96 };
            let back = dot(place - Vec3::Z * 0.4, width, SHADOW, Vec3::Z);
            dots.push(back.with_shape(Shape::Square).with_material(1));
        }
    }
    model(vec![matte("terre"), Material { lit: false, ..matte("ombre") }], dots)
}

/// Fond d'une grotte, une case derrière la terre.
fn cavern(place: Vec3, grain: f32) -> Dot {
    let relief = |place: Vec3| fbm(place * 0.55, 3, 9);
    let bump = relief(place);
    let tilt = |axis: Vec3| (relief(place - axis * 0.2) - relief(place + axis * 0.2)) * 3.0;
    let color = ramp(&CAVERN, 0.5 + 0.9 * bump + 0.2 * (grain - 0.5));
    let size = GAP * (0.86 + 0.5 * bump).clamp(0.4, 1.0);
    dot(place - Vec3::Z * 1.2, size, color, Vec3::new(tilt(Vec3::X), tilt(Vec3::Y), 1.0))
}

/// Herbes et fleurs sur tout ce qui est plat et à ciel ouvert.
pub fn grass(level: &Level) -> Model {
    let mut rng = Rng::new(3);
    let blades = Material {
        facing: Facing::Upright,
        motion: Motion::Sway,
        motion_strength: 0.35,
        translucency: 0.5,
        ..matte("herbe")
    };
    let mut dots = Vec::new();
    for x in 0..level.width {
        for y in 1..level.height {
            if level.is_earth(x, y) || !level.is_earth(x, y - 1) || level.at(x, y) == '^' {
                continue;
            }
            let is_dark = level.is_covered(x, y);
            for index in 0..if is_dark { 2 } else { 6 } {
                let size = rng.range(0.3, 0.75) * if is_dark { 0.7 } else { 1.0 };
                let is_near = index % 3 == 0;
                let layer = if is_near { 0.35 } else { -0.25 };
                let size = if is_near { size * 0.55 } else { size };
                let foot = Vec3::new(x as f32 + rng.unit(), y as f32 - 0.05, layer);
                let color = ramp(&MOSS, rng.range(0.1, 0.8));
                let blade =
                    dot(foot + Vec3::Y * size * 0.48, size, color, Vec3::new(0.0, 0.5, 1.0));
                dots.push(Dot { shape: FIRST_CUSTOM_SHAPE + rng.below(3) as u8, ..blade });
            }
            if rng.unit() < 0.3 {
                let petals = [[255, 150, 190], [150, 210, 255], [255, 224, 140]];
                let color = petals[rng.below(3) as usize];
                let height = rng.range(0.28, 0.6);
                let head = Vec3::new(x as f32 + rng.unit(), y as f32 + height, -0.2);
                (0..(height / 0.07) as i32).for_each(|step| {
                    let along = head - Vec3::Y * 0.07 * (step + 1) as f32;
                    dots.push(dot(along, 0.06, MOSS[1], Vec3::Z).with_material(1));
                });
                dots.extend((0..5).map(|petal| {
                    let turn = Vec2::from_angle(petal as f32 * TAU / 5.0 + 0.3) * 0.075;
                    dot(head + turn.extend(0.01), 0.09, color, turn.extend(0.1)).with_material(1)
                }));
                dots.push(
                    dot(head + Vec3::Z * 0.05, 0.08, [255, 246, 200], Vec3::Z).with_material(1),
                );
            }
        }
    }
    let shapes = (0..3).map(|seed| glyphs::tuft(5, 0.13, seed + 1)).collect();
    Model { shapes, ..model(vec![blades, matte("fleurs")], dots) }
}

/// Ronces : des tiges arquées hérissées de pointes claires.
pub fn brambles(level: &Level) -> Model {
    let mut rng = Rng::new(8);
    let mut dots = Vec::new();
    for foot in level.places('^') {
        let foot = foot.as_vec3() - Vec3::X * 0.5;
        for _ in 0..3 {
            let (start, reach) = (rng.unit(), rng.range(-0.9, 0.9));
            let height = rng.range(0.45, 0.95);
            let layer = rng.range(-0.3, 0.4);
            for step in 0..=14 {
                let along = step as f32 / 14.0;
                let rise = (along * PI).sin() * height;
                let place = foot + Vec3::new(start + reach * along, rise, layer);
                let color = mix([74, 22, 58], [150, 40, 82], along);
                dots.push(dot(place, 0.13 - 0.05 * along, color, Vec3::new(0.0, 0.4, 1.0)));
                if step % 3 == 1 {
                    let side = Vec2::from_angle(rng.range(0.2, PI - 0.2));
                    for (far, size) in [(0.09, 0.07), (0.15, 0.045), (0.19, 0.03)] {
                        let tip = place + (side * far).extend(0.02);
                        dots.push(dot(tip, size, [246, 150, 160], side.extend(0.6)));
                    }
                }
            }
        }
    }
    model(vec![matte("ronces")], dots)
}

/// Plan lointain : une ligne de collines et d'arbres qui se perd dans la brume.
pub struct Vista {
    pub depth: f32,
    /// Part du mouvement de la caméra que le plan suit.
    pub follow: f32,
    gap: f32,
    base: f32,
    trees: f32,
    colors: [[u8; 3]; 2],
}

pub const VISTAS: [Vista; 3] = [
    Vista {
        depth: -30.0,
        follow: 0.88,
        gap: 0.17,
        base: 5.6,
        trees: 0.8,
        colors: [[66, 104, 160], [34, 58, 112]],
    },
    Vista {
        depth: -20.0,
        follow: 0.72,
        gap: 0.15,
        base: 3.8,
        trees: 1.2,
        colors: [[44, 78, 128], [21, 38, 82]],
    },
    Vista {
        depth: -10.0,
        follow: 0.5,
        gap: 0.135,
        base: 1.6,
        trees: 1.6,
        colors: [[28, 54, 96], [11, 21, 52]],
    },
];

impl Vista {
    pub fn draw(&self, width: f32, seed: u32) -> Model {
        let mut rng = Rng::new(u64::from(seed) + 20);
        let hill = |x: f32| self.base + 2.4 * fbm(Vec3::new(x * 0.09, 0.5, 0.0), 3, seed);
        let mut trees = Vec::new();
        let mut x = -14.0;
        while x < width + 14.0 {
            let height = rng.range(2.2, 4.2) * self.trees;
            trees.push((x, hill(x), height, rng.unit() < 0.6));
            x += rng.range(0.5, 2.6) * self.trees;
        }
        let mut dots = Vec::new();
        let (columns, rows) = (((width + 28.0) / self.gap) as i32, (13.0 / self.gap) as i32);
        for column in 0..columns {
            let x = column as f32 * self.gap - 14.0;
            let ground = hill(x);
            let near: Vec<_> = trees.iter().filter(|tree| (tree.0 - x).abs() < 3.5).collect();
            for row in 0..rows {
                let y = row as f32 * self.gap - 1.0;
                let tree = |tree: &&&(f32, f32, f32, bool)| within(tree, Vec2::new(x, y));
                let inside = near.iter().map(|known| tree(&known)).fold(ground - y, f32::max);
                if inside <= 0.0 {
                    continue;
                }
                let grain = unit(hash(column as u32 ^ hash(row as u32 ^ seed)));
                // Le bord laisse passer la lune, le pied baigne dans la brume.
                let rim = (1.0 - inside / 0.5).max(0.0);
                let mist = (1.0 - (y - self.base + 2.0) / 5.0).clamp(0.0, 1.0);
                let color = mix(self.colors[1], self.colors[0], rim * 0.35 + mist * 0.75);
                let size = self.gap * (0.86 + 0.24 * mist + 0.1 * grain - 0.2 * rim);
                dots.push(dot(Vec3::new(x, y, 0.0), size, color, Vec3::Z));
                if inside > self.gap {
                    let back = dot(Vec3::new(x, y, -0.2), self.gap * 1.1, self.colors[1], Vec3::Z);
                    dots.push(back.with_shape(Shape::Square));
                }
            }
        }
        model(vec![Material { lit: false, ..matte("lointain") }], dots)
    }
}

/// Distance d'un endroit au bord d'un arbre, positive dedans.
fn within(&(foot, ground, height, is_pine): &(f32, f32, f32, bool), place: Vec2) -> f32 {
    let (x, y) = ((place.x - foot).abs(), place.y - ground);
    if y < -0.5 || y > height {
        return -1.0;
    }
    let trunk = if y < height * 0.5 { 0.045 * height - x } else { -1.0 };
    let crown = if is_pine {
        // Des étages en dents de scie, de plus en plus étroits.
        let share = (y / height - 0.16) / 0.84;
        let tier = 1.0 - (share * 5.0).fract();
        let half = ((1.0 - share) * 0.2 + tier * 0.11 * (1.15 - share)) * height;
        if share > 0.0 { half - x } else { -1.0 }
    } else {
        let lump = 0.12 * fbm(Vec3::new(place.x * 1.4, place.y * 1.4, foot), 2, 4);
        let from = Vec2::new(x * 0.85, y - height * 0.62) / height;
        (0.29 + lump - from.length()) * height
    };
    trunk.max(crown)
}

/// Le ciel, une trame de points plus gros là où il est plus clair, et la lune.
pub fn sky() -> Model {
    let moon = Vec2::new(6.4, 3.4);
    let mut dots = Vec::new();
    let gap = 0.24;
    for row in -34..=34 {
        for column in -62..=62 {
            let shift = if row % 2 == 0 { 0.0 } else { 0.5 };
            let place = Vec2::new(column as f32 + shift, row as f32) * gap;
            let far = place.distance(moon);
            let light = (0.42 - place.y * 0.055).clamp(0.05, 1.0) + 0.75 * (-far * 0.28).exp();
            let color = ramp(&[[12, 18, 48], [28, 48, 100], [74, 108, 168]], light * 0.8);
            dots.push(dot(place.extend(0.0), gap * (0.2 + 0.8 * light).min(1.0), color, Vec3::Z));
        }
    }
    let mut rng = Rng::new(12);
    for _ in 0..90 {
        let place = Vec2::new(rng.range(-14.0, 14.0), rng.range(-2.0, 8.0));
        if place.distance(moon) > 2.4 {
            let star = dot(place.extend(0.1), rng.range(0.05, 0.16), [226, 236, 255], Vec3::Z);
            dots.push(star.with_material(1).with_shape(Shape::Star));
        }
    }
    let fine = 0.1;
    for row in -16..=16 {
        for column in -16..=16 {
            let place = Vec2::new(column as f32, row as f32) * fine;
            let far = place.length();
            if far < 1.5 {
                let crater = fbm(place.extend(2.0) * 1.3, 3, 6);
                let color = mix([255, 244, 214], [176, 180, 200], crater * 1.8 + 0.1);
                let size = fine * (1.02 - 0.35 * (far / 1.5).powi(6) - 0.25 * crater.max(0.0));
                dots.push(dot((moon + place).extend(0.2), size, color, Vec3::Z).with_material(1));
            }
        }
    }
    let unlit = Material { lit: false, ..matte("ciel") };
    model(vec![unlit, glowing("astres", 0.35)], dots)
}

/// Dessin où chaque lettre est un point. La première ligne est en haut, le milieu du bas à
/// l'origine.
fn stitch(rows: &[&str], gap: f32, color: impl Fn(char) -> Option<[u8; 3]>) -> Vec<Dot> {
    let width = rows.iter().map(|row| row.len()).max().unwrap_or(0) as f32;
    let half = Vec2::new(width, rows.len() as f32) * 0.5;
    let mut dots = Vec::new();
    for (row, line) in rows.iter().rev().enumerate() {
        for (column, letter) in line.chars().enumerate() {
            let Some(color) = color(letter) else { continue };
            let spot = Vec2::new(column as f32 + 0.5, row as f32 + 0.5);
            let bulge = (spot - half) / half.max_element();
            let place = (spot - Vec2::X * half.x) * gap;
            dots.push(dot(place.extend(0.0), gap * 1.08, color, (bulge * 0.9).extend(0.75)));
        }
    }
    dots
}

pub const STITCH: f32 = 0.085;
/// Place de la lueur au bout de l'antenne, regard vers la droite.
pub const BULB: Vec2 = Vec2::new(0.42, 1.2);

const HOOD: [&str; 11] = [
    "....ccc....",
    "..cchhhcc..",
    ".cchhhhhhc.",
    ".chhfffffhc",
    "cchffffffhc",
    "cchffffffhc",
    "cchffffffhc",
    ".cchfffffhc",
    ".cccccccccc",
    "..mcccccmc.",
    "..mmcccmm..",
];

/// Le petit être à capuche. Ses groupes : corps, yeux, deux pieds et l'antenne.
pub fn hero(is_mirrored: bool) -> Model {
    let mut body = stitch(&HOOD, STITCH, |letter| match letter {
        'c' => Some([92, 62, 148]),
        'h' => Some([146, 100, 204]),
        'm' => Some([64, 42, 112]),
        'f' => Some([255, 222, 184]),
        _ => None,
    });
    let lift = |dots: &mut Vec<Dot>, by: Vec3, group: u16| {
        for dot in dots {
            dot.position = (Vec3::from(dot.position) + by).into();
            dot.group = group;
        }
    };
    lift(&mut body, Vec3::Y * 0.12, 1);
    let mut dots = backed(body, [52, 34, 92], 0);
    for side in [0.02, 0.22] {
        let mut eye = stitch(&["k", "k"], STITCH, |_| Some([44, 24, 60]));
        lift(&mut eye, Vec3::new(side, 0.54, 0.06), 2);
        dots.append(&mut eye);
    }
    for (group, side) in [(3, -0.2), (4, 0.17)] {
        let mut foot = stitch(&["bbb", "bbbb"], STITCH, |_| Some([232, 124, 84]));
        lift(&mut foot, Vec3::new(side, 0.0, 0.03), group);
        dots.extend(backed(foot, [120, 56, 50], 0));
    }
    for step in 0..7 {
        let along = step as f32 / 6.0;
        let place = Vec2::new(-0.02, 1.02).lerp(BULB, along) + Vec2::Y * 0.16 * (along * PI).sin();
        let stalk = dot(place.extend(0.02), 0.06, [146, 100, 204], Vec3::new(-0.3, 0.3, 1.0));
        dots.push(stalk.with_group(5));
    }
    for turn in 0..7 {
        let around = if turn == 0 { Vec2::ZERO } else { Vec2::from_angle(turn as f32) * 0.075 };
        let bulb = dot((BULB + around).extend(0.04), 0.1, [255, 226, 130], Vec3::Z);
        dots.push(bulb.with_group(5).with_material(1));
    }
    let pivots = [Vec2::ZERO, Vec2::ZERO, Vec2::new(0.2, 0.58), Vec2::new(-0.2, 0.2)];
    let pivots = pivots.into_iter().chain([Vec2::new(0.17, 0.2), Vec2::new(-0.02, 1.0)]);
    let names = ["racine", "corps", "yeux", "pied arrière", "pied avant", "antenne"];
    let mut groups: Vec<Group> = pivots
        .zip(names)
        .map(|(pivot, name)| Group {
            pivot: pivot.extend(0.0).into(),
            parent: (name != "racine").then_some(0),
            ..Group::new(name)
        })
        .collect();
    groups[2].parent = Some(1);
    groups[5].parent = Some(1);
    if is_mirrored {
        groups.iter_mut().for_each(|group| group.pivot[0] *= -1.0);
        for dot in &mut dots {
            dot.position[0] *= -1.0;
            let normal = dot.normal().map_or(Vec3::Z, Vec3::from);
            *dot = dot.with_normal((normal * Vec3::new(-1.0, 1.0, 1.0)).into());
        }
    }
    Model { groups, ..model(vec![matte("hermine"), glowing("lueur", 5.0)], dots) }
}

/// Une ombre : un tas de nuit avec deux yeux.
pub fn shade() -> Model {
    let rows = [
        "....ddd....",
        "..ddddddd..",
        ".ddddddddd.",
        ".dewdddewd.",
        "ddewdddewdd",
        "ddddddddddd",
        "ddddddddddd",
        "dd.ddd.dddd",
        "d...d...dd.",
    ];
    let mut dots = stitch(&rows, 0.09, |letter| match letter {
        'd' => Some([70, 48, 116]),
        _ => None,
    });
    dots = backed(dots, [24, 14, 44], 0);
    let eyes = stitch(&rows, 0.09, |letter| match letter {
        'e' => Some([255, 110, 130]),
        'w' => Some([255, 190, 170]),
        _ => None,
    });
    dots.extend(eyes.into_iter().map(|eye| eye.with_material(1)));
    model(vec![matte("ombre"), glowing("yeux", 2.4)], dots)
}

/// Champignon rebondissant, large d'une case et demie.
pub fn mushroom() -> Model {
    let rows = [
        "......rrrrrr......",
        "...rrrrwwrrrrrr...",
        "..rrwrrwwrrrrwrr..",
        ".rrrrrrrrrrwrrrrr.",
        "rrrwwrrrrrrrrrwwrr",
        "rrrrrrrrrrrrrrrrrr",
        "..pppppppppppppp..",
        "......pppppp......",
        "......qppppp......",
        "......qppppp......",
        ".....qqpppppp.....",
    ];
    let dots = stitch(&rows, 0.085, |letter| match letter {
        'r' => Some([232, 86, 74]),
        'w' => Some([255, 236, 214]),
        'p' => Some([240, 216, 190]),
        'q' => Some([190, 160, 150]),
        _ => None,
    });
    model(vec![matte("champignon")], backed(dots, [110, 50, 60], 0))
}

/// Fleur-lanterne, éteinte ou allumée. Sa clochette pend à [`BELL`].
pub const BELL: Vec3 = Vec3::new(0.34, 1.62, 0.0);

pub fn lantern(is_lit: bool) -> Model {
    let mut dots = Vec::new();
    for step in 0..=22 {
        let along = step as f32 / 22.0;
        let bend = Vec2::new(0.34 * along.powi(3), 1.98 * (along * 1.75).sin().max(0.0));
        dots.push(dot(
            bend.extend(0.0),
            0.12 - 0.04 * along,
            [70, 140, 110],
            Vec3::new(-0.4, 0.2, 1.0),
        ));
    }
    for (side, height) in [(-1.0, 0.3), (1.0, 0.55)] {
        for step in 1..=6 {
            let along = step as f32 / 6.0;
            let place = Vec3::new(side * along * 0.42, height + 0.22 * (along * 2.4).sin(), 0.03);
            dots.push(dot(
                place,
                0.13 * (1.15 - along * 0.6),
                [94, 178, 128],
                Vec3::new(0.0, 0.6, 1.0),
            ));
        }
    }
    let bell = ["..gg..", ".gggg.", "gggggg", "gggggg", "gggggg", "g.gg.g"];
    let color = if is_lit { [255, 196, 96] } else { [134, 144, 184] };
    for mut petal in stitch(&bell, 0.095, |letter| (letter == 'g').then_some(color)) {
        let place = Vec3::from(petal.position) + BELL - Vec3::Y * 0.28 + Vec3::Z * 0.06;
        petal.position = place.into();
        dots.push(petal.with_material(1));
    }
    let bell = if is_lit { glowing("clochette", 2.6) } else { matte("clochette") };
    model(vec![matte("tige"), bell], dots)
}

/// Passerelle d'une case, que l'on traverse par en dessous.
pub fn plank(seed: u32) -> Model {
    let mut dots = Vec::new();
    for row in 0..3 {
        for column in 0..FINE {
            let grain = unit(hash(column as u32 / 3 + row as u32 * 5 + seed * 11));
            let place = Vec3::new(column as f32 + 0.5 - FINE as f32 * 0.5, -0.5 - row as f32, 0.0);
            let color = ramp(&[[82, 56, 66], [138, 94, 84], [190, 140, 104]], grain);
            let color = if row == 2 { mix(color, [40, 28, 48], 0.6) } else { color };
            let tilt = Vec3::new(0.0, 0.6 - row as f32 * 0.6, 1.0);
            dots.push(dot(place * GAP, GAP * 1.04, color, tilt));
        }
    }
    model(vec![matte("planche")], backed(dots, [44, 30, 44], 0))
}

/// Radeau de feuilles, centré sur l'origine.
pub fn raft() -> Model {
    let half = RAFT.truncate() * 0.5;
    let (columns, rows) = ((RAFT.x / GAP) as i32, (RAFT.y / GAP) as i32 + 1);
    let mut dots = Vec::new();
    for column in 0..columns {
        let x = (column as f32 + 0.5) * GAP - half.x;
        let round = (1.0 - (x / half.x).powi(4)).max(0.0);
        for row in 0..rows {
            let y = half.y - (row as f32 + 0.5) * GAP;
            if (row as f32) < 1.0 + round * (rows - 1) as f32 {
                let vein = if row == 0 || column % 5 == 2 { 0.9 } else { 0.35 };
                let grain = unit(hash(column as u32 ^ hash(row as u32)));
                let tilt = Vec3::new(x / half.x * 0.4, 0.6 - row as f32 * 0.4, 1.0);
                let color = ramp(&MOSS, vein * 0.8 + 0.2 * grain);
                dots.push(dot(Vec3::new(x, y, 0.0), GAP * 1.05, color, tilt));
            }
        }
    }
    model(vec![matte("radeau")], backed(dots, [16, 48, 52], 0))
}

/// Caisse d'une case, centrée sur l'origine.
pub fn crate_model() -> Model {
    let mut dots = Vec::new();
    for y in 0..FINE {
        for x in 0..FINE {
            let edge = x.min(y).min(FINE - 1 - x).min(FINE - 1 - y);
            let is_brace = x == y || x == FINE - 1 - y;
            let color = match (edge, is_brace) {
                (0, _) => [222, 168, 112],
                (_, true) => [196, 140, 96],
                _ => [124, 82, 78],
            };
            let place =
                Vec3::new(x as f32 + 0.5, y as f32 + 0.5, 0.0) * GAP - Vec3::new(0.5, 0.5, 0.0);
            let size = GAP * if edge == 0 || is_brace { 1.05 } else { 0.9 };
            dots.push(dot(place * 0.96, size, color, (place.truncate() * 0.7).extend(1.0)));
        }
    }
    model(vec![matte("caisse")], backed(dots, [66, 42, 48], 0))
}

/// Grand arbre : son tronc, son feuillage, et les places où se posent les lucioles.
pub fn great_tree() -> (Model, Vec<Vec3>) {
    let mut dots = Vec::new();
    let heart = Vec2::new(0.0, 7.0);
    let branches = [(0.0, 0.0), (-2.6, 1.3), (2.7, 1.5), (-1.4, 2.6), (1.5, 2.8)];
    let gap = 0.13;
    let fits = |place: Vec2| {
        let sway = 0.25 * (place.y * 0.7).sin();
        let trunk = 0.62 + 0.9 * (-place.y * 1.1).exp() - 0.045 * place.y;
        let mut inside = if place.y < 7.0 { trunk - (place.x - sway).abs() } else { -1.0 };
        for (x, rise) in branches {
            let (from, to) = (Vec2::new(0.1, 3.6), heart + Vec2::new(x, rise - 0.6));
            let along =
                ((place - from).dot(to - from) / (to - from).length_squared()).clamp(0.0, 1.0);
            inside = inside.max(0.32 - 0.2 * along - place.distance(from.lerp(to, along)));
        }
        inside
    };
    let crowns =
        [(0.0, 2.0, 2.5), (-2.7, 0.8, 1.9), (2.8, 0.9, 2.0), (-1.4, 3.0, 1.7), (1.6, 3.1, 1.7)];
    let leafy = |place: Vec2| {
        let lump = 0.5 * fbm(place.extend(0.0) * 1.1, 3, 14);
        let round = |(x, y, radius): (f32, f32, f32)| {
            radius + lump - place.distance(heart + Vec2::new(x, y))
        };
        crowns.into_iter().map(round).fold(f32::MIN, f32::max)
    };
    for row in 0..100 {
        for column in -46..=46 {
            let place = Vec2::new(column as f32, row as f32 + 0.5) * gap;
            let grain = unit(hash(column as u32 ^ hash(row as u32 + 900)));
            let wood = fits(place);
            if wood > 0.0 {
                let bark = fbm(Vec3::new(place.x * 3.0, place.y * 0.6, 0.0), 2, 2) * 0.6;
                let color = ramp(&[[58, 44, 78], [104, 76, 104], [160, 122, 128]], 0.45 + bark);
                let tilt = Vec3::new(place.x.signum() * (0.8 - wood * 2.0).max(0.0), 0.0, 1.0);
                dots.push(dot(place.extend(0.0), gap * 1.05, color, tilt));
            }
            let crown = leafy(place);
            if crown > 0.0 {
                let light = 0.2 + 0.35 * (place.y - 6.0) / 6.0 + 0.5 * (grain - 0.5);
                let light = light + 0.5 * fbm(place.extend(5.0) * 1.6, 2, 3);
                let color =
                    ramp(&[[22, 78, 84], [48, 140, 110], [128, 206, 130], [226, 246, 170]], light);
                let size = gap * (1.12 - 0.5 * (1.0 - crown * 2.5).max(0.0)) * (0.85 + 0.3 * grain);
                let tilt = Vec3::new(place.x * 0.12, (place.y - 9.0) * 0.16, 1.0);
                let leaf = dot(place.extend(0.25 + 0.2 * grain), size, color, tilt);
                dots.push(leaf.with_material(1));
            }
        }
    }
    let mut rng = Rng::new(31);
    let mut perches: Vec<Vec3> = Vec::new();
    while perches.len() < 40 {
        let place = heart + Vec2::new(rng.range(-4.6, 4.7), rng.range(-1.0, 4.6));
        let is_alone = perches.iter().all(|perch| perch.truncate().distance(place) > 0.75);
        if leafy(place) > 0.35 && is_alone {
            perches.push(place.extend(0.8));
        }
    }
    let leaves = Material { motion: Motion::Sway, motion_strength: 0.12, ..matte("feuilles") };
    let (crown, wood): (Vec<Dot>, Vec<Dot>) = dots.into_iter().partition(|dot| dot.material == 1);
    let shade = |leaf: &Dot| {
        let place = Vec3::new(leaf.position[0], leaf.position[1], 0.2);
        dot(place, gap * 1.1, [14, 44, 54], Vec3::Z).with_shape(Shape::Square)
    };
    let mut dots = backed(wood, [30, 24, 48], 0);
    // Le bord du feuillage reste ajouré.
    dots.extend(crown.iter().filter(|leaf| leaf.size > gap * 0.75).map(shade));
    dots.extend(crown);
    (model(vec![matte("écorce"), leaves], dots), perches)
}
