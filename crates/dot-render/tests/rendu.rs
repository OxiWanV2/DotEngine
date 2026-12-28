#![allow(clippy::unwrap_used)]

use dot_core::voxel::voxel_model;
use dot_core::{Primitive, Transform};
use dot_format::{Dot, Material, Model, Shape};
use dot_render::{Camera, Canvas, FreeDot, Gpu, Image, Instance, Renderer, Scene, Settings};
use glam::{DVec3, IVec3, Vec2, Vec3};

const WIDTH: u32 = 320;
const HEIGHT: u32 = 240;

/// Les tests d'image sont ignorés sur une machine sans aucun pilote graphique.
fn open() -> Option<Gpu> {
    Gpu::headless().inspect_err(|error| eprintln!("test ignoré : {error}")).ok()
}

fn renderer(gpu: &Gpu) -> Renderer {
    let settings = Settings { max_visible: 1 << 20, ..Settings::default() };
    Renderer::new(gpu, Canvas::FORMAT, settings)
}

fn shoot(renderer: &mut Renderer, scene: &Scene, frames: u32) -> Image {
    let gpu = renderer.gpu().clone();
    let canvas = Canvas::new(&gpu, WIDTH, HEIGHT);
    for _ in 0..frames {
        renderer.render(scene, &canvas.view, canvas.size());
    }
    canvas.read(&gpu).unwrap()
}

/// Un modèle sans éclairage : la couleur affichée est exactement celle des points.
fn unlit(dots: Vec<Dot>) -> Model {
    let mut model = Model::from_dots(dots);
    model.materials[0].lit = false;
    model
}

fn share(image: &Image, mut test: impl FnMut([u8; 4]) -> bool) -> f32 {
    let count = image.pixels.as_chunks::<4>().0.iter().filter(|pixel| test(**pixel)).count();
    count as f32 / (image.width * image.height) as f32
}

const GREEN: [u8; 4] = [40, 200, 60, 255];

fn is_green(pixel: [u8; 4]) -> bool {
    pixel[1] > 150 && pixel[0] < 90
}

#[test]
fn une_surface_reste_pleine_a_toutes_les_distances() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let sphere = unlit(Primitive::Sphere { radius: 1.0 }.sample(0.012, GREEN, 4));
    let model = renderer.add_model(&sphere).unwrap();
    for distance in [1.6, 2.0, 3.0, 5.0, 8.0, 14.0, 25.0] {
        let scene = Scene {
            camera: Camera::looking_at(DVec3::Z * distance, DVec3::ZERO).with_fov(60.0),
            instances: vec![Instance::new(model, Transform::IDENTITY)],
            ..Default::default()
        };
        renderer.cut();
        let image = shoot(&mut renderer, &scene, 2);
        // Demi-angle apparent de la sphère, réduit d'un pixel et demi pour éviter le contour.
        let focal = f64::from(HEIGHT) * 0.5 / 30f64.to_radians().tan();
        let radius = focal / (distance * distance - 1.0).sqrt() - 1.5;
        let (mut inside, mut holes) = (0, 0);
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let dx = f64::from(x) + 0.5 - f64::from(WIDTH) * 0.5;
                let dy = f64::from(y) + 0.5 - f64::from(HEIGHT) * 0.5;
                if dx.hypot(dy) < radius {
                    inside += 1;
                    holes += i32::from(!is_green(image.pixel(x, y)));
                }
            }
        }
        assert!(inside > 100);
        assert!(holes * 500 <= inside, "à {distance} : {holes} trous sur {inside}");
    }
}

#[test]
fn le_plus_proche_masque_le_plus_lointain() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let wall = |color| {
        let dots = Primitive::Cuboid { size: Vec3::new(6.0, 6.0, 0.1) }.sample(0.05, color, 1);
        unlit(dots)
    };
    let near = renderer.add_model(&wall(GREEN)).unwrap();
    let far = renderer.add_model(&wall([220, 30, 30, 255])).unwrap();
    let scene = Scene {
        camera: Camera::looking_at(DVec3::Z * 4.0, DVec3::ZERO),
        instances: vec![
            Instance::new(far, Transform::at(DVec3::Z * -3.0)),
            Instance::new(near, Transform::IDENTITY),
        ],
        ..Default::default()
    };
    for frames in [1, 3] {
        renderer.cut();
        let image = shoot(&mut renderer, &scene, frames);
        assert!(share(&image, is_green) > 0.995, "après {frames} images");
    }
}

#[test]
fn les_voxels_se_touchent_sans_jour() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let cells = (0..16).flat_map(|x| (0..16).map(move |y| (IVec3::new(x, y, 0), GREEN, 0)));
    let mut wall = voxel_model(0.25, cells);
    wall.materials[0].lit = false;
    let model = renderer.add_model(&wall).unwrap();
    let scene = Scene {
        camera: Camera::looking_at(DVec3::new(2.0, 2.0, 2.0), DVec3::new(2.0, 2.0, 0.0)),
        instances: vec![Instance::new(model, Transform::IDENTITY)],
        ..Default::default()
    };
    assert_eq!(share(&shoot(&mut renderer, &scene, 1), is_green), 1.0);
}

#[test]
fn une_vue_a_plat_respecte_les_dimensions() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let square = Dot::new([1.0, 0.5, 0.0], 2.0, GREEN).with_shape(Shape::Square);
    let model = renderer.add_model(&unlit(vec![square])).unwrap();
    let scene = Scene {
        camera: Camera::flat(Vec2::ZERO, 12.0),
        instances: vec![Instance::new(model, Transform::IDENTITY)],
        ..Default::default()
    };
    // Vingt pixels par unité : un carré de 40 pixels de côté, à droite et au-dessus du centre.
    let image = shoot(&mut renderer, &scene, 1);
    let area = share(&image, is_green) * (WIDTH * HEIGHT) as f32;
    assert!((area - 1600.0).abs() <= 42.0, "{area} pixels");
    assert!(is_green(image.pixel(WIDTH / 2 + 2, HEIGHT / 2)));
    assert!(is_green(image.pixel(WIDTH / 2 + 38, HEIGHT / 2 - 28)));
    assert!(!is_green(image.pixel(WIDTH / 2 - 2, HEIGHT / 2)));
}

#[test]
fn les_points_libres_et_les_modeles_retires_se_comportent_bien() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let mut glow = Material::new("lueur");
    glow.lit = false;
    let look = renderer.add_look(&glow, Shape::Round, 1.0).unwrap();
    let model = renderer.add_model(&unlit(vec![Dot::new([0.0; 3], 1.0, GREEN)])).unwrap();
    let mut scene = Scene {
        camera: Camera::looking_at(DVec3::Z * 5.0, DVec3::ZERO),
        instances: vec![Instance::new(model, Transform::IDENTITY)],
        dots: vec![FreeDot {
            position: DVec3::new(1.5, 0.0, 0.0),
            velocity: Vec3::ZERO,
            size: 1.0,
            color: [230, 40, 40],
            normal: None,
            look,
        }],
        ..Default::default()
    };
    let is_red = |pixel: [u8; 4]| pixel[0] > 150 && pixel[1] < 90;
    let image = shoot(&mut renderer, &scene, 2);
    assert!(share(&image, is_green) > 0.01 && share(&image, is_red) > 0.01);

    renderer.remove_model(model);
    let image = shoot(&mut renderer, &scene, 2);
    assert_eq!(share(&image, is_green), 0.0, "un modèle retiré ne s'affiche plus");
    let reused = renderer.add_model(&unlit(vec![Dot::new([0.0; 3], 1.0, GREEN)])).unwrap();
    assert_eq!(share(&shoot(&mut renderer, &scene, 2), is_green), 0.0, "identifiant périmé");
    scene.instances[0].model = reused;
    assert!(share(&shoot(&mut renderer, &scene, 2), is_green) > 0.01);
}
