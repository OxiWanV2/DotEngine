//! La cabane du départ : elle regarde la baie, au bout d'un ponton.

use dot_engine::core::rng::{hash, unit};
use dot_engine::prelude::*;
use dot_engine::voxel::AIR;

use crate::land::{
    self, BRICKS, COBBLE, COPPER, GLASS, GRASS, LANTERN, LEAVES, LOG, PLANKS, POPPY, WATER,
};

/// Bout du ponton, là où l'on arrive, le regard vers la cabane.
pub const LANDING: DVec3 = DVec3::new(-232.5, 1.0, -30.5);
pub const GAZE: f32 = -1.45;

const LOW: IVec3 = IVec3::new(-200, 3, -35);
const HIGH: IVec3 = IVec3::new(-191, 7, -26);
const PORCH: i32 = LOW.x - 3;
const PIER: i32 = -31;

struct Builder<'a>(&'a Volume);

impl Builder<'_> {
    fn set(&self, x: i32, y: i32, z: i32, kind: u8) {
        self.0.set(IVec3::new(x, y, z), kind);
    }

    fn fill(&self, low: IVec3, high: IVec3, kind: u8) {
        for y in low.y..=high.y {
            for z in low.z..=high.z {
                (low.x..=high.x).for_each(|x| self.set(x, y, z, kind));
            }
        }
    }

    /// Pose une colonne qui descend jusqu'au sol, ou jusqu'au fond de l'eau.
    fn stand(&self, x: i32, top: i32, z: i32, kind: u8) {
        for y in (land::BOTTOM..=top).rev() {
            let below = self.0.get(IVec3::new(x, y, z));
            let is_free = below == AIR || below == WATER || land::is_plant(below);
            if y < top && !is_free {
                return;
            }
            self.set(x, y, z, kind);
        }
    }
}

pub fn build(volume: &Volume) {
    let builder = Builder(volume);
    clear_site(&builder);
    raise_walls(&builder);
    lay_roof(&builder);
    furnish(&builder);
    open_porch(&builder);
    drive_pier(&builder);
}

/// Dégage la colline et pose la cabane sur un socle de pavés.
fn clear_site(builder: &Builder) {
    let (low, high) = (LOW - IVec3::new(4, -1, 2), HIGH + IVec3::new(3, 14, 2));
    builder.fill(low, high, AIR);
    for z in LOW.z..=HIGH.z {
        for x in LOW.x..=HIGH.x {
            builder.stand(x, LOW.y - 1, z, COBBLE);
            builder.set(x, LOW.y, z, PLANKS);
        }
    }
    for z in low.z..=high.z {
        for x in HIGH.x + 1..=high.x {
            builder.set(x, LOW.y, z, GRASS);
        }
    }
}

fn raise_walls(builder: &Builder) {
    let floor = LOW + IVec3::Y;
    for y in floor.y..=HIGH.y {
        for z in LOW.z..=HIGH.z {
            for x in LOW.x..=HIGH.x {
                let sides = [x == LOW.x || x == HIGH.x, z == LOW.z || z == HIGH.z];
                let kind = match sides {
                    [true, true] => LOG,
                    [false, false] => continue,
                    _ if y == floor.y => COBBLE,
                    _ => PLANKS,
                };
                builder.set(x, y, z, kind);
            }
        }
    }
    for y in [floor.y + 1, floor.y + 2] {
        for x in [LOW.x + 2, LOW.x + 3, HIGH.x - 3, HIGH.x - 2] {
            builder.set(x, y, LOW.z, GLASS);
            builder.set(x, y, HIGH.z, GLASS);
        }
        for z in [LOW.z + 2, HIGH.z - 2] {
            builder.set(LOW.x, y, z, GLASS);
            builder.set(HIGH.x, y, z, GLASS);
        }
    }
    let door = LOW.z + 4;
    builder.fill(IVec3::new(LOW.x, floor.y, door), IVec3::new(LOW.x, floor.y + 1, door + 1), AIR);
}

/// Deux pans de cuivre, dont le faîte va de la baie à la colline.
fn lay_roof(builder: &Builder) {
    let half = (HIGH.z - LOW.z + 1) / 2;
    for step in 0..=half {
        let y = HIGH.y + step;
        for x in PORCH..=HIGH.x + 1 {
            builder.set(x, y, LOW.z - 1 + step, COPPER);
            builder.set(x, y, HIGH.z + 1 - step, COPPER);
        }
        for z in LOW.z + step..=HIGH.z - step {
            for x in [LOW.x, HIGH.x] {
                let is_window = step == 2 && (z == LOW.z + 4 || z == HIGH.z - 4);
                builder.set(x, y, z, if is_window { GLASS } else { PLANKS });
            }
        }
    }
    let (x, z) = (HIGH.x + 1, LOW.z + 3);
    builder.stand(x, HIGH.y + half + 2, z, BRICKS);
    builder.stand(x, HIGH.y + half + 2, z + 1, BRICKS);
}

fn furnish(builder: &Builder) {
    let floor = LOW.y + 1;
    let hearth = LOW.z + 3;
    builder.fill(
        IVec3::new(HIGH.x - 1, floor, hearth - 1),
        IVec3::new(HIGH.x - 1, HIGH.y + 2, hearth + 2),
        BRICKS,
    );
    builder.fill(
        IVec3::new(HIGH.x - 1, floor, hearth),
        IVec3::new(HIGH.x - 1, floor, hearth + 1),
        LANTERN,
    );
    let beam = HIGH.y;
    for z in [LOW.z + 3, HIGH.z - 3] {
        builder.fill(IVec3::new(LOW.x + 1, beam, z), IVec3::new(HIGH.x - 2, beam, z), LOG);
        builder.set(LOW.x + 4, beam - 1, z, LANTERN);
    }
    builder.fill(
        IVec3::new(LOW.x + 4, floor, HIGH.z - 2),
        IVec3::new(LOW.x + 6, floor, HIGH.z - 2),
        PLANKS,
    );
    builder.set(LOW.x + 1, floor, LOW.z + 1, LOG);
    builder.set(LOW.x + 2, floor, LOW.z + 1, LOG);
    builder.set(LOW.x + 1, floor + 1, LOW.z + 1, LOG);
}

/// Terrasse couverte, marches et chemin jusqu'au ponton.
fn open_porch(builder: &Builder) {
    for z in LOW.z..=HIGH.z {
        for x in PORCH..LOW.x {
            builder.set(x, LOW.y, z, PLANKS);
        }
        let is_post = (z - LOW.z) % 3 == 0;
        builder.stand(PORCH, LOW.y - 1, z, if is_post { LOG } else { COBBLE });
        if is_post {
            builder.fill(IVec3::new(PORCH, LOW.y + 1, z), IVec3::new(PORCH, HIGH.y - 1, z), LOG);
        }
    }
    for z in [LOW.z + 1, HIGH.z - 1] {
        builder.set(PORCH + 1, HIGH.y - 1, z, LANTERN);
        builder.set(PORCH + 1, LOW.y + 1, z, LEAVES);
    }
    for z in [LOW.z + 4, LOW.z + 5] {
        builder.stand(PORCH - 1, LOW.y - 1, z, COBBLE);
        builder.stand(PORCH - 2, LOW.y - 2, z, COBBLE);
    }
    for x in PORCH - 18..PORCH - 2 {
        for z in PIER..=PIER + 1 {
            let ground = land::height(x, z);
            if unit(hash(x as u32 ^ hash(z as u32))) < 0.8 {
                builder.set(x, ground - 1, z, COBBLE);
            }
        }
    }
    for (x, z) in [(PORCH - 2, LOW.z + 1), (PORCH - 4, LOW.z + 2), (PORCH - 3, HIGH.z - 1)] {
        let ground = land::height(x, z);
        builder.set(x, ground - 1, z, GRASS);
        builder.set(x, ground, z, POPPY);
    }
}

fn drive_pier(builder: &Builder) {
    for x in -234..=-214 {
        builder.fill(IVec3::new(x, 0, PIER - 1), IVec3::new(x, 0, PIER + 1), PLANKS);
    }
    // Un quai au ras de l'eau, pour remonter à la nage.
    builder.fill(IVec3::new(-237, -1, PIER - 1), IVec3::new(-235, -1, PIER + 1), PLANKS);
    for x in (-234..=-214).step_by(5) {
        for z in [PIER - 2, PIER + 2] {
            builder.stand(x, 1, z, LOG);
        }
        if x % 2 == 0 {
            builder.set(x, 2, PIER - 2, LANTERN);
            builder.set(x, 2, PIER + 2, LANTERN);
        }
    }
    let side = PIER + 4;
    for x in -231..=-226 {
        let is_end = x == -231 || x == -226;
        for z in side..=side + 2 {
            let is_rim = is_end || z != side + 1;
            builder.set(x, -1, z, PLANKS);
            builder.set(x, 0, z, if is_rim && !(is_end && z != side + 1) { PLANKS } else { AIR });
        }
    }
    builder.set(-230, 0, side + 1, LANTERN);
}
