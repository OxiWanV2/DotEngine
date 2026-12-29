//! Les bruits de la nuit et sa musique, tous fabriqués au lancement.

use std::f32::consts::TAU;

use dot_engine::audio::Wave;
use dot_engine::core::rng::Rng;
use dot_engine::prelude::*;

const RATE: u32 = 48_000;
/// Chemin parcouru entre deux pas.
const STRIDE: f32 = 1.3;
/// Durée d'une croche.
const BEAT: f64 = 0.31;
/// Quatre accords d'une mesure, en demi-tons au-dessus du la grave.
const CHORDS: [[i32; 4]; 4] = [[0, 7, 12, 15], [-4, 3, 8, 12], [3, 10, 15, 19], [-2, 5, 10, 14]];
/// Ordre des notes de l'accord, une par croche.
const FIGURE: [usize; 8] = [0, 2, 1, 3, 2, 1, 3, 2];
/// Gamme des lucioles ramassées, de plus en plus haute.
const SCALE: [i32; 10] = [0, 3, 5, 7, 10, 12, 15, 17, 19, 22];

pub struct Noises {
    steps: Vec<Sound>,
    jump: Sound,
    chime: Sound,
    bounce: Sound,
    pop: Sound,
    sigh: Sound,
    glow: Sound,
    harp: Sound,
    bass: Sound,
    walked: f32,
    fall: f32,
    beat: u64,
    rng: Rng,
}

fn semitones(count: i32) -> f32 {
    (count as f32 / 12.0).exp2()
}

impl Noises {
    pub fn new(engine: &mut Engine) -> Self {
        engine.audio.room = Room { size: 26.0, decay: 1.7, wet: 0.2 };
        let breeze = Synth {
            wave: Wave::Noise,
            hold: 9.0,
            decay: 0.01,
            soften: 420.0,
            volume: 1.2,
            ..Synth::default()
        };
        let breeze = breeze.render().seamless(1.5);
        engine.audio.play(Play::new(&breeze).looped().on(Bus::Ambience).volume(0.1));
        engine.audio.play(Play::new(&crickets()).looped().on(Bus::Ambience).volume(0.1));
        let pluck = Synth {
            wave: Wave::Triangle,
            pitch: 440.0,
            attack: 0.004,
            hold: 0.03,
            decay: 1.3,
            soften: 2600.0,
            soften_slide: -1.5,
            volume: 0.5,
            ..Synth::default()
        };
        let bounce = Synth { pitch: 170.0, slide: 5.5, hold: 0.1, decay: 0.22, ..Synth::jump() };
        let sigh = Synth { pitch: 520.0, slide: -2.2, hold: 0.2, decay: 0.6, ..pluck };
        let glow = Synth { pitch: 330.0, jump: (7.0 / 12.0, 0.16), hold: 0.3, decay: 1.8, ..pluck };
        Self {
            steps: (0..4).map(|seed| Synth::step().seeded(seed + 1).render()).collect(),
            jump: Synth { volume: 0.5, ..Synth::jump() }.render(),
            chime: Synth { pitch: 880.0, decay: 0.8, ..pluck }.render(),
            bounce: bounce.render(),
            pop: Synth { pitch: 420.0, slide: 7.0, hold: 0.02, decay: 0.09, ..pluck }.render(),
            sigh: sigh.render(),
            glow: glow.render(),
            harp: pluck.render(),
            bass: Synth { pitch: 110.0, attack: 0.03, hold: 0.5, decay: 2.0, ..pluck }.render(),
            walked: 0.0,
            fall: 0.0,
            beat: 0,
            rng: Rng::new(5),
        }
    }

    pub fn jump(&mut self, audio: &mut Audio) {
        audio.play(Play::new(&self.jump).volume(0.3).pitch(self.rng.range(0.95, 1.05)));
    }

    pub fn catch(&mut self, audio: &mut Audio, count: usize) {
        let octave = if count / SCALE.len() % 2 == 1 { 12 } else { 0 };
        let note = SCALE[count % SCALE.len()] + octave;
        audio.play(Play::new(&self.chime).volume(0.45).pitch(semitones(note)));
    }

    pub fn bounce(&mut self, audio: &mut Audio) {
        audio.play(Play::new(&self.bounce).volume(0.5).pitch(self.rng.range(0.92, 1.08)));
    }

    pub fn pop(&mut self, audio: &mut Audio) {
        audio.play(Play::new(&self.pop).volume(0.7));
    }

    pub fn sigh(&mut self, audio: &mut Audio) {
        audio.play(Play::new(&self.sigh).volume(0.6));
    }

    pub fn glow(&mut self, audio: &mut Audio) {
        audio.play(Play::new(&self.glow).volume(0.6));
    }

    pub fn step(&mut self, audio: &mut Audio, walker: &Walker, delta: f32) {
        if !walker.is_grounded() {
            self.fall = self.fall.max(-walker.velocity.y);
            return;
        }
        let landing = std::mem::take(&mut self.fall);
        self.walked += walker.velocity.x.abs() * delta;
        if landing > 4.0 || self.walked > STRIDE {
            self.walked = 0.0;
            let step = &self.steps[self.rng.below(self.steps.len() as u32) as usize];
            let volume = if landing > 4.0 { (landing * 0.05).min(0.8) } else { 0.22 };
            audio.play(Play::new(step).volume(volume).pitch(self.rng.range(0.9, 1.2)));
        }
    }

    /// Une harpe qui s'étoffe à mesure que la forêt s'éveille, `life` allant de zéro à un.
    pub fn sing(&mut self, audio: &mut Audio, time: f64, life: f32) {
        while self.beat as f64 * BEAT <= time {
            let (beat, late) = (self.beat, (time - self.beat as f64 * BEAT) as f32);
            self.beat += 1;
            let chord = CHORDS[(beat / 8 % 4) as usize];
            let place = (beat % 8) as usize;
            let mut play = |sound: &Sound, note: i32, volume: f32| {
                let play = Play::new(sound).on(Bus::Music).volume(volume).pitch(semitones(note));
                audio.play(Play { start: late, ..play });
            };
            if place == 0 {
                play(&self.bass, chord[0], 0.34);
            }
            // Au début, une note sur deux, puis des échos à l'octave.
            if place.is_multiple_of(2) || life > 0.3 {
                play(&self.harp, chord[FIGURE[place]] - 12, 0.2 + 0.08 * self.rng.unit());
            }
            if life > 0.6 && place % 4 == 3 {
                play(&self.harp, chord[FIGURE[(place + 3) % 8]] + 12, 0.1);
            }
        }
    }
}

/// Deux grillons qui se répondent.
fn crickets() -> Sound {
    let length = RATE as usize * 5;
    let mut samples = vec![0.0f32; length];
    for (pitch, period, shift, level) in [(4300.0, 0.83, 0.0, 0.5), (3900.0, 1.27, 0.4, 0.3)] {
        for (index, sample) in samples.iter_mut().enumerate() {
            let time = index as f32 / RATE as f32;
            let chirp = ((time + shift) / period).fract() * period;
            let pulse = (chirp * 34.0).fract();
            if chirp < 0.21 {
                *sample += (time * pitch * TAU).sin() * (pulse * TAU * 0.5).sin().powi(2) * level;
            }
        }
    }
    Sound::mono(RATE, samples).seamless(0.4)
}
