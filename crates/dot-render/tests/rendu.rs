#![allow(clippy::unwrap_used)]

mod commun;

use dot_core::voxel::voxel_model;
use dot_core::{Primitive, Transform};
use dot_format::{CustomShape, Dot, FIRST_CUSTOM_SHAPE, Material, Shape};
use dot_render::{Camera, Canvas, Environment, FreeDot, Grade, Instance, Mark, Scene, Smoothing};
use glam::{DVec3, IVec3, Vec2, Vec3};

use commun::{GREEN, HEIGHT, WIDTH, is_green, open, renderer, share, shoot, unlit};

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

#[test]
fn la_transparence_converge_vers_le_melange_attendu() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    renderer.settings.smoothing = Smoothing::Still;
    let square = |z, color, size| {
        let mut model = unlit(vec![Dot::new([0.0, 0.0, z], size, color).with_shape(Shape::Square)]);
        model.materials[0].solid = false;
        model
    };
    let back = renderer.add_model(&square(-1.0, [255, 0, 0, 255], 30.0)).unwrap();
    let front = renderer.add_model(&square(1.0, [0, 0, 255, 102], 30.0)).unwrap();
    let scene = Scene {
        camera: Camera::flat(Vec2::ZERO, 10.0),
        instances: [back, front].map(|m| Instance::new(m, Transform::IDENTITY)).to_vec(),
        grade: Grade { tone: false, ..Default::default() },
        ..Default::default()
    };
    let image = shoot(&mut renderer, &scene, 128);
    let mean = |channel: usize| {
        let sum: f32 =
            image.pixels.as_chunks::<4>().0.iter().map(|p| f32::from(p[channel]) / 255.0).sum();
        (sum / (WIDTH * HEIGHT) as f32).powf(2.2)
    };
    let (red, blue) = (mean(0), mean(2));
    assert!((red - 0.6).abs() < 0.12 && (blue - 0.4).abs() < 0.12, "rouge {red}, bleu {blue}");
    let first = image.pixel(10, 10);
    let spread = share(&image, |p| p[0].abs_diff(first[0]) < 24 && p[2].abs_diff(first[2]) < 24);
    assert!(spread > 0.98, "{spread}");
}

#[test]
fn un_objet_deplace_ne_laisse_pas_de_trainee() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    renderer.settings.smoothing = Smoothing::Temporal;
    let ball = unlit(Primitive::Sphere { radius: 0.6 }.sample(0.02, GREEN, 1));
    let model = renderer.add_model(&ball).unwrap();
    let canvas = Canvas::new(&gpu, WIDTH, HEIGHT);
    let mut scene = Scene {
        camera: Camera::looking_at(DVec3::Z * 6.0, DVec3::ZERO),
        instances: vec![Instance::new(model, Transform::at(DVec3::X * -2.0))],
        ..Default::default()
    };
    for step in 0..24 {
        let ball = &mut scene.instances[0];
        ball.past = ball.transform;
        ball.transform = Transform::at(DVec3::X * (-2.0 + f64::from(step) * 0.15));
        renderer.render(&scene, &canvas.view, canvas.size());
    }
    let image = canvas.read(&gpu).unwrap();
    let still = shoot(&mut renderer, &scene, 1);
    let (moving, expected) = (share(&image, is_green), share(&still, is_green));
    assert!((moving / expected - 1.0).abs() < 0.06, "{moving} au lieu de {expected}");
}

#[test]
fn les_petits_trous_d_une_surface_fermee_sont_combles() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    // Une grille régulière dont un point sur neuf manque.
    let spacing = 0.05f32;
    let wall = |solid| {
        let dots = (0..160 * 160)
            .filter(|index| index % 3 != 1 || index / 160 % 3 != 1)
            .map(|index| {
                let at = |i: i32| (i as f32 - 80.0) * spacing;
                Dot::new([at(index % 160), at(index / 160), 0.0], spacing * 1.42, GREEN)
                    .with_normal([0.0, 0.0, 1.0])
            })
            .collect();
        let mut model = unlit(dots);
        model.materials[0].solid = solid;
        model
    };
    let camera = Camera::looking_at(DVec3::Z * 3.6, DVec3::ZERO);
    let mut holes = |solid| {
        let model = renderer.add_model(&wall(solid)).unwrap();
        let instances = vec![Instance::new(model, Transform::IDENTITY)];
        let scene = Scene { camera, instances, ..Default::default() };
        renderer.cut();
        1.0 - share(&shoot(&mut renderer, &scene, 2), is_green)
    };
    let (open, closed) = (holes(false), holes(true));
    assert!(open > 0.02, "la surface ouverte garde ses trous : {open}");
    assert!(closed < 0.001, "la surface fermée est pleine : {closed}");
}

#[test]
fn les_couleurs_non_eclairees_restent_exactes() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    for color in [[255, 0, 0], [12, 200, 90], [128, 128, 128], [255, 255, 255], [3, 7, 40]] {
        let [r, g, b] = color;
        let square = Dot::new([0.0; 3], 30.0, [r, g, b, 255]).with_shape(Shape::Square);
        let model = renderer.add_model(&unlit(vec![square])).unwrap();
        let scene = Scene {
            camera: Camera::flat(Vec2::ZERO, 10.0),
            instances: vec![Instance::new(model, Transform::IDENTITY)],
            ..Default::default()
        };
        let shown = shoot(&mut renderer, &scene, 2).pixel(150, 90);
        let gap = (0..3).map(|i| shown[i].abs_diff(color[i])).max().unwrap();
        assert!(gap <= 7, "{color:?} devient {shown:?}");
    }
}

#[test]
fn l_interface_recouvre_l_image_a_ses_pixels_exacts() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let mark = |x: f32, y: f32, size: Vec2, color, shape| Mark {
        position: Vec2::new(x, y),
        size,
        color,
        shape,
    };
    let scene = Scene {
        environment: dot_render::Environment::plain(Vec3::ZERO),
        marks: vec![
            mark(50.0, 40.0, Vec2::new(40.0, 20.0), [255, 0, 0, 255], Shape::Square),
            mark(60.0, 40.0, Vec2::splat(10.0), [0, 0, 255, 255], Shape::Square),
            mark(150.0, 40.0, Vec2::splat(30.0), GREEN, Shape::Ring),
            mark(250.0, 60.0, Vec2::splat(41.0), GREEN, Shape::Triangle),
        ],
        ..Default::default()
    };
    let image = shoot(&mut renderer, &scene, 1);
    let red = share(&image, |pixel| pixel[0] == 255 && pixel[2] == 0);
    assert_eq!((red * (WIDTH * HEIGHT) as f32).round(), 40.0 * 20.0 - 10.0 * 10.0);
    assert_eq!(image.pixel(30, 30), [255, 0, 0, 255]);
    assert_eq!(image.pixel(69, 49), [255, 0, 0, 255]);
    assert!(image.pixel(29, 40)[0] < 5 && image.pixel(70, 40)[0] < 5);
    assert_eq!(image.pixel(60, 40), [0, 0, 255, 255]);
    assert!(is_green(image.pixel(138, 40)) && image.pixel(150, 40)[1] < 5);
    assert!(is_green(image.pixel(250, 45)) && is_green(image.pixel(236, 72)));
    assert!(image.pixel(236, 45)[1] < 5);
}

#[test]
fn une_police_commune_a_des_centaines_de_modeles_ne_manque_a_aucun() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let half = (0..64 * 64).map(|index| if index % 64 < 32 { 255 } else { 0 }).collect();
    let mut model =
        unlit(vec![Dot { shape: FIRST_CUSTOM_SHAPE, ..Dot::new([0.0; 3], 2.0, GREEN) }]);
    model.shapes.push(CustomShape { name: "moitié".into(), field: half });
    let ids: Vec<_> = (0..300).map(|_| renderer.add_model(&model).unwrap()).collect();
    ids[..299].iter().for_each(|id| renderer.remove_model(*id));

    let scene = Scene {
        camera: Camera::flat(Vec2::ZERO, 3.0),
        instances: vec![Instance::new(ids[299], Transform::IDENTITY)],
        environment: Environment::plain(Vec3::ZERO),
        ..Scene::default()
    };
    let image = shoot(&mut renderer, &scene, 2);
    let (left, right) =
        (image.pixel(WIDTH / 2 - 40, HEIGHT / 2), image.pixel(WIDTH / 2 + 40, HEIGHT / 2));
    assert!(is_green(left) && !is_green(right), "{left:?} à gauche, {right:?} à droite");
}
