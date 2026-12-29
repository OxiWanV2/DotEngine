use std::collections::HashMap;
use std::path::{Path, PathBuf};

use dot_audio::{Audio, Play, Sound, VoiceId};
use glam::{DVec3, Vec3};

use crate::world::{ObjectId, World};

/// Extinction d'un son dont l'objet a disparu, en secondes.
const FADE: f32 = 0.15;
/// Vitesse au-delà de laquelle un déplacement est un changement de place, en mètres par seconde.
const FASTEST: f32 = 200.0;

/// Sons chargés, et sons accrochés à un objet.
#[derive(Debug, Default)]
pub(crate) struct Sounds {
    files: HashMap<PathBuf, Sound>,
    carried: Vec<Carried>,
}

#[derive(Debug)]
struct Carried {
    voice: VoiceId,
    object: ObjectId,
    /// Point du repère de l'objet d'où vient le son.
    offset: DVec3,
    last: DVec3,
}

impl Sounds {
    pub fn known(&self, file: &Path) -> Option<Sound> {
        self.files.get(file).cloned()
    }

    pub fn keep(&mut self, file: &Path, sound: &Sound) {
        self.files.insert(file.into(), sound.clone());
    }

    pub fn carry(
        &mut self,
        audio: &mut Audio,
        world: &World,
        object: ObjectId,
        play: Play,
    ) -> VoiceId {
        let offset = play.place.unwrap_or(DVec3::ZERO);
        let last = world.shown(object).apply(offset);
        let play = if world.contains(object) { play } else { play.volume(0.0) };
        let voice = audio.play(play.at(last));
        self.carried.push(Carried { voice, object, offset, last });
        voice
    }

    pub fn follow(&mut self, audio: &mut Audio, world: &World, elapsed: f32) {
        self.carried.retain_mut(|carried| {
            let Some(play) = audio.get_mut(carried.voice) else {
                return false;
            };
            if !world.contains(carried.object) {
                play.velocity = Vec3::ZERO;
                if play.is_looped {
                    audio.stop(carried.voice, FADE);
                }
                return false;
            }
            let place = world.shown(carried.object).apply(carried.offset);
            if elapsed > 0.0 {
                let speed = (place - carried.last).as_vec3() / elapsed;
                let speed = if speed.length() < FASTEST { speed } else { Vec3::ZERO };
                play.velocity += (speed - play.velocity) * (elapsed * 10.0).min(1.0);
                carried.last = place;
            }
            play.place = Some(place);
            true
        });
    }
}
