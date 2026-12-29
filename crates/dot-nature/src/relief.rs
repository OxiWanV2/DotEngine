//! Bruits de terrain, calculés dans le plan XZ.
//!
//! La position est en double précision : le relief reste net à des centaines de kilomètres de
//! l'origine.

use dot_core::rng::hash;
use glam::{DMat2, DVec2, Vec2};

/// Tourne et resserre le motif d'une octave à la suivante, pour que leurs axes ne se voient pas.
const TURN: DMat2 = DMat2::from_cols(DVec2::new(1.6, 1.2), DVec2::new(-1.2, 1.6));
const MAX_OCTAVES: u32 = 16;
/// Ramène le bruit à peu près entre -1 et 1.
const GAIN: f32 = 1.6;

fn gradient(x: i64, y: i64, seed: u32) -> Vec2 {
    let value = hash(hash(x as u32 ^ seed) ^ (y as u32).rotate_left(11));
    let part = |shift: u32| (value >> shift & 0xffff) as f32 / 32_767.5 - 1.0;
    Vec2::new(part(0), part(16))
}

/// Bruit doux et sa pente.
pub fn noise(place: DVec2, seed: u32) -> (f32, Vec2) {
    // `floor` serait un appel de fonction sur les processeurs les plus anciens.
    let below = |value: f64| value as i64 - i64::from(value < value as i64 as f64);
    let (x, y) = (below(place.x), below(place.y));
    let inside = (place - DVec2::new(x as f64, y as f64)).as_vec2();
    let fade = inside * inside * inside * (inside * (inside * 6.0 - 15.0) + 10.0);
    let rise = 30.0 * inside * inside * (inside * (inside - 2.0) + 1.0);
    let corner = |dx: i64, dy: i64| {
        let gradient = gradient(x.wrapping_add(dx), y.wrapping_add(dy), seed);
        (gradient.dot(inside - Vec2::new(dx as f32, dy as f32)), gradient)
    };
    let [(a, ga), (b, gb), (c, gc), (d, gd)] =
        [corner(0, 0), corner(1, 0), corner(0, 1), corner(1, 1)];
    let (low, high) = (a + (b - a) * fade.x, c + (d - c) * fade.x);
    let along = |a: Vec2, b: Vec2, c: Vec2, d: Vec2| {
        let (low, high) = (a + (b - a) * fade.x, c + (d - c) * fade.x);
        low + (high - low) * fade.y
    };
    let twist = a - b - c + d;
    let slope = along(ga, gb, gc, gd)
        + rise * Vec2::new((b - a) + twist * fade.y, (c - a) + twist * fade.x);
    ((low + (high - low) * fade.y) * GAIN, slope * GAIN)
}

/// Collines douces, à peu près entre -1 et 1.
pub fn rolling(place: DVec2, octaves: u32, seed: u32) -> f32 {
    let (mut total, mut weight, mut share, mut place) = (0.0, 0.0, 1.0, place);
    for octave in 0..octaves.clamp(1, MAX_OCTAVES) {
        total += share * noise(place, seed.wrapping_add(octave)).0;
        weight += share;
        share *= 0.5;
        place = TURN * place + 17.3;
    }
    total / weight
}

/// Relief raviné, à peu près entre -1 et 1 : les pentes raides restent lisses, comme lavées par
/// l'eau, et les détails s'accrochent aux replats et aux crêtes.
pub fn eroded(place: DVec2, octaves: u32, seed: u32) -> f32 {
    let (mut total, mut weight, mut share, mut place) = (0.0, 0.0, 1.0, place);
    let mut worn = Vec2::ZERO;
    for octave in 0..octaves.clamp(1, MAX_OCTAVES) {
        let (value, slope) = noise(place, seed.wrapping_add(octave));
        worn += slope * 0.6;
        total += share * value / (1.0 + worn.length_squared());
        weight += share;
        share *= 0.5;
        place = TURN * place + 17.3;
    }
    total / weight * 1.6
}

/// Crêtes de montagne, entre 0 et 1, proches de un le long de lignes.
pub fn ridged(place: DVec2, octaves: u32, seed: u32) -> f32 {
    let (mut total, mut weight, mut share, mut place) = (0.0, 0.0, 1.0, place);
    let mut above = 1.0;
    for octave in 0..octaves.clamp(1, MAX_OCTAVES) {
        let crest = (1.0 - noise(place, seed.wrapping_add(octave)).0.abs()).max(0.0);
        let crest = crest * crest * above;
        // Les ravines se creusent sur les crêtes, pas au fond des vallées.
        above = (crest * 1.6).min(1.0);
        total += share * crest;
        weight += share;
        share *= 0.5;
        place = TURN * place + 17.3;
    }
    total / weight
}
