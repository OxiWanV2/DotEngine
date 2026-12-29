#![allow(clippy::unwrap_used)]

mod commun;

use dot_core::voxel::voxel_model;
use dot_core::{Primitive, Transform};
use dot_format::{Dot, Facing, Material, Model, Motion, Shape};
use dot_render::{Camera, Canvas, Image, Instance, Renderer, Scene, Settings, Wind};
use glam::{DVec3, IVec3, Vec2};

use commun::{GREEN, is_green, open, renderer, settings, share, shoot, unlit};

fn ball(material: Material, shape: Shape, alpha: u8) -> Model {
    let [r, g, b, _] = GREEN;
    let ball = Primitive::Sphere { radius: 1.0 }.sample(0.02, [r, g, b, alpha], 1);
    let dots = ball.into_iter().map(|dot| dot.with_shape(shape)).collect();
    Model { materials: vec![material], ..Model::from_dots(dots) }
}

fn field(material: Material, spacing: f32, size: f32) -> Model {
    let mut dots =
        Primitive::Plane { size: Vec2::splat(30.0) }.sample(spacing, [90, 130, 200, 170], 1);
    dots.iter_mut().for_each(|dot| dot.size = size);
    Model { materials: vec![material], ..Model::from_dots(dots) }
}

/// Toutes les sortes de points, assez loin pour n'occuper que quelques pixels.
fn models() -> Vec<(&'static str, Model, f64)> {
    let named = Material::new;
    let grass = Material {
        facing: Facing::Upright,
        motion: Motion::Sway,
        motion_strength: 0.3,
        ..named("herbe")
    };
    let cells = (0..4096).map(|n| (IVec3::new(n % 16, n / 256, n / 16 % 16), GREEN, 0));
    let mut plain = ball(named("sans normale"), Shape::Round, 255);
    plain.dots.iter_mut().for_each(|dot| *dot = Dot::new(dot.position, dot.size, dot.color));
    vec![
        ("posés", ball(named("mat"), Shape::Round, 255), 9.0),
        ("carrés", ball(named("mat"), Shape::Square, 255), 6.0),
        ("sans normale", plain, 9.0),
        ("transparents", ball(named("mat"), Shape::Round, 110), 9.0),
        ("doux", ball(named("mat"), Shape::Soft, 200), 9.0),
        (
            "face caméra",
            ball(Material { facing: Facing::Camera, ..named("mat") }, Shape::Star, 255),
            6.0,
        ),
        ("non éclairés", ball(Material { lit: false, ..named("mat") }, Shape::Round, 255), 9.0),
        ("herbe", field(grass, 0.1, 0.25), 24.0),
        (
            "eau",
            field(
                Material { motion: Motion::Wave, motion_strength: 0.3, ..named("eau") },
                0.05,
                0.06,
            ),
            24.0,
        ),
        ("cubes", voxel_model(0.03, cells), 14.0),
    ]
}

/// Part des pixels nettement différents, et écart moyen de tous.
fn difference(one: &Image, other: &Image) -> (f32, f32) {
    let pairs = one.pixels.as_chunks::<4>().0.iter().zip(other.pixels.as_chunks::<4>().0);
    let gaps: Vec<u8> =
        pairs.map(|(a, b)| (0..3).map(|i| a[i].abs_diff(b[i])).max().unwrap_or(0)).collect();
    let far = gaps.iter().filter(|gap| **gap > 16).count();
    let count = gaps.len() as f32;
    (far as f32 / count, gaps.iter().map(|gap| f32::from(*gap)).sum::<f32>() / count)
}

#[test]
fn les_petits_points_traces_par_calcul_donnent_la_meme_image() {
    let Some(gpu) = open() else { return };
    let mut renderers = [true, false].map(|compute_raster| {
        Renderer::new(&gpu, Canvas::FORMAT, Settings { compute_raster, ..settings() })
    });
    let mut most = 0.0f32;
    for (name, model, distance) in models() {
        for flat in [false, true] {
            let eye = DVec3::new(0.3, 0.35, 1.0).normalize() * distance;
            let mut scene = Scene { time: 3.7, ..Scene::default() };
            scene.environment.wind = Wind { force: 0.8, ..scene.environment.wind };
            scene.camera = match flat {
                false => Camera::looking_at(eye, DVec3::ZERO),
                true => Camera::flat(Vec2::ZERO, distance as f32 * 0.5),
            };
            let [(fast, computed), (plain, other)] = renderers.each_mut().map(|renderer| {
                let model = renderer.add_model(&model).unwrap();
                scene.instances = vec![Instance::new(model, Transform::IDENTITY)];
                renderer.cut();
                let image = shoot(renderer, &scene, 2);
                renderer.remove_model(model);
                let stats = renderer.measure();
                (image, stats.computed as f32 / stats.drawn as f32)
            });
            let (far, gap) = difference(&fast, &plain);
            assert_eq!(other, 0.0, "{name}, à plat {flat} : le circuit du GPU devait tout tracer");
            assert!(far < 0.005 && gap < 0.4, "{name}, à plat {flat} : {far} et {gap}");
            most = most.max(computed);
        }
    }
    let is_able = gpu.device.features().contains(wgpu::Features::SHADER_INT64_ATOMIC_MIN_MAX);
    assert_eq!(most > 0.99, is_able, "part tracée par calcul : {most}");
}

#[test]
fn les_points_s_ecartent_pour_tenir_le_budget() {
    let Some(gpu) = open() else { return };
    if !gpu.device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
        return;
    }
    let mut renderer = renderer(&gpu);
    let ball = unlit(ball(Material::new("mat"), Shape::Round, 255).dots);
    let model = renderer.add_model(&ball).unwrap();
    let scene = Scene {
        camera: Camera::looking_at(DVec3::Z * 3.0, DVec3::ZERO),
        instances: vec![Instance::new(model, Transform::IDENTITY)],
        ..Scene::default()
    };
    // Chaque image est attendue : sur une carte occupée, les mesures se feraient trop rares.
    let mut state = |budget: f32| {
        renderer.settings.gpu_budget = budget;
        let mut image = shoot(&mut renderer, &scene, 1);
        for _ in 0..200 {
            renderer.measure();
            image = shoot(&mut renderer, &scene, 1);
        }
        let stats = renderer.measure();
        (stats.ease, stats.drawn, share(&image, is_green))
    };
    let (ease, dots, area) = state(0.0);
    assert_eq!(ease, 1.0);
    let (tight, fewer, same) = state(0.001);
    assert!(tight >= 3.0 && fewer * 3 < dots, "écart {tight}, {fewer} points au lieu de {dots}");
    assert!((same / area - 1.0).abs() < 0.12, "la boule couvre {same} au lieu de {area}");
    let (loose, back, _) = state(1.0e6);
    assert_eq!((loose, back), (1.0, dots));
}
