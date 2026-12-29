//! Un archipel sans bords, tout en blocs : on y creuse, on y bâtit et on y pose de la lumière.
//!
//! ```text
//! cargo run --release -p dot-engine --example blocs
//! ```
//!
//! Avec `--monde ile.dotv`, ce que l'on bâtit est gardé dans un fichier et retrouvé la fois
//! suivante.
//! Avec `--capture image.png`, la démo enregistre une image sans ouvrir de fenêtre. On peut choisir
//! le point de vue : `--capture image.png x y z lacet tangage heure`.
//! Avec `--capture son.wav`, elle enregistre ce qui s'est entendu.

mod bag;
mod cabin;
mod land;
mod noises;

use std::f32::consts::{PI, TAU};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Instant;

use bag::Bag;
use dot_engine::prelude::*;
use dot_engine::render::{FreeDot, Look, Settings};
use dot_engine::voxel::{AIR, Strike};
use noises::Noises;

const EYES: f64 = 1.62;
const WALKING: f32 = 4.4;
const RUNNING: f32 = 7.2;
const SWIMMING: f32 = 3.0;
const FLYING: f32 = 14.0;
/// Profondeur à laquelle flottent les pieds d'un nageur.
const AFLOAT: f64 = 1.3;
const ARM: f32 = 5.5;
/// Attente entre deux gestes quand le bouton reste enfoncé.
const RHYTHM: f32 = 0.2;
/// Attente entre deux enregistrements du monde.
const DIARY: f64 = 5.0;
const HELP: &str = "ZQSD ou flèches : marcher   Maj : courir
Espace : sauter, nager vers le haut
Clic gauche : creuser   Clic droit : poser
Molette ou 1 à 9 : choisir un bloc
Clic du milieu : prendre le bloc visé
V : voler, se poser   T (tenir) : passer le temps
M : couper le son   F11 : plein écran
Échap : menu   H : cacher ce texte";

struct Islands {
    volume: Arc<Volume>,
    hero: ObjectId,
    yaw: f32,
    pitch: f32,
    /// Hauteur des yeux, qui adoucit les marches.
    eyes: Option<f64>,
    /// Place des yeux pendant un vol.
    flight: Option<DVec3>,
    hour: f32,
    bag: Bag,
    target: Option<Strike>,
    rest: f32,
    edge: Look,
    chips: Vec<EffectId>,
    noises: Noises,
    diary: Diary,
    shows_help: bool,
    last: Instant,
    pace: f32,
}

/// Fichier du monde, s'il y en a un.
#[derive(Default)]
struct Diary {
    path: Option<PathBuf>,
    is_late: bool,
    next: f64,
    writing: Option<JoinHandle<()>>,
}

impl Diary {
    fn open(volume: &Volume) -> Result<Self, Failure> {
        let mut arguments = std::env::args().skip_while(|argument| argument != "--monde").skip(1);
        let path = arguments.next().map(PathBuf::from);
        if let Some(path) = path.as_ref().filter(|path| path.exists()) {
            volume.restore_from(path)?;
        }
        Ok(Self { path, ..Self::default() })
    }

    /// Enregistre à côté du jeu, pour ne pas retenir l'image.
    fn write(&mut self, volume: &Arc<Volume>, time: f64) {
        let is_busy = self.writing.as_ref().is_some_and(|writing| !writing.is_finished());
        let Some(path) = self.path.clone().filter(|_| self.is_late && !is_busy) else { return };
        (self.is_late, self.next) = (false, time + DIARY);
        let volume = volume.clone();
        self.writing = Some(std::thread::spawn(move || save(&volume, &path)));
    }

    fn close(&mut self, volume: &Volume) {
        if let Some(writing) = self.writing.take() {
            // Une écriture interrompue a déjà dit pourquoi.
            let _ = writing.join();
        }
        if let Some(path) = self.path.as_ref().filter(|_| self.is_late) {
            save(volume, path);
        }
    }
}

fn save(volume: &Volume, path: &Path) {
    if let Err(error) = volume.save_to(path) {
        eprintln!("monde non enregistré dans {} : {error}", path.display());
    }
}

impl Drop for Islands {
    fn drop(&mut self) {
        self.diary.close(&self.volume);
    }
}

impl Game for Islands {
    fn start(engine: &mut Engine) -> Result<Self, Failure> {
        engine.window.captures_mouse = true;
        let volume = Volume::new(land::kinds(), land::archipelago)?;
        let diary = Diary::open(&volume)?;
        if volume.edit_count() == 0 {
            cabin::build(&volume);
        }
        let voxels = Voxels::new(volume).with_reach(448.0);
        let volume = voxels.volume().clone();
        engine.show_voxels(voxels);

        let hero = Object {
            transform: Transform::at(cabin::LANDING),
            walker: Some(legs()),
            ..Object::default()
        };
        let ink = Material { lit: false, solid: false, ..Material::new("trait") };
        let mut islands = Self {
            volume,
            hero: engine.world.spawn(hero),
            yaw: cabin::GAZE,
            pitch: 0.0,
            eyes: None,
            flight: None,
            hour: 9.3,
            bag: Bag::default(),
            target: None,
            rest: 0.0,
            edge: engine.renderer.add_look(&ink, Shape::Round, 1.0)?,
            chips: chips(engine)?,
            noises: Noises::new(engine),
            diary,
            shows_help: true,
            last: Instant::now(),
            pace: 0.0,
        };
        islands.light(engine);
        islands.look(engine, 0.0);
        Ok(islands)
    }

    fn step(&mut self, engine: &mut Engine) {
        let delta = engine.clock.delta();
        if engine.window.captures_mouse {
            self.work(engine, delta);
        }
        if self.flight.is_none() {
            self.walk(engine);
        }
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
        let haste = if engine.input.held('t') { 1.2 } else { 0.02 };
        self.hour = (self.hour + elapsed * haste).rem_euclid(24.0);
        self.light(engine);
        if engine.window.captures_mouse {
            let motion = engine.input.motion() * 0.0022
                - engine.input.stick(Side::Right) * Vec2::new(-1.0, 1.0) * elapsed * 2.8;
            self.yaw = (self.yaw - motion.x).rem_euclid(TAU);
            self.pitch = (self.pitch - motion.y).clamp(-1.55, 1.55);
            self.bag.choose(&engine.input);
        }
        self.look(engine, elapsed.min(0.1));
        self.aim(engine);
        self.noises.frame(engine, &self.volume, self.hour);
        if engine.clock.time() > self.diary.next {
            self.diary.write(&self.volume, engine.clock.time());
        }
        self.draw_hud(engine);
    }
}

/// Un marcheur qui monte un bloc sans sauter.
fn legs() -> Walker {
    Walker { stair: 1.05, ..Walker::default() }
}

/// Éclats de chaque sorte de bloc.
fn chips(engine: &mut Engine) -> Result<Vec<EffectId>, Failure> {
    let dust = Material { roughness: 0.9, ..Material::new("éclats") };
    let look = engine.renderer.add_look(&dust, Shape::Square, 1.0)?;
    let effect = |[dark, light]: [[u8; 3]; 2]| Effect {
        look,
        life: [0.35, 0.8],
        speed: [0.8, 3.2],
        area: 0.45,
        sizes: vec![0.075, 0.07, 0.0],
        colors: vec![light, dark],
        ..Effect::default()
    };
    Ok(bag::SHADES.map(|shades| engine.particles.add(effect(shades))).to_vec())
}

impl Islands {
    fn gaze(&self) -> Quat {
        Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(self.pitch)
    }

    /// Place le soleil et la lune d'après l'heure, puis l'air ou l'eau autour des yeux.
    fn light(&self, engine: &mut Engine) {
        let turn = (self.hour - 6.0) / 12.0 * PI;
        let direction = Vec3::new(-turn.cos() * 0.85, turn.sin() * 0.8, -0.45);
        engine.environment.sun = Sun { direction, size: 0.8, ..Sun::default() };
        let direction = Vec3::new(turn.cos() * 0.8, 0.12 - turn.sin() * 0.62, -0.6);
        engine.environment.moon = Some(Moon { direction, ..Moon::default() });
        let depth = self.depth(engine.camera.position) as f32;
        engine.environment.fog = if depth > 0.0 {
            // Sous l'eau, on voit à quelques mètres, dans un bleu qui s'éteint avec la profondeur.
            let tint = Vec3::new(0.06, 0.34, 0.42) * (-depth * 0.09).exp();
            Fog { density: 0.075, falloff: 0.0, tint, ..Fog::default() }
        } else {
            Fog { density: 0.0011, falloff: 0.012, ..Fog::default() }
        };
    }

    /// Hauteur d'eau au-dessus d'un point, nulle hors de l'eau.
    fn depth(&self, place: DVec3) -> f64 {
        let is_water = |cell| self.volume.get(cell) == land::WATER;
        let cell = self.volume.cell_at(place);
        let column = (0..64).map(|up| cell + IVec3::Y * up);
        let wet = column.take_while(|cell| is_water(*cell)).count();
        if wet == 0 { 0.0 } else { f64::from(cell.y + wet as i32) - place.y }
    }

    fn walk(&mut self, engine: &mut Engine) {
        let wish = engine.input.direction();
        let input = &engine.input;
        let is_running = input.held(Key::ShiftLeft) || input.held(Pad::LeftStick);
        let wants_up = input.held(Key::Space) || input.held(Pad::South);
        let wants_down = input.held(Key::ControlLeft) || input.held(Pad::East);
        let depth = self.depth(engine.world.place(self.hero).position + DVec3::Y * 0.05);
        let is_afloat = depth > AFLOAT - 0.15;
        let speed = match (is_afloat, is_running) {
            (true, _) => SWIMMING,
            (_, true) => RUNNING / (1.0 + depth as f32 * 1.4),
            _ => WALKING / (1.0 + depth as f32),
        };
        let Some(walker) = &mut engine.world[self.hero].walker else { return };
        walker.wish = Quat::from_rotation_y(self.yaw) * Vec3::new(wish.x, 0.0, -wish.y) * speed;
        if is_afloat {
            let is_held_back = Vec2::new(walker.velocity.x, walker.velocity.z).length() < 0.5;
            let is_at_bank = is_held_back && wish != Vec2::ZERO && depth < AFLOAT + 0.25;
            walker.gravity = 0.0;
            let rise = match depth {
                _ if wants_up && is_at_bank => 7.5,
                _ if wants_down => -2.6,
                depth if wants_up || depth < 2.4 => {
                    ((depth - AFLOAT) as f32 * 3.0).clamp(-1.0, 3.0)
                }
                _ => -0.4,
            };
            walker.velocity.y += (rise - walker.velocity.y) * if rise > 4.0 { 1.0 } else { 0.15 };
        } else {
            walker.gravity = Walker::default().gravity;
            if wants_up && walker.jump(1.25) {
                self.noises.jump(&mut engine.audio);
            }
        }
        self.noises.step(engine, &self.volume, self.hero, is_afloat);
    }

    /// Creuse ou pose un bloc, à chaque clic puis en cadence.
    fn work(&mut self, engine: &mut Engine, delta: f32) {
        self.rest -= delta;
        let input = &engine.input;
        let wants = |button: Button, pad: Pad| {
            let is_new = input.pressed(button) || input.pressed(pad);
            is_new || (self.rest <= 0.0 && (input.held(button) || input.held(pad)))
        };
        let digs = wants(Button::Left, Pad::RightTrigger);
        let places = wants(Button::Right, Pad::LeftTrigger);
        let picks = input.pressed(Button::Middle) || input.pressed(Pad::West);
        let Some(strike) = self.target else { return };
        if picks {
            self.bag.take(strike.kind);
        } else if digs {
            self.dig(engine, strike);
        } else if places {
            self.place(engine, strike);
        }
    }

    fn dig(&mut self, engine: &mut Engine, strike: Strike) {
        if strike.kind == land::BASE {
            return;
        }
        let sides = [IVec3::Y, IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];
        let is_flooded =
            sides.iter().any(|side| self.volume.get(strike.cell + side) == land::WATER);
        self.change(engine, strike.cell, if is_flooded { land::WATER } else { AIR });
        self.shatter(engine, strike.cell, strike.kind);
        let above = strike.cell + IVec3::Y;
        let plant = self.volume.get(above);
        if land::is_plant(plant) {
            self.change(engine, above, AIR);
            self.shatter(engine, above, plant);
        }
    }

    fn place(&mut self, engine: &mut Engine, strike: Strike) {
        let kind = self.bag.kind();
        let cell =
            if land::is_plant(strike.kind) { strike.cell } else { strike.cell + strike.face };
        let before = self.volume.get(cell);
        let is_free = before == AIR || before == land::WATER || land::is_plant(before);
        let is_rooted = !land::is_plant(kind)
            || matches!(self.volume.get(cell - IVec3::Y), land::GRASS | land::DIRT);
        let is_solid = self.volume.kind(kind).is_some_and(|kind| kind.is_solid);
        if is_free && is_rooted && !(is_solid && self.occupies(engine, cell)) {
            self.change(engine, cell, kind);
            let place = self.volume.centre_of(cell);
            self.noises.set_down(&mut engine.audio, kind, place);
        }
    }

    /// Vrai si le joueur se tient, même en partie, dans la case.
    fn occupies(&self, engine: &Engine, cell: IVec3) -> bool {
        let Some(walker) = &engine.world[self.hero].walker else { return false };
        let feet = engine.world.place(self.hero).position;
        let half = f64::from(walker.radius);
        let low = feet - DVec3::new(half, -0.02, half);
        let high = feet + DVec3::new(half, f64::from(walker.height), half);
        let corner = cell.as_dvec3();
        corner.cmplt(high).all() && (corner + 1.0).cmpgt(low).all()
    }

    fn change(&mut self, engine: &mut Engine, cell: IVec3, kind: u8) {
        if self.volume.set(cell, kind) {
            self.rest = RHYTHM;
            self.diary.is_late = true;
            self.diary.next = self.diary.next.max(engine.clock.time() + 1.0);
        }
    }

    fn shatter(&mut self, engine: &mut Engine, cell: IVec3, kind: u8) {
        let place = self.volume.centre_of(cell);
        if let Some(effect) = self.chips.get(usize::from(kind) - 1) {
            engine.particles.burst(*effect, place, 40);
        }
        self.noises.dig(&mut engine.audio, kind, place);
    }

    fn take_off(&mut self, engine: &mut Engine) {
        self.eyes = None;
        self.flight = match self.flight {
            Some(place) => {
                let hero = &mut engine.world[self.hero];
                hero.transform.position = place - DVec3::Y * EYES;
                hero.walker = Some(legs());
                engine.world.snap(self.hero);
                None
            }
            None => {
                engine.world[self.hero].walker = None;
                Some(engine.camera.position)
            }
        };
    }

    /// Place la caméra dans les yeux du marcheur, ou fait avancer le vol.
    fn look(&mut self, engine: &mut Engine, elapsed: f32) {
        let gaze = self.gaze();
        let position = match &mut self.flight {
            Some(place) => {
                let wish = engine.input.direction();
                let climb = engine.input.axis(Key::ControlLeft, Key::Space);
                let boost = if engine.input.held(Key::ShiftLeft) { 5.0 } else { 1.0 };
                let way = gaze * Vec3::new(wish.x, 0.0, -wish.y) + Vec3::Y * climb;
                let next = *place + (way * FLYING * boost * elapsed).as_dvec3();
                if !self.volume.is_solid(self.volume.cell_at(next)) {
                    *place = next;
                }
                *place
            }
            None => {
                let feet = engine.world.shown(self.hero).position;
                let last = self.eyes.filter(|last| (last - feet.y).abs() < 1.2).unwrap_or(feet.y);
                let eyes = last + (feet.y - last) * f64::from(1.0 - (-elapsed * 18.0).exp());
                self.eyes = Some(eyes);
                DVec3::new(feet.x, eyes + EYES, feet.z)
            }
        };
        engine.camera = Camera { position, rotation: gaze, ..Camera::default() }.with_fov(70.0);
    }

    /// Cherche le bloc visé et en dessine les arêtes.
    fn aim(&mut self, engine: &mut Engine) {
        let (eye, gaze) = (engine.camera.position, self.gaze() * Vec3::NEG_Z);
        self.target = self.volume.raycast(eye, gaze, ARM, |kind| !kind.is_liquid());
        engine.dots.clear();
        let Some(strike) = self.target.filter(|_| self.shows_help || self.flight.is_none()) else {
            return;
        };
        const DOTS: i32 = 28;
        let centre = self.volume.centre_of(strike.cell);
        for (axis, along) in IVec3::AXES.into_iter().enumerate() {
            let sides = [IVec3::AXES[(axis + 1) % 3], IVec3::AXES[(axis + 2) % 3]];
            for corner in 0..4 {
                let edge = sides[0] * (corner % 2 * 2 - 1) + sides[1] * (corner / 2 * 2 - 1);
                engine.dots.extend((0..=DOTS).map(|dot| {
                    let share = f64::from(dot) / f64::from(DOTS) * 2.0 - 1.0;
                    let offset = edge.as_dvec3() + along.as_dvec3() * share;
                    FreeDot {
                        position: centre + offset * 0.504,
                        size: 0.016,
                        color: [14, 16, 20],
                        look: self.edge,
                        ..FreeDot::default()
                    }
                }));
            }
        }
    }

    fn draw_hud(&mut self, engine: &mut Engine) {
        let (ready, building) = engine.voxels().map_or((0, 0), Voxels::progress);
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
        let centre = hud.at(Anchor::Centre, 0.0);
        for (side, size) in [(Vec2::ZERO, 2.0), (Vec2::X * 5.0, 1.5), (Vec2::Y * 5.0, 1.5)] {
            for side in [side, -side] {
                hud.dot(centre + side, size, [255, 255, 255, 190], Shape::Round);
            }
        }
        self.bag.draw(hud, &self.volume);
        hud.text(Vec2::splat(8.0), HELP, &Style::default());
        let right = Style::default().anchored(Anchor::TopRight);
        let rate = self.pace.max(1.0e-4).recip();
        let (hour, minute) = (self.hour as u32, (self.hour.fract() * 60.0) as u32);
        let place = self.volume.cell_at(engine.camera.position);
        let mut text = format!(
            "{rate:.0} images/s\n{hour:02} h {minute:02}\n{} {} {}",
            place.x, place.y, place.z
        );
        if building > 0 {
            text += &format!("\n{ready} morceaux, {building} en route");
        }
        hud.text(hud.at(Anchor::TopRight, 8.0), &text, &right);
    }
}

fn capture(config: Config, file: &str, view: &[f32]) -> Result<(), Failure> {
    let mut play = Headless::<Islands>::start(Config { size: (1920, 1080), ..config })?;
    play.game.shows_help = view.is_empty();
    if let [x, y, z, yaw, pitch, rest @ ..] = view {
        play.game.take_off(&mut play.engine);
        play.game.flight = Some(Vec3::new(*x, *y, *z).as_dvec3());
        (play.game.yaw, play.game.pitch) = (*yaw, *pitch);
        play.game.hour = rest.first().copied().unwrap_or(play.game.hour);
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
    let settings = Settings { shadow_distance: 220.0, ..Settings::default() };
    let config = Config { title: "L'archipel - DotEngine".into(), settings, ..Config::default() };
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--capture", file, ref view @ ..] => {
            let view = view.iter().map(|text| text.parse()).collect::<Result<Vec<f32>, _>>()?;
            capture(config, file, &view)
        }
        ["--capture"] => capture(config, "blocs.png", &[]),
        _ => run::<Islands>(config),
    }
}
