//! Une vallée sans bords : un lac, des forêts et des sommets, à parcourir à pied, à la nage ou en
//! volant.
//!
//! ```text
//! cargo run --release -p dot-engine --example vallee
//! ```
//!
//! Avec `--capture image.png`, la démo enregistre une image sans ouvrir de fenêtre. On peut choisir
//! le point de vue : `--capture image.png x z hauteur lacet tangage heure`.
//! Avec `--capture son.wav`, elle enregistre ce qui s'est entendu.

mod land;
mod noises;

use std::f32::consts::{PI, TAU};
use std::time::Instant;

use dot_engine::nature::plants;
use dot_engine::prelude::*;
use dot_engine::render::Settings;
use noises::Noises;

const EYES: f64 = 1.62;
const WALKING: f32 = 4.2;
const RUNNING: f32 = 9.0;
const SWIMMING: f32 = 2.4;
/// Profondeur à laquelle flottent les pieds d'un nageur.
const AFLOAT: f64 = 1.32;
const FLYING: f32 = 28.0;
const START: DVec2 = DVec2::new(120.0, 60.0);
const HELP: &str = "ZQSD ou flèches : marcher
Maj : courir   Espace : sauter
V : voler, se poser
T (tenir) : faire passer le temps
M : couper le son   F11 : plein écran
Échap : menu   H : cacher ce texte";

struct Valley {
    hero: ObjectId,
    yaw: f32,
    pitch: f32,
    /// Hauteur des yeux, qui adoucit les bosses du terrain.
    eyes: Option<f64>,
    /// Place des yeux pendant un vol.
    flight: Option<DVec3>,
    hour: f32,
    clouds: Vec<ObjectId>,
    noises: Noises,
    shows_help: bool,
    last: Instant,
    pace: f32,
}

impl Game for Valley {
    fn start(engine: &mut Engine) -> Result<Self, Failure> {
        engine.window.captures_mouse = true;
        engine.environment.fog = Fog { density: 0.000_35, falloff: 0.006, ..Fog::default() };
        let trunk = |share: f32| {
            move |model: &Model| {
                let height = model.bounds().map_or(1.0, |bounds| bounds.max[1]);
                Solid::capsule(height * 0.5, height * share)
            }
        };
        let landscape = Landscape::new(land::valley())
            .with_solid(land::OAKS, trunk(0.032))
            .with_solid(land::PINES, trunk(0.02))
            .with_solid(land::ROCKS, Solid::of);
        engine.show_landscape(landscape)?;

        let ground = land::height(START);
        let hero = Object {
            transform: Transform::at(DVec3::new(START.x, ground, START.y)),
            walker: Some(Walker::default()),
            ..Object::default()
        };
        let mut valley = Self {
            hero: engine.world.spawn(hero),
            yaw: -1.0,
            pitch: 0.02,
            eyes: None,
            flight: None,
            hour: 8.4,
            clouds: clouds(engine)?,
            noises: Noises::new(engine),
            shows_help: true,
            last: Instant::now(),
            pace: 0.0,
        };
        valley.light(engine);
        valley.look(engine, 0.0);
        Ok(valley)
    }

    fn step(&mut self, engine: &mut Engine) {
        for id in &self.clouds {
            let cloud = &mut engine.world[*id].transform.position;
            cloud.x += 0.04;
            if cloud.x > CLOUD_REACH {
                cloud.x -= 2.0 * CLOUD_REACH;
            }
        }
        if self.flight.is_some() {
            return;
        }
        let wish = engine.input.direction();
        let is_running = engine.input.held(Key::ShiftLeft) || engine.input.held(Pad::LeftStick);
        let wants_jump = engine.input.held(Key::Space) || engine.input.held(Pad::South);
        let depth = -engine.world.place(self.hero).position.y;
        let is_afloat = depth > AFLOAT - 0.12;
        let speed = match (is_afloat, is_running) {
            (true, _) => SWIMMING,
            // L'eau freine les jambes.
            (_, true) => RUNNING / (1.0 + depth.max(0.0) as f32 * 1.6),
            _ => WALKING / (1.0 + depth.max(0.0) as f32),
        };
        let Some(walker) = &mut engine.world[self.hero].walker else { return };
        walker.wish = Quat::from_rotation_y(self.yaw) * Vec3::new(wish.x, 0.0, -wish.y) * speed;
        if is_afloat {
            // La poussée de l'eau compense la chute et ramène doucement à la surface.
            let rise = ((depth - AFLOAT) as f32 * 3.0).clamp(-1.0, 3.0);
            walker.gravity = 0.0;
            walker.velocity.y += (rise - walker.velocity.y) * 0.2;
        } else {
            walker.gravity = Walker::default().gravity;
            if wants_jump && walker.jump(1.2) {
                self.noises.jump(&mut engine.audio);
            }
        }
        self.noises.step(engine, self.hero, is_afloat);
    }

    fn frame(&mut self, engine: &mut Engine) {
        let elapsed = self.last.elapsed().as_secs_f32();
        self.last = Instant::now();
        self.pace += (elapsed - self.pace) * 0.05;
        if engine.input.pressed(Key::Escape) {
            engine.window.captures_mouse = !engine.window.captures_mouse;
        }
        if engine.input.pressed(Key::F11) {
            engine.window.fullscreen = !engine.window.fullscreen;
        }
        if engine.input.pressed('h') {
            self.shows_help = !self.shows_help;
        }
        if engine.input.pressed('m') {
            engine.audio.volume = 1.0 - engine.audio.volume;
        }
        if engine.input.pressed('v') || engine.input.pressed(Pad::North) {
            self.take_off(engine);
        }
        if engine.input.held('t') {
            self.hour = (self.hour + elapsed * 1.2).rem_euclid(24.0);
            self.light(engine);
        }
        if engine.window.captures_mouse {
            let motion = engine.input.motion() * 0.0022
                - engine.input.stick(Side::Right) * Vec2::new(-1.0, 1.0) * elapsed * 2.8;
            self.yaw = (self.yaw - motion.x).rem_euclid(TAU);
            self.pitch = (self.pitch - motion.y).clamp(-1.5, 1.5);
        }
        self.look(engine, elapsed.min(0.1));
        self.noises.frame(engine, self.hour);
        self.draw_hud(engine);
    }
}

/// Distance au-delà de laquelle un nuage repart de l'autre côté.
const CLOUD_REACH: f64 = 2800.0;

fn clouds(engine: &mut Engine) -> Result<Vec<ObjectId>, Failure> {
    let mut clouds = Vec::new();
    for kind in 0..5u32 {
        let model = engine.add_model(&plants::cloud(260.0, u64::from(kind) + 3))?;
        for copy in 0..6u32 {
            let turn = (kind * 6 + copy * 7) as f32 * 2.4;
            let reach = 500.0 + 380.0 * (kind + copy) as f32;
            let place = Vec3::new(turn.cos(), 0.0, turn.sin()) * reach;
            let at = Transform::at(place + Vec3::Y * (460.0 + 30.0 * kind as f32))
                .rotated(Quat::from_rotation_y(turn))
                .scaled(0.8 + 0.25 * copy as f32);
            clouds.push(engine.world.spawn(Object::new(model, at).shadowless()));
        }
    }
    Ok(clouds)
}

impl Valley {
    fn gaze(&self) -> Quat {
        Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(self.pitch)
    }

    /// Place le soleil et la lune d'après l'heure.
    fn light(&self, engine: &mut Engine) {
        let turn = (self.hour - 6.0) / 12.0 * PI;
        let direction = Vec3::new(-turn.cos() * 0.85, turn.sin() * 0.8, -0.5);
        engine.environment.sun = Sun { direction, size: 0.8, ..Sun::default() };
        let direction = Vec3::new(turn.cos() * 0.8, 0.12 - turn.sin() * 0.62, -0.6);
        engine.environment.moon = Some(Moon { direction, ..Moon::default() });
    }

    fn take_off(&mut self, engine: &mut Engine) {
        engine.cut();
        self.eyes = None;
        self.flight = match self.flight {
            Some(place) => {
                let ground = land::height(DVec2::new(place.x, place.z)).max(-AFLOAT);
                let hero = &mut engine.world[self.hero];
                hero.transform.position = DVec3::new(place.x, ground, place.z);
                hero.walker = Some(Walker::default());
                None
            }
            None => {
                engine.world[self.hero].walker = None;
                Some(engine.camera.position + DVec3::Y * 2.0)
            }
        };
    }

    /// Place la caméra dans les yeux du marcheur, ou fait avancer le vol.
    fn look(&mut self, engine: &mut Engine, elapsed: f32) {
        let position = match &mut self.flight {
            Some(place) => {
                let wish = engine.input.direction();
                let climb = f32::from(u8::from(engine.input.held(Key::Space)))
                    - f32::from(u8::from(engine.input.held(Key::ControlLeft)));
                let boost = if engine.input.held(Key::ShiftLeft) { 6.0 } else { 1.0 };
                let gaze = Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(self.pitch);
                let way = gaze * Vec3::new(wish.x, 0.0, -wish.y) + Vec3::Y * climb;
                *place += (way * FLYING * boost * elapsed).as_dvec3();
                let ground = land::height(DVec2::new(place.x, place.z)).max(0.0);
                place.y = place.y.clamp(ground + 1.0, 2500.0);
                *place
            }
            None => {
                let feet = engine.world.shown(self.hero).position;
                let last = self.eyes.filter(|last| (last - feet.y).abs() < 0.8).unwrap_or(feet.y);
                let eyes = last + (feet.y - last) * f64::from(1.0 - (-elapsed * 14.0).exp());
                self.eyes = Some(eyes);
                DVec3::new(feet.x, eyes + EYES, feet.z)
            }
        };
        engine.camera =
            Camera { position, rotation: self.gaze(), ..Camera::default() }.with_fov(68.0);
    }

    fn draw_hud(&mut self, engine: &mut Engine) {
        let drawn = engine.renderer.stats().drawn;
        let building = engine.landscape().map_or(0, |landscape| landscape.progress().1);
        let hud = &mut engine.hud;
        if !engine.window.captures_mouse {
            let centre = hud.at(Anchor::Centre, 0.0);
            if hud.button(&engine.input, centre - Vec2::Y * 11.0, 110.0, "Reprendre") {
                engine.window.captures_mouse = true;
            }
            if hud.button(&engine.input, centre + Vec2::Y * 11.0, 110.0, "Quitter") {
                engine.window.close();
            }
        }
        if !self.shows_help {
            return;
        }
        hud.text(Vec2::splat(8.0), HELP, &Style::default());
        let right = Style::default().anchored(Anchor::TopRight);
        let rate = self.pace.max(1.0e-4).recip();
        let (hour, minute) = (self.hour as u32, (self.hour.fract() * 60.0) as u32);
        let mut text = format!(
            "{rate:.0} images/s\n{:.1} M points\n{hour:02} h {minute:02}   {:.0} m",
            drawn as f32 / 1.0e6,
            engine.camera.position.y,
        );
        if building > 0 {
            text += "\nle paysage arrive...";
        }
        hud.text(hud.at(Anchor::TopRight, 8.0), &text, &right);
    }
}

fn capture(config: Config, file: &str, view: &[f32]) -> Result<(), Failure> {
    let mut play = Headless::<Valley>::start(Config { size: (1920, 1080), ..config })?;
    play.game.shows_help = false;
    if let [x, z, up, yaw, pitch, rest @ ..] = view {
        let ground = land::height(DVec2::new((*x).into(), (*z).into())).max(0.0);
        let place = DVec3::new((*x).into(), ground + f64::from(*up), (*z).into());
        play.game.take_off(&mut play.engine);
        play.game.flight = Some(place);
        (play.game.yaw, play.game.pitch) = (*yaw, *pitch);
        if let [hour, ..] = rest {
            play.game.hour = *hour;
            play.game.light(&mut play.engine);
        }
    }
    if file.ends_with(".wav") {
        play.engine.audio.record();
        play.engine.input.press(Key::KeyW);
        play.play(12.0);
        std::fs::write(file, play.engine.audio.take_recording().to_wav())?;
    } else {
        play.play(0.5);
        play.shoot()?.save(file)?;
    }
    println!("{file} : {} objets, {:?}", play.engine.world.len(), play.engine.renderer.measure());
    Ok(())
}

fn main() -> Result<(), Failure> {
    let settings = Settings { shadow_distance: 320.0, ..Settings::default() };
    let config = Config { title: "La vallée - DotEngine".into(), settings, ..Config::default() };
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--capture", file, ref view @ ..] => {
            let view = view.iter().map(|text| text.parse()).collect::<Result<Vec<f32>, _>>()?;
            capture(config, file, &view)
        }
        ["--capture"] => capture(config, "vallee.png", &[]),
        _ => run::<Valley>(config),
    }
}
