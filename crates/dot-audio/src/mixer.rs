use std::f32::consts::TAU;
use std::sync::mpsc::{Receiver, SyncSender};

use crate::audio::{MAX_VOICES, VoiceId};
use crate::room::{Reverb, Room};
use crate::sound::Sound;

/// Instants calculés ensemble. Les réglages glissent de l'un à l'autre.
const BLOCK: usize = 128;
/// Temps que met un réglage pour rejoindre sa valeur, en secondes : plus court, il grésille.
const GLIDE: f32 = 0.012;
/// Plus courte entrée ou sortie d'un son coupé, en secondes.
const SOFTEST: f32 = 0.005;
/// Niveau que la sortie ne dépasse jamais.
const CEILING: f32 = 0.97;
const RECOVERY: f32 = 0.25;

/// Famille de sons réglée et mise en pause ensemble.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Bus {
    #[default]
    Effects,
    Ambience,
    Music,
    Interface,
}

impl Bus {
    pub const ALL: [Self; 4] = [Self::Effects, Self::Ambience, Self::Music, Self::Interface];
}

/// Réglages d'une voix, tels que le mélange les applique.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Target {
    pub gains: [f32; 2],
    /// Retard de chaque oreille, en secondes.
    pub delays: [f32; 2],
    pub speed: f32,
    pub muffle: f32,
    pub echo: f32,
    /// Vient d'un endroit : les deux canaux n'en font qu'un.
    pub is_placed: bool,
}

impl Target {
    fn mix(&self, other: &Self, share: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * share;
        Self {
            gains: [0, 1].map(|ear| mix(self.gains[ear], other.gains[ear])),
            delays: [0, 1].map(|ear| mix(self.delays[ear], other.delays[ear])),
            speed: mix(self.speed, other.speed),
            muffle: mix(self.muffle, other.muffle),
            echo: mix(self.echo, other.echo),
            is_placed: other.is_placed,
        }
    }
}

#[derive(Debug)]
pub(crate) enum Command {
    Start { id: VoiceId, sound: Sound, from: f64, is_looped: bool, bus: Bus, target: Target },
    Tune(VoiceId, Target),
    Stop(VoiceId, f32),
    Levels { master: f32, buses: [f32; 4], are_paused: [bool; 4] },
    Room(Room),
}

struct Voice {
    id: VoiceId,
    sound: Sound,
    cursor: f64,
    is_looped: bool,
    bus: Bus,
    now: Target,
    goal: Target,
    level: f32,
    /// Changement du niveau par instant : positif à l'entrée, négatif à la sortie.
    slope: f32,
    dull: [f32; 2],
}

/// Mélange de toutes les voix, mené par le fil du son.
pub(crate) struct Mixer {
    rate: f32,
    commands: Receiver<Command>,
    /// Les sons finis repartent vers le jeu, qui libère leur mémoire.
    ended: SyncSender<(VoiceId, Sound)>,
    voices: Vec<Voice>,
    master: [f32; 2],
    buses: [[f32; 2]; 4],
    are_paused: [bool; 4],
    reverb: Reverb,
    room: Room,
    /// Bloc calculé d'avance : le volume baisse avant un éclat trop fort, pas après.
    pending: [[f32; 2]; BLOCK],
    pending_peak: f32,
    limit: f32,
    ready: [[f32; 2]; BLOCK],
    /// Instants du bloc prêt déjà rendus.
    used: usize,
}

impl Mixer {
    pub fn new(
        rate: u32,
        commands: Receiver<Command>,
        ended: SyncSender<(VoiceId, Sound)>,
    ) -> Self {
        Self {
            rate: rate as f32,
            commands,
            ended,
            voices: Vec::with_capacity(MAX_VOICES * 2),
            master: [1.0; 2],
            buses: [[1.0; 2]; 4],
            are_paused: [false; 4],
            reverb: Reverb::new(rate as f32),
            room: Room::OPEN,
            pending: [[0.0; 2]; BLOCK],
            pending_peak: 0.0,
            limit: 1.0,
            ready: [[0.0; 2]; BLOCK],
            used: BLOCK,
        }
    }

    /// S'adapte à une nouvelle sortie. À ne pas appeler depuis le fil du son.
    #[cfg(feature = "output")]
    pub fn set_rate(&mut self, rate: u32) {
        if rate as f32 != self.rate {
            self.rate = rate as f32;
            self.reverb = Reverb::new(self.rate);
            self.reverb.set(self.room);
        }
    }

    pub fn rate(&self) -> f32 {
        self.rate
    }

    /// Remplit une sortie dont les valeurs de chaque canal alternent.
    pub fn render(&mut self, output: &mut [f32], channels: usize) {
        self.obey();
        for frame in output.chunks_exact_mut(channels.max(1)) {
            if self.used == BLOCK {
                self.advance();
                self.used = 0;
            }
            let [left, right] = self.ready[self.used];
            self.used += 1;
            match frame {
                [middle] => *middle = (left + right) * 0.5,
                [a, b, others @ ..] => {
                    (*a, *b) = (left, right);
                    others.fill(0.0);
                }
                [] => {}
            }
        }
    }

    fn obey(&mut self) {
        while let Ok(command) = self.commands.try_recv() {
            match command {
                Command::Start { id, sound, from, is_looped, bus, target } => {
                    if self.voices.len() == self.voices.capacity() {
                        continue;
                    }
                    let cursor = from.max(0.0) * f64::from(sound.rate());
                    let is_whole = cursor == 0.0;
                    let level = if is_whole { 1.0 } else { 0.0 };
                    let slope = if is_whole { 0.0 } else { 1.0 / (SOFTEST * self.rate) };
                    self.voices.push(Voice {
                        id,
                        sound,
                        cursor,
                        is_looped,
                        bus,
                        now: target,
                        goal: target,
                        level,
                        slope,
                        dull: [0.0; 2],
                    });
                }
                Command::Tune(id, target) => {
                    if let Some(voice) = self.voices.iter_mut().find(|voice| voice.id == id) {
                        voice.goal = target;
                    }
                }
                Command::Stop(id, fade) => {
                    if let Some(voice) = self.voices.iter_mut().find(|voice| voice.id == id) {
                        voice.slope = -1.0 / (fade.max(SOFTEST) * self.rate);
                    }
                }
                Command::Levels { master, buses, are_paused } => {
                    self.master[1] = master;
                    for (known, new) in self.buses.iter_mut().zip(buses) {
                        known[1] = new;
                    }
                    self.are_paused = are_paused;
                }
                Command::Room(room) => {
                    self.room = room;
                    self.reverb.set(room);
                }
            }
        }
    }

    /// Calcule le bloc suivant, et donne sa forme finale au précédent.
    fn advance(&mut self) {
        let share = 1.0 - (-(BLOCK as f32) / (GLIDE * self.rate)).exp();
        let mut sum = [[0.0f32; 2]; BLOCK];
        let mut echo = [0.0f32; BLOCK];
        let mut buses = [[0.0f32; 2]; 4];
        for (index, (level, spans)) in self.buses.iter_mut().zip(&mut buses).enumerate() {
            let goal = if self.are_paused[index] { 0.0 } else { level[1] };
            let next = level[0] + (goal - level[0]) * share;
            let next = if (next - goal).abs() < 1.0e-4 { goal } else { next };
            *spans = [level[0], next];
            level[0] = next;
        }
        for voice in &mut self.voices {
            let bus = voice.bus as usize;
            let is_frozen = self.are_paused[bus] && buses[bus] == [0.0; 2] && voice.slope >= 0.0;
            if !is_frozen {
                voice.add(self.rate, share, buses[bus], &mut sum, &mut echo);
            }
        }
        let ended = &self.ended;
        self.voices.retain(|voice| {
            // Un jeu trop occupé pour écouter l'apprendra au bloc suivant.
            !voice.is_over() || ended.try_send((voice.id, voice.sound.clone())).is_err()
        });
        self.reverb.add(&echo, &mut sum);

        let master = self.master[0] + (self.master[1] - self.master[0]) * share;
        let peak = sum.iter().flatten().fold(0.0f32, |peak, value| peak.max(value.abs()))
            * self.master[0].max(master);
        let allowed = |peak: f32| (CEILING / peak.max(1.0e-6)).min(1.0);
        let rise = 1.0 - (-(BLOCK as f32) / (RECOVERY * self.rate)).exp();
        let calm = self.limit + (1.0 - self.limit) * rise;
        let limit = calm.min(allowed(self.pending_peak)).min(allowed(peak));
        let waiting = std::mem::replace(&mut self.pending, sum);
        for (index, (out, value)) in self.ready.iter_mut().zip(waiting).enumerate() {
            let part = index as f32 / BLOCK as f32;
            let gain = self.limit + (limit - self.limit) * part;
            *out = value.map(|value| value * gain);
        }
        for (index, value) in self.pending.iter_mut().enumerate() {
            let part = index as f32 / BLOCK as f32;
            let gain = self.master[0] + (master - self.master[0]) * part;
            *value = value.map(|value| value * gain);
        }
        (self.master[0], self.limit, self.pending_peak) = (master, limit, peak);
    }
}

impl Voice {
    fn is_over(&self) -> bool {
        let margin = 0.01 * f64::from(self.sound.rate());
        (self.slope < 0.0 && self.level <= 0.0)
            || (!self.is_looped && self.cursor > self.sound.len() as f64 + margin)
    }

    fn add(
        &mut self,
        rate: f32,
        share: f32,
        bus: [f32; 2],
        sum: &mut [[f32; 2]; BLOCK],
        echo: &mut [f32; BLOCK],
    ) {
        let (now, next) = (self.now, self.now.mix(&self.goal, share));
        let own_rate = f64::from(self.sound.rate());
        let ratio = own_rate / f64::from(rate);
        // De 20 kHz, où rien ne s'entend, à 300 Hz, derrière un mur.
        let damping = |muffle: f32| {
            let highest = 20_000.0 * 0.015f32.powf(muffle);
            1.0 - (-TAU * highest / rate).exp()
        };
        let is_clear = now.muffle.max(next.muffle) < 1.0e-3;
        let damping = [damping(now.muffle), damping(next.muffle)];
        for index in 0..BLOCK {
            let part = index as f32 / BLOCK as f32;
            let mix = |a: f32, b: f32| a + (b - a) * part;
            self.level = (self.level + self.slope).clamp(0.0, 1.0);
            if self.is_over() {
                break;
            }
            let loud = self.level * mix(bus[0], bus[1]);
            let mut heard = 0.0;
            for ear in 0..2 {
                let delay = f64::from(mix(now.delays[ear], next.delays[ear])) * own_rate;
                let value = self.hear(ear, self.cursor - delay, next.is_placed);
                let dull = &mut self.dull[ear];
                *dull += (value - *dull) * mix(damping[0], damping[1]);
                let value = if is_clear { value } else { *dull };
                sum[index][ear] += value * mix(now.gains[ear], next.gains[ear]) * loud;
                heard += value * 0.5;
            }
            echo[index] += heard * mix(now.echo, next.echo) * loud;
            self.cursor += f64::from(mix(now.speed, next.speed)) * ratio;
        }
        self.now = next;
    }

    fn hear(&self, ear: usize, position: f64, is_placed: bool) -> f32 {
        if position < 0.0 {
            return 0.0;
        }
        let read = |channel| self.sound.read(channel, position, self.is_looped);
        match (self.sound.channels(), is_placed) {
            (1, _) => read(0),
            (_, true) => (read(0) + read(1)) * 0.5,
            _ => read(ear),
        }
    }
}
