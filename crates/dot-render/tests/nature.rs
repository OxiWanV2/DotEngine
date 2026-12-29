#![allow(clippy::unwrap_used)]

mod commun;

use dot_core::{Primitive, Transform};
use dot_format::{Dot, Facing, Material, Model, Motion, Shape};
use dot_render::{
    Camera, Canvas, Environment, Grade, Image, Instance, Lamp, Moon, Renderer, Scene, Settings,
    Sky, Smoothing, Sun, Wind,
};
use glam::{DVec3, Vec2, Vec3};

use commun::{GREEN, HEIGHT, WIDTH, is_green, luminance, open, renderer, share, shoot, unlit};

const GREY: [u8; 4] = [190, 190, 190, 255];

fn floor(material: Material) -> Model {
    let dots = Primitive::Plane { size: Vec2::splat(16.0) }.sample(0.05, GREY, 1);
    Model { materials: vec![material], ..Model::from_dots(dots) }
}

/// Eau plane, dont la quatrième composante de la couleur donne l'opacité.
fn sheet(color: [u8; 4]) -> Model {
    let water = Material {
        motion: Motion::Wave,
        motion_strength: 0.0,
        roughness: 0.4,
        solid: false,
        ..Material::new("eau")
    };
    let dots = Primitive::Plane { size: Vec2::splat(16.0) }.sample(0.1, color, 1);
    Model { materials: vec![water], ..Model::from_dots(dots) }
}

/// Éclat moyen d'une bande horizontale de l'image, de haut en bas entre 0 et 1.
fn light(image: &Image, rows: std::ops::Range<f32>) -> f32 {
    let row = |part: f32| (part * HEIGHT as f32) as u32;
    let mut total = 0.0;
    for y in row(rows.start)..row(rows.end) {
        total += (0..WIDTH).map(|x| luminance(image.pixel(x, y))).sum::<f32>() / WIDTH as f32;
    }
    total / (row(rows.end) - row(rows.start)) as f32
}

/// Un seul grand point carré, vu d'une direction donnée.
fn blade(facing: Facing, from: DVec3) -> f32 {
    let Some(gpu) = open() else { return 0.0 };
    let mut renderer = renderer(&gpu);
    let dot = Dot::new([0.0; 3], 1.0, GREEN).with_normal([0.0, 1.0, 0.0]).with_shape(Shape::Square);
    let mut model = unlit(vec![dot]);
    model.materials[0].facing = facing;
    let model = renderer.add_model(&model).unwrap();
    let scene = Scene {
        camera: Camera::looking_at(from, DVec3::ZERO),
        instances: vec![Instance::new(model, Transform::IDENTITY)],
        environment: Environment::plain(Vec3::ZERO),
        ..Default::default()
    };
    share(&shoot(&mut renderer, &scene, 1), is_green)
}

#[test]
fn un_point_debout_se_tourne_sans_se_coucher() {
    if open().is_none() {
        return;
    }
    let front = blade(Facing::Upright, DVec3::Z * 3.0);
    assert!(front > 0.05, "{front}");
    for from in [DVec3::X * 3.0, DVec3::new(-2.1, 0.0, -2.1)] {
        let side = blade(Facing::Upright, from);
        assert!((side / front - 1.0).abs() < 0.1, "de côté {side}, de face {front}");
    }
    let slanted = DVec3::new(0.0, 2.12, 2.12);
    let (upright, facing) = (blade(Facing::Upright, slanted), blade(Facing::Camera, slanted));
    assert!((0.5..0.92).contains(&(upright / facing)), "de biais {upright}, de face {facing}");
    // Vu du dessus, il se couche plutôt que de disparaître.
    assert!(blade(Facing::Upright, DVec3::new(0.0, 3.0, 0.01)) > front * 0.8);
    assert!(blade(Facing::Surface, DVec3::Z * 3.0) < front * 0.1);
}

#[test]
fn le_vent_penche_l_herbe_et_rien_ne_bouge_sans_lui() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let stem = (0..60).map(|step| {
        let dot = Dot::new([0.0, step as f32 * 0.03, 0.0], 0.12, GREEN);
        dot.with_normal([0.0, 0.0, 1.0])
    });
    let mut model = unlit(stem.collect());
    model.materials[0].motion = Motion::Sway;
    model.materials[0].motion_strength = 1.0;
    let model = renderer.add_model(&model).unwrap();
    let mut scene = Scene {
        camera: Camera::looking_at(DVec3::new(0.0, 0.9, 4.0), DVec3::Y * 0.9),
        instances: vec![Instance::new(model, Transform::IDENTITY)],
        environment: Environment::plain(Vec3::ZERO),
        ..Default::default()
    };
    // Écart horizontal entre la cime et le pied de la tige.
    let mut lean = |time: f64, force: f32| {
        scene.time = time;
        scene.environment.wind = Wind { direction: Vec3::X, force, agitation: 0.0 };
        let image = shoot(&mut renderer, &scene, 1);
        let green =
            |y: u32| -> Vec<u32> { (0..WIDTH).filter(|x| is_green(image.pixel(*x, y))).collect() };
        let rows: Vec<Vec<u32>> = (0..HEIGHT).map(green).filter(|row| row.len() > 2).collect();
        let centre = |row: &Vec<u32>| row.iter().sum::<u32>() as f32 / row.len() as f32;
        centre(&rows[1]) - centre(&rows[rows.len() - 2])
    };
    assert!(lean(3.0, 0.0).abs() < 1.0);
    let (first, second) = (lean(3.0, 1.0), lean(5.0, 1.0));
    assert!(first > 4.0 && second > 4.0, "{first} puis {second}");
    assert!((first - second).abs() > 1.0, "le vent souffle par rafales : {first} puis {second}");
}

#[test]
fn l_eau_reflete_ce_qui_l_entoure() {
    let Some(gpu) = open() else { return };
    // Un reflet vient de l'image précédente, que seul le lissage conserve.
    let settings = Settings { smoothing: Smoothing::Temporal, ..commun::settings() };
    let mut renderer = Renderer::new(&gpu, Canvas::FORMAT, settings);
    let water = Material {
        roughness: 0.05,
        motion: Motion::Wave,
        motion_strength: 0.002,
        ..Material::new("eau")
    };
    let water = renderer.add_model(&floor(water)).unwrap();
    let wall =
        Primitive::Cuboid { size: Vec3::new(3.0, 3.0, 0.2) }.sample(0.05, [255, 0, 0, 255], 1);
    let mut wall = Model::from_dots(wall);
    wall.materials[0].lit = false;
    let wall = renderer.add_model(&wall).unwrap();
    let mut scene = Scene {
        camera: Camera::looking_at(DVec3::new(0.0, 1.6, 6.0), DVec3::new(0.0, 0.6, 0.0)),
        instances: vec![
            Instance::new(water, Transform::IDENTITY),
            Instance::new(wall, Transform::at(DVec3::new(0.0, 1.5, -2.0))),
        ],
        ..Default::default()
    };
    scene.environment.sun.shadows = false;
    let size = Vec2::new(WIDTH as f32, HEIGHT as f32);
    let mirror = scene.camera.project(DVec3::new(0.0, 0.0, 0.6), size).unwrap();
    let mut redness = |scene: &Scene| {
        let image = shoot(&mut renderer, scene, 4);
        let [red, green, _, _] = image.pixel(mirror.x as u32, mirror.y as u32);
        f32::from(red) - f32::from(green)
    };
    let with_wall = redness(&scene);
    scene.instances.truncate(1);
    let without = redness(&scene);
    assert!(with_wall > without + 12.0, "avec le mur {with_wall}, sans {without}");
}

#[test]
fn un_objet_peut_ne_pas_faire_d_ombre() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let floor = renderer.add_model(&floor(Material::new("sol"))).unwrap();
    let roof = Primitive::Plane { size: Vec2::splat(8.0) }.sample(0.05, GREY, 1);
    let roof = renderer.add_model(&Model::from_dots(roof)).unwrap();
    let mut scene = Scene {
        camera: Camera::looking_at(DVec3::new(0.0, 2.0, 5.0), DVec3::ZERO),
        instances: vec![
            Instance::new(floor, Transform::IDENTITY),
            Instance::new(roof, Transform::at(DVec3::Y * 6.0)),
        ],
        ..Default::default()
    };
    scene.environment.sun.direction = Vec3::Y;
    let shaded = light(&shoot(&mut renderer, &scene, 1), 0.5..1.0);
    scene.instances[1].shadow = false;
    let free = light(&shoot(&mut renderer, &scene, 1), 0.5..1.0);
    assert!(free > shaded * 2.0, "à l'ombre {shaded}, sans ombre {free}");
}

fn night(moon: Option<Moon>) -> Environment {
    let sun = Sun { direction: Vec3::new(-0.3, -0.8, 0.2), ..Sun::default() };
    Environment { sun, moon, ..Environment::default() }
}

#[test]
fn la_lune_eclaire_et_fait_de_l_ombre_quand_le_soleil_est_couche() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let floor = renderer.add_model(&floor(Material::new("sol"))).unwrap();
    let ball = Primitive::Sphere { radius: 0.7 }.sample(0.03, GREY, 1);
    let ball = renderer.add_model(&Model::from_dots(ball)).unwrap();
    let camera = Camera::looking_at(DVec3::new(0.0, 3.0, 7.0), DVec3::ZERO);
    let mut scene = Scene {
        camera,
        instances: vec![
            Instance::new(floor, Transform::IDENTITY),
            Instance::new(ball, Transform::at(DVec3::Y * 2.0)),
        ],
        environment: night(None),
        grade: Grade { adaptation: 0.0, exposure: 8.0, ..Grade::default() },
        ..Default::default()
    };
    let size = Vec2::new(WIDTH as f32, HEIGHT as f32);
    let at = |image: &Image, x: f64| {
        let spot = camera.project(DVec3::new(x, 0.0, 0.0), size).unwrap();
        luminance(image.pixel(spot.x as u32, spot.y as u32))
    };
    let dark = shoot(&mut renderer, &scene, 2);
    let moon = Moon { direction: Vec3::new(0.5, 1.0, 0.0), ..Moon::default() };
    scene.environment = night(Some(moon));
    let moonlit = shoot(&mut renderer, &scene, 2);
    assert!(at(&moonlit, 2.0) > at(&dark, 2.0) * 3.0);
    let (shadow, lit) = (at(&moonlit, -1.0), at(&moonlit, 2.0));
    assert!(shadow < lit * 0.6, "ombre {shadow}, sol éclairé {lit}");

    // Le jour, la lune ne change presque rien.
    scene.environment = Environment { moon: Some(moon), ..Environment::default() };
    scene.grade = Grade::default();
    let both = light(&shoot(&mut renderer, &scene, 2), 0.7..1.0);
    scene.environment.moon = None;
    let alone = light(&shoot(&mut renderer, &scene, 2), 0.7..1.0);
    assert!((both / alone - 1.0).abs() < 0.1, "{both} et {alone}");
}

#[test]
fn les_etoiles_ne_sortent_que_la_nuit() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let camera = Camera::looking_at(DVec3::ZERO, DVec3::new(0.0, 1.0, -1.0));
    let mut scene = Scene { camera, environment: night(None), ..Default::default() };
    // Pixels nettement plus clairs que leur voisinage.
    let mut specks = |scene: &Scene| {
        let image = shoot(&mut renderer, scene, 1);
        let mut count = 0;
        for y in 2..HEIGHT - 2 {
            for x in 2..WIDTH - 2 {
                let around = [(x - 2, y), (x + 2, y), (x, y - 2), (x, y + 2)];
                let around = around.map(|(x, y)| luminance(image.pixel(x, y)));
                let brightest = around.into_iter().fold(0.0, f32::max);
                count += u32::from(luminance(image.pixel(x, y)) > brightest + 0.05);
            }
        }
        count
    };
    let shown = specks(&scene);
    assert!(shown > 30, "{shown} étoiles");
    scene.environment.stars = 0.0;
    assert_eq!(specks(&scene), 0);
    scene.environment = Environment::default();
    scene.environment.sun.direction = Vec3::new(0.0, 0.5, 1.0);
    assert_eq!(specks(&scene), 0);
}

#[test]
fn l_eau_laisse_le_soleil_atteindre_le_fond() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let bed = renderer.add_model(&floor(Material::new("sable"))).unwrap();
    let sheet = renderer.add_model(&sheet([40, 90, 120, 128])).unwrap();
    let mut scene = Scene {
        camera: Camera::looking_at(DVec3::new(0.0, 6.0, 3.0), DVec3::ZERO),
        instances: vec![
            Instance::new(bed, Transform::IDENTITY),
            Instance::new(sheet, Transform::at(DVec3::Y)),
        ],
        ..Default::default()
    };
    let shadowed = light(&shoot(&mut renderer, &scene, 1), 0.3..0.7);
    scene.environment.sun.shadows = false;
    let free = light(&shoot(&mut renderer, &scene, 1), 0.3..0.7);
    assert!((shadowed / free - 1.0).abs() < 0.02, "{shadowed} au lieu de {free}");
}

#[test]
fn le_fond_transparait_sans_hachures() {
    let Some(gpu) = open() else { return };
    let settings = Settings { smoothing: Smoothing::Temporal, ..commun::settings() };
    let mut renderer = Renderer::new(&gpu, Canvas::FORMAT, settings);
    let bed = renderer.add_model(&floor(Material::new("sable"))).unwrap();
    let sheet = renderer.add_model(&sheet([10, 30, 40, 226])).unwrap();
    let scene = Scene {
        camera: Camera::looking_at(DVec3::new(0.0, 6.0, 3.0), DVec3::ZERO),
        instances: vec![
            Instance::new(bed, Transform::IDENTITY),
            Instance::new(sheet, Transform::at(DVec3::Y)),
        ],
        ..Default::default()
    };
    let image = shoot(&mut renderer, &scene, 32);
    let (columns, rows) = (WIDTH / 3..WIDTH * 2 / 3, HEIGHT / 3..HEIGHT * 2 / 3);
    let shades: Vec<f32> = rows
        .flat_map(|y| columns.clone().map(move |x| (x, y)))
        .map(|(x, y)| luminance(image.pixel(x, y)))
        .collect();
    let mean = shades.iter().sum::<f32>() / shades.len() as f32;
    let gap = shades.iter().map(|shade| (shade - mean).powi(2)).sum::<f32>() / shades.len() as f32;
    assert!(gap.sqrt() < mean * 0.2, "écart {} pour {mean}", gap.sqrt());
}

#[test]
fn une_piece_eclairee_n_eblouit_pas_la_nuit() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let floor = renderer.add_model(&floor(Material::new("sol"))).unwrap();
    let mut scene = Scene {
        camera: Camera::looking_at(DVec3::new(0.0, 3.0, 5.0), DVec3::ZERO),
        instances: vec![Instance::new(floor, Transform::IDENTITY)],
        environment: night(Some(Moon::default())),
        ..Default::default()
    };
    let outside = light(&shoot(&mut renderer, &scene, 3), 0.4..1.0);
    let lamp = |x: f64| Lamp {
        position: DVec3::new(x, 3.0, 0.0),
        intensity: 9.0,
        reach: 20.0,
        ..Lamp::default()
    };
    scene.lamps = vec![lamp(-3.0), lamp(3.0)];
    // Le temps ne passe pas : l'œil garde son réglage de dehors.
    let dazzled = light(&shoot(&mut renderer, &scene, 3), 0.4..1.0);
    renderer.cut();
    let inside = light(&shoot(&mut renderer, &scene, 3), 0.4..1.0);
    assert!(inside > outside * 1.5, "la pièce reste plus claire : {inside} et {outside}");
    assert!(inside < dazzled * 0.6, "l'œil oublie la nuit : {inside} après {dazzled}");
}

#[test]
fn l_oeil_s_habitue_a_l_obscurite_mais_le_plein_jour_ne_change_pas() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let floor = renderer.add_model(&floor(Material::new("sol"))).unwrap();
    let mut scene = Scene {
        camera: Camera::looking_at(DVec3::new(0.0, 3.0, 5.0), DVec3::ZERO),
        instances: vec![Instance::new(floor, Transform::IDENTITY)],
        ..Default::default()
    };
    let mut shown = |environment: Environment, adaptation: f32| {
        scene.environment = environment;
        scene.grade.adaptation = adaptation;
        light(&shoot(&mut renderer, &scene, 1), 0.4..1.0)
    };
    let day = Environment::default();
    let (raw, adapted) = (shown(day, 0.0), shown(day, 1.0));
    assert!((raw / adapted - 1.0).abs() < 0.02, "{raw} et {adapted}");
    let moonlit = night(Some(Moon::default()));
    let (raw, adapted) = (shown(moonlit, 0.0), shown(moonlit, 0.6));
    assert!(adapted > raw * 2.0, "{raw} puis {adapted}");
    let plain = Environment { sky: Sky::Plain { color: Vec3::ZERO }, ..night(None) };
    let (raw, adapted) = (shown(plain, 0.0), shown(plain, 1.0));
    assert!((raw - adapted).abs() < 1.0e-3, "un fond uni ne s'adapte pas : {raw} et {adapted}");
}
