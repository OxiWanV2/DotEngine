//! Polices végétales : un seul point dessine une touffe entière.

use std::f32::consts::{PI, TAU};

use dot_core::rng::Rng;
use dot_format::{CustomShape, SHAPE_RESOLUTION};
use glam::Vec2;

/// Police dessinée par la distance à son contour, négative à l'intérieur, dans un carré allant de
/// -1 à 1.
pub fn glyph(name: impl Into<String>, distance: impl Fn(Vec2) -> f32) -> CustomShape {
    let side = SHAPE_RESOLUTION;
    let coordinate = |index: usize| (index as f32 + 0.5) / side as f32 * 2.0 - 1.0;
    let texel = |index: usize| {
        let spot = Vec2::new(coordinate(index % side), -coordinate(index / side));
        (128.0 - distance(spot) * 255.0).round().clamp(0.0, 255.0) as u8
    };
    CustomShape { name: name.into(), field: (0..side * side).map(texel).collect() }
}

/// Ruban courbe, de la largeur donnée à son pied et pointu à sa tête.
struct Strand {
    foot: Vec2,
    middle: Vec2,
    tip: Vec2,
    width: f32,
    /// Endroit le plus large, de 0 au pied à 1 à la tête.
    belly: f32,
}

impl Strand {
    fn distance(&self, spot: Vec2) -> f32 {
        const STEPS: usize = 28;
        let at = |index: usize| {
            let t = index as f32 / STEPS as f32;
            let (a, b) = (self.foot.lerp(self.middle, t), self.middle.lerp(self.tip, t));
            let rise = if t < self.belly { 0.55 + 0.45 * t / self.belly } else { 1.0 };
            let fall = ((1.0 - t) / (1.0 - self.belly)).min(1.0);
            spot.distance(a.lerp(b, t)) - self.width * rise * fall.powf(0.8)
        };
        (0..=STEPS).map(at).fold(f32::MAX, f32::min)
    }
}

fn strands(name: String, strands: Vec<Strand>) -> CustomShape {
    glyph(name, |spot| strands.iter().map(|strand| strand.distance(spot)).fold(f32::MAX, f32::min))
}

/// Touffe d'herbe vue de côté, dont les brins partent du bas. La largeur d'un brin se compte en
/// demi-hauteurs de touffe : environ 0.06 pour de l'herbe, bien moins pour des roseaux.
pub fn tuft(blades: u32, width: f32, seed: u64) -> CustomShape {
    let mut rng = Rng::new(seed);
    let blade = |index: u32| {
        let side = (index as f32 + 0.5) / blades.max(1) as f32 * 2.0 - 1.0;
        let lean = side * 0.55 + rng.range(-0.2, 0.2);
        let height = rng.range(0.9, 1.9) * (1.0 - 0.25 * side.abs());
        let foot = Vec2::new(side * 0.22 + rng.range(-0.05, 0.05), -1.0);
        let middle = foot + Vec2::new(lean * 0.25, height * 0.62);
        let tip = Vec2::new((foot.x + lean).clamp(-0.94, 0.94), (height - 1.0).min(0.95));
        Strand { foot, middle, tip, width: width * rng.range(0.8, 1.2), belly: 0.2 }
    };
    strands(format!("touffe {seed}"), (0..blades.max(1)).map(blade).collect())
}

/// Rameau : des feuilles autour d'un centre.
pub fn sprig(leaves: u32, seed: u64) -> CustomShape {
    let mut rng = Rng::new(seed);
    let leaf = |index: u32| {
        // Un angle d'or : les feuilles remplissent le disque sans s'aligner.
        let axis = Vec2::from_angle(index as f32 * 2.399_963 + rng.range(-0.3, 0.3));
        let reach = ((index as f32 + 0.5) / leaves.max(1) as f32).sqrt();
        let heading = axis.rotate(Vec2::from_angle(rng.range(-0.7, 0.7)));
        let length = rng.range(0.42, 0.55);
        let foot = axis * (reach - 0.35).max(0.0) * 0.8;
        let tip = (foot + heading * length).clamp_length_max(0.97);
        let middle = foot.midpoint(tip) + heading.perp() * rng.range(-0.08, 0.08);
        Strand { foot, middle, tip, width: rng.range(0.1, 0.135), belly: 0.45 }
    };
    strands(format!("rameau {seed}"), (0..leaves.max(1)).map(leaf).collect())
}

/// Aiguilles de conifère, de part et d'autre d'une tige verticale.
pub fn needles(pairs: u32, seed: u64) -> CustomShape {
    let mut rng = Rng::new(seed);
    let mut all = vec![Strand {
        foot: Vec2::NEG_Y * 0.95,
        middle: Vec2::ZERO,
        tip: Vec2::Y * 0.95,
        width: 0.05,
        belly: 0.1,
    }];
    for index in 0..pairs * 2 {
        let along = (index / 2) as f32 / pairs.max(1) as f32;
        let side = if index % 2 == 0 { 1.0 } else { -1.0 };
        let foot = Vec2::Y * (-0.9 + 1.55 * along);
        let angle = PI * 0.5 + side * rng.range(0.65, 1.0);
        let length = rng.range(0.55, 0.8) * (0.7 + 0.45 * (along * PI).sin());
        let tip = (foot + Vec2::from_angle(angle) * length).clamp_length_max(0.97);
        all.push(Strand { foot, middle: foot.midpoint(tip), tip, width: 0.06, belly: 0.3 });
    }
    strands(format!("aiguilles {seed}"), all)
}

/// Corolle vue de face.
pub fn blossom(petals: u32) -> CustomShape {
    let petals = petals.max(3);
    let petal = |index: u32| {
        let axis = Vec2::from_angle(index as f32 / petals as f32 * TAU + 0.3);
        Strand {
            foot: axis * 0.1,
            middle: axis * 0.5,
            tip: axis * 0.98,
            width: (2.1 / petals as f32).min(0.34),
            belly: 0.62,
        }
    };
    strands(format!("fleur {petals}"), (0..petals).map(petal).collect())
}
