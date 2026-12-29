#![allow(clippy::unwrap_used)]

mod commun;

use dot_core::{Primitive, Transform};
use dot_format::{Dot, Model};
use dot_render::{Camera, Environment, Image, Instance, Lamp, Openness, Scene, Sky, Sun};
use glam::{DVec3, UVec3, Vec2, Vec3};

use commun::{GREEN, HEIGHT, WIDTH, is_green, luminance, open, renderer, share, shoot, unlit};

const GREY: [u8; 4] = [190, 190, 190, 255];

fn floor() -> Model {
    Model::from_dots(Primitive::Plane { size: Vec2::splat(12.0) }.sample(0.04, GREY, 1))
}

/// Lumière uniforme venue de partout, sans soleil.
fn overcast() -> Environment {
    let white = Vec3::ONE;
    Environment {
        sky: Sky::Gradient { top: white, horizon: white, bottom: white },
        sun: Sun { intensity: 0.0, ..Sun::default() },
        ..Default::default()
    }
}

/// Luminance moyenne autour d'un point du monde.
fn light_at(image: &Image, camera: &Camera, place: DVec3) -> f32 {
    let size = Vec2::new(WIDTH as f32, HEIGHT as f32);
    let spot = camera.project(place, size).unwrap();
    let mut total = 0.0;
    for y in -2..=2 {
        for x in -2..=2 {
            total += luminance(image.pixel(
                (spot.x as i32 + x).clamp(0, WIDTH as i32 - 1) as u32,
                (spot.y as i32 + y).clamp(0, HEIGHT as i32 - 1) as u32,
            ));
        }
    }
    total / 25.0
}

#[test]
fn un_fond_uni_garde_sa_couleur_exacte() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let environment = Environment::plain(Vec3::new(0.2, 0.4, 0.6));
    let image = shoot(&mut renderer, &Scene { environment, ..Default::default() }, 1);
    for (x, y) in [(0, 0), (160, 120), (319, 239)] {
        let shown = image.pixel(x, y);
        for (value, expected) in shown.into_iter().zip([124u8, 170, 203]) {
            assert!(value.abs_diff(expected) <= 2, "{shown:?}");
        }
    }
}

#[test]
fn un_objet_porte_une_ombre() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let floor = renderer.add_model(&floor()).unwrap();
    let ball = Primitive::Sphere { radius: 0.7 }.sample(0.03, GREY, 1);
    let ball = renderer.add_model(&Model::from_dots(ball)).unwrap();
    let camera = Camera::looking_at(DVec3::new(0.0, 3.0, 7.0), DVec3::ZERO);
    let mut scene = Scene {
        camera,
        instances: vec![
            Instance::new(floor, Transform::IDENTITY),
            Instance::new(ball, Transform::at(DVec3::Y * 2.0)),
        ],
        ..Default::default()
    };
    // Le soleil penche vers la droite : l'ombre part vers la gauche.
    scene.environment.sun.direction = Vec3::new(0.5, 1.0, 0.0);
    let image = shoot(&mut renderer, &scene, 2);
    let at = |x: f64| light_at(&image, &camera, DVec3::new(x, 0.0, 0.0));
    let (shadow, sunny) = (at(-1.0), at(2.0));
    assert!(shadow < sunny * 0.5, "ombre {shadow}, soleil {sunny}");
    assert!(shadow > sunny * 0.02, "le ciel éclaire encore l'ombre : {shadow}");
    let even = (at(1.6) / at(3.0) - 1.0).abs();
    assert!(even < 0.05, "le sol dégagé est uniforme : {even}");

    scene.environment.sun.shadows = false;
    let image = shoot(&mut renderer, &scene, 2);
    let free = light_at(&image, &camera, DVec3::new(-1.0, 0.0, 0.0));
    assert!((free / sunny - 1.0).abs() < 0.1, "sans ombre : {free} pour {sunny}");
}

#[test]
fn une_lampe_n_eclaire_que_sa_portee() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let floor = renderer.add_model(&floor()).unwrap();
    let camera = Camera::looking_at(DVec3::new(0.0, 5.0, 6.0), DVec3::ZERO);
    let mut environment = Environment::plain(Vec3::ZERO);
    environment.night = Vec3::ZERO;
    let lamp = Lamp {
        position: DVec3::Y,
        color: Vec3::new(1.0, 0.2, 0.2),
        intensity: 2.0,
        reach: 2.5,
        cone: None,
    };
    let mut scene = Scene {
        camera,
        instances: vec![Instance::new(floor, Transform::IDENTITY)],
        lamps: vec![lamp],
        environment,
        ..Default::default()
    };
    scene.grade.bloom = 0.0;
    let image = shoot(&mut renderer, &scene, 1);
    let at = |x: f64| light_at(&image, &camera, DVec3::new(x, 0.0, 0.0));
    assert!(at(0.0) > 0.1 && at(0.0) > at(1.0) && at(1.0) > at(1.8));
    assert!(at(3.0) < 1.0e-3, "hors de portée : {}", at(3.0));

    scene.lamps[0].cone = Some((Vec3::NEG_Y, 20.0));
    let image = shoot(&mut renderer, &scene, 1);
    let at = |x: f64| light_at(&image, &camera, DVec3::new(x, 0.0, 0.0));
    assert!(at(0.0) > 0.1 && at(1.0) < 1.0e-3, "projecteur : {} puis {}", at(0.0), at(1.0));
}

#[test]
fn les_lampes_hors_champ_ne_prennent_pas_la_place_des_autres() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let floor = renderer.add_model(&floor()).unwrap();
    let camera = Camera::looking_at(DVec3::new(0.0, 5.0, 6.0), DVec3::ZERO);
    let mut environment = Environment::plain(Vec3::ZERO);
    environment.night = Vec3::ZERO;
    let lamp = |position: DVec3| Lamp { position, reach: 1.5, ..Lamp::default() };
    let behind = (0..600).map(|index| lamp(DVec3::new(f64::from(index % 10), 7.0, 9.0)));
    let mut scene = Scene {
        camera,
        instances: vec![Instance::new(floor, Transform::IDENTITY)],
        lamps: behind.chain([lamp(DVec3::new(-3.0, 0.5, 0.0))]).collect(),
        environment,
        ..Default::default()
    };
    scene.grade.bloom = 0.0;
    let image = shoot(&mut renderer, &scene, 1);
    let at = |x: f64| light_at(&image, &camera, DVec3::new(x, 0.0, 0.0));
    assert!(at(-3.0) > 0.1, "sous la lampe : {}", at(-3.0));
    assert!(at(3.0) < 1.0e-3, "loin d'elle : {}", at(3.0));
}

#[test]
fn le_ciel_n_eclaire_pas_une_case_fermee() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let floor = renderer.add_model(&floor()).unwrap();
    let camera = Camera::looking_at(DVec3::new(0.0, 5.0, 6.0), DVec3::ZERO);
    let scene = Scene {
        camera,
        instances: vec![Instance::new(floor, Transform::IDENTITY)],
        environment: overcast(),
        ..Default::default()
    };
    let size = UVec3::new(40, 24, 40);
    let columns = (0..size.y * size.z).flat_map(|_| 0..size.x);
    let mut openness = Openness {
        origin: DVec3::new(-20.0, -12.0, -20.0),
        cell: 1.0,
        size,
        values: columns.map(|x| if x < 20 { 0 } else { 255 }).collect(),
    };
    let mut lights = |openness: Option<&Openness>| {
        renderer.set_openness(openness).unwrap();
        let image = shoot(&mut renderer, &scene, 1);
        [-2.0, 2.0].map(|x| light_at(&image, &camera, DVec3::new(x, 0.0, 0.0)))
    };
    let [left, right] = lights(None);
    let [closed, open] = lights(Some(&openness));
    assert!(closed < left * 0.01, "case fermée : {closed} au lieu de {left}");
    assert!((open / right - 1.0).abs() < 0.02, "case ouverte : {open} au lieu de {right}");
    assert_eq!(lights(None), [left, right]);

    openness.values.pop();
    assert!(renderer.set_openness(Some(&openness)).is_err());
}

#[test]
fn un_recoin_recoit_moins_de_lumiere() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let floor = renderer.add_model(&floor()).unwrap();
    let wall = Primitive::Cuboid { size: Vec3::new(12.0, 3.0, 0.2) }.sample(0.04, GREY, 1);
    let wall = renderer.add_model(&Model::from_dots(wall)).unwrap();
    let camera = Camera::looking_at(DVec3::new(0.0, 3.0, 5.0), DVec3::new(0.0, 0.0, 0.5));
    let scene = Scene {
        camera,
        instances: vec![
            Instance::new(floor, Transform::IDENTITY),
            Instance::new(wall, Transform::at(DVec3::new(0.0, 1.5, -0.1))),
        ],
        environment: Environment { occlusion: 2.0, ..overcast() },
        ..Default::default()
    };
    let image = shoot(&mut renderer, &scene, 1);
    let at = |z: f64| light_at(&image, &camera, DVec3::new(0.0, 0.0, z));
    let (corner, open) = (at(0.12), at(2.0));
    assert!(corner < open * 0.85, "recoin {corner}, dégagé {open}");
    assert!(corner > open * 0.2, "recoin {corner}, dégagé {open}");
}

#[test]
fn une_source_vive_deborde_en_halo() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let mut bulb = Model::from_dots(vec![Dot::new([0.0; 3], 1.0, [255; 4])]);
    bulb.materials[0].emission = 200.0;
    let bulb = renderer.add_model(&bulb).unwrap();
    let mut scene = Scene {
        camera: Camera::looking_at(DVec3::Z * 8.0, DVec3::ZERO),
        instances: vec![Instance::new(bulb, Transform::IDENTITY)],
        environment: Environment::plain(Vec3::ZERO),
        ..Default::default()
    };
    let mut around = |bloom| {
        scene.grade.bloom = bloom;
        let image = shoot(&mut renderer, &scene, 1);
        light_at(&image, &scene.camera, DVec3::X * 1.0)
    };
    assert!(around(0.0) < 1.0e-3);
    assert!(around(0.1) > 0.01);
}

#[test]
fn le_brouillard_efface_le_lointain() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let wall = Primitive::Cuboid { size: Vec3::new(40.0, 40.0, 0.2) }.sample(0.2, GREEN, 1);
    let wall = renderer.add_model(&unlit(wall)).unwrap();
    let mut scene = Scene {
        camera: Camera::looking_at(DVec3::Z * 10.0, DVec3::ZERO),
        instances: vec![Instance::new(wall, Transform::IDENTITY)],
        environment: overcast(),
        ..Default::default()
    };
    assert!(share(&shoot(&mut renderer, &scene, 1), is_green) > 0.99);
    scene.environment.fog.density = 0.5;
    scene.environment.fog.falloff = 0.0;
    let image = shoot(&mut renderer, &scene, 1);
    assert_eq!(share(&image, is_green), 0.0);
    scene.environment.fog.tint = Vec3::new(0.05, 0.2, 0.4);
    let image = shoot(&mut renderer, &scene, 1);
    assert!(share(&image, |[red, green, blue, _]| red < green && green < blue) > 0.99);
}

#[test]
fn un_nuage_sans_normale_garde_du_relief() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let sheet = |z: f32, half: i32| {
        (-half..half).flat_map(move |x| {
            (-half..half).map(move |y| Dot::new([x as f32 * 0.05, y as f32 * 0.05, z], 0.075, GREY))
        })
    };
    let cloud = Model::from_dots(sheet(0.0, 80).chain(sheet(1.0, 14)).collect());
    let cloud = renderer.add_model(&cloud).unwrap();
    let camera = Camera::looking_at(DVec3::Z * 5.0, DVec3::ZERO);
    let scene = Scene {
        camera,
        instances: vec![Instance::new(cloud, Transform::IDENTITY)],
        environment: overcast(),
        ..Default::default()
    };
    let image = shoot(&mut renderer, &scene, 1);
    let line = HEIGHT / 2;
    let row: Vec<f32> = (0..WIDTH).map(|x| luminance(image.pixel(x, line))).collect();
    let open = row[WIDTH as usize / 2];
    let darkest = row.iter().copied().fold(f32::INFINITY, f32::min);
    assert!(darkest < open * 0.6, "contour {darkest}, surface {open}");
}
