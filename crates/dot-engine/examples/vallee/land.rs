//! Le paysage de la vallée : un lac, des prés, des forêts et des sommets enneigés.

use dot_engine::nature::relief::{eroded, ridged, rolling};
use dot_engine::nature::{Land, Plant, Soil, Spot, Turf, Water, glyphs, plants};
use dot_engine::prelude::*;

/// Place de chaque espèce dans `Land::plants`.
pub const OAKS: usize = 0;
pub const PINES: usize = 1;
pub const ROCKS: usize = 3;

/// Place de l'herbe dans les matières du sol.
pub const GRASS: u8 = 0;

const MEADOW: &str = "
let clump = noise(p * 5, 3)
let blade = noise(vec(p.x * 34, p.y * 8, p.z * 34), 2)
color = base * (0.62 + 0.4 * clump + 0.3 * blade)
height = 0.03 * clump + 0.015 * blade
roughness = 0.95
translucency = 0.25";

const CLIFF: &str = "
let bands = noise(vec(p.x * 0.35, p.y * 2.6, p.z * 0.35), 4)
let grain = noise(warp(p * 1.4, 0.3), 5)
let crack = smoothstep(0.0, 0.1, edges(warp(p * 0.9, 0.3)))
color = base * (0.5 + 0.45 * grain + 0.4 * bands) * (0.72 + 0.28 * crack)
height = 0.1 * grain - 0.06 * (1 - crack)
roughness = 0.92";

const GRAVEL: &str = "
let stone = cells(p * 24)
let tone = patches(p * 24)
color = base * (0.65 + 0.55 * tone) * (1.1 - 0.5 * stone)
height = 0.018 * (1 - stone)
roughness = 0.8 - 0.3 * tone";

const SNOW: &str = "
let drift = noise(p * 0.8, 4)
color = base * (0.94 + 0.08 * drift)
height = 0.08 * drift
roughness = 0.6
translucency = 0.3";

fn material(name: &str, rule: &str) -> Material {
    Material { rule: Some(rule.trim().into()), ..Material::new(name) }
}

fn smooth(low: f32, high: f32, value: f32) -> f32 {
    let share = ((value - low) / (high - low)).clamp(0.0, 1.0);
    share * share * (3.0 - 2.0 * share)
}

fn mix(a: Vec3, b: Vec3, share: f32) -> Vec3 {
    a + (b - a) * share.clamp(0.0, 1.0)
}

/// Hauteur du sol. Le lac est à zéro.
pub fn height(place: DVec2) -> f64 {
    let far = place / 1900.0;
    let country = rolling(far + 0.35, 3, 3);
    // Des montagnes tout autour, une cuvette au milieu.
    let ring = smooth(420.0, 1700.0, place.length() as f32);
    let uplift = smooth(-0.25, 0.45, country + ring * 0.75 - 0.3);
    let peaks = ridged(place / 1250.0, 8, 11) * uplift;
    let hills = eroded(place / 310.0, 7, 5);
    let bumps = rolling(place / 13.0, 3, 9);
    let basin = smooth(60.0, 380.0, (place - DVec2::new(40.0, -150.0)).length() as f32);
    let meadow = -7.0 + 15.0 * basin + 13.0 * hills * (0.35 + 0.65 * basin) + 26.0 * country * ring;
    let height = meadow + 620.0 * peaks * peaks * peaks.sqrt() + 0.35 * bumps;
    // La rive descend doucement.
    f64::from(if height < 1.6 { 1.6 - (1.6 - height) * 0.8 } else { height })
}

fn dress(spot: &Spot) -> Soil {
    let (flat, slope, rise) = (spot.flat(), spot.slope(), spot.place.y as f32);
    let patch = rolling(flat / 46.0, 3, 21);
    let fine = rolling(flat / 5.0, 2, 22);
    let grain = rolling(flat / 0.9, 2, 23);
    let lush = Vec3::new(82.0, 112.0, 40.0);
    let dry = Vec3::new(138.0, 134.0, 62.0);
    let shade = Vec3::new(54.0, 84.0, 34.0);
    let mut color = mix(lush, dry, smooth(-0.15, 0.6, patch + 0.3 * fine));
    color = mix(color, shade, smooth(0.0, 0.5, -patch));
    let shore = rise + 0.35 * fine + 0.3 * grain;
    // Près du gravier, l'herbe est rase et jaunie.
    color = mix(Vec3::new(120.0, 112.0, 66.0), color, smooth(0.8, 1.7, shore));
    let vigor = smooth(0.7, 1.25, shore) * smooth(0.36, 0.2, slope);
    let cold = smooth(105.0, 190.0, rise + 22.0 * patch);

    let snow = rise + 34.0 * patch - 130.0 * slope;
    if snow > 215.0 && slope < 0.42 {
        return Soil { material: 3, color: [236, 241, 250], grass: 0.0 };
    }
    if slope + 0.05 * fine > 0.3 - 0.1 * cold {
        let stone =
            mix(Vec3::new(132.0, 124.0, 112.0), Vec3::new(104.0, 102.0, 104.0), patch + 0.5);
        return Soil { material: 1, color: stone.to_array().map(|part| part as u8), grass: 0.0 };
    }
    if shore < 0.85 {
        // Le gravier mouillé est plus sombre.
        let wet = smooth(0.45, -0.1, rise);
        let sand = mix(Vec3::new(176.0, 160.0, 132.0), Vec3::new(92.0, 84.0, 70.0), wet);
        return Soil { material: 2, color: sand.to_array().map(|part| part as u8), grass: 0.0 };
    }
    let color = mix(color, Vec3::new(126.0, 120.0, 84.0), cold);
    let color = color.to_array().map(|part| part as u8);
    Soil { material: 0, color, grass: vigor * (1.0 - 0.85 * cold) }
}

/// Densité de la forêt.
fn woods(spot: &Spot) -> f32 {
    smooth(0.02, 0.3, rolling(spot.flat() / 210.0, 3, 31))
}

pub fn valley() -> Land {
    let soils = vec![
        material("pré", MEADOW),
        material("falaise", CLIFF),
        material("grève", GRAVEL),
        material("neige", SNOW),
    ];
    let tufts = |blades: u32, width: f32, seed: u64| {
        (0..4).map(|index| glyphs::tuft(blades, width, seed + index)).collect()
    };
    let flower = |colors: [[u8; 3]; 2], seed: u32| {
        move |spot: &Spot, soil: &Soil, rng: &mut dot_engine::core::rng::Rng| {
            let bed = smooth(0.18, 0.5, rolling(spot.flat() / 17.0, 2, seed));
            (rng.unit() < bed * soil.grass).then(|| colors[rng.below(2) as usize])
        }
    };
    let leaves = [[92, 122, 46], [110, 128, 44], [78, 112, 44], [128, 126, 46]];
    let oaks =
        (0..4).map(|index| plants::broadleaf(7.0 + index as f32, leaves[index], 40 + index as u64));
    let pines = (0..4).map(|index| {
        plants::conifer(
            10.0 + 1.5 * index as f32,
            [50 + 5 * index, 80 + 5 * index, 50],
            60 + u64::from(index),
        )
    });
    let bushes = (0..3).map(|index| plants::bush(1.4, [84, 112, 50], 80 + index));
    let rocks = (0..5).map(|index| plants::rock(1.3, [148, 142, 132], 90 + index));
    Land::new(height, soils, dress)
        .with_turf(Turf::grass(tufts(9, 0.058, 1), 22.0, [0.22, 0.48]))
        .with_turf(Turf::new(tufts(7, 0.034, 20), 3.0, [0.7, 1.15], |spot, _, rng| {
            // Des roseaux les pieds dans l'eau.
            let rise = spot.place.y as f32;
            let bed = smooth(0.1, 0.4, rolling(spot.flat() / 23.0, 2, 25));
            let share = smooth(-0.4, -0.05, rise) * smooth(0.75, 0.3, rise) * bed;
            (rng.unit() < share).then_some([112, 126, 62])
        }))
        .with_turf(
            Turf::new(
                vec![glyphs::blossom(5), glyphs::blossom(8)],
                5.0,
                [0.05, 0.08],
                flower([[240, 236, 226], [236, 204, 72]], 41),
            )
            .raised(0.36),
        )
        .with_turf(
            Turf::new(
                vec![glyphs::blossom(5)],
                5.0,
                [0.05, 0.075],
                flower([[158, 96, 190], [204, 78, 92]], 47),
            )
            .raised(0.33),
        )
        .with_plant(Plant::new(oaks.collect(), 0.011, |spot, soil| {
            let low = smooth(75.0, 40.0, spot.place.y as f32);
            soil.grass * low * (0.04 + woods(spot))
        }))
        .with_plant(Plant::new(pines.collect(), 0.024, |spot, soil| {
            let rise = spot.place.y as f32;
            let belt = smooth(12.0, 45.0, rise) * smooth(185.0, 130.0, rise);
            smooth(0.0, 0.3, soil.grass) * belt * (0.03 + woods(spot))
        }))
        .with_plant(
            Plant::new(bushes.collect(), 0.012, |spot, soil| {
                soil.grass * (0.1 + 0.6 * woods(spot))
            })
            .scaled(0.6, 1.5),
        )
        .with_plant(
            Plant::new(rocks.collect(), 0.008, |spot, soil| {
                let scree = smooth(0.1, 0.3, spot.slope());
                0.12 + 0.6 * scree + if soil.material == 2 { 0.25 } else { 0.0 }
            })
            .scaled(0.4, 2.6)
            .leaning(0.8, 0.12),
        )
        .with_water(Water::at(0.0).waves(0.12))
}
