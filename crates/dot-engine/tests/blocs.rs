#![allow(clippy::unwrap_used)]

use std::sync::LazyLock;

use dot_engine::prelude::*;
use dot_engine::render::{Gpu, Image, Settings};
use dot_engine::voxel::AIR;

static GPU: LazyLock<Option<Gpu>> = LazyLock::new(|| {
    Gpu::headless().inspect_err(|error| eprintln!("tests ignorés : {error}")).ok()
});

const GROUND: u8 = 1;
const LAMP: u8 = 2;
const STONE: u8 = 3;

/// Une plaine dont le dessus est à la hauteur zéro, sans fin et sans éclairage.
fn plain() -> Volume {
    let ground = Material { lit: false, ..Material::new("sol") };
    let kinds = vec![
        Kind::of("sol", Material { rule: Some("color = #14dc28".to_owned()), ..ground }),
        Kind::cube("lampe", "color = #ffffff").glowing(Vec3::ONE, 5.0, 12.0),
        Kind::cube("pierre", "color = #a0a0a0"),
    ];
    let generator = |chunk: &mut Chunk| {
        for (x, z) in chunk.columns() {
            chunk.fill_column(x, z, -8, 0, GROUND);
        }
    };
    Volume::new(kinds, generator).unwrap().with_heights(-32..64)
}

struct Yard;

impl Game for Yard {
    fn start(engine: &mut Engine) -> Result<Self, Failure> {
        engine.environment = Environment::plain(Vec3::new(1.0, 0.0, 1.0));
        engine.show_voxels(Voxels::new(plain()).with_reach(160.0));
        engine.camera = above(DVec2::splat(0.5));
        Ok(Self)
    }

    fn step(&mut self, _: &mut Engine) {}
}

fn above(place: DVec2) -> Camera {
    let eye = DVec3::new(place.x, 24.0, place.y);
    Camera::looking_at(eye, eye + DVec3::new(0.0, -1.0, -1.0e-3))
}

fn start() -> Option<Headless<Yard>> {
    let settings = Settings {
        max_visible: 1 << 21,
        max_detail: 1 << 16,
        shadow_size: 512,
        ..Settings::default()
    };
    let config = Config { size: (320, 180), settings, ..Config::default() };
    Some(Headless::start_on(GPU.as_ref()?, config).unwrap())
}

fn is_sky(pixel: &[u8; 4]) -> bool {
    pixel[0] > 150 && pixel[1] < 120 && pixel[2] > 150
}

/// Part de l'image où le fond se voit à travers le sol.
fn holes(image: &Image) -> f32 {
    let pixels = image.pixels.as_chunks::<4>().0;
    pixels.iter().filter(|pixel| is_sky(pixel)).count() as f32 / pixels.len() as f32
}

fn volume(play: &Headless<Yard>) -> std::sync::Arc<Volume> {
    play.engine.voxels().unwrap().volume().clone()
}

/// Creuse un puits de trois cases de côté à travers toute la plaine.
fn dig(volume: &Volume, centre: IVec3) {
    for y in -8..0 {
        for z in -1..=1 {
            for x in -1..=1 {
                volume.set(centre + IVec3::new(x, y, z), AIR);
            }
        }
    }
}

/// Joue des images courtes jusqu'à ce que plus aucun morceau ne soit en fabrication.
fn settle(play: &mut Headless<Yard>) {
    for _ in 0..600 {
        play.advance(1.0 / 60.0);
        if play.engine.voxels().unwrap().progress().1 == 0 {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    panic!("morceaux jamais finis : {:?}", play.engine.voxels().unwrap().progress());
}

#[test]
fn un_puits_se_voit_puis_se_rebouche() {
    let Some(mut play) = start() else { return };
    assert_eq!(holes(&play.shoot().unwrap()), 0.0);
    let volume = volume(&play);
    dig(&volume, IVec3::ZERO);
    let image = play.shoot().unwrap();
    let middle = image.pixels.as_chunks::<4>().0[90 * 320 + 160];
    assert!(is_sky(&middle), "au centre du puits : {middle:?}");
    // 9 m² vus à 24 m et plus, avec 45° d'ouverture : quelques pour cent de l'image au plus.
    let share = holes(&image);
    assert!((0.002..0.03).contains(&share), "part creusée : {share}");

    for y in -8..0 {
        for z in -1..=1 {
            for x in -1..=1 {
                assert!(volume.set(IVec3::new(x, y, z), GROUND));
            }
        }
    }
    assert_eq!(holes(&play.shoot().unwrap()), 0.0);
}

/// Creuser à cheval sur quatre morceaux ne doit laisser voir aucun trou pendant qu'ils se refont.
#[test]
fn une_modification_ne_fait_pas_clignoter_ses_voisins() {
    let Some(mut play) = start() else { return };
    play.shoot().unwrap();
    let volume = volume(&play);
    for turn in 0..30 {
        let kind = if turn % 2 == 0 { AIR } else { GROUND };
        for cell in [IVec3::new(0, -1, 0), IVec3::new(-1, -1, 0), IVec3::new(0, -1, -1)] {
            volume.set(cell, kind);
        }
        play.advance(1.0 / 60.0);
        play.draw().unwrap();
        let bare = holes(&play.read().unwrap());
        assert_eq!(bare, 0.0, "image {turn}");
    }
}

#[test]
fn les_corps_suivent_les_blocs() {
    let Some(mut play) = start() else { return };
    let shape = Solid::ball(0.4);
    let ball = |x: f64| {
        Object { transform: Transform::at(DVec3::new(x, 0.5, 0.5)), ..Object::default() }
            .solid(shape.clone())
            .body(Body::default())
    };
    let [dug, spared] = [0.5, 12.5].map(|x| play.engine.world.spawn(ball(x)));
    play.play(4.0);
    let height = |play: &Headless<Yard>, id| play.engine.world.place(id).position.y;
    for id in [dug, spared] {
        assert!((height(&play, id) - 0.4).abs() < 0.05, "posée à {}", height(&play, id));
    }
    // Endormie depuis longtemps, la bille doit quand même tomber quand son sol disparaît.
    dig(&volume(&play), IVec3::ZERO);
    play.play(1.0);
    assert!(height(&play, dug) < -2.0, "restée à {}", height(&play, dug));
    assert!((height(&play, spared) - 0.4).abs() < 0.05);
}

#[test]
fn le_monde_suit_la_camera() {
    let Some(mut play) = start() else { return };
    play.shoot().unwrap();
    let loaded = play.engine.world.len();
    for step in 1..=20 {
        play.engine.camera = above(DVec2::new(f64::from(step) * 60.0, 0.5));
        settle(&mut play);
        play.draw().unwrap();
    }
    assert_eq!(holes(&play.shoot().unwrap()), 0.0);
    // À 1,2 km du départ, les premiers morceaux sont oubliés.
    assert!(play.engine.world.len() < loaded * 2, "{} puis {loaded}", play.engine.world.len());
    // Un bond hors du monde, puis le retour.
    play.engine.camera = above(DVec2::new(1.0e7, -1.0e7));
    assert_eq!(holes(&play.shoot().unwrap()), 0.0);
}

#[test]
fn un_bloc_lumineux_eclaire_tant_qu_il_est_pose() {
    let Some(mut play) = start() else { return };
    play.engine.environment.ambient = 0.0;
    let volume = volume(&play);
    // Le sol de ce test ignore la lumière : la pierre la reçoit.
    for z in -4..=4 {
        for x in -4..=4 {
            volume.set(IVec3::new(x, -1, z), STONE);
        }
    }
    let light = |play: &mut Headless<Yard>| {
        let image = play.shoot().unwrap();
        let pixels = image.pixels.as_chunks::<4>().0;
        pixels.iter().map(|pixel| u64::from(pixel[0]) + u64::from(pixel[2])).sum::<u64>()
    };
    let before = light(&mut play);
    volume.set(IVec3::new(0, 3, 0), LAMP);
    let with = light(&mut play);
    volume.set(IVec3::new(0, 3, 0), AIR);
    let after = light(&mut play);
    assert!(with as f64 > before as f64 * 1.05, "{before} puis {with}");
    assert!((after as f64 / before as f64 - 1.0).abs() < 0.01, "{before} puis {after}");
}

#[test]
fn le_jour_n_entre_pas_dans_une_piece_fermee() {
    let Some(mut play) = start() else { return };
    let white = Vec3::ONE;
    play.engine.environment = Environment {
        sky: Sky::Gradient { top: white, horizon: white, bottom: white },
        sun: Sun { intensity: 0.0, ..Sun::default() },
        occlusion: 0.0,
        ..Environment::default()
    };
    let volume = volume(&play);
    for (x, y, z) in (0..9).flat_map(|x| (0..6).flat_map(move |y| (0..9).map(move |z| (x, y, z)))) {
        if [x, z].contains(&0) || [x, z].contains(&8) || [0, 5].contains(&y) {
            volume.set(IVec3::new(x, y, z), STONE);
        }
    }
    play.engine.camera = Camera::looking_at(DVec3::new(4.5, 2.5, 7.0), DVec3::new(4.5, 2.5, 0.0));
    let mut light = |volume: &Volume, opening: u8| {
        for x in 3..6 {
            for z in 5..8 {
                volume.set(IVec3::new(x, 5, z), opening);
            }
        }
        let image = play.shoot().unwrap();
        let pixels = image.pixels.as_chunks::<4>().0;
        pixels.iter().map(|pixel| f32::from(pixel[1])).sum::<f32>() / pixels.len() as f32
    };
    let (closed, open) = (light(&volume, STONE), light(&volume, AIR));
    assert!(closed < open * 0.3 && open > 60.0, "fermée {closed}, ouverte {open}");
    assert!((light(&volume, STONE) - closed).abs() < 1.0, "refermée");
}

#[test]
fn retirer_les_blocs_rend_tout() {
    let Some(mut play) = start() else { return };
    play.engine.finish_scenery(1.0);
    assert!(play.engine.world.len() > 20);
    play.engine.hide_voxels();
    assert!(play.engine.voxels().is_none());
    assert!(play.engine.world.is_empty());
    play.advance(0.1);
    play.draw().unwrap();
    assert_eq!(play.engine.renderer.stats().loaded, 0);
    assert_eq!(holes(&play.read().unwrap()), 1.0);
}
