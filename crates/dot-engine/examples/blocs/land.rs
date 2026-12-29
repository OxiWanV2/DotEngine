//! L'archipel : ses blocs et la façon dont il se fabrique.

use dot_engine::core::noise::fbm;
use dot_engine::core::rng::{hash, unit};
use dot_engine::format::{CustomShape, Facing, Motion};
use dot_engine::nature::{glyphs, relief};
use dot_engine::prelude::*;
use dot_engine::voxel::{AIR, SIDE};

pub const STONE: u8 = 1;
pub const SLATE: u8 = 2;
pub const DIRT: u8 = 3;
pub const GRASS: u8 = 4;
pub const SAND: u8 = 5;
pub const SNOW: u8 = 6;
pub const LOG: u8 = 7;
pub const LEAVES: u8 = 8;
pub const NEEDLES: u8 = 9;
pub const PLANKS: u8 = 10;
pub const BRICKS: u8 = 11;
pub const COBBLE: u8 = 12;
pub const GLASS: u8 = 13;
pub const LANTERN: u8 = 14;
pub const CRYSTAL: u8 = 15;
pub const COPPER: u8 = 16;
pub const WATER: u8 = 17;
pub const TUFT: u8 = 18;
pub const POPPY: u8 = 19;
pub const BELL: u8 = 20;
pub const BASE: u8 = 21;

/// Blocs que le joueur peut poser.
pub const POUCH: [u8; 14] = [
    PLANKS, BRICKS, COBBLE, GLASS, LANTERN, LOG, LEAVES, STONE, GRASS, COPPER, SAND, SNOW, CRYSTAL,
    POPPY,
];

pub const BOTTOM: i32 = -64;
const TOP: i32 = 128;
const SEED: u32 = 20;

/// Toutes les textures ont seize carrés par bloc. `u` et `v` suivent la face vue.
const FACE: &str = "
let q = floor(p * 16) + 0.5
let up = step(0.5, abs(n.y))
let u = mix(mix(p.x, p.z, abs(n.x)), p.x, up)
let v = mix(p.y, p.z, up)
let grit = patches(q * 0.37)
";

const STONE_RULE: &str = "
let bed = noise(q * vec(0.1, 0.26, 0.1), 3)
color = ramp(0.3 * grit + 0.7 * bed, #55595e, #72777c, #8c9195, #a8abac)
height = 0.02 * bed
roughness = 0.9";

const SLATE_RULE: &str = "
let bed = noise(q * vec(0.07, 0.6, 0.07), 2)
color = ramp(0.25 * grit + 0.75 * bed, #26292f, #363a42, #474c56, #5b616b)
height = 0.025 * bed
roughness = 0.8";

const DIRT_RULE: &str = "
let clod = noise(q * 0.45, 2)
color = ramp(0.55 * grit + 0.45 * clod, #46301f, #5f432b, #785639, #8d6a48)
roughness = 0.97";

const GRASS_RULE: &str = "
let clod = noise(q * 0.45, 2)
let soil = ramp(0.55 * grit + 0.45 * clod, #46301f, #5f432b, #785639, #8d6a48)
let field = noise(p * 0.11, 2)
let blade = 0.45 * grit + 0.35 * clod + 0.3 * field
let green = ramp(blade, #38551f, #4c6f28, #648736, #84a048)
let fringe = 0.72 + 0.2 * patches(vec(q.x, 3, q.z) * 0.71)
color = mix(soil, green, max(step(0.5, n.y), step(fringe, fract(p.y)) * step(-0.5, n.y)))
height = 0.012 * grit
roughness = 0.95";

const SAND_RULE: &str = "
let dune = noise(q * vec(0.05, 0.3, 0.12), 2)
color = ramp(0.5 * grit + 0.5 * dune, #b79c6a, #cbb27f, #dbc693, #e7d6a9)
roughness = 0.96";

const SNOW_RULE: &str = "
let drift = noise(q * 0.09, 2)
color = ramp(0.35 * grit + 0.65 * drift, #cfdce8, #e2ebf3, #f3f8fc)
roughness = 0.75";

const LOG_RULE: &str = "
let side = abs(fract(p) - 0.5)
let ring = floor(max(side.x, side.z) * 16)
let bark = noise(vec(floor(u * 16) * 0.9, floor(v * 16) * 0.13, 0.5), 2)
let rings = mix(#a98250, #c9a56e, mod(ring, 2)) * (0.9 + 0.2 * grit)
let trunk = ramp(0.75 * bark + 0.25 * grit, #33241a, #4b3626, #654a34, #7d6146)
color = mix(trunk, mix(rings, #4b3626, step(6.5, ring)), up)
height = 0.03 * bark * (1 - up)
roughness = 0.92";

const LEAVES_RULE: &str = "
let bunch = noise(q * 0.3, 2)
color = ramp(0.5 * grit + 0.5 * bunch, #22401a, #37602a, #53813a, #719c4a)
density = step(0.26, patches(q * 1.31))
roughness = 0.85
translucency = 0.35";

const NEEDLES_RULE: &str = "
let bunch = noise(q * vec(0.3, 0.5, 0.3), 2)
color = ramp(0.5 * grit + 0.5 * bunch, #14291d, #21402c, #31563b, #47704d)
density = step(0.22, patches(q * vec(1.31, 0.9, 1.31)))
roughness = 0.85
translucency = 0.2";

const PLANKS_RULE: &str = "
let row = floor(v * 4)
let gap = max(step(fract(v * 4), 0.25), step(fract(u * 0.5 + 0.37 * row), 0.032))
let grain = noise(vec(floor(u * 16) * 0.12, floor(v * 16) * 1.3, row), 2)
color = ramp(0.8 * grain + 0.2 * grit, #7f5930, #a07543, #bd975a, #cfae74) * (1 - 0.42 * gap)
height = 0.01 * grain - 0.02 * gap
roughness = 0.7";

const BRICKS_RULE: &str = "
let row = floor(v * 4)
let brick = floor(u * 2 + 0.5 * mod(row, 2))
let joint = max(step(fract(v * 4), 0.25), step(fract(u * 2 + 0.5 * mod(row, 2)), 0.125))
let tone = patches(vec(brick, row, 0.5) * 1.7)
color = mix(ramp(0.7 * tone + 0.3 * grit, #6d3224, #8d4530, #a55b40, #b97355), #b5aa9b, joint)
height = -0.03 * joint
roughness = 0.88";

const COBBLE_RULE: &str = "
let joint = step(edges(q * 0.19), 0.11)
let tone = patches(q * 0.19)
color = mix(ramp(0.7 * tone + 0.3 * grit, #5b5d5e, #797b7a, #979791), #3b3c3b, joint)
height = -0.04 * joint
roughness = 0.9";

const GLASS_RULE: &str = "
let side = abs(fract(vec(u, v, 0)) - 0.5)
let rim = step(0.43, max(side.x, side.y))
let glint = step(0.86, fract(u + v)) * step(0.2, fract(u))
color = mix(#c6e2ee, #eef7fb, rim)
density = max(rim, 0.35 * glint)
roughness = 0.05";

const LANTERN_RULE: &str = "
let side = abs(fract(vec(u, v, 0)) - 0.5)
let rim = step(0.37, max(side.x, side.y))
let bar = step(min(side.x, side.y), 0.063)
let frame = max(rim, bar)
let flame = 1 - length(side) * 0.7
color = mix(#ffc46b * flame, #352519 * (0.8 + 0.4 * grit), frame)
emission = 10 * flame * (1 - frame)
roughness = 0.6";

const CRYSTAL_RULE: &str = "
let facet = patches(q * 0.23)
let vein = step(edges(q * 0.23), 0.12)
color = mix(ramp(0.8 * facet + 0.2 * grit, #145a78, #2c9ab4, #79dce4), #d6fbff, vein)
emission = 0.7 + 2.6 * facet * facet + 2 * vein
roughness = 0.2";

const COPPER_RULE: &str = "
let side = abs(fract(vec(u, v, 0)) - 0.5)
let seam = step(0.43, max(side.x, side.y))
let rivet = step(0.3, min(side.x, side.y)) * (1 - step(0.37, min(side.x, side.y)))
let age = smoothstep(0.52, 0.72, noise(p * 1.7 + 9, 3) + 0.1 * grit)
let clean = ramp(0.7 * noise(q * 0.2, 2) + 0.3 * grit, #9a5432, #c4764a, #dd9868)
color = mix(clean, #4f8f7c * (0.8 + 0.4 * grit), age) * (1 - 0.35 * seam + 0.25 * rivet)
height = 0.03 * rivet - 0.02 * seam
metallic = 0.9 * (1 - age)
roughness = 0.34 + 0.45 * age";

const BASE_RULE: &str = "
color = ramp(grit, #101114, #1b1d22, #2a2d34)
roughness = 0.95";

pub fn kinds() -> Vec<Kind> {
    let cube = |name: &str, rule: &str| Kind::cube(name, format!("{FACE}{rule}"));
    vec![
        cube("pierre", STONE_RULE),
        cube("ardoise", SLATE_RULE),
        cube("terre", DIRT_RULE),
        cube("herbe", GRASS_RULE),
        cube("sable", SAND_RULE),
        cube("neige", SNOW_RULE),
        cube("bûche", LOG_RULE),
        cube("feuilles", LEAVES_RULE).leafy(),
        cube("aiguilles", NEEDLES_RULE).leafy(),
        cube("planches", PLANKS_RULE),
        cube("briques", BRICKS_RULE),
        cube("pavés", COBBLE_RULE),
        cube("verre", GLASS_RULE).glassy(),
        cube("lanterne", LANTERN_RULE).glowing(Vec3::new(1.0, 0.62, 0.28), 7.0, 14.0),
        cube("cristal", CRYSTAL_RULE).glowing(Vec3::new(0.3, 0.85, 1.0), 3.0, 9.0),
        cube("cuivre", COPPER_RULE),
        Kind::water("eau"),
        Kind::plant("touffe", tuft()),
        Kind::plant("coquelicot", flower([196, 44, 30], glyphs::blossom(5))),
        Kind::plant("campanule", flower([96, 92, 205], glyphs::blossom(6))),
        cube("socle", BASE_RULE),
    ]
}

fn blades(name: &str) -> Material {
    Material {
        roughness: 0.9,
        translucency: 0.5,
        facing: Facing::Upright,
        motion: Motion::Sway,
        motion_strength: 0.09,
        solid: false,
        ..Material::new(name)
    }
}

const FIRST_SHAPE: u8 = dot_engine::format::FIRST_CUSTOM_SHAPE;

fn tuft() -> Model {
    let dots = [(-0.16, 0.1, 0.62), (0.17, 0.12, 0.7), (0.02, -0.17, 0.55)].map(|(x, z, size)| {
        let dot = Dot::new([x, size * 0.48, z], size, [98, 134, 52, 255]);
        Dot { shape: FIRST_SHAPE, ..dot.with_normal([0.0, 1.0, 0.0]) }
    });
    Model {
        materials: vec![blades("brins")],
        shapes: vec![glyphs::tuft(9, 0.085, 4)],
        ..Model::from_dots(dots.to_vec())
    }
}

fn flower(petals: [u8; 3], corolla: CustomShape) -> Model {
    let [red, green, blue] = petals;
    let up = [0.0, 1.0, 0.0];
    let stem = Dot::new([0.0, 0.24, 0.0], 0.5, [84, 122, 50, 255]).with_normal(up);
    let head = Dot::new([0.0, 0.5, 0.0], 0.27, [red, green, blue, 255]).with_normal(up);
    let heart = Dot::new([0.0, 0.51, 0.01], 0.08, [240, 200, 90, 255]).with_normal(up);
    let facing = Material { facing: Facing::Camera, ..blades("pétales") };
    Model {
        materials: vec![blades("tige"), facing],
        shapes: vec![glyphs::tuft(4, 0.08, 9), corolla],
        ..Model::from_dots(vec![
            Dot { shape: FIRST_SHAPE, ..stem },
            Dot { shape: FIRST_SHAPE + 1, ..head.with_material(1) },
            heart.with_material(1),
        ])
    }
}

pub fn is_plant(kind: u8) -> bool {
    matches!(kind, TUFT | POPPY | BELL)
}

fn dice(x: i32, z: i32, salt: u32) -> f32 {
    unit(hash(hash(hash(x as u32) ^ z as u32) ^ salt))
}

/// Hauteur du sol, en blocs au-dessus de la mer.
pub fn height(x: i32, z: i32) -> i32 {
    let place = DVec2::new(f64::from(x), f64::from(z));
    let land = relief::rolling(place / 260.0, 3, SEED);
    let hills = relief::rolling(place / 90.0, 4, SEED + 1);
    let inland = ((land - 0.02) * 3.0).clamp(0.0, 1.0);
    let ridge = relief::ridged(place / 520.0, 5, SEED + 2);
    let peaks = (ridge - 0.3).max(0.0) * 150.0 * inland * inland;
    (land * 46.0 - 1.0 + hills * (2.5 + 9.0 * inland) + peaks).round() as i32
}

/// Bruit du sous-sol, calculé un bloc sur quatre puis adouci entre les mesures.
struct Caves {
    values: Vec<[f32; 2]>,
}

const STEP: i32 = 4;
const COUNT: i32 = SIDE / STEP + 1;

impl Caves {
    fn new(low: IVec3) -> Self {
        let values = (0..COUNT.pow(3)).map(|index| {
            let inside = IVec3::new(index % COUNT, index / COUNT % COUNT, index / COUNT / COUNT);
            let place = (low + inside * STEP).as_vec3() * Vec3::new(1.0, 1.6, 1.0) / 38.0;
            [SEED + 7, SEED + 8].map(|seed| fbm(place, 3, seed))
        });
        Self { values: values.collect() }
    }

    /// Vrai dans une galerie : là où deux bruits s'annulent ensemble.
    fn is_open(&self, inside: IVec3, width: f32) -> bool {
        let (corner, share) = (inside / STEP, (inside % STEP).as_vec3() / STEP as f32);
        let mut mixed = [0.0; 2];
        for index in 0..8 {
            let side = IVec3::new(index & 1, index >> 1 & 1, index >> 2);
            let at = corner + side;
            let near = Vec3::ONE - (side.as_vec3() - share).abs();
            let values = self.values[(at.x + at.y * COUNT + at.z * COUNT * COUNT) as usize];
            mixed = [0, 1].map(|part| mixed[part] + values[part] * near.element_product());
        }
        mixed[0] * mixed[0] + mixed[1] * mixed[1] < width * width
    }
}

/// Sorte d'un bloc du sol, d'après sa profondeur.
fn soil(y: i32, ground: i32, snow: i32) -> u8 {
    let depth = ground - 1 - y;
    match depth {
        _ if y < BOTTOM + 2 => BASE,
        _ if y < -22 => SLATE,
        0..4 if ground < 3 => SAND,
        0..2 if ground > snow => SNOW,
        _ if ground > snow - 14 => STONE,
        0 => GRASS,
        depth if depth < 4 => DIRT,
        _ => STONE,
    }
}

fn snow_line(x: i32, z: i32) -> i32 {
    58 + (dice(x, z, 1) * 5.0) as i32
}

pub fn archipelago(chunk: &mut Chunk) {
    let low = chunk.low();
    let mut caves = None;
    for (x, z) in chunk.columns() {
        let ground = height(x, z);
        let snow = snow_line(x, z);
        if low.y >= ground.max(0) + 2 {
            continue;
        }
        for y in low.y..(low.y + SIDE).min(ground) {
            // Sous la mer, le plafond reste épais : l'eau ne coule pas dans les galeries.
            let roof = if ground < 4 { 6 } else { 0 };
            let width = 0.075 + 0.05 * (-f32::from(y as i16) / 60.0).clamp(0.0, 1.0);
            let is_deep = y >= BOTTOM + 3 && ground - y > roof;
            let caves = caves.get_or_insert_with(|| Caves::new(low));
            if !(is_deep && caves.is_open(IVec3::new(x, y, z) - low, width)) {
                chunk.set(IVec3::new(x, y, z), soil(y, ground, snow));
            } else if dice(x, z ^ y << 12, 2) < 0.004 && y < ground - 8 {
                chunk.set(IVec3::new(x, y, z), CRYSTAL);
            }
        }
        chunk.fill_column(x, z, ground, 0, WATER);
        let spot = IVec3::new(x, ground, z);
        let is_meadow = (3..snow - 14).contains(&ground);
        if is_meadow && chunk.get(spot - IVec3::Y) == GRASS {
            let field = relief::rolling(DVec2::new(f64::from(x), f64::from(z)) / 40.0, 2, 40);
            let plant = match dice(x, z, 3) {
                chance if chance < 0.10 + 0.22 * field => TUFT,
                chance if chance > 0.985 && field > 0.0 => POPPY,
                chance if chance > 0.985 => BELL,
                _ => AIR,
            };
            chunk.put(spot, plant);
        }
    }
    if low.y < TOP && low.y + SIDE > 0 {
        plant_trees(chunk);
    }
}

/// Un arbre au plus par carré de `GROVE` blocs. Chaque morceau replante ceux qui le touchent.
const GROVE: i32 = 6;
const WIDEST: i32 = 4;

fn plant_trees(chunk: &mut Chunk) {
    let low = chunk.low();
    let range = |low: i32| (low - WIDEST).div_euclid(GROVE)..=(low + SIDE + WIDEST) / GROVE;
    for cell_z in range(low.z) {
        for cell_x in range(low.x) {
            let pick = |salt| (dice(cell_x, cell_z, salt) * (GROVE - 1) as f32) as i32;
            let (x, z) = (cell_x * GROVE + pick(10), cell_z * GROVE + pick(11));
            let ground = height(x, z);
            let place = DVec2::new(f64::from(x), f64::from(z));
            let forest = relief::rolling(place / 130.0, 3, SEED + 5) + 0.1;
            let is_fertile = (4..snow_line(x, z) - 10).contains(&ground);
            let foot = IVec3::new(x, ground, z);
            if !is_fertile || dice(cell_x, cell_z, 12) > forest * 1.6 {
                continue;
            }
            let size = dice(cell_x, cell_z, 13);
            if f32::from(ground as i16) + size * 14.0 > 30.0 {
                pine(chunk, foot, size);
            } else {
                oak(chunk, foot, size);
            }
        }
    }
}

fn trunk(chunk: &mut Chunk, foot: IVec3, height: i32) {
    if chunk.get(foot - IVec3::Y) == GRASS {
        chunk.set(foot - IVec3::Y, DIRT);
    }
    chunk.fill_column(foot.x, foot.z, foot.y, foot.y + height, LOG);
}

fn oak(chunk: &mut Chunk, foot: IVec3, size: f32) {
    let height = 4 + (size * 4.0) as i32;
    trunk(chunk, foot, height);
    let heart = foot + IVec3::Y * height;
    let radius = 2.3 + size * 1.4;
    for y in -2..=WIDEST {
        for z in -WIDEST..=WIDEST {
            for x in -WIDEST..=WIDEST {
                let offset = IVec3::new(x, y, z);
                let ragged = dice(heart.x + x, heart.z + z, 20 + y as u32 % 16) * 0.9;
                let reach = (offset.as_vec3() * Vec3::new(1.0, 1.25, 1.0)).length();
                if reach + ragged < radius + 0.4 {
                    chunk.put(heart + offset, LEAVES);
                }
            }
        }
    }
}

fn pine(chunk: &mut Chunk, foot: IVec3, size: f32) {
    let height = 8 + (size * 7.0) as i32;
    trunk(chunk, foot, height - 2);
    for y in 2..=height + 1 {
        // Des étages qui s'évasent, de plus en plus étroits vers la cime.
        let share = (height + 1 - y) as f32 / height as f32;
        let tier = (y % 3) as f32 * 0.75;
        let radius = (0.4 + share * 3.6 - tier).max(0.6).min(WIDEST as f32);
        let reach = radius.ceil() as i32;
        for z in -reach..=reach {
            for x in -reach..=reach {
                if ((x * x + z * z) as f32) < radius * radius + 0.4 {
                    chunk.put(foot + IVec3::new(x, y, z), NEEDLES);
                }
            }
        }
    }
}
