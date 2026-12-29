//! Faces de cubes découpées en carrés, vues de près.
#![allow(clippy::unwrap_used)]

mod commun;

use commun::*;
use dot_core::Transform;
use dot_core::voxel::voxel_model;
use dot_format::{Material, Model};
use dot_render::{
    Camera, Canvas, Environment, Image, Instance, Prepared, Renderer, Scene, Settings,
};
use glam::{DVec3, IVec3, Quat, Vec3, dvec3};

const BACKGROUND: Vec3 = Vec3::new(1.0, 0.0, 1.0);

fn block(size: IVec3, rule: &str) -> Model {
    let cells = (0..size.x).flat_map(move |x| {
        (0..size.y).flat_map(move |y| (0..size.z).map(move |z| IVec3::new(x, y, z)))
    });
    let mut model = voxel_model(1.0, cells.map(|cell| (cell, [128, 128, 128, 255], 0)));
    model.materials =
        vec![Material { rule: Some(rule.into()), lit: false, ..Material::new("essai") }];
    model
}

fn show(renderer: &mut Renderer, prepared: &Prepared, camera: Camera, pose: Transform) -> Image {
    let id = renderer.add_prepared(prepared).unwrap();
    let scene = Scene {
        camera,
        instances: vec![Instance::new(id, pose)],
        environment: Environment::plain(BACKGROUND),
        ..Default::default()
    };
    let canvas = Canvas::new(&renderer.gpu().clone(), WIDTH, HEIGHT);
    let is_ready = renderer.prepare(&scene, &canvas.view, canvas.size(), 100);
    assert!(is_ready, "il manque encore {} détails", renderer.stats().missing);
    let image = shoot(renderer, &scene, 3);
    renderer.measure();
    renderer.remove_model(id);
    image
}

fn is_background([red, green, blue, _]: [u8; 4]) -> bool {
    red > 240 && green < 10 && blue > 240
}

fn is_red([red, green, blue, _]: [u8; 4]) -> bool {
    red > 200 && green < 60 && blue < 60
}

fn is_blue([red, green, blue, _]: [u8; 4]) -> bool {
    blue > 200 && green < 60 && red < 60
}

#[test]
fn les_faces_montrent_le_dessin_de_leur_regle() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let rule = "color = mix(#ff0000, #0000ff, step(0.5, fract(p.x * 4)))";
    let model = Prepared::new(&block(IVec3::ONE, rule)).unwrap();
    let camera = Camera::looking_at(dvec3(0.5, 0.5, 2.1), dvec3(0.5, 0.5, 0.0)).with_fov(50.0);
    let image = show(&mut renderer, &model, camera, Transform::default());
    assert_eq!(renderer.stats().detail, 256, "une seule face visible, en 16 sur 16");
    let (red, blue) = (share(&image, is_red), share(&image, is_blue));
    assert!((red / blue - 1.0).abs() < 0.03, "{red} rouge, {blue} bleu");
    let other = share(&image, |pixel| !(is_red(pixel) || is_blue(pixel) || is_background(pixel)));
    assert!(other < 1.0e-3, "{other} d'une autre teinte");
}

#[test]
fn seules_les_faces_degagees_sont_decoupees() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let model = block(IVec3::splat(3), "color = mix(#203040, #90a0b0, noise(p * 8, 3))");
    let camera = Camera::looking_at(dvec3(6.0, 6.0, 6.0), DVec3::splat(1.5)).with_fov(50.0);
    let details = |renderer: &mut Renderer, model: &Prepared| {
        show(renderer, model, camera, Transform::default());
        renderer.stats().detail
    };
    let alone = details(&mut renderer, &Prepared::new(&model).unwrap());
    assert!(alone > 0 && alone % 27 == 0, "trois côtés de neuf faces : {alone}");

    let buried = Prepared::among(&model, &|_, next| next.y < 3).unwrap();
    let topped = details(&mut renderer, &buried);
    assert_eq!(topped * 3, alone, "seul le dessus est dégagé");
}

#[test]
fn des_cubes_voisins_se_touchent_sans_fente() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let rule = "color = mix(#208030, #30a040, patches(p * 16))\nheight = 0.03 * noise(p * 5)";
    let floor = Prepared::new(&block(IVec3::new(24, 1, 24), rule)).unwrap();
    let camera = Camera::looking_at(dvec3(10.3, 2.7, 9.1), dvec3(11.5, 1.0, 11.4)).with_fov(40.0);
    let turned = Transform::at(dvec3(0.137, 0.0, 0.211)).rotated(Quat::from_rotation_y(0.4));
    for pose in [Transform::default(), turned] {
        let camera = Camera {
            position: pose.apply(camera.position),
            rotation: pose.rotation * camera.rotation,
            ..camera
        };
        let image = show(&mut renderer, &floor, camera, pose);
        assert!(renderer.stats().detail > 5_000, "{:?}", renderer.stats());
        let odd = share(&image, |[red, green, blue, _]| red > 70 || green < 100 || blue > 100);
        assert_eq!(odd, 0.0, "on voit autre chose que le dessus des cubes");
    }
}

#[test]
fn les_vides_d_une_regle_laissent_voir_derriere() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let rule = "color = #ff0000\ndensity = step(0.5, fract(p.x * 4))";
    let model = Prepared::new(&block(IVec3::ONE, rule)).unwrap();
    let camera = Camera::looking_at(dvec3(0.5, 0.5, 1.9), dvec3(0.5, 0.5, 0.0)).with_fov(40.0);
    let whole = Prepared::new(&block(IVec3::ONE, "color = #ff0000")).unwrap();
    let full = share(&show(&mut renderer, &whole, camera, Transform::default()), is_red);
    let half = share(&show(&mut renderer, &model, camera, Transform::default()), is_red);
    assert!((half / full - 0.5).abs() < 0.02, "{half} pour {full}");
}

/// De loin comme vus du soleil, les cubes sont simplifiés : ils ne doivent pas pour autant ombrer le
/// sol dont ils font partie.
#[test]
fn un_sol_plat_ne_se_fait_pas_d_ombre() {
    let Some(gpu) = open() else { return };
    let mut floor = block(IVec3::new(96, 1, 96), "color = #b0b0b0");
    floor.materials[0].lit = true;
    let floor = Prepared::new(&floor).unwrap();
    let camera = Camera::looking_at(dvec3(48.0, 60.0, 50.0), dvec3(48.0, 0.0, 48.0)).with_fov(50.0);
    let suns = [Vec3::new(0.5, 0.62, 0.31), Vec3::new(0.2, 1.0, -0.1), Vec3::new(-0.6, 0.3, 0.5)];
    let sides = [2048, 512, 256, 128, 64];
    for (shadow_size, direction) in sides.into_iter().flat_map(|side| suns.map(|sun| (side, sun))) {
        let settings = Settings { shadow_distance: 90.0, shadow_size, ..settings() };
        let mut renderer = Renderer::new(&gpu, Canvas::FORMAT, settings);
        let id = renderer.add_prepared(&floor).unwrap();
        let mut scene = Scene {
            camera,
            instances: vec![Instance::new(id, Transform::default())],
            ..Default::default()
        };
        scene.environment.occlusion = 0.0;
        scene.environment.sun.direction = direction;
        let mut lights = |shadows: bool| -> Vec<f32> {
            scene.environment.sun.shadows = shadows;
            let image = shoot(&mut renderer, &scene, 6);
            image.pixels.as_chunks::<4>().0.iter().map(|pixel| luminance(*pixel)).collect()
        };
        let (shaded, open) = (lights(true), lights(false));
        let is_darker = |(shaded, open): &(&f32, &f32)| **shaded < **open * 0.9;
        let part = shaded.iter().zip(&open).filter(is_darker).count() as f32 / open.len() as f32;
        assert!(part < 1.0e-3, "sur {shadow_size} texels, {part} du sol dans l'ombre");
    }
}

#[test]
fn le_sol_va_jusqu_aux_bords_de_l_image() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let prepared = Prepared::new(&block(IVec3::new(40, 1, 40), "color = #00ff00")).unwrap();
    let id = renderer.add_prepared(&prepared).unwrap();
    let canvas = Canvas::new(&gpu, 320, 180);
    for turn in 0..48 {
        let angle = f64::from(turn) * 0.377;
        let height = 1.4 + (angle * 7.0).sin().abs() * 1.5;
        let eye = dvec3(20.0 + angle.sin(), height, 20.0 + (angle * 3.0).cos());
        let toward = dvec3(angle.cos(), -0.1 - (angle * 5.0).cos().abs(), angle.sin());
        let scene = Scene {
            camera: Camera::looking_at(eye, eye + toward).with_fov(70.0),
            instances: vec![Instance::new(id, Transform::IDENTITY)],
            environment: Environment::plain(BACKGROUND),
            ..Default::default()
        };
        renderer.prepare(&scene, &canvas.view, canvas.size(), 100);
        let image = canvas.read(&gpu).unwrap();
        let ground = (108..180).flat_map(|y| (0..320).map(move |x| (x, y)));
        let gaps = ground.filter(|(x, y)| image.pixel(*x, *y)[0] > 60).count();
        assert_eq!(gaps, 0, "trous au bord de la vue {turn}");
    }
}
