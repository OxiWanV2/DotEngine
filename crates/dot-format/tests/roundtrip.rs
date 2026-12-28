#![allow(clippy::unwrap_used)]

mod common;

use std::io::Cursor;

use common::full_model;
use dot_format::{
    DOT_BYTES, Dot, Limits, Model, ModelFile, NO_NORMAL, decode_normal, encode_normal,
};

#[test]
fn un_modele_complet_se_relit_a_l_identique() {
    let model = full_model();
    let bytes = model.to_bytes().unwrap();
    assert_eq!(Model::from_bytes(&bytes, &Limits::default()).unwrap(), model);
}

#[test]
fn un_modele_vide_se_relit_a_l_identique() {
    let model = Model::new();
    let bytes = model.to_bytes().unwrap();
    assert_eq!(Model::from_bytes(&bytes, &Limits::default()).unwrap(), model);
}

#[test]
fn l_ecriture_est_toujours_la_meme() {
    assert_eq!(full_model().to_bytes().unwrap(), full_model().to_bytes().unwrap());
}

#[test]
fn un_grand_modele_occupe_plusieurs_blocs() {
    let dots = (0..50_000)
        .map(|i| Dot::new([i as f32, (i % 7) as f32, 0.5], 1.0, [i as u8, 0, 0, 255]))
        .collect();
    let model = Model::from_dots(dots);
    let bytes = model.to_bytes().unwrap();
    assert!(bytes.len() > 50_000 * DOT_BYTES);
    assert_eq!(Model::from_bytes(&bytes, &Limits::default()).unwrap(), model);
}

#[test]
fn les_noeuds_se_lisent_un_par_un() {
    let model = full_model();
    let bytes = model.to_bytes().unwrap();
    let mut file = ModelFile::new(Cursor::new(&bytes), &Limits::default()).unwrap();
    assert_eq!(file.dot_count() as usize, model.dots.len());
    assert!(file.skeleton().dots.is_empty());
    for (index, node) in model.tree.as_ref().unwrap().nodes.iter().enumerate().rev() {
        assert_eq!(file.read_node(index).unwrap(), model.dots[node.dots()]);
    }
    assert!(file.read_node(99).is_err());
}

#[test]
fn enregistrer_remplace_le_fichier_sans_rien_laisser() {
    let directory = std::env::temp_dir().join(format!("dotm-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("modele.dotm");

    Model::new().save(&path).unwrap();
    let model = full_model();
    model.save(&path).unwrap();
    assert_eq!(Model::load(&path).unwrap(), model);
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 1);

    let mut broken = model;
    broken.dots[0].size = f32::NAN;
    assert!(broken.save(&path).is_err());
    assert!(Model::load(&path).is_ok());
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 1);
    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn les_normales_gardent_leur_direction() {
    for i in 0..2000 {
        let height = 1.0 - 2.0 * (i as f32 + 0.5) / 2000.0;
        let angle = i as f32 * 2.399_963;
        let radius = (1.0 - height * height).sqrt();
        let normal = [radius * angle.cos(), height, radius * angle.sin()];
        let decoded = decode_normal(encode_normal(normal)).unwrap();
        let dot: f32 = normal.iter().zip(decoded).map(|(a, b)| a * b).sum();
        assert!(dot > 0.999_999, "{normal:?} devient {decoded:?}");
    }
    assert_eq!(encode_normal([0.0; 3]), NO_NORMAL);
    assert_eq!(encode_normal([f32::NAN, 0.0, 1.0]), NO_NORMAL);
    assert_eq!(decode_normal(NO_NORMAL), None);
}
