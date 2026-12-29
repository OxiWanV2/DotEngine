use std::f32::consts::TAU;

use dot_core::rng::Rng;

use crate::sound::Sound;

const RATE: u32 = 48_000;
const LONGEST: f32 = 30.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Wave {
    #[default]
    Sine,
    Triangle,
    Saw,
    Square,
    Noise,
}

/// Recette d'un son fabriqué, pour donner une voix à un jeu sans un seul fichier.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Synth {
    pub wave: Wave,
    /// Hauteur de départ, en hertz.
    pub pitch: f32,
    /// Octaves gagnées par seconde.
    pub slide: f32,
    /// Saut de hauteur, en octaves, et moment où il arrive, en secondes.
    pub jump: (f32, f32),
    /// Ampleur du tremblement, en octaves, et nombre d'oscillations par seconde.
    pub vibrato: (f32, f32),
    /// Durées de la montée, du palier et de l'extinction, en secondes.
    pub attack: f32,
    pub hold: f32,
    pub decay: f32,
    /// Part de souffle mêlée à l'onde, de zéro à un.
    pub grit: f32,
    /// Fréquence au-dessus de laquelle le son est adouci, en hertz, et octaves gagnées par seconde.
    pub soften: f32,
    pub soften_slide: f32,
    pub volume: f32,
    pub seed: u64,
}

impl Default for Synth {
    fn default() -> Self {
        Self {
            wave: Wave::Sine,
            pitch: 440.0,
            slide: 0.0,
            jump: (0.0, 0.0),
            vibrato: (0.0, 0.0),
            attack: 0.002,
            hold: 0.05,
            decay: 0.2,
            grit: 0.0,
            soften: 18_000.0,
            soften_slide: 0.0,
            volume: 0.6,
            seed: 1,
        }
    }
}

impl Synth {
    /// Choc sourd d'un objet, d'autant plus grave qu'il est lourd.
    pub fn thud(weight: f32) -> Self {
        let weight = weight.clamp(0.01, 1000.0).powf(0.25);
        Self {
            pitch: 150.0 / weight,
            slide: -6.0 / weight,
            hold: 0.008,
            decay: 0.12 * weight,
            grit: 0.45,
            soften: 1800.0 / weight,
            soften_slide: -9.0,
            volume: 0.9,
            ..Self::default()
        }
    }

    /// Pas sur un sol dur.
    pub fn step() -> Self {
        Self {
            wave: Wave::Noise,
            hold: 0.004,
            decay: 0.07,
            soften: 1500.0,
            soften_slide: -14.0,
            volume: 0.5,
            ..Self::default()
        }
    }

    pub fn jump() -> Self {
        Self {
            wave: Wave::Triangle,
            pitch: 260.0,
            slide: 4.5,
            hold: 0.06,
            decay: 0.12,
            ..Self::default()
        }
    }

    /// Objet ramassé : deux notes montantes.
    pub fn chime() -> Self {
        Self {
            wave: Wave::Triangle,
            pitch: 988.0,
            jump: (5.0 / 12.0, 0.07),
            hold: 0.08,
            decay: 0.35,
            volume: 0.45,
            ..Self::default()
        }
    }

    /// Bouton d'une interface.
    pub fn click() -> Self {
        Self { pitch: 1400.0, slide: -20.0, hold: 0.002, decay: 0.03, ..Self::default() }
    }

    pub fn hurt() -> Self {
        Self {
            wave: Wave::Saw,
            pitch: 320.0,
            slide: -5.0,
            hold: 0.05,
            decay: 0.2,
            grit: 0.25,
            soften: 3500.0,
            volume: 0.5,
            ..Self::default()
        }
    }

    pub fn explosion() -> Self {
        Self {
            wave: Wave::Noise,
            hold: 0.12,
            decay: 1.4,
            soften: 2600.0,
            soften_slide: -4.0,
            volume: 1.0,
            ..Self::default()
        }
    }

    pub fn laser() -> Self {
        Self {
            wave: Wave::Saw,
            pitch: 1500.0,
            slide: -14.0,
            hold: 0.03,
            decay: 0.16,
            soften: 9000.0,
            volume: 0.4,
            ..Self::default()
        }
    }

    pub fn seeded(self, seed: u64) -> Self {
        Self { seed, ..self }
    }

    pub fn render(&self) -> Sound {
        let clean = |value: f32, low: f32, high: f32| {
            if value.is_finite() { value.clamp(low, high) } else { low }
        };
        let [attack, hold, decay] =
            [self.attack, self.hold, self.decay].map(|time| clean(time, 5.0e-4, LONGEST));
        let rate = RATE as f32;
        let count = ((attack + hold + decay).min(LONGEST) * rate) as usize;
        let grit = if self.wave == Wave::Noise { 1.0 } else { clean(self.grit, 0.0, 1.0) };
        let mut rng = Rng::new(self.seed);
        let (mut phase, mut soft, mut softer) = (0.0f32, 0.0f32, 0.0f32);
        let mut samples = Vec::with_capacity(count);
        for index in 0..count {
            let time = index as f32 / rate;
            let sway = self.vibrato.0 * (time * self.vibrato.1 * TAU).sin();
            let jump = if self.jump.1 > 0.0 && time >= self.jump.1 { self.jump.0 } else { 0.0 };
            let octaves = clean(self.slide * time + sway + jump, -20.0, 20.0);
            let step = clean(self.pitch * octaves.exp2(), 1.0, rate * 0.45) / rate;
            phase = (phase + step).fract();
            let raw = if grit < 1.0 { oscillate(self.wave, phase, step) } else { 0.0 };
            let raw = raw + (rng.range(-1.0, 1.0) - raw) * grit;
            let edge = self.soften * clean(self.soften_slide * time, -20.0, 20.0).exp2();
            let share = 1.0 - (-TAU * clean(edge, 20.0, rate * 0.45) / rate).exp();
            soft += (raw - soft) * share;
            softer += (soft - softer) * share;
            let level = match time {
                time if time < attack => time / attack,
                time if time < attack + hold => 1.0,
                time => {
                    let rest = 1.0 - (time - attack - hold) / decay;
                    rest.max(0.0).powf(2.5)
                }
            };
            samples.push(softer * level * clean(self.volume, 0.0, 4.0));
        }
        Sound::mono(RATE, samples)
    }
}

fn oscillate(wave: Wave, phase: f32, step: f32) -> f32 {
    // Arrondit les sauts de l'onde, qui sinon ajoutent des fréquences fausses.
    let smooth = |phase: f32| {
        if phase < step {
            let near = phase / step;
            near + near - near * near - 1.0
        } else if phase > 1.0 - step {
            let near = (phase - 1.0) / step;
            near * near + near + near + 1.0
        } else {
            0.0
        }
    };
    match wave {
        Wave::Sine => (phase * TAU).sin(),
        Wave::Triangle => 1.0 - 4.0 * (phase - 0.5).abs(),
        Wave::Saw => phase * 2.0 - 1.0 - smooth(phase),
        Wave::Square => {
            let half = if phase < 0.5 { 1.0 } else { -1.0 };
            half + smooth(phase) - smooth((phase + 0.5).fract())
        }
        Wave::Noise => 0.0,
    }
}
