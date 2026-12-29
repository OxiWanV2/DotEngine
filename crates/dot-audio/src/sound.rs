use std::f32::consts::FRAC_PI_2;
use std::path::Path;
use std::sync::Arc;

/// Un fichier plus gros que cela n'est pas un son de jeu.
const MAX_BYTES: u64 = 256 << 20;
const MAX_RATE: u32 = 384_000;

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SoundError {
    #[error("lecture impossible : {0}")]
    Io(#[from] std::io::Error),
    #[error("ce n'est pas un fichier WAV")]
    NotWav,
    #[error("fichier WAV abîmé : {0}")]
    Damaged(&'static str),
    #[error("format de son non pris en charge : {0}")]
    Unsupported(String),
    #[error("ce son dépasse 256 Mio")]
    TooLarge,
}

/// Son entier en mémoire. Ses copies partagent les mêmes données.
#[derive(Clone)]
pub struct Sound {
    data: Arc<Data>,
}

struct Data {
    rate: u32,
    channels: usize,
    samples: Vec<f32>,
}

impl std::fmt::Debug for Sound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Sound({:.2} s, {} Hz)", self.seconds(), self.data.rate)
    }
}

impl PartialEq for Sound {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.data, &other.data)
    }
}

impl Sound {
    /// Son d'une oreille.
    pub fn mono(rate: u32, samples: Vec<f32>) -> Self {
        Self::new(rate, 1, samples)
    }

    /// Son de deux oreilles, dont les valeurs alternent : gauche, droite, gauche...
    pub fn stereo(rate: u32, samples: Vec<f32>) -> Self {
        Self::new(rate, 2, samples)
    }

    fn new(rate: u32, channels: usize, mut samples: Vec<f32>) -> Self {
        samples.truncate(samples.len() / channels * channels);
        for sample in &mut samples {
            *sample = if sample.is_finite() { sample.clamp(-8.0, 8.0) } else { 0.0 };
        }
        Self { data: Arc::new(Data { rate: rate.clamp(1, MAX_RATE), channels, samples }) }
    }

    pub fn load(path: impl AsRef<Path>) -> Result<Self, SoundError> {
        let path = path.as_ref();
        if std::fs::metadata(path)?.len() > MAX_BYTES {
            return Err(SoundError::TooLarge);
        }
        Self::from_wav(&std::fs::read(path)?)
    }

    /// Lit un fichier WAV d'un ou deux canaux : entiers de 8 à 32 bits, ou flottants.
    pub fn from_wav(bytes: &[u8]) -> Result<Self, SoundError> {
        let is_riff = bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE");
        let mut rest = bytes.get(12..).filter(|_| is_riff).ok_or(SoundError::NotWav)?;
        let mut layout = None;
        while let Some((name, tail)) = rest.split_first_chunk::<4>() {
            let (size, tail) = tail.split_first_chunk().ok_or(SoundError::Damaged("bloc coupé"))?;
            let size = u32::from_le_bytes(*size) as usize;
            // Un enregistrement interrompu annonce souvent plus de données qu'il n'en contient.
            let (body, next) = tail.split_at(size.min(tail.len()));
            match name {
                b"fmt " => layout = Some(Layout::read(body)?),
                b"data" => {
                    let layout = layout.ok_or(SoundError::Damaged("format absent"))?;
                    return Ok(Self::new(layout.rate, layout.channels, layout.decode(body)));
                }
                _ => {}
            }
            rest = next.get(size % 2..).unwrap_or_default();
        }
        Err(SoundError::Damaged("aucune donnée"))
    }

    /// Fichier WAV de 16 bits.
    pub fn to_wav(&self) -> Vec<u8> {
        let Data { rate, channels, samples } = &*self.data;
        let (width, size) = (channels * 2, samples.len() * 2);
        let mut bytes = Vec::with_capacity(44 + size);
        bytes.extend(b"RIFF");
        bytes.extend((36 + size as u32).to_le_bytes());
        bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0");
        bytes.extend((*channels as u16).to_le_bytes());
        bytes.extend(rate.to_le_bytes());
        bytes.extend((rate * width as u32).to_le_bytes());
        bytes.extend((width as u16).to_le_bytes());
        bytes.extend(b"\x10\0data");
        bytes.extend((size as u32).to_le_bytes());
        let whole = |sample: &f32| (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        bytes.extend(samples.iter().flat_map(|sample| whole(sample).to_le_bytes()));
        bytes
    }

    pub fn rate(&self) -> u32 {
        self.data.rate
    }

    pub fn channels(&self) -> usize {
        self.data.channels
    }

    pub fn samples(&self) -> &[f32] {
        &self.data.samples
    }

    /// Nombre d'instants.
    pub fn len(&self) -> usize {
        self.data.samples.len() / self.data.channels
    }

    pub fn is_empty(&self) -> bool {
        self.data.samples.is_empty()
    }

    pub fn seconds(&self) -> f32 {
        self.len() as f32 / self.data.rate as f32
    }

    /// Fond les `overlap` dernières secondes dans les premières, pour une boucle sans raccord.
    pub fn seamless(&self, overlap: f32) -> Self {
        let Data { rate, channels, ref samples } = *self.data;
        let overlap = (overlap.max(0.0) * rate as f32) as usize;
        let overlap = overlap.min(self.len() / 2);
        let rest = self.len() - overlap;
        let mut joined = samples[..rest * channels].to_vec();
        for (index, sample) in joined.iter_mut().take(overlap * channels).enumerate() {
            let part = (index / channels) as f32 / overlap as f32 * FRAC_PI_2;
            *sample = *sample * part.sin() + samples[rest * channels + index] * part.cos();
        }
        Self::new(rate, channels, joined)
    }

    /// Valeur entre deux instants, par une courbe qui passe par les quatre plus proches.
    pub(crate) fn read(&self, channel: usize, position: f64, is_looped: bool) -> f32 {
        let start = position.floor();
        let part = (position - start) as f32;
        let (first, count) = (start as i64, self.len() as i64);
        let at = |step: i64| {
            let index = first + step;
            let index = if is_looped { index.rem_euclid(count) } else { index };
            if (0..count).contains(&index) {
                self.data.samples[index as usize * self.data.channels + channel]
            } else {
                0.0
            }
        };
        let (a, b, c, d) = (at(-1), at(0), at(1), at(2));
        let bend = [c - a, 2.0 * a - 5.0 * b + 4.0 * c - d, 3.0 * (b - c) + d - a];
        b + 0.5 * part * (bend[0] + part * (bend[1] + part * bend[2]))
    }
}

struct Layout {
    rate: u32,
    channels: usize,
    bits: u16,
    is_float: bool,
}

impl Layout {
    fn read(body: &[u8]) -> Result<Self, SoundError> {
        let short = |at: usize| Some(u16::from_le_bytes(body.get(at..at + 2)?.try_into().ok()?));
        let long = |at: usize| Some(u32::from_le_bytes(body.get(at..at + 4)?.try_into().ok()?));
        let parts = (short(0), short(2), long(4), short(14));
        let (Some(kind), Some(channels), Some(rate), Some(bits)) = parts else {
            return Err(SoundError::Damaged("format coupé"));
        };
        // Le format étendu cache le vrai au début d'un identifiant.
        let kind = if kind == 0xfffe { short(24).unwrap_or(0) } else { kind };
        let is_float = kind == 3;
        let is_known = match kind {
            1 => matches!(bits, 8 | 16 | 24 | 32),
            3 => matches!(bits, 32 | 64),
            _ => false,
        };
        if !is_known {
            return Err(SoundError::Unsupported(format!("type {kind} de {bits} bits")));
        }
        if !(1..=2).contains(&channels) {
            return Err(SoundError::Unsupported(format!("{channels} canaux")));
        }
        if !(1000..=MAX_RATE).contains(&rate) {
            return Err(SoundError::Unsupported(format!("{rate} Hz")));
        }
        Ok(Self { rate, channels: usize::from(channels), bits, is_float })
    }

    fn decode(&self, body: &[u8]) -> Vec<f32> {
        let whole = |bytes: &[u8]| {
            let mut wide = [0; 4];
            wide[4 - bytes.len()..].copy_from_slice(bytes);
            i32::from_le_bytes(wide) as f32 / 2_147_483_648.0
        };
        let pieces = body.chunks_exact(usize::from(self.bits / 8));
        match (self.is_float, self.bits) {
            (true, 64) => pieces
                .map(|piece| piece.try_into().map_or(0.0, f64::from_le_bytes) as f32)
                .collect(),
            (true, _) => {
                pieces.map(|piece| piece.try_into().map_or(0.0, f32::from_le_bytes)).collect()
            }
            // Seuls les entiers de 8 bits n'ont pas de signe.
            (_, 8) => body.iter().map(|byte| (f32::from(*byte) - 128.0) / 128.0).collect(),
            _ => pieces.map(whole).collect(),
        }
    }
}
