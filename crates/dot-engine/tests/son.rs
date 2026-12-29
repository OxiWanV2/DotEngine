//! Ce qu'entend le joueur selon la caméra et les objets.
#![allow(clippy::unwrap_used)]

use std::f32::consts::{FRAC_PI_2, TAU};
use std::sync::LazyLock;

use dot_engine::EngineError;
use dot_engine::audio::Listener;
use dot_engine::prelude::*;
use dot_engine::render::{Gpu, Settings};

static GPU: LazyLock<Option<Gpu>> = LazyLock::new(|| {
    Gpu::headless().inspect_err(|error| eprintln!("tests ignorés : {error}")).ok()
});

struct Silence;

impl Game for Silence {
    fn start(engine: &mut Engine) -> Result<Self, Failure> {
        engine.audio.record();
        Ok(Self)
    }

    fn step(&mut self, _: &mut Engine) {}
}

fn start(assets: &str) -> Option<Headless<Silence>> {
    let settings = Settings {
        max_visible: 1 << 16,
        max_detail: 1 << 14,
        shadow_size: 256,
        ..Settings::default()
    };
    let config = Config { size: (64, 64), assets: assets.into(), settings, ..Config::default() };
    Some(Headless::start_on(GPU.as_ref()?, config).unwrap())
}

fn sine(seconds: f32) -> Sound {
    let wave = |index: usize| (index as f32 / 48_000.0 * 480.0 * TAU).sin() * 0.5;
    Sound::mono(48_000, (0..(seconds * 48_000.0) as usize).map(wave).collect())
}

/// Force du son dans chaque oreille pendant la durée donnée.
fn hear(play: &mut Headless<Silence>, seconds: f32) -> [f32; 2] {
    play.play(seconds);
    let sound = play.engine.audio.take_recording();
    [0, 1].map(|ear| {
        let samples = sound.samples().iter().skip(ear).step_by(2);
        (samples.map(|value| value * value).sum::<f32>() / sound.len() as f32).sqrt()
    })
}

#[test]
fn un_son_suit_son_objet_et_la_camera() {
    let Some(mut play) = start("assets") else { return };
    let at_left = Transform::at(DVec3::new(-3.0, 0.0, 0.0));
    let object = play.engine.world.spawn(Object { transform: at_left, ..Object::default() });
    play.engine.play_on(object, Play::new(&sine(0.1)).looped());
    let [left, right] = hear(&mut play, 0.4);
    assert!(left > right * 2.0, "{left} {right}");

    play.engine.world[object].transform.position.x = 3.0;
    hear(&mut play, 0.2);
    let [left, right] = hear(&mut play, 0.4);
    assert!(right > left * 2.0, "{left} {right}");

    play.engine.camera.rotation = Quat::from_rotation_y(2.0 * FRAC_PI_2);
    hear(&mut play, 0.2);
    let [left, right] = hear(&mut play, 0.4);
    assert!(left > right * 2.0, "le joueur s'est retourné : {left} {right}");

    play.engine.ears = Some(Listener { position: DVec3::X * 6.0, ..Listener::default() });
    hear(&mut play, 0.2);
    let ears = hear(&mut play, 0.4);
    assert!(ears[0] > ears[1] * 2.0, "{ears:?}");
    play.engine.ears = Some(Listener { position: DVec3::ZERO, ..Listener::default() });
    hear(&mut play, 0.2);
    let ears = hear(&mut play, 0.4);
    assert!(ears[1] > ears[0] * 2.0, "{ears:?}");
}

#[test]
fn le_point_d_ou_vient_un_son_tourne_avec_l_objet() {
    let Some(mut play) = start("assets") else { return };
    let object = play.engine.world.spawn(Object::default());
    let bell = Play::new(&sine(0.1)).looped().at(DVec3::X * 2.0);
    let voice = play.engine.play_on(object, bell);
    play.play(0.1);
    play.engine.world[object].transform.rotation = Quat::from_rotation_y(FRAC_PI_2);
    play.play(0.1);
    let place = play.engine.audio.get_mut(voice).unwrap().place.unwrap();
    assert!(place.distance(DVec3::NEG_Z * 2.0) < 1.0e-3, "{place}");
}

#[test]
fn un_objet_retire_eteint_ses_boucles_et_laisse_finir_le_reste() {
    let Some(mut play) = start("assets") else { return };
    let object = play.engine.world.spawn(Object::default());
    let motor = play.engine.play_on(object, Play::new(&sine(0.1)).looped());
    let cry = play.engine.play_on(object, Play::new(&sine(0.5)));
    play.play(0.1);
    play.engine.world.remove(object);
    play.play(0.1);
    assert!(!play.engine.audio.is_playing(motor));
    assert!(play.engine.audio.is_playing(cry));
    hear(&mut play, 0.6);
    assert!(!play.engine.audio.is_playing(cry));
    assert!(hear(&mut play, 0.2) == [0.0; 2]);

    let lost = play.engine.play_on(object, Play::new(&sine(0.1)).looped());
    play.play(0.1);
    assert!(!play.engine.audio.is_playing(lost));
    assert!(hear(&mut play, 0.2) == [0.0; 2], "un objet absent ne fait pas de bruit");
}

#[test]
fn en_2d_seul_l_ecart_dans_le_plan_compte() {
    let Some(mut play) = start("assets") else { return };
    let projection = Projection::Flat { height: 12.0, reach: 1000.0 };
    play.engine.camera = Camera { position: DVec3::Z * 500.0, projection, ..Camera::default() };
    play.engine.audio.play(Play::new(&sine(0.1)).looped().at(DVec3::ZERO));
    let near = hear(&mut play, 0.4);
    assert!(near[0] > 0.1, "{near:?}");
    play.engine.camera.position.x = 100.0;
    hear(&mut play, 0.2);
    assert!(hear(&mut play, 0.4)[0] < 0.001);
}

#[test]
fn un_son_se_charge_une_fois_et_depuis_les_ressources_seulement() {
    let folder = std::env::temp_dir().join(format!("dotengine-sons-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("note.wav"), sine(0.1).to_wav()).unwrap();
    std::fs::write(folder.join("faux.wav"), b"pas un son").unwrap();
    let Some(mut play) = start(folder.to_str().unwrap()) else { return };
    let engine = &mut play.engine;
    let note = engine.load_sound("note.wav").unwrap();
    assert_eq!(note.len(), 4800);
    std::fs::remove_file(folder.join("note.wav")).unwrap();
    let again = engine.load_sound("note.wav").unwrap();
    assert_eq!(note, again);

    assert!(matches!(engine.load_sound("../note.wav"), Err(EngineError::Path(_))));
    let failure = engine.load_sound("faux.wav").unwrap_err();
    assert!(failure.to_string().contains("faux.wav"), "{failure}");
    assert!(matches!(engine.load_sound("absent.wav"), Err(EngineError::Sound { .. })));
    std::fs::remove_dir_all(&folder).unwrap();
}
