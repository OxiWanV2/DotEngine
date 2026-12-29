use std::f32::consts::TAU;

/// Longueurs des lignes, en part de la plus longue : leurs rapports évitent les battements.
const LINES: [f32; 8] = [1.0, 0.917, 0.831, 0.757, 0.683, 0.619, 0.547, 0.479];
const SPEED_OF_SOUND: f32 = 343.0;
/// Plus grande pièce, en mètres.
const WIDEST: f32 = 120.0;

/// Écho du lieu où se trouve le joueur.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Room {
    /// Distance entre les murs, en mètres.
    pub size: f32,
    /// Temps que met l'écho pour s'éteindre, en secondes.
    pub decay: f32,
    /// Force de l'écho, de zéro à un. À zéro, il ne coûte rien.
    pub wet: f32,
}

impl Default for Room {
    fn default() -> Self {
        Self::OPEN
    }
}

impl Room {
    /// Dehors, sans écho.
    pub const OPEN: Self = Self { size: 10.0, decay: 0.5, wet: 0.0 };
    pub const CHAMBER: Self = Self { size: 6.0, decay: 0.5, wet: 0.25 };
    pub const HALL: Self = Self { size: 25.0, decay: 1.8, wet: 0.35 };
    pub const CAVE: Self = Self { size: 50.0, decay: 3.5, wet: 0.5 };
}

/// Lignes à retard qui se nourrissent les unes les autres, comme le son entre des murs.
pub(crate) struct Reverb {
    rate: f32,
    lines: [Line; 8],
    wet: f32,
    goal: f32,
    /// Reste d'écho, en instants, avant que les lignes soient silencieuses.
    tail: u32,
    decay: f32,
}

struct Line {
    buffer: Vec<f32>,
    at: usize,
    length: usize,
    gain: f32,
    dull: f32,
}

impl Reverb {
    pub fn new(rate: f32) -> Self {
        let longest = (WIDEST / SPEED_OF_SOUND * rate) as usize + 2;
        let lines = LINES.map(|share| Line {
            buffer: vec![0.0; (longest as f32 * share) as usize + 2],
            at: 0,
            length: 1,
            gain: 0.0,
            dull: 0.0,
        });
        let mut reverb = Self { rate, lines, wet: 0.0, goal: 0.0, tail: 0, decay: 0.0 };
        reverb.set(Room::OPEN);
        reverb
    }

    /// Ne réserve aucune mémoire : peut être appelé pendant que le son joue.
    pub fn set(&mut self, room: Room) {
        let longest = room.size.clamp(1.0, WIDEST) / SPEED_OF_SOUND * self.rate;
        self.decay = room.decay.clamp(0.05, 20.0) * self.rate;
        for (line, share) in self.lines.iter_mut().zip(LINES) {
            line.length = ((longest * share) as usize).clamp(1, line.buffer.len() - 1);
            // Mille fois plus faible au bout du temps demandé.
            line.gain = 0.001f32.powf(line.length as f32 / self.decay);
        }
        self.goal = room.wet.clamp(0.0, 1.0);
    }

    /// Ajoute l'écho de `input` à `output`.
    pub fn add(&mut self, input: &[f32], output: &mut [[f32; 2]]) {
        if input.iter().any(|value| value.abs() > 1.0e-6) {
            self.tail = (self.decay * 1.5) as u32 + self.lines[0].length as u32;
        }
        if self.tail == 0 || (self.wet == 0.0 && self.goal == 0.0) {
            self.wet = self.goal;
            return;
        }
        self.tail = self.tail.saturating_sub(input.len() as u32);
        let (step, damping) =
            ((self.goal - self.wet) / input.len() as f32, 1.0 - (-TAU * 5200.0 / self.rate).exp());
        for (value, out) in input.iter().zip(output) {
            self.wet += step;
            let mut heard = [0.0; 8];
            for (heard, line) in heard.iter_mut().zip(&mut self.lines) {
                let back = (line.at + line.buffer.len() - line.length) % line.buffer.len();
                // Les murs absorbent d'abord les aigus.
                line.dull += (line.buffer[back] - line.dull) * damping;
                *heard = line.dull * line.gain;
            }
            let mirror = heard.iter().sum::<f32>() * 0.25;
            for (index, (heard, line)) in heard.iter().zip(&mut self.lines).enumerate() {
                let sign = if index % 2 == 0 { 0.5 } else { -0.5 };
                // Trop faible pour s'entendre, assez pour ralentir le processeur.
                let fed = value * sign + heard - mirror;
                line.buffer[line.at] = if fed.abs() < 1.0e-12 { 0.0 } else { fed };
                line.at = (line.at + 1) % line.buffer.len();
            }
            let [a, b, c, d, e, f, g, h] = heard;
            out[0] += (a - c + e - g) * self.wet;
            out[1] += (b - d + f - h) * self.wet;
        }
        self.wet = self.goal;
    }
}
