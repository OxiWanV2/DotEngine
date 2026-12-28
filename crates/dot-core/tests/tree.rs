#![allow(clippy::unwrap_used)]

use dot_core::pack::{SurfaceTable, pack_node, unpack};
use dot_core::rng::Rng;
use dot_core::{PointIndex, build_tree};
use dot_format::{Dot, Grid, Limits, Model};
use glam::Vec3;

fn sphere(count: usize, radius: f32) -> Model {
    let mut rng = Rng::new(7);
    let dots = (0..count)
        .map(|_| {
            let normal = rng.direction();
            let position = normal * radius + Vec3::new(3.0, -2.0, 5.0);
            Dot::new(position.into(), 0.02, [200, 90, 30, 255]).with_normal(normal.into())
        })
        .collect();
    Model::from_dots(dots)
}

fn sorted(model: &Model) -> Vec<[u32; 3]> {
    let mut keys: Vec<[u32; 3]> =
        model.dots.iter().map(|dot| dot.position.map(f32::to_bits)).collect();
    keys.sort_unstable();
    keys
}

#[test]
fn la_hierarchie_est_valide_et_garde_chaque_point() {
    for count in [0, 1, 2, 500, 60_000] {
        let mut model = sphere(count, 2.0);
        let before = sorted(&model);
        build_tree(&mut model);
        model.validate(&Limits::default()).unwrap();
        assert_eq!(sorted(&model), before);
    }
}

#[test]
fn les_points_restent_dans_leur_noeud() {
    let mut model = sphere(60_000, 2.0);
    build_tree(&mut model);
    for node in &model.tree.as_ref().unwrap().nodes {
        let (min, max) = (Vec3::from(node.min), Vec3::from(node.min) + node.size);
        for dot in &model.dots[node.dots()] {
            let position = Vec3::from(dot.position);
            assert!(position.cmpge(min - 1.0e-4).all() && position.cmple(max + 1.0e-4).all());
        }
    }
}

#[test]
fn chaque_palier_est_reparti_regulierement() {
    let mut model = sphere(80_000, 2.0);
    build_tree(&mut model);
    let root = &model.tree.as_ref().unwrap().nodes[0];
    for step in 4..16 {
        let count = root.lod[step] as usize;
        if count < 16 {
            continue;
        }
        let points: Vec<Vec3> = model.dots[..count].iter().map(|dot| dot.position.into()).collect();
        let radius = root.spacing * (-root.lod_step * (step + 1) as f32).exp2();
        let index = PointIndex::new(&points);

        let closest = points
            .iter()
            .map(|&point| index.nearest(point, 2, radius * 8.0)[1].1.sqrt())
            .fold(f32::INFINITY, f32::min);
        assert!(closest > radius * 0.8, "palier {step} : {closest} pour {radius}");

        // Aucun point de la sphère n'est loin d'un point retenu.
        let mut rng = Rng::new(3);
        for _ in 0..500 {
            let probe = rng.direction() * 2.0 + Vec3::new(3.0, -2.0, 5.0);
            let gap = index.nearest(probe, 1, radius * 8.0)[0].1.sqrt();
            assert!(gap < radius * 1.7, "palier {step} : trou de {gap} pour {radius}");
        }
    }
}

#[test]
fn des_points_confondus_ne_bloquent_pas_la_construction() {
    let dots = vec![Dot::new([1.0, 2.0, 3.0], 0.1, [255; 4]); 30_000];
    let mut model = Model::from_dots(dots);
    build_tree(&mut model);
    model.validate(&Limits::default()).unwrap();
    assert_eq!(model.dots.len(), 30_000);
}

#[test]
fn des_amas_eloignes_ont_chacun_leur_racine() {
    let mut model = sphere(20_000, 1.0);
    let far: Vec<Dot> = model
        .dots
        .iter()
        .map(|dot| {
            let [x, y, z] = dot.position;
            Dot { position: [x + 5000.0, y, z], ..*dot }
        })
        .collect();
    model.dots.extend(far);
    build_tree(&mut model);
    model.validate(&Limits::default()).unwrap();
    assert!(model.tree.unwrap().roots >= 2);
}

#[test]
fn l_empaquetage_respecte_l_ecart_entre_points() {
    let mut model = sphere(60_000, 2.0);
    build_tree(&mut model);
    let mut surfaces = SurfaceTable::default();
    for node in &model.tree.as_ref().unwrap().nodes {
        let dots = &model.dots[node.dots()];
        for (dot, packed) in dots.iter().zip(pack_node(node, dots, &mut surfaces)) {
            let back = unpack(node, packed);
            let error = back.position.distance(dot.position.into());
            assert!(error < node.finest * 0.25, "{error} pour {}", node.finest);
            assert!((back.size / dot.size - 1.0).abs() < 0.03);
            assert_eq!(back.color, dot.color[..3]);
            let cosine = Vec3::from(back.normal.unwrap()).dot(dot.normal().unwrap().into());
            assert!(cosine > 0.999);
        }
    }
    assert_eq!(surfaces.keys().len(), 1);
}

#[test]
fn un_modele_clairseme_garde_des_positions_precises() {
    let lights = (0..200).map(|index| {
        let along = index as f32 * 5.0;
        Dot::new([along, (along * 0.01).sin() * 20.0, 0.0], 0.05, [255, 220, 160, 255])
    });
    let mut model = Model::from_dots(lights.collect());
    build_tree(&mut model);
    model.validate(&Limits::default()).unwrap();
    let mut surfaces = SurfaceTable::default();
    for node in &model.tree.as_ref().unwrap().nodes {
        let dots = &model.dots[node.dots()];
        for (dot, packed) in dots.iter().zip(pack_node(node, dots, &mut surfaces)) {
            let error = unpack(node, packed).position.distance(dot.position.into());
            assert!(error < 0.02, "décalage de {error}");
        }
    }
}

#[test]
fn un_nuage_tres_etendu_n_a_pas_trop_de_racines() {
    let mut rng = Rng::new(2);
    let stars = (0..40_000).map(|_| {
        let place = rng.direction() * rng.range(100.0, 1000.0);
        Dot::new(place.into(), 0.01, [255; 4])
    });
    let mut model = Model::from_dots(stars.collect());
    build_tree(&mut model);
    model.validate(&Limits::default()).unwrap();
    assert!(model.tree.unwrap().roots <= 625);
}

#[test]
fn les_voxels_sont_empaquetes_exactement() {
    let cell = 0.1;
    let mut dots = Vec::new();
    for x in 0..90 {
        for z in 0..90 {
            for y in 0..(1 + (x * z) % 5) {
                let centre = [x, y, z].map(|v| (v as f32 + 0.5) * cell);
                dots.push(Dot::new(centre, cell, [40, 160, 60, 255]));
            }
        }
    }
    let mut model = Model::from_dots(dots);
    model.grid = Some(Grid { origin: [0.0; 3], cell });
    build_tree(&mut model);
    let mut surfaces = SurfaceTable::default();
    for node in &model.tree.as_ref().unwrap().nodes {
        let dots = &model.dots[node.dots()];
        for (dot, packed) in dots.iter().zip(pack_node(node, dots, &mut surfaces)) {
            let error = unpack(node, packed).position.distance(dot.position.into());
            assert!(error < 1.0e-4, "décalage de {error}");
        }
    }
}
