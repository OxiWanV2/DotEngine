#![allow(clippy::unwrap_used)]

use dot_core::{COVER, PointIndex, Primitive};
use dot_editor::document::Document;
use dot_editor::pick::{Ray, pick};
use dot_editor::tools::{self, Dressing, Ink, Relief, Shift, Touch};
use dot_format::{Channel, Clip, Dot, Group, Interpolation, Key, Material, Model, Shape, Track};
use glam::{Affine3A, IVec3, Quat, Vec2, Vec3};

const INK: Ink = Ink { color: [200, 90, 40], size: 0.05, shape: 0, material: 0, group: 0 };

fn touch(place: Vec3, radius: f32) -> Touch {
    Touch { place, normal: Vec3::Y, radius, hardness: 0.5 }
}

fn poses(document: &Document) -> Vec<Affine3A> {
    let groups = &document.frame().groups;
    dot_core::pose::pose_matrices(groups, &dot_core::pose::rest_joints(groups))
}

fn plane(side: f32) -> Document {
    let mut document = Document::default();
    let size = Primitive::Plane { size: Vec2::splat(side) };
    let dots = tools::build(size, Vec3::ZERO, Vec3::Y, &INK, 0.0);
    document.insert(dots.into_iter().map(|dot| (dot, false)));
    document.commit();
    document
}

fn places(document: &Document) -> Vec<Vec3> {
    document.state().dots().map(|(dot, _)| dot.position.into()).collect()
}

#[test]
fn annuler_puis_retablir_rend_exactement_les_memes_points() {
    let mut document = plane(1.0);
    let start = document.to_model();
    let all = poses(&document);
    tools::erase(&mut document, &all, &touch(Vec3::ZERO, 0.2));
    document.commit();
    tools::paint(&mut document, &all, &touch(Vec3::new(0.3, 0.0, 0.3), 0.2), [0, 0, 255], 1.0);
    document.commit();
    let end = document.to_model();
    assert!(end.dots.len() < start.dots.len());

    assert!(document.undo() && document.undo());
    assert_eq!(document.to_model(), start);
    assert!(document.redo() && document.redo() && !document.redo());
    assert_eq!(document.to_model(), end);

    document.undo();
    tools::erase(&mut document, &all, &touch(Vec3::ZERO, 0.4));
    document.commit();
    assert!(!document.can_redo(), "un nouveau geste oublie ce qui était annulé");
}

#[test]
fn un_geste_sans_effet_ne_s_annule_pas() {
    let mut document = plane(1.0);
    document.mark_saved(document.state().id());
    let (before, all) = (document.state().id(), poses(&document));
    tools::erase(&mut document, &all, &touch(Vec3::splat(9.0), 0.2));
    document.edit_frame(|frame| frame.groups[0].visible = true);
    document.commit();
    assert_eq!(document.state().id(), before);
    assert!(!document.is_modified());
}

#[test]
fn revenir_a_la_version_enregistree_n_est_plus_une_modification() {
    let mut document = plane(1.0);
    document.mark_saved(document.state().id());
    let all = poses(&document);
    tools::erase(&mut document, &all, &touch(Vec3::ZERO, 0.2));
    document.commit();
    assert!(document.is_modified());
    document.undo();
    assert!(!document.is_modified());
}

#[test]
fn abandonner_un_geste_ne_laisse_rien() {
    let mut document = plane(1.0);
    let (start, all) = (document.to_model(), poses(&document));
    tools::erase(&mut document, &all, &touch(Vec3::ZERO, 0.3));
    document.cancel();
    assert_eq!(document.to_model(), start);
}

/// racine, corps, bras (enfant du corps), main (enfant du bras), tête (enfant du corps).
fn body() -> Document {
    let group = |name: &str, parent| Group { parent, ..Group::new(name) };
    let track = |group| Track {
        group,
        channel: Channel::Translation,
        interpolation: Interpolation::Linear,
        keys: vec![Key { time: 0.0, value: [0.0; 4] }],
    };
    let dots = (0..5u16).map(|index| {
        let place = [f32::from(index), 0.0, 0.0];
        Dot::new(place, 0.1, [index as u8, 0, 0, 255]).with_group(index)
    });
    let model = Model {
        groups: vec![
            group("racine", None),
            group("corps", Some(0)),
            group("bras", Some(1)),
            group("main", Some(2)),
            group("tête", Some(1)),
        ],
        clips: vec![Clip {
            name: "marche".into(),
            duration: 1.0,
            looping: true,
            tracks: vec![track(2), track(4)],
        }],
        ..Model::from_dots(dots.collect())
    };
    Document::new(model)
}

fn group_of(document: &Document, red: u8) -> Option<String> {
    let dots = document.state().dots().map(|(dot, _)| *dot);
    let dot = dots.into_iter().find(|dot| dot.color[0] == red)?;
    Some(document.frame().groups[usize::from(dot.group)].name.clone())
}

#[test]
fn retirer_un_groupe_emporte_ses_enfants_et_ses_points() {
    let mut document = body();
    assert!(document.remove_group(2));
    let names: Vec<&str> = document.frame().groups.iter().map(|g| g.name.as_str()).collect();
    assert_eq!(names, ["racine", "corps", "tête"]);
    assert_eq!(document.frame().groups[2].parent, Some(1));
    assert_eq!(group_of(&document, 4).as_deref(), Some("tête"));
    assert_eq!((group_of(&document, 2), group_of(&document, 3)), (None, None));
    let tracks: Vec<u16> = document.frame().clips[0].tracks.iter().map(|t| t.group).collect();
    assert_eq!(tracks, [2], "la piste de la tête suit son groupe, celle du bras disparaît");
    document.check().unwrap();
    assert!(!document.remove_group(0), "il reste toujours un groupe");
}

#[test]
fn changer_de_parent_garde_les_parents_avant_leurs_enfants() {
    let mut document = body();
    let placed = document.set_parent(1, Some(4));
    assert_eq!(placed, None, "le corps ne peut pas dépendre de sa tête");

    let head = document.set_parent(2, Some(4)).unwrap();
    assert_eq!(document.frame().groups[usize::from(head)].name, "bras");
    let groups = &document.frame().groups;
    for (index, group) in groups.iter().enumerate() {
        assert!(group.parent.is_none_or(|parent| usize::from(parent) < index));
    }
    for (red, name) in [(0, "racine"), (1, "corps"), (2, "bras"), (3, "main"), (4, "tête")] {
        assert_eq!(group_of(&document, red).as_deref(), Some(name));
    }
    let track = &document.frame().clips[0].tracks[0];
    assert_eq!(groups[usize::from(track.group)].name, "bras");
    document.check().unwrap();
}

#[test]
fn retirer_une_matiere_ne_change_pas_celle_des_autres_points() {
    let dots = (0..3u8).map(|index| {
        Dot::new([f32::from(index), 0.0, 0.0], 0.1, [index, 0, 0, 255]).with_material(index)
    });
    let materials = ["a", "b", "c"].map(Material::new).to_vec();
    let mut document = Document::new(Model { materials, ..Model::from_dots(dots.collect()) });
    assert!(document.remove_material(1));
    let name = |red: u8| {
        let (dot, _) = document.state().dots().find(|(dot, _)| dot.color[0] == red).unwrap();
        document.frame().materials[usize::from(dot.material)].name.clone()
    };
    assert_eq!([name(0), name(1), name(2)], ["a", "a", "c"]);
}

#[test]
fn un_modele_ajoute_garde_ses_matieres_ses_groupes_et_ses_animations() {
    let mut document = body();
    let mut other = body().to_model();
    other.materials.push(Material::new("cuir"));
    other.dots.iter_mut().for_each(|dot| {
        dot.material = 1;
        dot.color[0] += 100;
    });
    let root = document.merge("jumeau", other).unwrap();
    assert_eq!(document.frame().groups[usize::from(root)].name, "jumeau");
    assert_eq!(document.state().len(), 10);
    for (red, name) in [(3, "main"), (103, "main"), (104, "tête")] {
        assert_eq!(group_of(&document, red).as_deref(), Some(name));
    }
    let (dot, _) = document.state().dots().find(|(dot, _)| dot.color[0] == 102).unwrap();
    assert_eq!(document.frame().materials[usize::from(dot.material)].name, "cuir");
    assert_eq!(document.family(root).len(), 6);
    assert_eq!(document.frame().clips[1].tracks[0].group, dot.group);
    document.check().unwrap();
    document.undo();
    assert_eq!(document.to_model(), body().to_model());
}

#[test]
fn le_document_enregistre_se_relit_a_l_identique() {
    let mut document = plane(0.6);
    document.add_group("roue", Some(0));
    let model = document.to_model();
    let bytes = model.to_bytes().unwrap();
    let read = Model::from_bytes(&bytes, &Default::default()).unwrap();
    assert_eq!(read, model);
    let again = Document::new(read);
    assert_eq!(again.state().len(), document.state().len());
}

#[test]
fn la_visee_suit_la_pose_du_groupe() {
    let mut document = plane(1.0);
    let ray = Ray { origin: Vec3::new(3.1, 5.0, 0.1), way: Vec3::NEG_Y };
    assert!(pick(document.state(), &poses(&document), &ray).is_none());

    document.edit_frame(|frame| {
        frame.groups[0].translation = [3.0, 1.0, 0.0];
        frame.groups[0].scale = 2.0;
    });
    let hit = pick(document.state(), &poses(&document), &ray).unwrap();
    assert!((hit.place - Vec3::new(3.1, 1.0, 0.1)).length() < 1.0e-4);
    assert!((hit.distance - 4.0).abs() < 1.0e-4 && hit.normal.y > 0.999);

    document.edit_frame(|frame| frame.groups[0].visible = false);
    assert!(pick(document.state(), &poses(&document), &ray).is_none(), "groupe masqué");
}

#[test]
fn un_point_opaque_ne_se_vise_que_de_face() {
    let document = plane(1.0);
    let below = Ray { origin: Vec3::new(0.0, -2.0, 0.0), way: Vec3::Y };
    assert!(pick(document.state(), &poses(&document), &below).is_none());
}

#[test]
fn un_cube_vise_donne_la_face_touchee() {
    let mut document = Document::default();
    let grid = tools::grid(&mut document, 1.0);
    tools::put_cubes(&mut document, &grid, &[IVec3::ZERO], &INK);
    let all = poses(&document);
    for (way, normal) in [(Vec3::NEG_Y, Vec3::Y), (Vec3::X, Vec3::NEG_X), (Vec3::NEG_Z, Vec3::Z)] {
        let ray = Ray { origin: Vec3::splat(0.5) - way * 4.0, way };
        let hit = pick(document.state(), &all, &ray).unwrap();
        assert_eq!(hit.normal, normal);
        assert!((hit.distance - 3.5).abs() < 1.0e-5);
    }
}

#[test]
fn le_pinceau_couvre_sans_trou_et_sans_doublon() {
    let mut document = Document::default();
    let pose = Affine3A::IDENTITY;
    let brush = touch(Vec3::ZERO, 0.5);
    let first = tools::lay(&mut document, &pose, &brush, &INK, 0.0, 1);
    let again = tools::lay(&mut document, &pose, &brush, &INK, 0.0, 2);
    assert!(first > 300 && again * 10 < first, "{first} puis {again} points");

    let index = PointIndex::new(&places(&document));
    for step in 0..400 {
        let (turn, reach) = (step as f32 * 2.4, (step as f32 / 400.0).sqrt() * 0.45);
        let spot = Vec3::new(turn.cos() * reach, 0.0, turn.sin() * reach);
        let near = index.nearest(spot, 1, 1.0);
        assert!(near[0].1.sqrt() < INK.size * 0.5, "trou en {spot}");
    }
}

#[test]
fn le_pinceau_epouse_une_surface_courbe() {
    let mut document = Document::default();
    let sphere = tools::build(Primitive::Sphere { radius: 1.0 }, Vec3::ZERO, Vec3::Y, &INK, 0.5);
    document.insert(sphere.into_iter().map(|dot| (dot, false)));
    document.commit();
    let before = document.state().len();
    let brush = touch(Vec3::Y, 0.5);
    let added = tools::lay(&mut document, &Affine3A::IDENTITY, &brush, &INK, INK.size, 3);
    assert!(added > 100 && document.state().len() == before + added);
    let risen: Vec<f32> = places(&document)
        .iter()
        .map(|p| p.length())
        .filter(|r| *r > 1.0 + 0.5 * INK.size)
        .collect();
    assert_eq!(risen.len(), added);
    assert!(risen.iter().all(|radius| (radius - 1.0 - INK.size).abs() < 0.01));
}

#[test]
fn peindre_au_bord_du_pinceau_est_plus_leger_qu_au_centre() {
    let mut document = plane(1.0);
    let all = poses(&document);
    let brush = Touch { hardness: 0.0, ..touch(Vec3::ZERO, 0.4) };
    tools::paint(&mut document, &all, &brush, [0, 0, 255], 1.0);
    let blue = |low: f32, high: f32| {
        let dots = document
            .state()
            .dots()
            .filter(|(dot, _)| (low..high).contains(&Vec3::from(dot.position).length()));
        let all: Vec<f32> = dots.map(|(dot, _)| f32::from(dot.color[2])).collect();
        all.iter().sum::<f32>() / all.len() as f32
    };
    let (centre, middle, edge, outside) =
        (blue(0.0, 0.06), blue(0.18, 0.24), blue(0.34, 0.4), blue(0.45, 0.7));
    assert!(centre > middle && middle > edge && edge >= outside, "{centre} {middle} {edge}");
    assert_eq!(outside, f32::from(INK.color[2]));
}

#[test]
fn habiller_ne_change_que_ce_qui_est_demande() {
    let mut document = plane(1.0);
    document.edit_frame(|frame| frame.materials.push(Material::new("métal")));
    let all = poses(&document);
    let ink = Ink { material: 1, shape: Shape::Star.id(), size: 0.2, ..INK };
    let what = Dressing { material: true, shape: false, size: false };
    let changed = tools::dress(&mut document, &all, &touch(Vec3::ZERO, 0.2), &ink, what);
    let dressed = document.state().dots().filter(|(dot, _)| dot.material == 1);
    let is_kept = |(dot, _): (&Dot, bool)| dot.shape == 0 && dot.size == INK.size;
    assert_eq!(dressed.map(is_kept).filter(|kept| *kept).count(), changed);
    assert!(changed > 0);
}

#[test]
fn sculpter_souleve_sans_ouvrir_de_trou() {
    let mut document = plane(1.0);
    let all = poses(&document);
    for _ in 0..12 {
        let top = Ray { origin: Vec3::Y * 5.0, way: Vec3::NEG_Y };
        let place = pick(document.state(), &all, &top).unwrap().place;
        let brush = Touch { hardness: 0.1, ..touch(place, 0.35) };
        tools::sculpt(&mut document, &all, &brush, Relief::Raise, 1.0);
    }
    let points = places(&document);
    let top = points.iter().map(|point| point.y).fold(0.0, f32::max);
    assert!(top > 0.2, "sommet à {top}");
    let index = PointIndex::new(&points);
    let widest = points
        .iter()
        .map(|point| index.nearest(*point, 4, 1.0).last().unwrap().1.sqrt())
        .fold(0.0, f32::max);
    assert!(widest < INK.size * 1.4, "écart de {widest}");
    let slope = document
        .state()
        .dots()
        .filter(|(dot, _)| dot.normal().is_some_and(|normal| normal[1] < 0.9));
    assert!(slope.count() > 50, "les normales suivent la pente");
}

#[test]
fn lisser_rabote_une_bosse() {
    let mut document = plane(1.0);
    let all = poses(&document);
    document.edit_all(|dot, _| {
        dot.position[1] = (dot.position[0] * 40.0).sin() * 0.01;
        dot_editor::document::Fate::Keep
    });
    let rough = |document: &Document| {
        let near = places(document).into_iter().filter(|p| p.length() < 0.25);
        let heights: Vec<f32> = near.map(|p| p.y.abs()).collect();
        heights.iter().sum::<f32>() / heights.len() as f32
    };
    let before = rough(&document);
    for _ in 0..10 {
        tools::sculpt(&mut document, &all, &touch(Vec3::ZERO, 0.5), Relief::Smooth, 1.0);
    }
    assert!(rough(&document) < before * 0.4, "{before} puis {}", rough(&document));
}

#[test]
fn les_cubes_ne_se_superposent_pas_et_se_retirent() {
    let mut document = Document::default();
    let grid = tools::grid(&mut document, 0.5);
    let row: Vec<IVec3> = (0..4).map(|x| IVec3::new(x, 0, 0)).collect();
    tools::put_cubes(&mut document, &grid, &row, &INK);
    tools::put_cubes(&mut document, &grid, &row[1..3], &Ink { color: [0, 0, 9], ..INK });
    assert_eq!(document.state().len(), 4);
    let blue = document.state().dots().filter(|(dot, _)| dot.color[2] == 9).count();
    assert_eq!(blue, 2);
    assert_eq!(tools::remove_cubes(&mut document, &grid, &row[..1], 0), 1);
    assert_eq!(document.state().len(), 3);

    let expected =
        dot_core::voxel::voxel_model(0.5, row[1..].iter().map(|cell| (*cell, [0, 0, 0, 255], 0)));
    for dot in &expected.dots {
        let (own, _) =
            document.state().dots().find(|(own, _)| own.position == dot.position).unwrap();
        assert_eq!(own.normal, dot.normal, "même côté dégagé qu'un modèle construit d'un coup");
    }
}

#[test]
fn deplacer_la_selection_ne_touche_pas_au_reste() {
    let mut document = plane(1.0);
    document.edit_frame(|frame| {
        frame.groups[0].rotation = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2).to_array();
    });
    let all = poses(&document);
    let brush = Touch { normal: Vec3::NEG_X, ..touch(Vec3::ZERO, 0.2) };
    let chosen = tools::choose(&mut document, &all, &brush, true);
    let still = document.state().len() - chosen;
    document.commit();
    let before = tools::chosen_centre(document.state(), &all).unwrap();
    tools::shift_chosen(&mut document, &all, &Shift::by(Vec3::new(0.0, 0.0, 2.0)));
    let after = tools::chosen_centre(document.state(), &all).unwrap();
    assert!((after - before - Vec3::Z * 2.0).length() < 1.0e-4, "{before} {after}");
    let near = document.state().dots().filter(|(dot, _)| dot.position[2].abs() < 0.6).count();
    assert_eq!(near, still);

    let twice = Shift::scaled(after, 2.0);
    tools::shift_chosen(&mut document, &all, &twice);
    assert!(tools::chosen_dots(document.state()).iter().all(|dot| dot.size == INK.size * 2.0));
}

#[test]
fn dupliquer_selectionne_la_copie_seule() {
    let mut document = plane(0.5);
    let all = poses(&document);
    let chosen = tools::choose(&mut document, &all, &touch(Vec3::ZERO, 0.1), true);
    let before = document.state().len();
    assert_eq!(tools::duplicate_chosen(&mut document), chosen);
    assert_eq!(document.state().len(), before + chosen);
    assert_eq!(document.state().chosen(), chosen);
    assert_eq!(tools::remove_chosen(&mut document), chosen);
    assert_eq!(document.state().len(), before);
}

#[test]
fn le_reflet_complete_une_moitie_de_modele() {
    let mut document = Document::default();
    let half = tools::build(
        Primitive::Sphere { radius: 0.3 },
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::Y,
        &INK,
        0.5,
    );
    let count = half.len();
    document.insert(half.into_iter().map(|dot| (dot, false)));
    let all = poses(&document);
    assert_eq!(tools::mirror_copy(&mut document, &all, 0), count);
    let points = places(&document);
    let index = PointIndex::new(&points);
    for point in &points {
        let twin = *point * Vec3::new(-1.0, 1.0, 1.0);
        assert!(!index.nearest(twin, 1, 0.01).is_empty());
    }
}

#[test]
fn la_selection_s_etend_a_la_piece_entiere_mais_pas_a_la_voisine() {
    let mut document = Document::default();
    let mut counts = Vec::new();
    for x in [0.0, 3.0] {
        let ball = Primitive::Sphere { radius: 0.5 };
        let dots = tools::build(ball, Vec3::X * x, Vec3::Y, &INK, 0.5);
        counts.push(dots.len());
        document.insert(dots.into_iter().map(|dot| (dot, false)));
    }
    let all = poses(&document);
    tools::choose(&mut document, &all, &touch(Vec3::Y * 0.5, 0.06), true);
    tools::choose_linked(&mut document);
    assert_eq!(document.state().chosen(), counts[0]);
    tools::invert_chosen(&mut document);
    assert_eq!(document.state().chosen(), counts[1]);
}

#[test]
fn changer_de_groupe_ne_deplace_rien_a_l_ecran() {
    let mut document = plane(0.5);
    let wheel = document.add_group("roue", Some(0));
    document.edit_frame(|frame| {
        frame.groups[1].translation = [4.0, 2.0, 0.0];
        frame.groups[1].rotation = Quat::from_rotation_x(0.7).to_array();
        frame.groups[1].scale = 0.5;
    });
    let all = poses(&document);
    let world = |document: &Document| {
        let mut places: Vec<Vec3> = document
            .state()
            .dots()
            .map(|(dot, _)| all[usize::from(dot.group)].transform_point3(dot.position.into()))
            .collect();
        places.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.z.total_cmp(&b.z)));
        places
    };
    let before = world(&document);
    tools::choose_all(&mut document, true);
    assert_eq!(tools::regroup_chosen(&mut document, &all, wheel), before.len());
    let after = world(&document);
    let index = PointIndex::new(&after);
    assert!(before.iter().all(|place| !index.nearest(*place, 1, 1.0e-4).is_empty()));
    assert!(document.state().dots().all(|(dot, _)| dot.group == wheel));
}

#[test]
fn la_symetrie_rend_un_coup_par_reflet() {
    let brush = touch(Vec3::new(1.0, 2.0, 3.0), 0.1);
    assert_eq!(brush.mirrored([false; 3]).len(), 1);
    let twins = brush.mirrored([true, false, true]);
    assert_eq!(twins.len(), 4);
    assert!(twins.iter().any(|twin| twin.place == Vec3::new(-1.0, 2.0, -3.0)));
}

#[test]
fn les_volumes_se_posent_sur_la_surface() {
    let volumes = [
        Primitive::Cuboid { size: Vec3::new(1.0, 2.0, 1.0) },
        Primitive::Sphere { radius: 0.5 },
        Primitive::Cylinder { radius: 0.4, height: 1.0 },
        Primitive::Cone { radius: 0.4, height: 1.0 },
        Primitive::Capsule { radius: 0.3, height: 0.8 },
        Primitive::Torus { radius: 0.5, tube: 0.15 },
    ];
    for volume in volumes {
        let dots = tools::build(volume, Vec3::X, Vec3::X, &INK, 0.0);
        let low = dots.iter().map(|dot| dot.position[0]).fold(f32::INFINITY, f32::min);
        assert!((low - 1.0).abs() < 0.03, "{volume:?} commence à {low}");
        let expected = tools::area_of(&volume) / INK.spacing().powi(2);
        assert!(dots.len() as f32 > expected * 0.5, "{volume:?}");
    }
    assert!((INK.spacing() * COVER - INK.size).abs() < 1.0e-6);
}
