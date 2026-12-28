#![allow(clippy::unwrap_used)]

mod common;

use std::io::Cursor;

use common::full_model;
use dot_format::{
    DOT_BYTES, Dot, Limits, Model, ModelFile, NO_NORMAL, decode_normal, encode_normal,
};

#[test]
fn full_model_survives_a_roundtrip() {
    let model = full_model();
    let bytes = model.to_bytes().unwrap();
    assert_eq!(Model::from_bytes(&bytes, &Limits::default()).unwrap(), model);
}

#[test]
fn empty_model_survives_a_roundtrip() {
    let model = Model::new();
    let bytes = model.to_bytes().unwrap();
    assert_eq!(Model::from_bytes(&bytes, &Limits::default()).unwrap(), model);
}

#[test]
fn encoding_is_deterministic() {
    assert_eq!(full_model().to_bytes().unwrap(), full_model().to_bytes().unwrap());
}

#[test]
fn large_models_span_several_blocks() {
    let dots = (0..50_000)
        .map(|i| Dot::new([i as f32, (i % 7) as f32, 0.5], 1.0, [i as u8, 0, 0, 255]))
        .collect();
    let model = Model::from_dots(dots);
    let bytes = model.to_bytes().unwrap();
    assert!(bytes.len() > 50_000 * DOT_BYTES);
    assert_eq!(Model::from_bytes(&bytes, &Limits::default()).unwrap(), model);
}

#[test]
fn nodes_can_be_read_one_by_one() {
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
fn saving_replaces_the_file_and_leaves_nothing_behind() {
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
fn normals_keep_their_direction() {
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
