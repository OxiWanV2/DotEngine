//! Les bruits de l'archipel, tous fabriqués au lancement.

use std::f32::consts::TAU;

use dot_engine::audio::Wave;
use dot_engine::core::rng::Rng;
use dot_engine::prelude::*;

use crate::land;

const STRIDE: f32 = 1.9;
const STROKE: f32 = 2.6;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Family {
    Stone,
    Earth,
    Wood,
    Leaf,
    Glass,
    Metal,
    Water,
}

const FAMILIES: [Family; 7] = [
    Family::Stone,
    Family::Earth,
    Family::Wood,
    Family::Leaf,
    Family::Glass,
    Family::Metal,
    Family::Water,
];

fn family(kind: u8) -> Family {
    match kind {
        land::DIRT | land::GRASS | land::SAND | land::SNOW => Family::Earth,
        land::LOG | land::PLANKS => Family::Wood,
        land::LEAVES | land::NEEDLES | land::TUFT | land::POPPY | land::BELL => Family::Leaf,
        land::GLASS | land::CRYSTAL | land::LANTERN => Family::Glass,
        land::COPPER => Family::Metal,
        land::WATER => Family::Water,
        _ => Family::Stone,
    }
}

pub struct Noises {
    hits: Vec<Vec<Sound>>,
    drip: Sound,
    birds: Vec<Sound>,
    wind: VoiceId,
    sea: VoiceId,
    walked: f32,
    fall: f32,
    next_song: f64,
    rng: Rng,
}

/// Choc d'une matière : un souffle filtré, et une note pour ce qui résonne.
fn hits(family: Family) -> Vec<Sound> {
    let thud = Synth {
        wave: Wave::Noise,
        attack: 0.002,
        hold: 0.02,
        decay: 0.1,
        volume: 0.8,
        ..Synth::default()
    };
    let note = Synth { wave: Wave::Triangle, attack: 0.001, hold: 0.01, ..thud };
    let recipe = match family {
        Family::Stone => Synth { soften: 2600.0, soften_slide: -2.0, grit: 0.4, ..thud },
        Family::Earth => Synth { soften: 1100.0, decay: 0.12, ..thud },
        Family::Wood => Synth { pitch: 210.0, slide: -1.5, decay: 0.13, ..note },
        Family::Leaf => Synth { soften: 5200.0, attack: 0.012, decay: 0.11, volume: 0.5, ..thud },
        Family::Glass => Synth { pitch: 1850.0, slide: 0.3, decay: 0.3, volume: 0.4, ..note },
        Family::Metal => Synth { pitch: 540.0, slide: -0.1, decay: 0.45, volume: 0.5, ..note },
        Family::Water => Synth { soften: 1000.0, soften_slide: 3.0, decay: 0.3, ..thud },
    };
    let vary = |seed: u64| Synth { ..recipe.seeded(seed + 1) }.render();
    (0..4).map(vary).collect()
}

impl Noises {
    pub fn new(engine: &mut Engine) -> Self {
        engine.audio.room = Room { size: 40.0, decay: 1.2, wet: 0.06 };
        let breath = Synth { wave: Wave::Noise, hold: 9.0, decay: 0.01, ..Synth::default() };
        let mut ambience = |soften: f32| {
            let sound = Synth { soften, volume: 1.5, ..breath }.render().seamless(1.5);
            engine.audio.play(Play::new(&sound).on(Bus::Ambience).looped().volume(0.0))
        };
        let (wind, sea) = (ambience(360.0), ambience(900.0));
        let song = Synth {
            pitch: 3100.0,
            slide: 0.7,
            vibrato: (0.1, 22.0),
            attack: 0.02,
            hold: 0.18,
            decay: 0.12,
            volume: 0.5,
            ..Synth::default()
        };
        let whistle = Synth { pitch: 2400.0, slide: -0.6, vibrato: (0.03, 9.0), hold: 0.4, ..song };
        let drip = Synth {
            pitch: 900.0,
            slide: 2.2,
            vibrato: (0.0, 1.0),
            attack: 0.001,
            hold: 0.02,
            decay: 0.16,
            ..song
        };
        Self {
            hits: FAMILIES.map(hits).to_vec(),
            drip: drip.render(),
            birds: [song, whistle].iter().map(Synth::render).collect(),
            wind,
            sea,
            walked: 0.0,
            fall: 0.0,
            next_song: 1.0,
            rng: Rng::new(11),
        }
    }

    fn hit(&mut self, kind: u8) -> Play {
        let sounds = &self.hits[family(kind) as usize];
        let index = self.rng.below(sounds.len() as u32) as usize;
        Play::new(&sounds[index]).pitch(self.rng.range(0.9, 1.12))
    }

    pub fn dig(&mut self, audio: &mut Audio, kind: u8, place: DVec3) {
        let hit = self.hit(kind).volume(0.8).at(place);
        audio.play(hit);
    }

    pub fn set_down(&mut self, audio: &mut Audio, kind: u8, place: DVec3) {
        let hit = self.hit(kind);
        audio.play(hit.volume(0.6).pitch(0.8).at(place));
    }

    pub fn jump(&mut self, audio: &mut Audio) {
        let hit = self.hit(land::LEAVES);
        audio.play(hit.volume(0.3));
    }

    /// Les pas, dont le bruit dépend du bloc foulé, et les brasses.
    pub fn step(&mut self, engine: &mut Engine, volume: &Volume, hero: ObjectId, is_afloat: bool) {
        let feet = engine.world.place(hero).position;
        let Some(walker) = &engine.world[hero].walker else { return };
        let (velocity, is_grounded) = (walker.velocity, walker.is_grounded());
        if !is_grounded && !is_afloat {
            self.fall = self.fall.max(-velocity.y);
            return;
        }
        let landing = std::mem::take(&mut self.fall);
        self.walked += Vec2::new(velocity.x, velocity.z).length() * engine.clock.delta();
        let stride = if is_afloat { STROKE } else { STRIDE };
        if self.walked < stride && landing < 5.0 {
            return;
        }
        self.walked = 0.0;
        let here = volume.get(volume.cell_at(feet + DVec3::Y * 0.1));
        let under = volume.get(volume.cell_at(feet - DVec3::Y * 0.1));
        let kind = if here == land::WATER { here } else { under };
        let force = if landing > 5.0 { (landing * 0.07).min(1.0) } else { 0.3 };
        let hit = self.hit(kind);
        engine.audio.play(hit.volume(force).pitch(0.7));
    }

    /// Ce qui dure : le vent, la mer, les oiseaux dehors et les gouttes sous terre.
    pub fn frame(&mut self, engine: &mut Engine, volume: &Volume, hour: f32) {
        let time = engine.clock.time();
        let eye = engine.camera.position;
        let ground = land::height(eye.x.floor() as i32, eye.z.floor() as i32);
        let is_buried = eye.y < f64::from(ground) - 3.0;
        let is_under_water = volume.get(volume.cell_at(eye)) == land::WATER;
        let swell = |period: f64| ((time / period).fract() as f32 * TAU).sin() * 0.5 + 0.5;
        let force = 0.6 * swell(17.0) + 0.4 * swell(6.7);
        engine.environment.wind.force = 0.3 + 0.3 * force;
        let open = f32::from(u8::from(!is_buried && !is_under_water));
        if let Some(wind) = engine.audio.get_mut(self.wind) {
            let height = (eye.y as f32 / 90.0).clamp(0.0, 1.0);
            let wanted = (0.04 + 0.1 * force + 0.2 * height) * open;
            wind.volume += (wanted - wind.volume) * 0.04;
            wind.pitch = 0.75 + 0.45 * force;
        }
        if let Some(sea) = engine.audio.get_mut(self.sea) {
            let near = (1.0 - eye.y as f32 / 25.0).clamp(0.0, 1.0);
            let shore = (1.0 - (ground as f32 / 9.0).abs()).clamp(0.0, 1.0);
            let wanted = near * (0.03 + 0.16 * shore * swell(5.3)) * open;
            sea.volume += (wanted - sea.volume) * 0.04;
        }
        if time < self.next_song || is_under_water {
            return;
        }
        let turn = self.rng.range(0.0, TAU);
        let reach = f64::from(self.rng.range(8.0, 30.0));
        let way = DVec3::new(f64::from(turn.cos()), 0.2, f64::from(turn.sin()));
        let is_day = (5.5..20.5).contains(&hour);
        let song = if is_buried {
            Play::new(&self.drip).volume(0.3).pitch(self.rng.range(0.8, 1.3))
        } else {
            let index = self.rng.below(self.birds.len() as u32) as usize;
            Play::new(&self.birds[index]).volume(0.25).pitch(self.rng.range(0.9, 1.15))
        };
        if is_buried || is_day {
            engine.audio.play(song.on(Bus::Ambience).at(eye + way * reach).reach(6.0, 60.0));
        }
        self.next_song = time + f64::from(self.rng.range(0.8, 6.0));
    }
}
