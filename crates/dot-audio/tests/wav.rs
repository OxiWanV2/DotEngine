#![allow(clippy::unwrap_used)]

use dot_audio::{Sound, SoundError};
use dot_core::rng::Rng;

fn wav(kind: u16, channels: u16, bits: u16, data: &[u8]) -> Vec<u8> {
    let mut bytes = b"RIFF\0\0\0\0WAVE".to_vec();
    // Un bloc inconnu de taille impaire est suivi d'un octet de remplissage.
    bytes.extend(b"LIST\x03\0\0\0abc\0fmt \x10\0\0\0");
    bytes.extend(kind.to_le_bytes());
    bytes.extend(channels.to_le_bytes());
    bytes.extend(44_100u32.to_le_bytes());
    bytes.extend(0u32.to_le_bytes());
    bytes.extend(0u16.to_le_bytes());
    bytes.extend(bits.to_le_bytes());
    bytes.extend(b"data");
    bytes.extend((data.len() as u32).to_le_bytes());
    bytes.extend(data);
    bytes
}

fn close(sound: &Sound, expected: &[f32]) {
    assert_eq!(sound.samples().len(), expected.len());
    for (found, wanted) in sound.samples().iter().zip(expected) {
        assert!((found - wanted).abs() < 0.01, "{found} au lieu de {wanted}");
    }
}

#[test]
fn chaque_format_se_lit() {
    let expected = [0.0, 0.5, -0.5, -1.0];
    let int = |bits: u32| -> Vec<u8> {
        let half = 1i64 << (bits - 1);
        let whole = expected.map(|value| (value as f64 * half as f64) as i64);
        let size = bits as usize / 8;
        whole.iter().flat_map(|value| value.to_le_bytes()[..size].to_vec()).collect()
    };
    for bits in [16, 24, 32] {
        close(&Sound::from_wav(&wav(1, 1, bits as u16, &int(bits))).unwrap(), &expected);
    }
    close(&Sound::from_wav(&wav(1, 1, 8, &[128, 192, 64, 0])).unwrap(), &expected);
    let single: Vec<u8> = expected.iter().flat_map(|value| value.to_le_bytes()).collect();
    close(&Sound::from_wav(&wav(3, 1, 32, &single)).unwrap(), &expected);
    let double: Vec<u8> =
        expected.iter().flat_map(|value| f64::from(*value).to_le_bytes()).collect();
    close(&Sound::from_wav(&wav(3, 1, 64, &double)).unwrap(), &expected);

    let stereo = Sound::from_wav(&wav(1, 2, 16, &int(16))).unwrap();
    assert_eq!((stereo.channels(), stereo.len(), stereo.rate()), (2, 2, 44_100));
}

#[test]
fn un_son_enregistre_se_relit() {
    let samples: Vec<f32> = (0..1000).map(|index| (index as f32 * 0.05).sin()).collect();
    let sound = Sound::stereo(22_050, samples.clone());
    let read = Sound::from_wav(&sound.to_wav()).unwrap();
    assert_eq!((read.rate(), read.channels(), read.len()), (22_050, 2, 500));
    close(&read, &samples);
}

#[test]
fn un_fichier_coupe_garde_ce_qu_il_contient() {
    let whole = Sound::mono(48_000, vec![0.25; 1000]).to_wav();
    let sound = Sound::from_wav(&whole[..44 + 501]).unwrap();
    assert_eq!(sound.len(), 250);
}

#[test]
fn les_formats_inconnus_sont_refuses() {
    let unsupported = |bytes: &[u8]| {
        assert!(matches!(Sound::from_wav(bytes), Err(SoundError::Unsupported(_))));
    };
    unsupported(&wav(2, 1, 4, &[0; 8]));
    unsupported(&wav(1, 6, 16, &[0; 24]));
    unsupported(&wav(1, 0, 16, &[0; 24]));
    unsupported(&wav(1, 1, 12, &[0; 24]));
    assert!(matches!(Sound::from_wav(b"OggS"), Err(SoundError::NotWav)));
    assert!(matches!(Sound::from_wav(b"RIFF\0\0\0\0WAVE"), Err(SoundError::Damaged(_))));
}

#[test]
fn un_fichier_abime_ne_fait_jamais_planter() {
    let source = wav(1, 2, 24, &[7; 96]);
    let mut rng = Rng::new(3);
    for _ in 0..60_000 {
        let mut bytes = source.clone();
        for _ in 0..=rng.below(6) {
            let at = rng.below(bytes.len() as u32) as usize;
            bytes[at] = rng.next_u32() as u8;
        }
        bytes.truncate(rng.below(bytes.len() as u32 * 2) as usize);
        if let Ok(sound) = Sound::from_wav(&bytes) {
            assert!(sound.samples().len() <= bytes.len());
            assert!(sound.samples().iter().all(|value| value.is_finite()));
        }
    }
}
