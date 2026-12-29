#![allow(clippy::unwrap_used)]

use std::sync::LazyLock;

use dot_engine::nature::{Land, Plant, Soil, plants, relief};
use dot_engine::prelude::*;
use dot_engine::render::{Gpu, Image, Settings};

static GPU: LazyLock<Option<Gpu>> = LazyLock::new(|| {
    Gpu::headless().inspect_err(|error| eprintln!("tests ignorés : {error}")).ok()
});

fn height(place: DVec2) -> f64 {
    f64::from(relief::rolling(place / 80.0, 3, 5)) * 10.0
}

/// Collines vertes et rochers solides, sans éclairage pour reconnaître les couleurs.
fn hills() -> Landscape {
    let ground = Material { lit: false, ..Material::new("sol") };
    let dress = |_: &_| Soil { color: [20, 220, 40], ..Soil::default() };
    let rock = |seed| plants::rock(3.0, [120; 3], seed);
    let land = Land::new(height, vec![ground], dress)
        .with_plant(Plant::new(vec![rock(1), rock(2)], 0.004, |_, _| 1.0))
        .with_spacing(0.5);
    Landscape::new(land).with_solid(0, Solid::of).with_reach(500.0)
}

struct Walk {
    hero: ObjectId,
}

impl Game for Walk {
    fn start(engine: &mut Engine) -> Result<Self, Failure> {
        engine.environment = Environment::plain(Vec3::new(1.0, 0.0, 1.0));
        engine.show_landscape(hills())?;
        engine.camera = above(DVec2::ZERO);
        let place = DVec3::new(0.0, height(DVec2::ZERO) + 1.0, 0.0);
        let hero = Object { transform: Transform::at(place), ..Object::default() };
        Ok(Self { hero: engine.world.spawn(hero.walker(Walker::default())) })
    }

    fn step(&mut self, _: &mut Engine) {}
}

/// Caméra qui regarde le sol, à quarante mètres au-dessus de lui.
fn above(place: DVec2) -> Camera {
    let eye = DVec3::new(place.x, height(place) + 40.0, place.y);
    Camera::looking_at(eye, eye + DVec3::new(0.0, -1.0, -0.4))
}

fn start() -> Option<Headless<Walk>> {
    let settings = Settings {
        max_visible: 1 << 21,
        max_detail: 1 << 16,
        shadow_size: 512,
        ..Settings::default()
    };
    let config = Config { size: (320, 180), settings, ..Config::default() };
    Some(Headless::start_on(GPU.as_ref()?, config).unwrap())
}

/// Part de l'image où le fond se voit à travers le sol.
fn holes(image: &Image) -> f32 {
    let pixels = image.pixels.as_chunks::<4>().0;
    let is_hole = |pixel: &&[u8; 4]| pixel[0] > 150 && pixel[1] < 120 && pixel[2] > 150;
    pixels.iter().filter(is_hole).count() as f32 / pixels.len() as f32
}

#[test]
fn le_sol_ne_se_troue_jamais_quand_on_se_deplace() {
    let Some(mut play) = start() else { return };
    assert_eq!(holes(&play.shoot().unwrap()), 0.0);
    // 240 m en deux secondes, sans attendre la fabrication des nouveaux carrés.
    for frame in 1..=120 {
        play.engine.camera = above(DVec2::new(f64::from(frame) * 2.0, f64::from(frame) * -0.7));
        play.advance(1.0 / 60.0);
        play.draw().unwrap();
        if frame % 10 == 0 {
            let bare = holes(&play.read().unwrap());
            assert!(bare < 1.0e-3, "image {frame} : {bare}");
        }
    }
}

#[test]
fn on_marche_sur_le_sol_et_les_rochers_arretent() {
    let Some(mut play) = start() else { return };
    let hero = play.game.hero;
    play.play(1.0);
    let feet = play.engine.world.place(hero).position;
    let ground = height(DVec2::new(feet.x, feet.z));
    assert!((feet.y - ground).abs() < 0.1, "pieds à {}, sol à {ground}", feet.y);

    let is_rock = |object: &&Object| object.solid.is_some() && object.model.is_some();
    let rocks = play.engine.world.iter().map(|(_, object)| object).filter(is_rock);
    let rock = rocks
        .map(|rock| rock.transform.position)
        .min_by(|a, b| a.length().total_cmp(&b.length()))
        .unwrap();
    let away = DVec3::new(6.0, 0.0, 0.0);
    let start = rock + away;
    let feet = DVec3::new(start.x, height(DVec2::new(start.x, start.z)), start.z);
    play.engine.world[hero].transform.position = feet;
    play.engine.world[hero].walker.as_mut().unwrap().wish = Vec3::NEG_X * 3.0;
    play.play(1.5);
    let reached = play.engine.world.place(hero).position;
    let gap = DVec2::new(reached.x - rock.x, reached.z - rock.z).length();
    assert!(gap > 0.9, "à {gap} m du centre du rocher");
}

#[test]
fn retirer_le_paysage_rend_tout() {
    let Some(mut play) = start() else { return };
    play.engine.finish_landscape(1.0);
    assert!(play.engine.world.len() > 100);
    assert!(play.engine.landscape().unwrap().progress().0 > 4);
    play.engine.hide_landscape();
    assert!(play.engine.landscape().is_none());
    assert_eq!(play.engine.world.len(), 1);
    play.advance(0.1);
    play.draw().unwrap();
    assert_eq!(play.engine.renderer.stats().loaded, 0);
    assert_eq!(holes(&play.read().unwrap()), 1.0);
}
