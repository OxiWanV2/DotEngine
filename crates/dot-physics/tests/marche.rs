#![allow(clippy::unwrap_used)]

use dot_core::rng::Rng;
use dot_core::voxel::voxel_model;
use dot_core::{Primitive, Transform};
use dot_format::{Dot, Model};
use dot_physics::{Blocks, Collider, Filter, Ground, Shape, Shell, Space, Walker};
use glam::{DVec2, DVec3, IVec3, Quat, Vec2, Vec3};

const TICK: f32 = 1.0 / 60.0;

fn points(primitive: Primitive) -> Shape {
    Shape::Shell(Shell::of(&Model::from_dots(primitive.sample(0.04, [255; 4], 3)), 0.2))
}

fn at(x: f64, y: f64, z: f64) -> Transform {
    Transform::at(DVec3::new(x, y, z))
}

/// Un sol de 20 unités de côté au moins, donné de cinq façons.
fn floors() -> Vec<(&'static str, Shape, Transform)> {
    let slabs = (-20..20).flat_map(|x| (-20..20).map(move |z| (IVec3::new(x, -1, z), [255; 4], 0)));
    let blocks = voxel_model(0.5, slabs);
    vec![
        ("points", points(Primitive::Plane { size: Vec2::splat(20.0) }), Transform::IDENTITY),
        ("boîte", Shape::cuboid(Vec3::new(20.0, 1.0, 20.0)), at(0.0, -0.5, 0.0)),
        ("cases", Shape::of(&blocks, 0.0), Transform::IDENTITY),
        ("fonction", Shape::Ground(Ground::new(0.1, |_| 0.0)), Transform::IDENTITY),
        ("monde", Shape::Blocks(Blocks::live(0.5, -8..8, |cell| cell.y < 0)), Transform::IDENTITY),
    ]
}

fn walk(walker: &mut Walker, space: &mut Space, wish: Vec3, seconds: f32) {
    walker.wish = wish;
    for _ in 0..(seconds / TICK).round() as u32 {
        walker.step(space, TICK);
    }
}

#[test]
fn on_tombe_puis_on_marche_sur_tous_les_sols() {
    for (name, shape, place) in floors() {
        let mut space = Space::default();
        space.add(Collider::new(shape, place));
        let mut walker = Walker::at(DVec3::new(0.1, 2.0, 0.2));
        assert!(!walker.is_grounded());
        walk(&mut walker, &mut space, Vec3::ZERO, 1.0);
        assert!(walker.is_grounded(), "{name}");
        assert!(walker.position.y.abs() < 0.01, "{name} : {}", walker.position);
        let start = walker.position;
        let (mut low, mut high) = (f64::MAX, f64::MIN);
        for _ in 0..90 {
            walker.wish = Vec3::new(4.0, 0.0, 2.0);
            walker.step(&mut space, TICK);
            assert!(walker.is_grounded(), "{name}");
            low = low.min(walker.position.y);
            high = high.max(walker.position.y);
        }
        assert!(high - low < 2.0e-3, "{name} : {low} à {high}");
        let moved = walker.position - start;
        assert!((moved.x - 5.9).abs() < 0.15 && (moved.z - 2.95).abs() < 0.1, "{name} : {moved}");
    }
}

#[test]
fn un_mur_arrete_mais_laisse_glisser() {
    for (name, shape, place) in floors() {
        let mut space = Space::default();
        space.add(Collider::new(shape, place));
        space.add(Collider::new(
            points(Primitive::Cuboid { size: Vec3::splat(4.0) }),
            at(4.0, 2.0, 0.0),
        ));
        let mut walker = Walker::at(DVec3::new(0.0, 0.05, -1.0));
        walk(&mut walker, &mut space, Vec3::new(5.0, 0.0, 0.8), 1.5);
        assert!((walker.position.x - 1.7).abs() < 0.02, "{name} : {}", walker.position);
        assert!((walker.position.z - 0.2).abs() < 0.1, "{name} : {}", walker.position);
        assert!(walker.velocity.x.abs() < 0.2, "{name} : {}", walker.velocity);
    }
}

#[test]
fn un_escalier_se_monte_et_se_descend_sans_decoller() {
    let stairs = (0..12).flat_map(|x: i32| {
        (0..12).flat_map(move |z| {
            let height = x.min(11 - x).max(0);
            (0..height).map(move |y| (IVec3::new(x, y, z), [255; 4], 0))
        })
    });
    let blocks = Shape::of(&voxel_model(0.3, stairs), 0.0);
    let mut dots = Vec::new();
    for level in 0..5u8 {
        // Des dalles empilées, de plus en plus courtes.
        let size = Vec3::new(3.0 - 0.6 * f32::from(level), 0.3, 3.6);
        let centre = Vec3::new(1.8, 0.15 + 0.3 * f32::from(level), 1.8);
        dots.extend(Primitive::Cuboid { size }.sample(0.04, [255; 4], 7).into_iter().map(|dot| {
            let position = Vec3::from(dot.position) + centre;
            Dot { position: position.into(), ..dot }
        }));
    }
    let surface = Shape::Shell(Shell::of(&Model::from_dots(dots), 0.15));
    for (name, solid) in [("cases", blocks), ("points", surface)] {
        let mut space = Space::default();
        space.add(Collider::new(Shape::Ground(Ground::new(0.1, |_| 0.0)), Transform::IDENTITY));
        space.add(Collider::new(solid, Transform::IDENTITY));
        let mut walker = Walker::at(DVec3::new(-1.0, 0.0, 1.8));
        walk(&mut walker, &mut space, Vec3::ZERO, 0.2);
        let mut top = 0f64;
        for _ in 0..200 {
            walker.wish = Vec3::X * 2.0;
            walker.step(&mut space, TICK);
            assert!(walker.is_grounded(), "{name} : {}", walker.position);
            top = top.max(walker.position.y);
        }
        assert!((top - 1.5).abs() < 0.05, "{name} : {top}");
        let end = walker.position;
        assert!(end.x > 4.2 && end.y.abs() < 0.01, "{name} : {end}");
        // Une marche trop haute reste un mur.
        let mut walker = Walker::at(DVec3::new(-1.0, 0.0, 1.8));
        walker.stair = 0.2;
        walk(&mut walker, &mut space, Vec3::X * 2.0, 2.0);
        assert!(walker.position.x.abs() < 0.05, "{name} : {}", walker.position);
    }
}

#[test]
fn une_boule_lancee_s_arrete_au_contact() {
    let mut space = Space::default();
    space.add(Collider::new(
        points(Primitive::Cuboid { size: Vec3::splat(4.0) }),
        at(5.0, 0.0, 0.0),
    ));
    let filter = Filter::default();
    let from = DVec3::new(0.0, 0.3, 0.2);
    let hit = space.sweep(from, 0.25, Vec3::X * 200.0, &filter).unwrap();
    assert!((hit.distance - 2.75).abs() < 0.02 && hit.normal.x < -0.99, "{hit:?}");
    assert!((hit.point.x - 2.75).abs() < 0.02);
    assert!(space.sweep(from, 0.25, Vec3::X * 2.0, &filter).is_none());
    assert!(space.sweep(hit.point, 0.25, Vec3::NEG_X * 2.0, &filter).is_none());
}

#[test]
fn une_pente_douce_se_gravit_et_une_raide_repousse() {
    for (degrees, climbs) in [(20f32, true), (40.0, true), (60.0, false)] {
        let slope = f64::from(degrees.to_radians().tan());
        let mut space = Space::default();
        let height = move |p: DVec2| p.x.max(0.0) * slope;
        space.add(Collider::new(Shape::Ground(Ground::new(0.05, height)), Transform::IDENTITY));
        let mut walker = Walker::at(DVec3::new(-1.0, 0.0, 0.0));
        walk(&mut walker, &mut space, Vec3::X * 3.0, 2.0);
        assert_eq!(walker.position.x > 4.0, climbs, "{degrees} : {}", walker.position);
        if climbs {
            let rest = walker.position;
            walk(&mut walker, &mut space, Vec3::ZERO, 2.0);
            assert!((walker.position - rest).as_vec3().length() < 0.15, "{degrees}");
        } else {
            assert!(walker.position.x < 0.4, "{}", walker.position);
        }
    }
}

#[test]
fn un_saut_atteint_la_hauteur_demandee_et_s_arrete_au_plafond() {
    let mut space = Space::default();
    space.add(Collider::new(Shape::cuboid(Vec3::new(10.0, 1.0, 10.0)), at(0.0, -0.5, 0.0)));
    let mut walker = Walker::at(DVec3::ZERO);
    walk(&mut walker, &mut space, Vec3::ZERO, 0.1);
    let leap = |walker: &mut Walker, space: &mut Space| {
        assert!(walker.jump(1.2) && !walker.jump(1.2));
        let mut top = 0f64;
        for _ in 0..90 {
            walker.wish = Vec3::ZERO;
            walker.step(space, TICK);
            top = top.max(walker.position.y);
        }
        assert!(walker.is_grounded());
        top
    };
    assert!((leap(&mut walker, &mut space) - 1.2).abs() < 0.02);
    space.add(Collider::new(Shape::cuboid(Vec3::new(10.0, 1.0, 10.0)), at(0.0, 2.75, 0.0)));
    assert!((leap(&mut walker, &mut space) - 0.5).abs() < 0.02);
}

#[test]
fn une_vitesse_vers_le_haut_decolle_un_corps_pose() {
    for (name, shape, place) in floors() {
        let mut space = Space::default();
        space.add(Collider::new(shape, place));
        let mut walker = Walker::at(DVec3::ZERO);
        walk(&mut walker, &mut space, Vec3::ZERO, 0.1);
        assert!(walker.is_grounded(), "{name}");
        walker.gravity = 0.0;
        walker.velocity.y = 0.5;
        walk(&mut walker, &mut space, Vec3::X, 1.0);
        assert!(!walker.is_grounded(), "{name}");
        assert!((walker.position.y - 0.5).abs() < 0.02, "{name} : {}", walker.position);
    }
}

#[test]
fn une_plateforme_emporte_ce_qu_elle_porte() {
    let mut space = Space::default();
    let shape = Shape::cuboid(Vec3::new(4.0, 0.4, 4.0));
    let lift = space.add(Collider::new(shape, at(0.0, -0.2, 0.0)));
    let mut walker = Walker::at(DVec3::new(1.0, 0.0, 0.0));
    walk(&mut walker, &mut space, Vec3::ZERO, 0.1);
    let mut time = 0.0;
    for _ in 0..240 {
        time += f64::from(TICK);
        let turn = Quat::from_rotation_y(time as f32 * 0.5);
        space.start_step();
        space.move_to(lift, at(time * 1.5, -0.2 + (time * 2.0).sin(), 0.0).rotated(turn));
        space.end_step();
        walker.wish = Vec3::ZERO;
        walker.step(&mut space, TICK);
        assert!(walker.is_grounded(), "{time}");
        let place = space.get(lift).unwrap().place;
        let held = place.inverse_apply(walker.position);
        let expected = DVec3::new(1.0, 0.2, 0.0);
        assert!(held.distance(expected) < 0.03, "{time} : {held}");
    }
}

#[test]
fn rien_ne_se_traverse_meme_a_grande_vitesse() {
    let mut rng = Rng::new(11);
    let mut space = Space::default();
    space.add(Collider::new(Shape::Ground(Ground::new(0.1, |_| 0.0)), Transform::IDENTITY));
    let wall = points(Primitive::Cuboid { size: Vec3::new(0.2, 6.0, 12.0) });
    let wall = std::sync::Arc::new(wall);
    for turn in 0..4 {
        let turn = Quat::from_rotation_y(turn as f32 * std::f32::consts::FRAC_PI_2);
        let centre = turn * Vec3::new(5.0, 3.0, 0.0);
        let place = Transform::at(centre.as_dvec3()).rotated(turn);
        space.add(Collider::new(wall.clone(), place));
    }
    space.end_step();
    let mut walker = Walker::at(DVec3::ZERO);
    (walker.grip, walker.steering) = (1.0e4, 1.0e4);
    for _ in 0..2000 {
        let wish = rng.direction() * rng.range(5.0, 90.0);
        walker.wish = wish;
        walker.step(&mut space, TICK);
        if rng.unit() < 0.05 {
            walker.jump(0.8);
        }
        let place = walker.position;
        assert!(place.x.abs() < 4.7 && place.z.abs() < 4.7, "{place}");
        assert!(place.y > -0.05 && place.y < 5.0, "{place}");
    }
}

#[test]
fn un_rayon_trouve_le_plus_proche_ou_qu_il_soit_range() {
    let mut space = Space::default();
    let ball = std::sync::Arc::new(Shape::Ball { radius: 0.5 });
    let ids: Vec<_> = (0..100u32)
        .map(|index| {
            let place = at(f64::from(index) * 2.0 + 5.0, 0.0, 0.0);
            let collider = Collider::new(ball.clone(), place);
            space.add(Collider { owner: index.into(), layers: 1 << (index % 2), ..collider })
        })
        .collect();
    let first = |space: &Space, filter: &Filter| {
        space.raycast(DVec3::ZERO, Vec3::X, 1000.0, filter).map(|hit| (hit.owner, hit.distance))
    };
    let all = Filter::default();
    let odd = Filter { layers: 2, ..all };
    for _ in 0..2 {
        assert_eq!(first(&space, &all), Some((0, 4.5)));
        assert_eq!(first(&space, &odd), Some((1, 6.5)));
        assert_eq!(first(&space, &Filter { ignored: Some(ids[0]), ..all }), Some((1, 6.5)));
        space.end_step();
    }
    space.move_to(ids[50], at(2.0, 0.0, 0.0));
    assert_eq!(first(&space, &all), Some((50, 1.5)));
    (0..100).for_each(|_| {
        space.start_step();
        space.end_step();
        assert_eq!(first(&space, &all), Some((50, 1.5)));
    });
    space.remove(ids[50]);
    space.remove(ids[0]);
    assert_eq!(first(&space, &all), Some((1, 6.5)));
    assert_eq!(space.len(), 98);
    assert!(space.touching(DVec3::new(7.0, 0.9, 0.0), 0.5, &all).len() == 1);
    assert!(space.raycast(DVec3::ZERO, Vec3::ZERO, 10.0, &all).is_none());
}

#[test]
fn creuser_une_case_ouvre_un_passage() {
    let wall = (0..4).flat_map(|y| (0..4).map(move |z| (IVec3::new(0, y, z), [255; 4], 0)));
    let model = voxel_model(1.0, wall);
    let blocks = Blocks::of(&model, model.grid.unwrap());
    let mut space = Space::default();
    let id = space.add(Collider::new(Shape::Blocks(blocks), Transform::IDENTITY));
    let look = |space: &Space| {
        let origin = DVec3::new(-3.0, 1.5, 1.5);
        space.raycast(origin, Vec3::X, 10.0, &Filter::default()).map(|hit| hit.distance)
    };
    assert_eq!(look(&space), Some(3.0));
    space.edit_blocks(id, |blocks| blocks.set(IVec3::new(0, 1, 1), false));
    assert_eq!(look(&space), None);
}

#[test]
fn un_monde_en_blocs_reste_precis_tres_loin() {
    let far = IVec3::new(80_000_000, 0, -70_000_000);
    let is_filled = move |cell: IVec3| cell.y < 0 || cell.x == far.x + 6 && cell.y < 3;
    let mut space = Space::default();
    let world = Shape::Blocks(Blocks::live(0.5, -20..20, is_filled));
    let id = space.add(Collider::new(world, Transform::IDENTITY));
    let start = far.as_dvec3() * 0.5 + DVec3::new(0.25, 0.3, 0.25);
    let mut walker = Walker::at(start);
    walk(&mut walker, &mut space, Vec3::ZERO, 0.5);
    assert!(walker.position.y.abs() < 0.01, "{}", walker.position);
    walk(&mut walker, &mut space, Vec3::X * 4.0, 2.0);
    let gap = f64::from(far.x + 6) * 0.5 - walker.position.x;
    assert!((gap - f64::from(walker.radius)).abs() < 0.02, "arrêté à {gap} du mur");

    let hit = space.raycast(start, Vec3::X, 100.0, &Filter::default()).unwrap();
    assert_eq!((hit.collider, hit.normal), (id, Vec3::NEG_X));
    assert!((hit.distance - 2.75).abs() < 1.0e-3, "{}", hit.distance);
    let lost = space.raycast(start + DVec3::Y * 5.0, Vec3::X, f32::INFINITY, &Filter::default());
    assert!(lost.is_none());
}
