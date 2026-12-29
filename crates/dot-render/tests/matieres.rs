//! Détails tirés des règles de matière, vus de près.
#![allow(clippy::unwrap_used)]

mod commun;

use commun::*;
use dot_core::{Primitive, Transform};
use dot_format::Model;
use dot_material::library;
use dot_render::{Camera, Canvas, Environment, Image, Instance, Renderer, Scene, Settings};
use glam::{DVec3, Vec2, Vec3, dvec3};

const BACKGROUND: Vec3 = Vec3::new(1.0, 0.0, 1.0);

/// Mur de points espacés d'un dixième de mètre.
fn wall(rule: &str, lit: bool) -> Model {
    let dots = Primitive::Plane { size: Vec2::splat(4.0) }.sample(0.1, [150, 150, 150, 255], 1);
    let mut model = Model::from_dots(dots);
    model.materials[0].rule = Some(rule.into());
    model.materials[0].lit = lit;
    model
}

/// Vue de près, un peu de biais, d'un modèle posé à plat.
fn close_up(renderer: &mut Renderer, model: &Model) -> (Scene, Image) {
    let id = renderer.add_model(model).unwrap();
    let scene = Scene {
        camera: Camera::looking_at(dvec3(0.1, 0.7, 0.5), DVec3::ZERO).with_fov(50.0),
        instances: vec![Instance::new(id, Transform::default())],
        environment: Environment::plain(BACKGROUND),
        ..Default::default()
    };
    let image = settle(renderer, &scene);
    (scene, image)
}

/// Image dont tous les détails sont calculés.
fn settle(renderer: &mut Renderer, scene: &Scene) -> Image {
    let canvas = Canvas::new(&renderer.gpu().clone(), WIDTH, HEIGHT);
    let is_ready = renderer.prepare(scene, &canvas.view, canvas.size(), 100);
    assert!(is_ready, "il manque encore {} détails", renderer.stats().missing);
    let image = shoot(renderer, scene, 3);
    renderer.measure();
    image
}

/// Une matière polie peut refléter le fond, mais jamais à l'identique.
fn is_background(pixel: [u8; 4]) -> bool {
    pixel == [255, 0, 255, 255]
}

#[test]
fn aucune_matiere_ne_laisse_de_trou_de_pres() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    for name in library::names() {
        let (scene, image) = close_up(&mut renderer, &wall(library::source(name).unwrap(), true));
        assert!(renderer.stats().detail > 1_000, "{name} : {:?}", renderer.stats());
        let holes = share(&image, is_background);
        assert!(holes < 2.0e-4, "{name} laisse voir le fond sur {:.3} %", holes * 100.0);
        renderer.remove_model(scene.instances[0].model);
    }
}

#[test]
fn un_motif_devient_net_de_pres() {
    let Some(gpu) = open() else { return };
    let rule = "color = mix(#ff0000, #0000ff, step(0, p.x))";
    let muddled = |settings: Settings| {
        let mut renderer = Renderer::new(&gpu, Canvas::FORMAT, settings);
        let (_, image) = close_up(&mut renderer, &wall(rule, false));
        // La limite traverse l'écran : à gauche tout doit être rouge, à droite tout bleu.
        let middle = Vec2::new(WIDTH as f32, HEIGHT as f32) * 0.5;
        let camera = Camera::looking_at(dvec3(0.1, 0.7, 0.5), DVec3::ZERO).with_fov(50.0);
        let ray = |x: u32, y: u32| {
            let focal = camera.focal(middle * 2.0);
            let spot = (Vec2::new(x as f32, y as f32) + 0.5 - middle) / focal;
            let direction = camera.forward() + camera.right() * spot.x - camera.up() * spot.y;
            let place = camera.position.as_vec3();
            place + direction * (-place.y / direction.y)
        };
        let mut wrong = 0;
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let [r, _, b, _] = image.pixel(x, y);
                let place: Vec3 = ray(x, y);
                wrong += u32::from(place.x.abs() > 0.01 && (place.x < 0.0) != (r > b));
            }
        }
        wrong as f32 / (WIDTH * HEIGHT) as f32
    };
    let base = settings();
    let coarse = muddled(Settings { detail: 0.0, ..base });
    let fine = muddled(base);
    assert!(coarse > 0.004, "les points seuls sont grossiers : {coarse}");
    assert!(fine < 0.0005, "les détails sont exacts : {fine}");
}

#[test]
fn les_details_gardent_l_aspect_moyen() {
    let Some(gpu) = open() else { return };
    let base = settings();
    let mean = |image: &Image| {
        let pixels = image.pixels.as_chunks::<4>().0;
        pixels.iter().map(|pixel| luminance(*pixel)).sum::<f32>() / pixels.len() as f32
    };
    for name in ["roche", "mousse", "neige", "sable", "paves"] {
        let [coarse, fine] = [0.0, 2.5].map(|detail| {
            let settings = Settings { detail, ..base };
            let mut renderer = Renderer::new(&gpu, Canvas::FORMAT, settings);
            let (_, image) = close_up(&mut renderer, &wall(library::source(name).unwrap(), true));
            mean(&image)
        });
        assert!((fine / coarse - 1.0).abs() < 0.12, "{name} : {coarse} puis {fine}");
    }
}

#[test]
fn les_details_sont_gardes_d_une_image_a_l_autre() {
    let Some(gpu) = open() else { return };
    let mut renderer = renderer(&gpu);
    let (mut scene, before) =
        close_up(&mut renderer, &wall("height = 0.05 * noise(p * 6, 3)", true));
    let elsewhere = Camera::looking_at(dvec3(1.2, 0.7, -0.9), dvec3(0.9, 0.0, -1.2));
    let home = std::mem::replace(&mut scene.camera, elsewhere.with_fov(50.0));
    settle(&mut renderer, &scene);
    scene.camera = home;
    renderer.cut();
    let after = shoot(&mut renderer, &scene, 1);
    assert_eq!(renderer.measure().missing, 0, "de retour au départ, tout est encore là");
    let same = before.pixels.iter().zip(&after.pixels).filter(|(a, b)| a.abs_diff(**b) < 8).count();
    let same = same as f32 / before.pixels.len() as f32;
    assert!(same > 0.99, "{same}");
}

#[test]
fn une_place_limitee_grossit_les_details_sans_trouer() {
    let Some(gpu) = open() else { return };
    let settings = Settings { max_detail: 4096, detail_budget: 2048, ..settings() };
    let mut renderer = Renderer::new(&gpu, Canvas::FORMAT, settings);
    let (_, image) = close_up(&mut renderer, &wall(library::source("roche").unwrap(), true));
    let detail = renderer.stats().detail;
    assert!((500..=4096).contains(&detail), "{detail}");
    assert!(share(&image, is_background) < 2.0e-4);
}

#[test]
fn une_vue_trop_chargee_finit_par_se_stabiliser() {
    let Some(gpu) = open() else { return };
    let settings = Settings { max_detail: 1 << 14, detail_budget: 4096, ..settings() };
    let mut renderer = Renderer::new(&gpu, Canvas::FORMAT, settings);
    // Assez serré pour que chaque point visible ne puisse pas garder un paquet de détails.
    let dots = Primitive::Plane { size: Vec2::splat(4.0) }.sample(0.02, [150, 150, 150, 255], 1);
    let mut model = wall(library::source("roche").unwrap(), true);
    model.dots = dots;
    let (_, image) = close_up(&mut renderer, &model);
    assert!(share(&image, is_background) < 2.0e-4);
}

#[test]
fn une_surface_cachee_ne_prend_pas_la_place_des_details() {
    let Some(gpu) = open() else { return };
    let mut model = wall("height = 0.01 * noise(p * 6, 3)", true);
    model.dots = Primitive::Plane { size: Vec2::splat(4.0) }.sample(0.05, [150, 150, 150, 255], 1);
    let mut renderer = renderer(&gpu);
    let (mut scene, _) = close_up(&mut renderer, &model);
    let alone = renderer.stats().detail;
    let below = Transform::at(dvec3(0.0, -0.2, 0.0));
    scene.instances.push(Instance::new(scene.instances[0].model, below));
    let [seen, masked] = [false, true].map(|occlusion| {
        renderer.settings.occlusion = occlusion;
        settle(&mut renderer, &scene);
        renderer.stats().detail - alone
    });
    assert!(masked * 3 < seen, "{alone} seule, puis {seen} et {masked} de plus");
}
