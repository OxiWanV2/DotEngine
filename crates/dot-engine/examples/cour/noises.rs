//! Les bruits de la cour, tous fabriqués au lancement.

use std::f32::consts::TAU;

use dot_engine::audio::Wave;
use dot_engine::core::rng::Rng;
use dot_engine::prelude::*;

const RATE: u32 = 48_000;
/// Chemin parcouru entre deux pas.
const STRIDE: f32 = 1.75;
/// Vitesse en dessous de laquelle un choc ne s'entend pas.
const FAINT: f32 = 0.9;
/// Chocs joués à chaque pas de jeu : l'écroulement d'une pile en donne bien plus.
const MOST_SHOCKS: usize = 5;

pub struct Noises {
    steps: Vec<Sound>,
    wood: Vec<Sound>,
    hollow: Vec<Sound>,
    stone: Vec<Sound>,
    iron: Vec<Sound>,
    whoosh: Sound,
    bird: Sound,
    wind: VoiceId,
    winch: VoiceId,
    lift_height: f64,
    walked: f32,
    fall: f32,
    next_bird: f64,
    rng: Rng,
}

impl Noises {
    pub fn new(engine: &mut Engine, lift: ObjectId) -> Self {
        engine.audio.room = Room { size: 22.0, decay: 0.9, wet: 0.16 };
        let gust = Synth {
            wave: Wave::Noise,
            hold: 9.0,
            decay: 0.01,
            soften: 380.0,
            volume: 1.6,
            ..Synth::default()
        };
        let gust = Play::new(&gust.render().seamless(1.5)).on(Bus::Ambience).volume(0.0);
        let motor = Synth {
            wave: Wave::Saw,
            pitch: 48.0,
            hold: 2.0,
            decay: 0.01,
            grit: 0.12,
            soften: 260.0,
            ..Synth::default()
        };
        let motor = Play::new(&motor.render().seamless(0.5)).looped().volume(0.0).reach(2.5, 40.0);
        let fire = fire();
        let lamps: Vec<_> = engine
            .world
            .iter()
            .filter_map(|(id, object)| Some((id, object.lamp?.position)))
            .collect();
        for (index, (id, place)) in lamps.into_iter().enumerate() {
            let burning = Play::new(&fire).looped().on(Bus::Ambience).at(place);
            let start = index as f32 * 1.3;
            engine.play_on(id, Play { start, ..burning.reach(0.7, 14.0).volume(0.5) });
        }
        let variants = |recipe: Synth, count: u64| -> Vec<Sound> {
            let vary = |seed| {
                let pitch = recipe.pitch * (0.9 + 0.07 * seed as f32);
                Synth { pitch, ..recipe.seeded(seed + 1) }.render()
            };
            (0..count).map(vary).collect()
        };
        let knock = Synth {
            wave: Wave::Triangle,
            slide: -3.0,
            attack: 0.001,
            hold: 0.004,
            soften_slide: -12.0,
            volume: 0.9,
            ..Synth::default()
        };
        let wood = Synth { pitch: 190.0, decay: 0.13, grit: 0.4, soften: 2600.0, ..knock };
        let hollow = Synth { pitch: 96.0, decay: 0.24, grit: 0.25, soften: 1500.0, ..knock };
        let stone = Synth { pitch: 420.0, decay: 0.09, grit: 0.7, soften: 5200.0, ..knock };
        let iron = Synth { slide: -1.0, decay: 0.3, ..Synth::thud(60.0) };
        let whoosh = Synth {
            wave: Wave::Noise,
            attack: 0.07,
            hold: 0.02,
            decay: 0.16,
            soften: 900.0,
            soften_slide: 4.0,
            volume: 0.7,
            ..Synth::default()
        };
        let bird = Synth {
            pitch: 3100.0,
            slide: 0.7,
            jump: (-0.25, 0.16),
            vibrato: (0.09, 26.0),
            attack: 0.02,
            hold: 0.24,
            decay: 0.12,
            volume: 0.5,
            ..Synth::default()
        };
        Self {
            steps: variants(Synth::step(), 5),
            wood: variants(wood, 4),
            hollow: variants(hollow, 4),
            stone: variants(stone, 4),
            iron: variants(iron, 3),
            whoosh: whoosh.render(),
            bird: bird.render(),
            wind: engine.audio.play(gust.looped()),
            winch: engine.play_on(lift, motor),
            lift_height: engine.world.place(lift).position.y,
            walked: 0.0,
            fall: 0.0,
            next_bird: 1.5,
            rng: Rng::new(7),
        }
    }

    pub fn jump(&mut self, audio: &mut Audio) {
        audio.play(pick(&mut self.rng, &self.steps).volume(0.5).pitch(1.25));
    }

    pub fn throw(&mut self, audio: &mut Audio) {
        let pitch = self.rng.range(0.9, 1.15);
        audio.play(Play::new(&self.whoosh).volume(0.35).pitch(pitch));
    }

    /// Les pas du personnage et les chocs du pas de jeu précédent.
    pub fn step(&mut self, engine: &mut Engine, hero: ObjectId) {
        let Some(walker) = &engine.world[hero].walker else { return };
        let (velocity, is_grounded) = (walker.velocity, walker.is_grounded());
        if is_grounded {
            self.walked += Vec2::new(velocity.x, velocity.z).length() * engine.clock.delta();
            let landing = std::mem::take(&mut self.fall);
            if landing > 3.0 || self.walked > STRIDE {
                self.walked = 0.0;
                let volume = if landing > 3.0 { (landing * 0.1).min(1.0) } else { 0.42 };
                let step = pick(&mut self.rng, &self.steps);
                engine.audio.play(step.volume(volume));
            }
        } else {
            self.fall = self.fall.max(-velocity.y);
        }

        let mut shocks: Vec<_> = engine.world.space.shocks().to_vec();
        shocks.retain(|shock| shock.speed > FAINT);
        shocks.sort_by(|a, b| b.speed.total_cmp(&a.speed));
        for shock in shocks.into_iter().take(MOST_SHOCKS) {
            let volume = ((shock.speed - FAINT) / 9.0).powf(0.7).min(1.0);
            for collider in [shock.a, shock.b] {
                let object = engine.world.object_of(collider).and_then(|id| engine.world.get(id));
                let sounds = match object.map(|object| object.name.as_str()) {
                    Some("caisse" | "planche") => &self.wood,
                    Some("tonneau") => &self.hollow,
                    Some("domino") => &self.stone,
                    Some("boulet") => &self.iron,
                    _ => continue,
                };
                let sound = pick(&mut self.rng, sounds).volume(volume);
                engine.audio.play(sound.at(shock.point).reach(3.5, 70.0));
            }
        }
    }

    /// Ce qui dure : le vent, le treuil et les oiseaux.
    pub fn frame(&mut self, engine: &mut Engine, lift: ObjectId) {
        let time = engine.clock.time();
        let swell = |period: f64| ((time / period).fract() as f32 * TAU).sin() * 0.5 + 0.5;
        if let Some(wind) = engine.audio.get_mut(self.wind) {
            let force = 0.6 * swell(17.0) + 0.4 * swell(6.7);
            wind.volume = 0.08 + 0.22 * force;
            wind.pitch = 0.75 + 0.5 * force;
        }
        let elapsed = engine.clock.delta();
        let height = engine.world.shown(lift).position.y;
        let speed = ((height - self.lift_height) as f32 / elapsed.max(1.0e-3)).abs().min(2.0);
        self.lift_height = height;
        if let Some(winch) = engine.audio.get_mut(self.winch) {
            let share = (elapsed * 6.0).min(1.0);
            winch.volume += (speed * 0.7 - winch.volume) * share;
            winch.pitch += (0.8 + speed * 0.35 - winch.pitch) * share;
        }
        if time > self.next_bird {
            self.next_bird = time + f64::from(self.rng.range(1.0, 7.0));
            let turn = self.rng.range(0.0, TAU);
            let reach = self.rng.range(18.0, 42.0);
            let place = Vec3::new(turn.cos() * reach, 6.0, turn.sin() * reach);
            let bird = Play::new(&self.bird).on(Bus::Ambience).at(place.as_dvec3());
            let pitch = self.rng.range(0.85, 1.3);
            engine.audio.play(bird.reach(9.0, 90.0).volume(0.4).pitch(pitch));
        }
    }
}

/// Une variante au hasard, un peu plus haute ou plus grave à chaque fois.
fn pick(rng: &mut Rng, sounds: &[Sound]) -> Play {
    let index = rng.below(sounds.len() as u32) as usize;
    Play::new(&sounds[index]).pitch(rng.range(0.9, 1.12))
}

/// Un souffle sourd et des crépitements.
fn fire() -> Sound {
    let mut rng = Rng::new(3);
    let mut samples = vec![0.0f32; RATE as usize * 6];
    let (mut soft, mut breath) = (0.0f32, 0.0f32);
    for (index, sample) in samples.iter_mut().enumerate() {
        soft += (rng.range(-1.0, 1.0) - soft) * 0.035;
        breath += (soft - breath) * 0.2;
        *sample = breath * (0.8 + 0.3 * (index as f32 / RATE as f32 * 5.1).sin());
    }
    for _ in 0..70 {
        let at = rng.below(samples.len() as u32 - RATE) as usize;
        let (level, length) = (rng.range(0.05, 0.5), rng.range(30.0, 220.0));
        for (index, sample) in samples[at..].iter_mut().take(length as usize * 4).enumerate() {
            *sample += rng.range(-level, level) * (-(index as f32) / length).exp();
        }
    }
    Sound::mono(RATE, samples).seamless(0.8)
}
