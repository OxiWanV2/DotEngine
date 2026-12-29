//! Les bruits de la vallée, tous fabriqués au lancement.

use std::f32::consts::TAU;

use dot_engine::audio::Wave;
use dot_engine::core::rng::Rng;
use dot_engine::prelude::*;

use crate::land;

/// Chemin parcouru entre deux pas, et entre deux brasses.
const STRIDE: f32 = 1.9;
const STROKE: f32 = 2.6;
/// Distance à laquelle on cherche la rive.
const EARSHOT: f64 = 14.0;

pub struct Noises {
    grass: Vec<Sound>,
    gravel: Vec<Sound>,
    splash: Vec<Sound>,
    birds: Vec<Sound>,
    cricket: Sound,
    wind: VoiceId,
    water: VoiceId,
    walked: f32,
    fall: f32,
    next_song: f64,
    rng: Rng,
}

fn variants(recipe: Synth, count: u64) -> Vec<Sound> {
    let vary = |seed: u64| {
        let soften = recipe.soften * (0.85 + 0.1 * seed as f32);
        Synth { soften, ..recipe.seeded(seed + 1) }.render()
    };
    (0..count).map(vary).collect()
}

impl Noises {
    pub fn new(engine: &mut Engine) -> Self {
        engine.audio.room = Room { size: 60.0, decay: 1.4, wet: 0.08 };
        let breath = Synth { wave: Wave::Noise, hold: 9.0, decay: 0.01, ..Synth::default() };
        let gust = Synth { soften: 380.0, volume: 1.6, ..breath }.render().seamless(1.5);
        let gust = Play::new(&gust).on(Bus::Ambience).looped().volume(0.0);
        let lapping = Play::new(&lapping()).on(Bus::Ambience).looped().volume(0.0);
        let rustle = Synth {
            wave: Wave::Noise,
            attack: 0.012,
            hold: 0.03,
            decay: 0.09,
            volume: 0.55,
            ..Synth::default()
        };
        let song = Synth {
            pitch: 3000.0,
            slide: 0.8,
            vibrato: (0.1, 24.0),
            attack: 0.02,
            hold: 0.2,
            decay: 0.12,
            volume: 0.5,
            ..Synth::default()
        };
        let whistle = Synth { pitch: 2300.0, slide: -0.6, vibrato: (0.03, 9.0), hold: 0.4, ..song };
        let trill = Synth { pitch: 3900.0, jump: (-0.3, 0.09), vibrato: (0.2, 38.0), ..song };
        Self {
            grass: variants(Synth { soften: 1500.0, ..rustle }, 5),
            gravel: variants(Synth { soften: 5200.0, grit: 0.6, volume: 0.7, ..rustle }, 5),
            splash: variants(
                Synth { soften: 1100.0, soften_slide: 3.0, decay: 0.32, volume: 0.9, ..rustle },
                4,
            ),
            birds: [song, whistle, trill].iter().map(Synth::render).collect(),
            cricket: cricket(),
            wind: engine.audio.play(gust),
            water: engine.audio.play(lapping),
            walked: 0.0,
            fall: 0.0,
            next_song: 1.0,
            rng: Rng::new(11),
        }
    }

    pub fn jump(&mut self, audio: &mut Audio) {
        audio.play(pick(&mut self.rng, &self.grass).volume(0.5).pitch(1.3));
    }

    /// Les pas, dont le bruit dépend du sol, et les brasses.
    pub fn step(&mut self, engine: &mut Engine, hero: ObjectId, is_afloat: bool) {
        let place = engine.world.place(hero).position;
        let Some(walker) = &engine.world[hero].walker else { return };
        let (velocity, is_grounded) = (walker.velocity, walker.is_grounded());
        if !is_grounded && !is_afloat {
            self.fall = self.fall.max(-velocity.y);
            return;
        }
        let landing = std::mem::take(&mut self.fall);
        self.walked += Vec2::new(velocity.x, velocity.z).length() * engine.clock.delta();
        let stride = if is_afloat { STROKE } else { STRIDE };
        if self.walked < stride && landing < 4.0 {
            return;
        }
        self.walked = 0.0;
        let material = engine.landscape().map(|landscape| {
            let land = landscape.land();
            land.soil(&land.spot(DVec2::new(place.x, place.z), 0.4)).material
        });
        let sounds = match material {
            _ if place.y < -0.06 => &self.splash,
            Some(land::GRASS) => &self.grass,
            _ => &self.gravel,
        };
        let volume = if landing > 4.0 { (landing * 0.08).min(1.0) } else { 0.4 };
        engine.audio.play(pick(&mut self.rng, sounds).volume(volume));
    }

    /// Ce qui dure : le vent, le clapot, et les bêtes selon l'heure.
    pub fn frame(&mut self, engine: &mut Engine, hour: f32) {
        let time = engine.clock.time();
        let eye = engine.camera.position;
        let swell = |period: f64| ((time / period).fract() as f32 * TAU).sin() * 0.5 + 0.5;
        let force = 0.6 * swell(17.0) + 0.4 * swell(6.7);
        engine.environment.wind.force = 0.3 + 0.35 * force;
        if let Some(wind) = engine.audio.get_mut(self.wind) {
            let height = (eye.y as f32 / 260.0).clamp(0.0, 1.0);
            wind.volume = 0.05 + 0.14 * force + 0.3 * height;
            wind.pitch = 0.75 + 0.45 * force + 0.3 * height;
        }
        // La rive s'entend du côté où elle est.
        let (mut side, mut wet) = (Vec3::ZERO, 0.0);
        for index in 0..8 {
            let (sin, cos) = (index as f32 / 8.0 * TAU).sin_cos();
            let way = Vec3::new(cos, 0.0, sin);
            let spot = DVec2::new(eye.x, eye.z) + DVec2::new(cos.into(), sin.into()) * EARSHOT;
            if land::height(spot) < 0.0 {
                side += way / 8.0;
                wet += 1.0 / 8.0;
            }
        }
        if let Some(water) = engine.audio.get_mut(self.water) {
            let near = (1.0 - eye.y as f32 / 30.0).clamp(0.0, 1.0);
            // Au milieu du lac, il n'y a plus de bord où l'eau clapote.
            let shore = wet * (1.6 - wet) * near;
            water.volume += (shore * 0.55 - water.volume) * 0.05;
            let right = engine.camera.rotation * Vec3::X;
            water.pan += ((side * 1.2).dot(right).clamp(-0.8, 0.8) - water.pan) * 0.05;
        }
        if time > self.next_song && eye.y < 120.0 {
            let is_day = (5.5..20.5).contains(&hour);
            let turn = self.rng.range(0.0, TAU);
            let reach = f64::from(self.rng.range(12.0, 45.0));
            let height = if is_day { 5.0 } else { -1.0 };
            let place = eye
                + DVec3::new(f64::from(turn.cos()) * reach, height, f64::from(turn.sin()) * reach);
            let song = match is_day {
                true => pick(&mut self.rng, &self.birds).volume(0.35),
                false => Play::new(&self.cricket).volume(0.25).pitch(self.rng.range(0.92, 1.08)),
            };
            engine.audio.play(song.on(Bus::Ambience).at(place).reach(8.0, 90.0));
            self.next_song = time + f64::from(self.rng.range(0.4, if is_day { 5.0 } else { 1.5 }));
        }
    }
}

/// Une variante au hasard, un peu plus haute ou plus grave à chaque fois.
fn pick(rng: &mut Rng, sounds: &[Sound]) -> Play {
    let index = rng.below(sounds.len() as u32) as usize;
    Play::new(&sounds[index]).pitch(rng.range(0.88, 1.14))
}

const RATE: u32 = 48_000;

/// De petites vagues qui se brisent l'une après l'autre sur le gravier.
fn lapping() -> Sound {
    let mut rng = Rng::new(5);
    let length = 14.0;
    let mut samples = vec![0.0f32; (RATE as f32 * length) as usize];
    let mut start = 0.0;
    while start < length - 2.2 {
        let (level, span) = (rng.range(0.25, 0.8), rng.range(0.7, 1.4));
        let (mut soft, mut body) = (0.0f32, 0.0f32);
        let first = (start * RATE as f32) as usize;
        for (index, sample) in samples[first..].iter_mut().enumerate() {
            let t = index as f32 / RATE as f32 / span;
            if t > 1.5 {
                break;
            }
            // Un souffle grave qui monte, puis un frisson plus clair qui s'éteint.
            let rise = (t / 0.35).min(1.0);
            let bright = 0.02 + 0.2 * (rise - (t - 0.35).max(0.0) * 1.2).clamp(0.0, 1.0);
            soft += (rng.range(-1.0, 1.0) - soft) * bright;
            body += (soft - body) * 0.5;
            *sample += body * level * rise * rise * (1.0 - t / 1.5).powi(2);
        }
        start += rng.range(0.6, 1.7);
    }
    Sound::mono(RATE, samples).seamless(1.2)
}

/// Une stridulation : des impulsions rapides, par groupes de trois.
fn cricket() -> Sound {
    let sample = |index: u32| {
        let t = index as f32 / RATE as f32;
        let beat = (t * 26.0).fract();
        let is_on = (t * 26.0) as u32 % 4 < 3;
        let shape = (beat * std::f32::consts::PI).sin().powi(2) * f32::from(u8::from(is_on));
        (t * 4300.0 * TAU).sin() * shape * 0.5
    };
    Sound::mono(RATE, (0..RATE * 6 / 10).map(sample).collect())
}
