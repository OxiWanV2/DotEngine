use std::collections::{BTreeMap, VecDeque};
use std::f32::consts::FRAC_PI_4;
#[cfg(feature = "output")]
use std::sync::mpsc::TryRecvError;
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};

use glam::{DVec3, Quat, Vec3};

use crate::mixer::{Bus, Command, Mixer, Target};
#[cfg(feature = "output")]
use crate::output::Output;
use crate::room::Room;
use crate::sound::Sound;

/// Sons joués en même temps. Au-delà, les plus faibles laissent leur place.
pub const MAX_VOICES: usize = 96;
const RATE: u32 = 48_000;
const QUEUE: usize = 1024;
const SPEED_OF_SOUND: f32 = 343.0;
/// Vitesse au-delà de laquelle un déplacement est un changement de place, en mètres par seconde.
const FASTEST: f32 = 200.0;
/// Écart d'arrivée entre les deux oreilles, en secondes, quand le son vient de côté.
const BETWEEN_EARS: f32 = 0.000_65;
/// Attente entre deux recherches de haut-parleurs, en secondes.
#[cfg(feature = "output")]
const RETRY: f32 = 5.0;

/// Son en train d'être joué.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VoiceId(u64);

/// Façon de jouer un son.
#[derive(Clone, Debug, PartialEq)]
pub struct Play {
    pub sound: Sound,
    pub volume: f32,
    /// Vitesse de lecture : à deux, le son monte d'une octave.
    pub pitch: f32,
    pub is_looped: bool,
    pub bus: Bus,
    /// D'où vient le son. Sans place, il s'entend pareil partout.
    pub place: Option<DVec3>,
    pub velocity: Vec3,
    /// Distance en dessous de laquelle le son est entier.
    pub near: f32,
    /// Distance à partir de laquelle il ne s'entend plus.
    pub far: f32,
    /// Étouffement, de zéro à un, comme derrière un mur.
    pub muffle: f32,
    /// Part du son renvoyée par les murs, pour un son qui vient d'un endroit.
    pub echo: f32,
    /// Côté d'où vient un son sans place, de -1 à gauche à 1 à droite.
    pub pan: f32,
    /// Endroit du son où commencer, en secondes.
    pub start: f32,
}

impl Play {
    pub fn new(sound: &Sound) -> Self {
        Self {
            sound: sound.clone(),
            volume: 1.0,
            pitch: 1.0,
            is_looped: false,
            bus: Bus::Effects,
            place: None,
            velocity: Vec3::ZERO,
            near: 2.0,
            far: 60.0,
            muffle: 0.0,
            echo: 1.0,
            pan: 0.0,
            start: 0.0,
        }
    }

    pub fn volume(self, volume: f32) -> Self {
        Self { volume, ..self }
    }

    pub fn pitch(self, pitch: f32) -> Self {
        Self { pitch, ..self }
    }

    pub fn looped(self) -> Self {
        Self { is_looped: true, ..self }
    }

    pub fn on(self, bus: Bus) -> Self {
        Self { bus, ..self }
    }

    pub fn at(self, place: impl Into<DVec3>) -> Self {
        Self { place: Some(place.into()), ..self }
    }

    pub fn reach(self, near: f32, far: f32) -> Self {
        Self { near, far, ..self }
    }

    pub fn muffled(self, muffle: f32) -> Self {
        Self { muffle, ..self }
    }

    pub fn panned(self, pan: f32) -> Self {
        Self { pan, ..self }
    }
}

/// Oreilles du joueur.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Listener {
    pub position: DVec3,
    /// Regarde vers -Z, comme une caméra.
    pub rotation: Quat,
    /// Recul devant la scène d'un jeu en 2D, où la profondeur ne compte pas.
    pub depth: Option<f32>,
}

impl Default for Listener {
    fn default() -> Self {
        Self { position: DVec3::ZERO, rotation: Quat::IDENTITY, depth: None }
    }
}

#[derive(Debug)]
struct Live {
    play: Play,
    sent: Target,
    is_stopping: bool,
}

/// Tous les sons d'un jeu.
pub struct Audio {
    pub listener: Listener,
    /// Écho du lieu.
    pub room: Room,
    /// Volume de l'ensemble.
    pub volume: f32,
    /// Vitesse des bruitages et de l'ambiance, pour accompagner un ralenti.
    pub speed: f32,
    volumes: [f32; 4],
    are_paused: [bool; 4],
    voices: BTreeMap<VoiceId, Live>,
    next: u64,
    /// Volumes, pauses et écho connus du mélange.
    sent: Option<(f32, [f32; 4], [bool; 4], Room)>,
    outbox: VecDeque<Command>,
    commands: SyncSender<Command>,
    ended: Receiver<(VoiceId, Sound)>,
    mixer: Arc<Mutex<Mixer>>,
    last_place: Option<DVec3>,
    drift: Vec3,
    /// Instants dus au mélange quand personne ne l'écoute.
    owed: f64,
    recording: Option<Vec<f32>>,
    #[cfg(feature = "output")]
    speakers: Option<Speakers>,
}

#[cfg(feature = "output")]
#[derive(Default)]
struct Speakers {
    output: Option<Output>,
    /// Ouverture en cours sur un autre fil : elle peut prendre bien plus d'une image.
    search: Option<Receiver<Result<Output, cpal::Error>>>,
    wait: f32,
    has_failed: bool,
}

impl std::fmt::Debug for Audio {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let voices = self.voices.len();
        f.debug_struct("Audio").field("voices", &voices).finish_non_exhaustive()
    }
}

impl Audio {
    /// Joue dans les haut-parleurs. Sans eux, le jeu continue en silence, et le son revient dès
    /// qu'il y en a.
    #[cfg(feature = "output")]
    pub fn open() -> Self {
        let mut audio = Self::silent();
        audio.speakers = Some(Speakers::default());
        audio.reconnect(0.0);
        audio
    }

    /// Ne joue rien, mais se comporte comme si : les sons avancent et se terminent.
    pub fn silent() -> Self {
        let (commands, inbox) = sync_channel(QUEUE);
        let (outbox, ended) = sync_channel(QUEUE);
        Self {
            listener: Listener::default(),
            room: Room::OPEN,
            volume: 1.0,
            speed: 1.0,
            volumes: [1.0; 4],
            are_paused: [false; 4],
            voices: BTreeMap::new(),
            next: 0,
            sent: None,
            outbox: VecDeque::new(),
            commands,
            ended,
            mixer: Arc::new(Mutex::new(Mixer::new(RATE, inbox, outbox))),
            last_place: None,
            drift: Vec3::ZERO,
            owed: 0.0,
            recording: None,
            #[cfg(feature = "output")]
            speakers: None,
        }
    }

    /// Joue un son. S'il y en a déjà trop, le plus faible s'arrête.
    pub fn play(&mut self, play: Play) -> VoiceId {
        let id = VoiceId(self.next);
        self.next += 1;
        if play.sound.is_empty() {
            return id;
        }
        let target = self.target(&play);
        let playing = self.voices.iter().filter(|(_, live)| !live.is_stopping);
        if playing.clone().count() >= MAX_VOICES {
            let quietest =
                playing.min_by(|a, b| loudness(&a.1.sent).total_cmp(&loudness(&b.1.sent)));
            match quietest {
                Some((other, live)) if loudness(&live.sent) < loudness(&target) => {
                    let other = *other;
                    self.stop(other, 0.0);
                }
                _ => return id,
            }
        }
        self.outbox.push_back(Command::Start {
            id,
            sound: play.sound.clone(),
            from: f64::from(finite(play.start, 0.0).max(0.0)),
            is_looped: play.is_looped,
            bus: play.bus,
            target,
        });
        self.voices.insert(id, Live { play, sent: target, is_stopping: false });
        self.flush();
        id
    }

    /// Réglages d'un son en cours, appliqués à la prochaine image. Rien s'il est terminé.
    pub fn get_mut(&mut self, id: VoiceId) -> Option<&mut Play> {
        self.voices.get_mut(&id).filter(|live| !live.is_stopping).map(|live| &mut live.play)
    }

    pub fn is_playing(&self, id: VoiceId) -> bool {
        self.voices.get(&id).is_some_and(|live| !live.is_stopping)
    }

    /// Nombre de sons en cours.
    pub fn len(&self) -> usize {
        self.voices.values().filter(|live| !live.is_stopping).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Éteint un son en `fade` secondes.
    pub fn stop(&mut self, id: VoiceId, fade: f32) {
        if let Some(live) = self.voices.get_mut(&id).filter(|live| !live.is_stopping) {
            live.is_stopping = true;
            self.outbox.push_back(Command::Stop(id, finite(fade, 0.0).clamp(0.0, 60.0)));
        }
    }

    /// Éteint tous les sons d'une famille.
    pub fn stop_all(&mut self, bus: Bus, fade: f32) {
        let on_bus = self.voices.iter().filter(|(_, live)| live.play.bus == bus);
        for id in on_bus.map(|(id, _)| *id).collect::<Vec<_>>() {
            self.stop(id, fade);
        }
    }

    pub fn set_volume(&mut self, bus: Bus, volume: f32) {
        self.volumes[bus as usize] = volume;
    }

    pub fn volume_of(&self, bus: Bus) -> f32 {
        self.volumes[bus as usize]
    }

    /// Fige une famille de sons, qui reprendra au même endroit.
    pub fn pause(&mut self, bus: Bus, is_paused: bool) {
        self.are_paused[bus as usize] = is_paused;
    }

    /// Vrai si des haut-parleurs jouent les sons.
    pub fn is_audible(&self) -> bool {
        #[cfg(feature = "output")]
        return self.speakers.as_ref().is_some_and(|speakers| speakers.output.is_some());
        #[cfg(not(feature = "output"))]
        false
    }

    /// Garde désormais tout ce qui est joué sans haut-parleurs, pour un test ou une vidéo.
    pub fn record(&mut self) {
        self.recording = Some(Vec::new());
    }

    /// Ce qui a été joué depuis le début de l'enregistrement.
    pub fn take_recording(&mut self) -> Sound {
        let samples = self.recording.as_mut().map(std::mem::take).unwrap_or_default();
        let rate = self.mixer.lock().unwrap_or_else(PoisonError::into_inner).rate();
        Sound::stereo(rate as u32, samples)
    }

    /// Applique les réglages et avance de `elapsed` secondes. À appeler à chaque image.
    pub fn update(&mut self, elapsed: f32) {
        while let Ok((id, _sound)) = self.ended.try_recv() {
            self.voices.remove(&id);
        }
        self.follow_listener(elapsed);
        let changes: Vec<(VoiceId, Target)> = self
            .voices
            .iter()
            .filter(|(_, live)| !live.is_stopping)
            .map(|(id, live)| (*id, self.target(&live.play)))
            .collect();
        for (id, target) in changes {
            if let Some(live) = self.voices.get_mut(&id).filter(|live| live.sent != target) {
                live.sent = target;
                self.outbox.push_back(Command::Tune(id, target));
            }
        }
        let level = |volume: f32| finite(volume, 0.0).clamp(0.0, 8.0);
        let general = (level(self.volume), self.volumes.map(level), self.are_paused, self.room);
        if self.sent != Some(general) {
            let (master, buses, are_paused, room) = general;
            if self.sent.is_none_or(|sent| sent.3 != room) {
                self.outbox.push_back(Command::Room(room));
            }
            self.outbox.push_back(Command::Levels { master, buses, are_paused });
            self.sent = Some(general);
        }
        self.flush();
        #[cfg(feature = "output")]
        self.reconnect(elapsed);
        if !self.is_audible() {
            self.pretend(elapsed);
        }
    }

    fn flush(&mut self) {
        while let Some(command) = self.outbox.pop_front() {
            match self.commands.try_send(command) {
                Ok(()) => {}
                // Le fil du son est en retard : la suite partira à la prochaine image.
                Err(TrySendError::Full(command)) => return self.outbox.push_front(command),
                Err(TrySendError::Disconnected(_)) => return self.outbox.clear(),
            }
        }
    }

    fn follow_listener(&mut self, elapsed: f32) {
        let place = self.listener.position;
        let last = self.last_place.replace(place).unwrap_or(place);
        if elapsed > 0.0 {
            let speed = (place - last).as_vec3() / elapsed;
            let speed = if speed.length() < FASTEST { speed } else { Vec3::ZERO };
            self.drift += (speed - self.drift) * (elapsed * 10.0).min(1.0);
        }
    }

    /// Fait avancer les sons que personne n'écoute.
    fn pretend(&mut self, elapsed: f32) {
        let mut mixer = self.mixer.lock().unwrap_or_else(PoisonError::into_inner);
        self.owed += f64::from(finite(elapsed, 0.0).clamp(0.0, 1.0)) * f64::from(mixer.rate());
        let count = self.owed as usize;
        self.owed -= count as f64;
        let mut heard = vec![0.0; count * 2];
        mixer.render(&mut heard, 2);
        if let Some(recording) = &mut self.recording {
            recording.append(&mut heard);
        }
    }

    #[cfg(feature = "output")]
    fn reconnect(&mut self, elapsed: f32) {
        let Some(speakers) = &mut self.speakers else { return };
        if speakers.output.as_ref().is_some_and(|output| !output.is_lost()) {
            return;
        }
        speakers.output = None;
        if let Some(search) = &speakers.search {
            let found = match search.try_recv() {
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => None,
                Ok(found) => Some(found.and_then(|output| output.start())),
            };
            speakers.search = None;
            match found {
                Some(Ok(output)) => {
                    speakers.output = Some(output);
                    speakers.has_failed = false;
                }
                Some(Err(error)) if !speakers.has_failed => {
                    log::warn!("pas de son : {error}");
                    speakers.has_failed = true;
                }
                _ => {}
            }
            return;
        }
        speakers.wait -= elapsed;
        if speakers.wait > 0.0 {
            return;
        }
        speakers.wait = RETRY;
        let (found, search) = sync_channel(1);
        let mixer = self.mixer.clone();
        let opening = std::thread::Builder::new().name("haut-parleurs".into());
        let open = move || {
            // L'échec ne dit qu'une chose : le jeu s'est arrêté entre-temps.
            let _ = found.send(Output::open(&mixer));
        };
        if opening.spawn(open).is_ok() {
            speakers.search = Some(search);
        }
    }

    /// Ce que les oreilles perçoivent d'un son.
    fn target(&self, play: &Play) -> Target {
        let volume = finite(play.volume, 0.0).clamp(0.0, 8.0);
        let pace = match play.bus {
            Bus::Effects | Bus::Ambience => finite(self.speed, 1.0),
            Bus::Music | Bus::Interface => 1.0,
        };
        let speed = finite(play.pitch * pace, 1.0).clamp(0.01, 16.0);
        let muffle = finite(play.muffle, 0.0).clamp(0.0, 1.0);
        let Some(place) = play.place.filter(|place| place.is_finite()) else {
            let pan = finite(play.pan, 0.0).clamp(-1.0, 1.0);
            let gains = [(1.0 - pan).min(1.0) * volume, (1.0 + pan).min(1.0) * volume];
            return Target { gains, speed, muffle, ..Target::default() };
        };

        let gap = (place - self.listener.position).as_vec3();
        let mut local = self.listener.rotation.inverse() * gap;
        if self.listener.depth.is_some() {
            local.z = 0.0;
        }
        let distance = local.length();
        let near = finite(play.near, 1.0).max(1.0e-3);
        let far = finite(play.far, near).max(near * 1.001);
        let away = ((distance - near) / (far - near)).clamp(0.0, 1.0);
        let fall = near / distance.max(near) * (1.0 - away * away);

        // Un son qui traverse la tête ne doit pas sauter d'une oreille à l'autre.
        let spread = local.with_z(self.listener.depth.unwrap_or(local.z)).length();
        let side = (local.x / spread.max(near * 0.4)).clamp(-1.0, 1.0);
        let (right, left) = ((side * 0.85 + 1.0) * FRAC_PI_4).sin_cos();
        let late = side * BETWEEN_EARS;
        let behind = (local.z / distance.max(near)).max(0.0);

        let way = gap.normalize_or_zero();
        let toward = |velocity: Vec3| {
            let along = finite(velocity.dot(way), 0.0);
            SPEED_OF_SOUND + along.clamp(-FASTEST, FASTEST)
        };
        let shift = toward(self.drift) / toward(play.velocity);
        Target {
            gains: [left * volume * fall, right * volume * fall],
            delays: [late.max(0.0), (-late).max(0.0)],
            speed: speed * shift,
            muffle: (muffle + behind * 0.2 + away * 0.3).min(1.0),
            echo: finite(play.echo, 0.0).clamp(0.0, 4.0) * volume * fall.sqrt() * (1.0 - away),
            is_placed: true,
        }
    }
}

fn loudness(target: &Target) -> f32 {
    target.gains[0].max(target.gains[1])
}

fn finite(value: f32, instead: f32) -> f32 {
    if value.is_finite() { value } else { instead }
}
