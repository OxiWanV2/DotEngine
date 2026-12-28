#![allow(clippy::unwrap_used)]

mod common;

use common::full_model;
use dot_format::{FormatError, Limits, Model};

fn load(bytes: &[u8]) -> Result<Model, FormatError> {
    Model::from_bytes(bytes, &Limits::default())
}

/// Recalcule la somme de l'en-tête pour atteindre les contrôles situés derrière elle.
fn reseal(bytes: &mut [u8]) {
    let count = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(&bytes[..28]);
    hasher.update(&bytes[32..32 + count * 24]);
    let crc = hasher.finalize();
    bytes[28..32].copy_from_slice(&crc.to_le_bytes());
}

#[test]
fn tout_fichier_tronque_est_refuse() {
    let bytes = full_model().to_bytes().unwrap();
    for length in 0..bytes.len() {
        assert!(load(&bytes[..length]).is_err(), "accepté à {length} octets");
    }
}

#[test]
fn tout_octet_altere_est_detecte() {
    let mut bytes = full_model().to_bytes().unwrap();
    for index in 0..bytes.len() {
        for mask in [0x01, 0x80, 0xff] {
            bytes[index] ^= mask;
            assert!(load(&bytes).is_err(), "octet {index} altéré sans être détecté");
            bytes[index] ^= mask;
        }
    }
    assert!(load(&bytes).is_ok());
}

#[test]
fn des_donnees_en_trop_sont_refusees() {
    let mut bytes = full_model().to_bytes().unwrap();
    bytes.push(0);
    assert!(matches!(load(&bytes), Err(FormatError::Corrupt(_))));
}

#[test]
fn une_taille_annoncee_ne_depasse_jamais_le_fichier() {
    let original = full_model().to_bytes().unwrap();
    let count = u32::from_le_bytes(original[8..12].try_into().unwrap()) as usize;
    for entry in 0..count {
        for length in [u64::MAX, u64::MAX / 2, 1 << 40, original.len() as u64] {
            let mut bytes = original.clone();
            let at = 32 + entry * 24 + 16;
            bytes[at..at + 8].copy_from_slice(&length.to_le_bytes());
            reseal(&mut bytes);
            assert!(load(&bytes).is_err());
        }
    }
}

#[test]
fn un_bloc_inconnu_suit_la_regle_de_casse() {
    let mut bytes = Model::new().to_bytes().unwrap();
    let find = |bytes: &[u8], tag: &[u8]| bytes.windows(4).position(|w| w == tag).unwrap();

    let at = find(&bytes, b"GRUP");
    bytes[at..at + 4].copy_from_slice(b"ZZZZ");
    reseal(&mut bytes);
    assert!(matches!(load(&bytes), Err(FormatError::UnknownChunk(_))));

    bytes[at..at + 4].copy_from_slice(b"zzzz");
    reseal(&mut bytes);
    assert!(matches!(load(&bytes), Err(FormatError::MissingChunk(_))));

    bytes[at..at + 4].copy_from_slice(b"MATL");
    reseal(&mut bytes);
    assert!(load(&bytes).is_err());
}

#[test]
fn les_limites_sont_respectees() {
    let bytes = full_model().to_bytes().unwrap();
    let base = Limits::default();
    for limits in [
        Limits { max_dots: 11, ..base },
        Limits { max_groups: 1, ..base },
        Limits { max_shapes: 0, ..base },
        Limits { max_clips: 0, ..base },
        Limits { max_keys: 1, ..base },
        Limits { max_nodes: 2, ..base },
        Limits { max_meta: 1, ..base },
        Limits { max_text: 5, ..base },
    ] {
        let result = Model::from_bytes(&bytes, &limits);
        assert!(result.is_err(), "limite ignorée : {limits:?}");
    }
    assert!(Model::from_bytes(&bytes, &Limits::untrusted()).is_ok());
}

#[test]
fn un_modele_invalide_n_est_jamais_ecrit() {
    let breakages: [fn(&mut Model); 16] = [
        |m| m.dots[2].position[1] = f32::NAN,
        |m| m.dots[2].position[1] = 1.0e9,
        |m| m.dots[0].size = 0.0,
        |m| m.dots[0].size = f32::INFINITY,
        |m| m.dots[0].group = 2,
        |m| m.dots[0].material = 9,
        |m| m.dots[0].shape = 200,
        |m| m.groups[1].parent = Some(1),
        |m| m.groups[1].rotation = [0.0; 4],
        |m| m.groups[0].name = "a\nb".into(),
        |m| m.groups.clear(),
        |m| m.materials[0].roughness = 1.5,
        |m| m.shapes[0].field.clear(),
        |m| m.clips[0].tracks[0].keys.reverse(),
        |m| m.tree.as_mut().unwrap().nodes[1].count = 2,
        |m| m.tree.as_mut().unwrap().nodes[0].first_child = 0,
    ];
    for (index, breakage) in breakages.into_iter().enumerate() {
        let mut model = full_model();
        breakage(&mut model);
        assert!(model.to_bytes().is_err(), "anomalie {index} acceptée");
    }
}

#[test]
fn des_octets_au_hasard_ne_font_jamais_paniquer() {
    let original = full_model().to_bytes().unwrap();
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..20_000 {
        let mut bytes = original.clone();
        for _ in 0..1 + random() % 8 {
            let index = random() as usize % bytes.len();
            bytes[index] = random() as u8;
        }
        if random() % 2 == 0 {
            bytes[8..12].copy_from_slice(&original[8..12]);
            reseal(&mut bytes);
        }
        let _ = load(&bytes);
    }
}
