#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use dot_core::rng::Rng;
use dot_core::{Primitive, Transform};
use dot_format::{Grid, Model};
use dot_physics::{Blocks, Body, Collider, ColliderId, Ground, Shape, Shell, Space, Walker};
use glam::{DVec2, DVec3, IVec3, Quat, Vec3};

const TICK: f32 = 1.0 / 60.0;

#[derive(Default)]
struct Scene {
    space: Space,
}

impl Scene {
    fn on_flat_ground() -> Self {
        let mut scene = Self::default();
        scene.fix(Shape::Ground(Ground::new(0.1, |_| 0.0)), Transform::IDENTITY);
        scene
    }

    fn fix(&mut self, shape: impl Into<Arc<Shape>>, place: Transform) -> ColliderId {
        self.space.add(Collider::new(shape, place))
    }

    fn drop(&mut self, shape: impl Into<Arc<Shape>>, place: Transform, body: Body) -> ColliderId {
        let id = self.fix(shape, place);
        self.space.set_body(id, Some(body));
        id
    }

    fn step(&mut self) {
        self.space.start_step();
        self.space.simulate(TICK);
        self.space.end_step();
    }

    fn play(&mut self, seconds: f32) {
        (0..(seconds / TICK).round() as u32).for_each(|_| self.step());
    }

    fn place(&self, id: ColliderId) -> Transform {
        self.space.get(id).unwrap().place
    }
}

fn at(x: f64, y: f64, z: f64) -> Transform {
    Transform::at(DVec3::new(x, y, z))
}

fn dotted(size: Vec3, detail: f32) -> Shape {
    let dots = Primitive::Cuboid { size }.sample(size.min_element().min(0.3) * 0.1, [255; 4], 2);
    Shape::Shell(Shell::of(&Model::from_dots(dots), detail))
}

fn voxels(size: IVec3, cell: f32) -> Shape {
    let origin = (size.as_vec3() * -0.5 * cell).into();
    let mut blocks = Blocks::new(Grid { cell, origin });
    for index in 0..size.element_product() {
        let layer = size.x * size.y;
        let place = IVec3::new(index % size.x, index / size.x % size.y, index / layer);
        blocks.set(place, true);
    }
    Shape::Blocks(blocks)
}

#[test]
fn la_chute_libre_suit_la_physique() {
    let mut scene = Scene::default();
    let body = Body { drag: 0.0, velocity: Vec3::X * 3.0, ..Body::default() };
    let ball = scene.drop(Shape::Ball { radius: 0.5 }, at(0.0, 100.0, 0.0), body);
    scene.play(2.0);
    let place = scene.place(ball).position;
    assert!((place.x - 6.0).abs() < 1.0e-3);
    assert!((place.y - (100.0 - 0.5 * 9.81 * 4.0)).abs() < 0.12, "{place}");
}

#[test]
fn un_choc_est_signale_une_fois_avec_sa_vitesse() {
    let mut scene = Scene::on_flat_ground();
    let floor = scene.fix(Shape::cuboid(Vec3::ONE), at(9.0, 0.0, 0.0));
    let balls = [0.0, 4.0]
        .map(|x| scene.drop(Shape::Ball { radius: 0.5 }, at(x, 5.5, 0.0), Body::default()));
    let mut shocks = Vec::new();
    for _ in 0..180 {
        scene.step();
        shocks.extend_from_slice(scene.space.shocks());
    }
    assert_eq!(shocks.len(), 2, "{shocks:?}");
    let expected = (2.0f32 * 9.81 * 5.0).sqrt();
    for shock in &shocks {
        assert!(balls.contains(&shock.a) && shock.b != floor);
        assert!((shock.speed - expected).abs() < 0.4, "{shock:?} au lieu de {expected}");
        assert!(shock.point.y.abs() < 0.2, "{shock:?}");
    }
}

#[test]
fn chaque_forme_se_pose_a_plat_puis_s_endort_sur_chaque_sol() {
    let size = Vec3::new(1.0, 0.6, 0.8);
    let bodies = [
        ("boule", Shape::Ball { radius: 0.3 }),
        ("boîte", Shape::cuboid(size)),
        ("points", dotted(size, 0.15)),
        ("cases", voxels(IVec3::new(10, 6, 8), 0.1)),
    ];
    let mut blocks = Blocks::new(Grid { cell: 0.25, origin: [0.0; 3] });
    for x in -16..16 {
        for z in -16..16 {
            blocks.set(IVec3::new(x, -1, z), true);
        }
    }
    let grounds = [
        ("plan", Arc::new(Shape::Ground(Ground::new(0.1, |_| 0.0))), 0.0),
        ("dalle", Arc::new(Shape::cuboid(Vec3::new(8.0, 1.0, 8.0))), -0.5),
        ("cases", Arc::new(Shape::Blocks(blocks)), 0.0),
        ("monde", Arc::new(Shape::Blocks(Blocks::live(0.25, -9..9, |cell| cell.y < 0))), 0.0),
        ("points", Arc::new(dotted(Vec3::new(8.0, 1.0, 8.0), 0.5)), -0.5),
    ];
    for (name, shape) in bodies {
        let shape = Arc::new(shape);
        for (ground, floor, height) in &grounds {
            let mut scene = Scene::default();
            scene.fix(floor.clone(), at(0.0, *height, 0.0));
            let tilt = Quat::from_rotation_z(0.3) * Quat::from_rotation_x(0.2);
            let place = at(0.05, 1.5, 0.07).rotated(tilt);
            let id = scene.drop(shape.clone(), place, Body::default());
            scene.play(5.0);
            let place = scene.place(id);
            let label = format!("{name} sur {ground} : {:?}", place);
            assert!((place.position.y - 0.3).abs() < 0.02, "{label}");
            assert!(place.position.x.abs() < 1.5 && place.position.z.abs() < 1.5, "{label}");
            assert!(scene.space.is_asleep(id), "{label} {:?}", scene.space.body(id));
            if name != "boule" {
                assert!((place.rotation * Vec3::Y).y > 0.999, "{label}");
            }
        }
    }
}

#[test]
fn une_balle_en_points_roule_comme_une_vraie_boule() {
    let dots = Primitive::Sphere { radius: 0.3 }.sample(0.03, [255; 4], 2);
    let shell = Shape::Shell(Shell::of(&Model::from_dots(dots), 0.1));
    let ends = [Shape::Ball { radius: 0.3 }, shell].map(|shape| {
        let mut scene = Scene::on_flat_ground();
        let body = Body { velocity: Vec3::X * 2.0, ..Body::default() };
        let id = scene.drop(shape, at(0.0, 0.3, 0.0), body);
        scene.play(1.5);
        assert!((scene.place(id).position.y - 0.3).abs() < 0.01, "{:?}", scene.place(id));
        scene.place(id).position.x
    });
    assert!(ends[0] > 1.5 && (ends[0] - ends[1]).abs() < 0.1, "{ends:?}");
}

#[test]
fn une_table_tient_sur_ses_pieds_et_porte_une_caisse() {
    let mut dots = Primitive::Cuboid { size: Vec3::new(1.0, 0.1, 0.7) }.sample(0.02, [255; 4], 2);
    for (x, z) in [(-0.42, -0.27), (0.42, -0.27), (-0.42, 0.27), (0.42, 0.27)] {
        let leg = Primitive::Cuboid { size: Vec3::new(0.1, 0.5, 0.1) };
        dots.extend(leg.sample(0.02, [255; 4], 3).into_iter().map(|mut dot| {
            let moved = Vec3::from(dot.position) + Vec3::new(x, -0.3, z);
            dot.position = moved.into();
            dot
        }));
    }
    let mut scene = Scene::on_flat_ground();
    let shape = Shape::Shell(Shell::of(&Model::from_dots(dots), 0.08));
    let table = scene.drop(shape, at(0.0, 0.6, 0.0), Body::default());
    let load = scene.drop(Shape::cuboid(Vec3::splat(0.4)), at(0.1, 1.2, 0.0), Body::default());
    scene.play(4.0);
    let (table, load) = (scene.place(table), scene.place(load));
    assert!((table.position.y - 0.55).abs() < 0.02 && (table.rotation * Vec3::Y).y > 0.999);
    assert!((load.position.y - 0.8).abs() < 0.03, "{load:?}");
}

#[test]
fn une_pile_de_caisses_tient_debout_puis_s_ecroule_sans_sa_base() {
    for shape in [Shape::cuboid(Vec3::ONE), dotted(Vec3::ONE, 0.25)] {
        let mut scene = Scene::on_flat_ground();
        let shape = Arc::new(shape);
        let pile: Vec<ColliderId> = (0..10)
            .map(|level| {
                let place = at(0.0, 0.5 + f64::from(level) * 1.02, 0.0);
                scene.drop(shape.clone(), place, Body::default())
            })
            .collect();
        scene.play(5.0);
        for (level, id) in pile.iter().enumerate() {
            let place = scene.place(*id).position;
            let expected = DVec3::new(0.0, 0.5 + level as f64, 0.0);
            assert!(place.distance(expected) < 0.06, "{level} : {place}");
            assert!(scene.space.is_asleep(*id), "{level} {:?}", scene.space.body(*id));
        }
        let before: Vec<f64> = pile.iter().map(|id| scene.place(*id).position.y).collect();
        scene.space.remove(pile[0]);
        scene.play(3.0);
        for (id, before) in pile.iter().zip(before).skip(1) {
            let height = scene.place(*id).position.y;
            assert!(height < before - 0.9, "{before} : {height}");
        }
    }
}

#[test]
fn le_frottement_retient_sur_une_pente_ou_laisse_glisser() {
    let slope = 0.4;
    for (friction, stays) in [(0.7, true), (0.1, false)] {
        let mut scene = Scene::default();
        let ground = Ground::new(0.1, move |p: DVec2| p.x * slope);
        scene.space.add(Collider {
            friction,
            ..Collider::new(Shape::Ground(ground), Transform::IDENTITY)
        });
        let tilt = Quat::from_rotation_z((slope as f32).atan());
        let place = Transform::at((tilt * Vec3::Y * 0.52).as_dvec3()).rotated(tilt);
        let id = scene.drop(Shape::cuboid(Vec3::ONE), place, Body::default());
        scene.space.change(id, |collider| collider.friction = friction);
        scene.play(2.0);
        let moved = scene.place(id).position.x - place.position.x;
        assert_eq!(moved > -0.1, stays, "{friction} : {moved}");
        assert!(stays || moved < -3.0, "{moved}");
    }
}

#[test]
fn un_rebond_rend_la_part_demandee() {
    for bounce in [0.0f32, 0.5, 0.8] {
        let mut scene = Scene::on_flat_ground();
        let body = Body { drag: 0.0, ..Body::default() };
        let id = scene.drop(Shape::Ball { radius: 0.2 }, at(0.0, 2.2, 0.0), body);
        scene.space.change(id, |collider| collider.bounce = bounce);
        let mut has_landed = false;
        let mut top = 0f64;
        for _ in 0..120 {
            scene.step();
            has_landed |= scene.place(id).position.y < 0.25;
            if has_landed && scene.space.body(id).unwrap().velocity.y > 0.0 {
                top = top.max(scene.place(id).position.y - 0.2);
            }
        }
        let expected = f64::from(2.0 * bounce * bounce);
        assert!((top - expected).abs() < 0.2, "{bounce} : {top} au lieu de {expected}");
    }
}

#[test]
fn un_tas_de_corps_reste_dans_sa_cuve() {
    let mut scene = Scene::on_flat_ground();
    let wall = Arc::new(Shape::cuboid(Vec3::new(0.4, 8.0, 7.0)));
    for turn in 0..4 {
        let turn = Quat::from_rotation_y(turn as f32 * std::f32::consts::FRAC_PI_2);
        let place = Transform::at((turn * Vec3::new(3.0, 4.0, 0.0)).as_dvec3()).rotated(turn);
        scene.fix(wall.clone(), place);
    }
    let mut rng = Rng::new(5);
    let shapes = [
        Arc::new(Shape::cuboid(Vec3::new(0.7, 0.5, 0.6))),
        Arc::new(Shape::Ball { radius: 0.3 }),
        Arc::new(Shape::Capsule { half: 0.3, radius: 0.2 }),
        Arc::new(dotted(Vec3::new(0.9, 0.3, 0.3), 0.1)),
    ];
    let ids: Vec<ColliderId> = (0..120)
        .map(|index| {
            let level = f64::from(index / 9);
            let place = at(
                f64::from(index % 3) * 1.4 - 1.4 + f64::from(rng.range(-0.1, 0.1)),
                1.0 + level * 1.1,
                f64::from(index / 3 % 3) * 1.4 - 1.4,
            );
            let place = place.rotated(Quat::from_scaled_axis(rng.direction()));
            scene.drop(shapes[index as usize % 4].clone(), place, Body::default())
        })
        .collect();
    scene.play(8.0);
    let mut moving = 0;
    for id in &ids {
        let place = scene.place(*id).position;
        assert!(place.x.abs() < 2.8 && place.z.abs() < 2.8, "{place}");
        assert!(place.y > 0.1 && place.y < 8.0, "{place}");
        moving += u32::from(scene.space.body(*id).unwrap().velocity.length() > 0.3);
    }
    assert!(moving < 12, "{moving} corps encore agités");
}

#[test]
fn un_tas_finit_par_s_endormir() {
    let sizes = [Vec3::new(0.7, 0.5, 0.6), Vec3::new(1.2, 0.2, 0.3)];
    let kinds = [
        ("boîtes", sizes.map(Shape::cuboid)),
        ("points", sizes.map(|size| dotted(size, 0.1))),
        ("cases", [voxels(IVec3::new(7, 5, 6), 0.1), voxels(IVec3::new(12, 2, 3), 0.1)]),
    ];
    for (name, shapes) in kinds {
        let shapes = shapes.map(Arc::new);
        let mut scene = Scene::default();
        scene.fix(Shape::cuboid(Vec3::new(40.0, 1.0, 40.0)), at(0.0, -0.5, 0.0));
        let mut rng = Rng::new(3);
        let ids: Vec<ColliderId> = (0..40)
            .map(|index| {
                let (x, z) = (f64::from(index % 3) * 0.8, f64::from(index / 3 % 3) * 0.8);
                let turn = Quat::from_scaled_axis(rng.direction());
                let place = at(x, 1.0 + f64::from(index / 9) * 0.9, z).rotated(turn);
                scene.drop(shapes[index as usize % 2].clone(), place, Body::default())
            })
            .collect();
        scene.play(12.0);
        let awake = ids.iter().filter(|id| !scene.space.is_asleep(**id)).count();
        assert!(awake <= 2, "{name} : {awake} éveillés");
    }
}

#[test]
fn des_poutres_croisees_se_portent() {
    for shape in [Shape::cuboid(Vec3::new(4.0, 0.2, 0.2)), dotted(Vec3::new(4.0, 0.2, 0.2), 0.1)] {
        let mut scene = Scene::on_flat_ground();
        let beam = Arc::new(shape);
        for z in [-1.3, 1.3] {
            scene.fix(beam.clone(), at(0.0, 0.1, z));
        }
        let across = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let place = at(0.37, 0.5, 0.0).rotated(across);
        let id = scene.drop(beam, place, Body::default());
        scene.play(3.0);
        let place = scene.place(id).position;
        assert!((place.y - 0.3).abs() < 0.02, "{place}");
    }
}

#[test]
fn un_poteau_plus_fin_que_les_points_d_appui_arrete_une_caisse() {
    let size = Vec3::new(0.06, 1.0, 0.06);
    for post in [Shape::cuboid(size), dotted(size, 0.05)] {
        let mut scene = Scene::on_flat_ground();
        let post = Arc::new(post);
        for (x, z) in [(-0.31, -0.22), (0.29, -0.27), (0.03, 0.33)] {
            scene.fix(post.clone(), at(x, 0.5, z));
        }
        let id = scene.drop(Shape::cuboid(Vec3::ONE), at(0.0, 1.8, 0.0), Body::default());
        scene.play(3.0);
        let place = scene.place(id).position;
        assert!((place.y - 1.5).abs() < 0.02, "{place}");
        assert!(scene.space.is_asleep(id));
    }
}

#[test]
fn un_projectile_ne_traverse_pas_un_mur_fin() {
    let wall = Vec3::new(0.1, 6.0, 6.0);
    for wall in [Shape::cuboid(wall), dotted(wall, 0.3)] {
        for speed in [30.0, 90.0, 300.0, 400.0, 900.0] {
            let mut scene = Scene::on_flat_ground();
            scene.fix(wall.clone(), at(10.0, 3.0, 0.0));
            let body = Body { velocity: Vec3::X * speed, gravity: 0.0, ..Body::default() };
            let id = scene.drop(Shape::Ball { radius: 0.1 }, at(0.0, 1.0, 0.0), body);
            scene.play(1.0);
            assert!(scene.place(id).position.x < 9.9, "{speed} : {}", scene.place(id).position);
        }
    }
}

#[test]
fn une_plateforme_entraine_les_caisses_et_les_reveille() {
    let mut scene = Scene::default();
    let deck = scene.fix(Shape::cuboid(Vec3::new(6.0, 0.5, 6.0)), at(0.0, -0.25, 0.0));
    let id = scene.drop(Shape::cuboid(Vec3::ONE), at(0.0, 0.5, 0.0), Body::default());
    scene.play(1.5);
    assert!(scene.space.is_asleep(id));
    for step in 1..=180 {
        scene.space.start_step();
        let speed = 2.0 * f64::from(TICK);
        scene.space.move_to(deck, at(f64::from(step) * speed, -0.25, 0.0));
        scene.space.simulate(TICK);
        scene.space.end_step();
    }
    let gap = scene.place(deck).position.x - scene.place(id).position.x;
    assert!(gap.abs() < 0.5, "{gap}");
}

#[test]
fn creuser_sous_une_caisse_endormie_la_fait_tomber() {
    let mut scene = Scene::on_flat_ground();
    let mut blocks = Blocks::new(Grid { cell: 1.0, origin: [0.0; 3] });
    blocks.set(IVec3::new(0, 1, 0), true);
    let ground = scene.fix(Shape::Blocks(blocks), Transform::IDENTITY);
    let id = scene.drop(Shape::cuboid(Vec3::splat(0.6)), at(0.5, 2.31, 0.5), Body::default());
    scene.play(1.5);
    assert!(scene.space.is_asleep(id));
    scene.space.edit_blocks(ground, |blocks| blocks.set(IVec3::new(0, 1, 0), false));
    scene.play(1.5);
    let place = scene.place(id).position;
    assert!((place.y - 0.3).abs() < 0.02, "{place}");
}

#[test]
fn un_bloc_retire_d_un_monde_vivant_fait_tomber_ce_qu_il_porte() {
    let mut scene = Scene::default();
    let is_dug = Arc::new(AtomicBool::new(false));
    let dug = is_dug.clone();
    let is_filled = move |cell: IVec3| match cell.y {
        0 => !dug.load(Ordering::Relaxed),
        y => y < -2,
    };
    scene.fix(Shape::Blocks(Blocks::live(1.0, -9..9, is_filled)), Transform::IDENTITY);
    let id = scene.drop(Shape::cuboid(Vec3::splat(0.6)), at(0.5, 1.31, 0.5), Body::default());
    scene.play(1.5);
    assert!(scene.space.is_asleep(id));
    is_dug.store(true, Ordering::Relaxed);
    scene.space.stir(DVec3::splat(0.5), 1.0);
    scene.play(2.0);
    let place = scene.place(id).position;
    assert!((place.y + 1.7).abs() < 0.02, "{place}");
}

#[test]
fn un_corps_qui_en_heurte_un_endormi_le_reveille() {
    let mut scene = Scene::on_flat_ground();
    let shape = Arc::new(Shape::Ball { radius: 0.5 });
    let still = scene.drop(shape.clone(), at(5.0, 0.5, 0.0), Body::default());
    scene.play(1.0);
    assert!(scene.space.is_asleep(still));
    let body = Body { velocity: Vec3::X * 6.0, ..Body::default() };
    scene.drop(shape, at(0.0, 0.5, 0.0), body);
    scene.play(2.0);
    assert!(scene.place(still).position.x > 5.5, "{}", scene.place(still).position);
}

#[test]
fn un_personnage_pousse_une_caisse_legere_mais_pas_une_lourde() {
    for (mass, moves) in [(20.0, true), (5000.0, false)] {
        let mut scene = Scene::on_flat_ground();
        let id = scene.drop(Shape::cuboid(Vec3::ONE), at(2.0, 0.5, 0.0), Body::with_mass(mass));
        let mut walker = Walker { wish: Vec3::X * 3.0, strength: 600.0, ..Walker::at(DVec3::ZERO) };
        for _ in 0..180 {
            walker.step(&mut scene.space, TICK);
            scene.step();
        }
        let moved = scene.place(id).position.x - 2.0;
        assert_eq!(moved > 1.0, moves, "{mass} : {moved}");
        assert!(walker.position.x < scene.place(id).position.x - 0.7, "{}", walker.position);
    }
}

#[test]
fn un_corps_a_plat_ne_quitte_pas_son_plan() {
    let mut scene = Scene::on_flat_ground();
    let mut rng = Rng::new(3);
    let shape = Arc::new(Shape::cuboid(Vec3::ONE));
    let ids: Vec<ColliderId> = (0..12)
        .map(|index| {
            let x = f64::from(rng.range(-1.0, 1.0));
            let turn = Quat::from_rotation_z(rng.range(-1.0, 1.0));
            let place = at(x, 1.0 + f64::from(index) * 1.5, 0.0).rotated(turn);
            scene.drop(shape.clone(), place, Body { is_flat: true, ..Body::default() })
        })
        .collect();
    scene.play(5.0);
    for id in ids {
        let place = scene.place(id);
        assert!(place.position.z.abs() < 1.0e-3, "{}", place.position);
        assert!((place.rotation * Vec3::Z).z > 0.9999);
        assert!(place.position.y > 0.4, "{}", place.position);
    }
}

#[test]
fn la_simulation_est_reproductible() {
    let run = || {
        let mut scene = Scene::on_flat_ground();
        let shape = Arc::new(Shape::cuboid(Vec3::ONE));
        let ids: Vec<ColliderId> = (0..30)
            .map(|index| {
                let place = at(f64::from(index % 4) * 0.7, 1.0 + f64::from(index) * 0.8, 0.0);
                scene.drop(shape.clone(), place, Body::default())
            })
            .collect();
        scene.play(3.0);
        ids.iter().map(|id| scene.place(*id).position).collect::<Vec<_>>()
    };
    assert_eq!(run(), run());
}
