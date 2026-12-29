#![allow(clippy::unwrap_used)]

use std::sync::LazyLock;

use dot_engine::prelude::*;
use dot_engine::render::{Gpu, Image, Settings};
use dot_engine::text_model;

/// Partagé par tous les tests : le pilote de NVIDIA se bloque parfois quand un fil ferme son GPU
/// pendant qu'un autre se termine.
static GPU: LazyLock<Option<Gpu>> = LazyLock::new(|| {
    Gpu::headless().inspect_err(|error| eprintln!("tests ignorés : {error}")).ok()
});

const RED: [u8; 4] = [230, 20, 20, 255];

fn config() -> Config {
    let settings = Settings {
        max_visible: 1 << 19,
        max_detail: 1 << 16,
        shadow_size: 512,
        ..Settings::default()
    };
    Config { size: (320, 180), settings, ..Config::default() }
}

fn start<G: Game>() -> Option<Headless<G>> {
    Some(Headless::start_on(GPU.as_ref()?, config()).unwrap())
}

fn unlit(dots: Vec<Dot>) -> Model {
    let mut model = Model::from_dots(dots);
    model.materials[0].lit = false;
    model
}

/// Barycentre horizontal des pixels rouges.
fn red_column(image: &Image) -> Option<f32> {
    let is_red = |x, y| {
        let [r, g, b, _] = image.pixel(x, y);
        r > 150 && g < 90 && b < 90
    };
    let mut columns = Vec::new();
    for y in 0..image.height {
        columns.extend((0..image.width).filter(|x| is_red(*x, y)).map(|x| x as f32 + 0.5));
    }
    (!columns.is_empty()).then(|| columns.iter().sum::<f32>() / columns.len() as f32)
}

/// Une bille rouge avance d'une unité par seconde devant une caméra à plat.
struct Rolling {
    ball: ObjectId,
    steps: u32,
    frames: u32,
}

impl Game for Rolling {
    fn start(engine: &mut Engine) -> Result<Self, Failure> {
        let ball = unlit(Primitive::Sphere { radius: 0.3 }.sample(0.02, RED, 1));
        let model = engine.add_model(&ball)?;
        engine.environment = Environment::plain(Vec3::ZERO);
        engine.camera = Camera::flat(Vec2::ZERO, 9.0);
        let ball = engine.world.spawn(Object::new(model, Transform::IDENTITY));
        Ok(Self { ball, steps: 0, frames: 0 })
    }

    fn step(&mut self, engine: &mut Engine) {
        self.steps += 1;
        let speed = 1.0 + 3.0 * engine.input.axis(Key::KeyA, Key::KeyD);
        if let Some(ball) = engine.world.get_mut(self.ball) {
            ball.transform.position.x += f64::from(speed * engine.clock.delta());
        }
        if engine.input.pressed(Key::KeyR) {
            engine.world.remove(self.ball);
        }
    }

    fn frame(&mut self, engine: &mut Engine) {
        self.frames += 1;
        let title = Style::default().anchored(Anchor::TopRight);
        let corner = engine.hud.at(Anchor::TopRight, 4.0);
        engine.hud.text(corner, "Élan : été", &title);
    }
}

#[test]
fn un_jeu_avance_et_s_affiche_sans_fenetre() {
    let Some(mut play) = start::<Rolling>() else { return };
    let pixels = 180.0 / 9.0;
    let image = play.shoot().unwrap();
    assert!((red_column(&image).unwrap() - 160.0).abs() < 1.0);
    assert_eq!(play.game.steps, 0);

    play.play(2.0);
    assert_eq!(play.game.steps, 120);
    let image = play.shoot().unwrap();
    // L'affichage a toujours un pas de retard, pour glisser entre deux états connus.
    let expected = 160.0 + (2.0 - 1.0 / 60.0) * pixels;
    assert!((red_column(&image).unwrap() - expected).abs() < 1.0);

    play.engine.input.press(Key::KeyD);
    play.play(1.0);
    play.engine.input.release(Key::KeyD);
    assert!((play.engine.world[play.game.ball].transform.position.x - 6.0).abs() < 1.0e-3);

    let white = |x: std::ops::Range<u32>| {
        x.flat_map(|x| (0..20).map(move |y| (x, y)))
            .filter(|(x, y)| image.pixel(*x, *y) == [255, 255, 255, 255])
            .count()
    };
    assert!(white(250..320) > 60 && white(0..200) == 0);

    play.engine.input.press(Key::KeyR);
    play.play(0.1);
    assert!(red_column(&play.shoot().unwrap()).is_none());
    assert!(play.engine.world.is_empty());
}

#[test]
fn une_camera_deplacee_hors_du_jeu_change_aussitot_la_vue() {
    let Some(mut play) = start::<Rolling>() else { return };
    play.play(1.0);
    let ball = play.engine.world.place(play.game.ball).position.truncate().as_vec2();
    play.engine.camera = Camera::flat(ball - Vec2::X * 3.0, 9.0);
    let column = red_column(&play.shoot().unwrap()).unwrap();
    assert!((column - 160.0 - 3.0 * 20.0).abs() < 1.0, "vue à {column}");
}

/// Une caméra qui file avec l'objet qu'elle regarde.
struct Following(Rolling);

impl Game for Following {
    fn start(engine: &mut Engine) -> Result<Self, Failure> {
        Rolling::start(engine).map(Self)
    }

    fn step(&mut self, engine: &mut Engine) {
        self.0.step(engine);
        let place = engine.world.place(self.0.ball).position;
        engine.camera = Camera::flat(place.truncate().as_vec2(), 9.0);
    }
}

#[test]
fn la_camera_glisse_comme_les_objets() {
    let Some(mut play) = start::<Following>() else { return };
    play.engine.input.press(Key::KeyD);
    play.play(0.5);
    for _ in 0..7 {
        // Des images quatre fois plus rapides que les pas.
        play.advance(1.0 / 240.0);
        let gap = play.engine.world.shown(play.game.0.ball).position.x
            - play.engine.shown_camera().position.x;
        assert!(gap.abs() < 1.0e-4, "{gap}");
    }
}

#[test]
fn les_lampes_et_le_texte_suivent_les_objets() {
    struct Night(ObjectId);
    impl Game for Night {
        fn start(engine: &mut Engine) -> Result<Self, Failure> {
            engine.environment = Environment::plain(Vec3::ZERO);
            engine.environment.ambient = 0.0;
            let wall = Primitive::Cuboid { size: Vec3::new(20.0, 6.0, 0.2) };
            let wall = engine.add_model(&Model::from_dots(wall.sample(0.05, [200; 4], 2)))?;
            engine.world.spawn(Object::new(wall, Transform::at(DVec3::NEG_Z)));
            let sign = engine.add_model(&text_model("DOT", 0.1, RED, Shape::Round))?;
            let sign = engine.world.spawn(Object::new(sign, Transform::at(DVec3::X * -4.0)));
            engine.world[sign].lamp =
                Some(Lamp { position: DVec3::Z, intensity: 6.0, reach: 4.0, ..Lamp::default() });
            engine.camera = Camera::looking_at(DVec3::Z * 9.0, DVec3::ZERO);
            Ok(Self(sign))
        }

        fn step(&mut self, engine: &mut Engine) {
            engine.world[self.0].transform.position.x += 0.1;
        }
    }
    let Some(mut play) = start::<Night>() else { return };
    let brightest = |image: &Image| {
        let level = |x| (0..image.height).map(|y| u32::from(image.pixel(x, y)[1])).sum::<u32>();
        (0..image.width).max_by_key(|x| level(*x)).unwrap()
    };
    let before = brightest(&play.shoot().unwrap());
    play.play(80.0 / 60.0);
    let after = brightest(&play.shoot().unwrap());
    assert!(before < 110 && after > 210, "{before} puis {after}");
}

/// Une caisse lue dans un fichier, lâchée sur une dalle.
struct Dropping {
    load: ObjectId,
    shocks: usize,
}

static ASSETS: LazyLock<std::path::PathBuf> = LazyLock::new(|| {
    let folder = std::env::temp_dir().join(format!("dotengine-caisse-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let dots = Primitive::Cuboid { size: Vec3::ONE }.sample(0.03, RED, 1);
    let model = Model::from_dots(dots);
    model.save(folder.join("caisse.dotm")).unwrap();
    folder
});

impl Game for Dropping {
    fn start(engine: &mut Engine) -> Result<Self, Failure> {
        let (model, solid) = engine.load_solid("caisse.dotm")?;
        assert_eq!(engine.load_solid("caisse.dotm")?, (model, solid.clone()));
        assert_eq!(engine.load("caisse.dotm")?, model);
        let slab = Solid::cuboid(Vec3::new(20.0, 1.0, 20.0));
        engine.world.spawn(Object::default().solid(slab));
        let place = Transform::at(DVec3::Y * 4.0).rotated(Quat::from_rotation_x(0.2));
        let load = Object::new(model, place).solid(solid).body(Body::default());
        Ok(Self { load: engine.world.spawn(load), shocks: 0 })
    }

    fn step(&mut self, engine: &mut Engine) {
        self.shocks += engine.world.space.shocks().iter().filter(|shock| shock.speed > 5.0).count();
    }
}

#[test]
fn une_caisse_en_fichier_tombe_et_se_pose() {
    let Some(gpu) = GPU.as_ref() else { return };
    let config = Config { assets: ASSETS.clone(), ..config() };
    let mut play = Headless::<Dropping>::start_on(gpu, config).unwrap();
    std::fs::remove_dir_all(&*ASSETS).unwrap();
    play.play(3.0);
    let place = play.engine.world.place(play.game.load);
    assert!((place.position.y - 1.0).abs() < 0.02, "{place:?}");
    assert_eq!(play.game.shocks, 1);
}
