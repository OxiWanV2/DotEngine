//! Une cour où l'on se promène, où tout se lance et se renverse.
//!
//! ```text
//! cargo run --release -p dot-engine --example cour
//! ```
//!
//! Avec `--capture image.png`, la démo joue quelques secondes sans fenêtre puis enregistre une image.
//! Avec `--capture son.wav`, elle enregistre ce qui s'est entendu.

mod decor;
mod noises;

use std::collections::VecDeque;
use std::f32::consts::{FRAC_PI_2, PI};
use std::time::Instant;

use decor::{DOMINO, LIFT, PLANK, Prop, WALL, YARD};
use dot_engine::prelude::*;
use dot_engine::render::Settings;
use noises::Noises;

const EYES: f64 = 1.62;
const WALKING: f32 = 3.6;
const RUNNING: f32 = 6.8;
const THROW: f32 = 13.0;
/// Objets lancés gardés dans la cour : les plus anciens disparaissent.
const MOST_THROWN: usize = 300;
const HELP: &str = "ZQSD ou flèches : marcher
Maj : courir   Espace : sauter
Clic gauche : lancer
Clic droit : attraper, lâcher
Molette : changer d'objet
F : ralenti   R : tout ranger
M : couper le son
Échap : menu   H : cacher l'aide";

struct Court {
    hero: ObjectId,
    lift: ObjectId,
    yaw: f32,
    pitch: f32,
    /// Hauteur des yeux, qui adoucit la montée des marches.
    eyes: Option<f64>,
    ammunition: [Prop; 3],
    choice: usize,
    domino: Prop,
    plank: Prop,
    placed: Vec<ObjectId>,
    thrown: VecDeque<ObjectId>,
    held: Option<ObjectId>,
    dust: EffectId,
    pollen: EffectId,
    noises: Noises,
    shows_help: bool,
    last: Instant,
    pace: f32,
}

impl Game for Court {
    fn start(engine: &mut Engine) -> Result<Self, Failure> {
        engine.environment.sun =
            Sun { direction: Vec3::new(0.62, 0.36, 0.42), size: 0.9, ..Sun::default() };
        engine.environment.fog = Fog { density: 0.006, falloff: 0.09, ..Fog::default() };
        engine.window.captures_mouse = true;

        let lift = build(engine)?;
        let boxed = decor::crate_model();
        let barrel = decor::barrel();
        let ammunition = [
            decor::prop(engine, "caisse", &boxed, Solid::cuboid(Vec3::splat(0.6)), 14.0)?,
            decor::prop(engine, "tonneau", &barrel, Solid::detailed(&barrel, 0.09), 25.0)?,
            {
                let solid = Solid { bounce: 0.25, ..Solid::ball(0.22) };
                decor::prop(engine, "boulet", &decor::ball(), solid, 60.0)?
            },
        ];
        let domino = decor::prop(engine, "domino", &decor::domino(), Solid::cuboid(DOMINO), 45.0)?;
        let plank = decor::prop(engine, "planche", &decor::plank(), Solid::cuboid(PLANK), 30.0)?;

        let walker = Walker { strength: 420.0, ..Walker::default() };
        let start = Transform::at(DVec3::new(0.0, 0.0, 9.5));
        let hero = Object { transform: start, ..Object::default() }.walker(walker);
        let soft = Material {
            name: "poussière".into(),
            translucency: 0.5,
            solid: false,
            ..Material::new("")
        };
        let dust = Effect {
            look: engine.renderer.add_look(&soft, Shape::Soft, 0.35)?,
            life: [0.5, 1.1],
            speed: [0.3, 1.6],
            area: 0.12,
            sizes: vec![0.05, 0.22, 0.3],
            colors: vec![[196, 180, 156]],
            pull: Vec3::Y * 0.25,
            drag: 2.6,
            ..Effect::default()
        };
        let glow = Material { emission: 5.0, ..soft.clone() };
        let pollen = Effect {
            look: engine.renderer.add_look(&glow, Shape::Round, 1.0)?,
            life: [4.0, 8.0],
            speed: [0.05, 0.25],
            area: 9.0,
            sizes: vec![0.0, 0.012, 0.012, 0.0],
            colors: vec![[255, 214, 140]],
            pull: Vec3::new(0.02, 0.012, 0.0),
            drag: 0.2,
            ..Effect::default()
        };
        let mut court = Self {
            hero: engine.world.spawn(hero),
            lift,
            yaw: 0.0,
            pitch: -0.06,
            eyes: None,
            ammunition,
            choice: 0,
            domino,
            plank,
            placed: Vec::new(),
            thrown: VecDeque::new(),
            held: None,
            dust: engine.particles.add(dust),
            pollen: engine.particles.add(pollen),
            noises: Noises::new(engine, lift),
            shows_help: true,
            last: Instant::now(),
            pace: 0.0,
        };
        court.tidy(engine);
        Ok(court)
    }

    fn step(&mut self, engine: &mut Engine) {
        let turn = Quat::from_rotation_y(self.yaw);
        let wish = engine.input.direction();
        let is_running = engine.input.held(Key::ShiftLeft) || engine.input.held(Pad::LeftStick);
        let speed = if is_running { RUNNING } else { WALKING };
        let wants_jump = engine.input.pressed(Key::Space) || engine.input.pressed(Pad::South);
        if let Some(walker) = &mut engine.world[self.hero].walker {
            walker.wish = turn * Vec3::new(wish.x, 0.0, -wish.y) * speed;
            if wants_jump && walker.jump(1.1) {
                self.noises.jump(&mut engine.audio);
            }
        }
        if engine.world[self.hero].transform.position.y < -30.0 {
            engine.world[self.hero].transform.position = DVec3::Z * 9.5;
        }

        // Le monte-charge attend en bas, monte, attend en haut, redescend.
        let phase = (engine.clock.time() / 14.0).fract() as f32;
        let rise = smooth((phase - 0.15) / 0.3) - smooth((phase - 0.65) / 0.3);
        engine.world[self.lift].transform.position.y = f64::from(LIFT.y * 0.5 + rise * WALL);

        if engine.input.pressed(Key::KeyR) {
            self.tidy(engine);
        }
        if engine.window.captures_mouse {
            self.handle(engine);
        }
        self.noises.step(engine, self.hero);
        let puffs: Vec<_> = engine.world.space.shocks().iter().copied().take(24).collect();
        for shock in puffs.iter().filter(|shock| shock.speed > 1.6) {
            engine.particles.burst(self.dust, shock.point, (shock.speed * 1.5).min(14.0) as u32);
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
        if engine.input.pressed(Key::KeyH) {
            self.shows_help = !self.shows_help;
        }
        if engine.input.pressed(Key::KeyF) {
            engine.clock.speed = if engine.clock.speed < 1.0 { 1.0 } else { 0.15 };
        }
        if engine.input.pressed(Key::KeyM) {
            engine.audio.volume = 1.0 - engine.audio.volume;
        }
        engine.audio.speed = engine.clock.speed.max(0.35);
        if engine.window.captures_mouse {
            let motion = engine.input.motion() * 0.0022
                - engine.input.stick(Side::Right) * Vec2::new(-1.0, 1.0) * elapsed * 2.8;
            self.yaw = (self.yaw - motion.x).rem_euclid(2.0 * PI);
            self.pitch = (self.pitch - motion.y).clamp(-1.5, 1.5);
        }
        let feet = engine.world.shown(self.hero).position;
        let last = self.eyes.filter(|last| (last - feet.y).abs() < 0.8).unwrap_or(feet.y);
        let eyes = last + (feet.y - last) * f64::from(1.0 - (-elapsed * 16.0).exp());
        self.eyes = Some(eyes);
        engine.camera = Camera {
            position: DVec3::new(feet.x, eyes + EYES, feet.z),
            rotation: self.gaze(),
            ..Camera::default()
        }
        .with_fov(68.0);
        engine.particles.stream(self.pollen, feet + DVec3::Y * 2.0, 22.0, elapsed.min(0.1));
        self.noises.frame(engine, self.lift);
        self.draw_hud(engine);
    }
}

impl Court {
    fn gaze(&self) -> Quat {
        Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(self.pitch)
    }

    fn head(&self, engine: &Engine) -> DVec3 {
        engine.world.place(self.hero).position + DVec3::Y * EYES
    }

    /// Remet les piles, les dominos et la bascule en place.
    fn tidy(&mut self, engine: &mut Engine) {
        self.held = None;
        for id in self.placed.drain(..).chain(self.thrown.drain(..)) {
            engine.world.remove(id);
        }
        let (boxed, barrel) = (&self.ammunition[0], &self.ammunition[1]);
        let mut objects = Vec::new();
        // Une pyramide sur la terrasse.
        for level in 0..5 {
            for column in 0..5 - level {
                for row in 0..2 {
                    let x = (f64::from(column) - f64::from(4 - level) * 0.5) * 0.64;
                    let y = 1.2 + 0.3 + f64::from(level) * 0.6;
                    objects.push(boxed.at(x, y, -9.2 - f64::from(row) * 0.64));
                }
            }
        }
        // Deux rangées de tonneaux, et quelques caisses isolées.
        for index in 0..6 {
            let (x, level) = (f64::from(index % 3) * 0.7, f64::from(index / 3));
            objects.push(barrel.at(-10.6 + x, 0.43 + level * 0.87, -3.0 + level * 0.02));
        }
        for (x, y, z) in [(4.6, 0.3, 6.6), (5.3, 0.3, 6.9), (4.9, 0.9, 6.7), (-4.2, 0.3, 7.6)] {
            objects.push(boxed.at(x, y, z));
        }
        // Des dominos en arc de cercle.
        for index in 0..24 {
            let turn = -0.25 * PI + index as f32 * 0.115;
            let place = Vec3::new(turn.cos() * 5.6 - 5.6, DOMINO.y * 0.5, turn.sin() * 5.6 + 1.2);
            let mut domino = self.domino.at(place.x.into(), place.y.into(), place.z.into());
            domino.transform.rotation = Quat::from_rotation_y(-turn);
            objects.push(domino);
        }
        // La bascule, avec une caisse à un bout.
        let mut plank = self.plank.at(7.2, 0.62, 0.0);
        plank.transform.rotation = Quat::from_rotation_z(-0.12);
        objects.push(plank);
        objects.push(boxed.at(8.9, 0.8, 0.0));
        for (index, object) in objects.iter_mut().enumerate() {
            let shade = 215 + (index * 37 % 41) as u8;
            object.tint = [shade, shade - 6, shade - 12];
        }
        self.placed = objects.into_iter().map(|object| engine.world.spawn(object)).collect();
    }

    /// Vise, attrape, porte et lance.
    fn handle(&mut self, engine: &mut Engine) {
        let wheel = engine.input.wheel();
        if wheel != 0.0 {
            let count = self.ammunition.len() as i32;
            self.choice = (self.choice as i32 - wheel.signum() as i32).rem_euclid(count) as usize;
        }
        self.held = self.held.filter(|id| engine.world.contains(*id));
        let forward = self.gaze() * Vec3::NEG_Z;
        let head = self.head(engine);
        if engine.input.pressed(Button::Right) {
            self.held = match self.held {
                Some(_) => None,
                None => self.aimed(engine),
            };
        }
        if let Some(id) = self.held {
            let goal = head + (forward * 1.7).as_dvec3();
            let gap = (goal - engine.world.place(id).position).as_vec3();
            if let Some(body) = &mut engine.world[id].body {
                body.velocity = (gap * 14.0).clamp_length_max(14.0);
                body.spin *= 0.85;
            }
            if gap.length() > 2.5 {
                self.held = None;
            }
        }
        if engine.input.pressed(Button::Left) {
            let momentum =
                engine.world[self.hero].walker.as_ref().map_or(Vec3::ZERO, |hero| hero.velocity);
            let velocity = forward * THROW + momentum;
            self.noises.throw(&mut engine.audio);
            if let Some(id) = self.held.take() {
                if let Some(body) = &mut engine.world[id].body {
                    body.velocity = velocity;
                }
                return;
            }
            // Au ras d'un mur, l'objet naît plus près au lieu de naître dedans.
            let filter = Filter::default();
            let free = engine.world.space.sweep(head, 0.35, forward * 1.1, &filter);
            let start = head + (forward * free.map_or(1.1, |hit| hit.distance)).as_dvec3();
            let mut object = self.ammunition[self.choice].at(start.x, start.y, start.z);
            object.transform.rotation = Quat::from_rotation_y(self.yaw);
            if let Some(body) = &mut object.body {
                body.velocity = velocity;
                body.spin = self.gaze() * Vec3::new(-3.0, 0.6, 0.0);
            }
            self.thrown.push_back(engine.world.spawn(object));
            if self.thrown.len() > MOST_THROWN
                && let Some(oldest) = self.thrown.pop_front()
            {
                engine.world.remove(oldest);
            }
        }
    }

    fn aimed(&self, engine: &Engine) -> Option<ObjectId> {
        let forward = self.gaze() * Vec3::NEG_Z;
        let hit = engine.world.raycast(self.head(engine), forward, 3.2, &Filter::default())?;
        hit.object.filter(|id| engine.world[*id].body.is_some())
    }

    fn draw_hud(&mut self, engine: &mut Engine) {
        let aimed = self.aimed(engine).is_some() && self.held.is_none();
        let (objects, drawn) = (engine.world.len(), engine.renderer.stats().drawn);
        let hud = &mut engine.hud;
        let centre = hud.at(Anchor::Centre, 0.0);
        if engine.window.captures_mouse {
            let (size, shape) = if aimed { (11.0, Shape::Ring) } else { (3.0, Shape::Round) };
            hud.dot(centre, size, [255, 255, 255, 210], shape);
        } else {
            let lines = [("Reprendre", -14.0), ("Tout ranger", 8.0), ("Quitter", 30.0)];
            let clicked = lines
                .map(|(label, y)| hud.button(&engine.input, centre + Vec2::Y * y, 110.0, label));
            if clicked[0] || clicked[1] {
                engine.window.captures_mouse = true;
            }
            if clicked[2] {
                engine.window.close();
            }
            if clicked[1] {
                self.tidy(engine);
            }
        }
        let hud = &mut engine.hud;
        let small = Style::default();
        let bottom = Style::default().anchored(Anchor::BottomLeft);
        let name = self.ammunition[self.choice].name;
        hud.text(hud.at(Anchor::BottomLeft, 8.0), &format!("Lancer : {name}"), &bottom);
        if self.shows_help {
            hud.text(Vec2::splat(8.0), HELP, &small);
        }
        let right = Style::default().anchored(Anchor::TopRight);
        let rate = self.pace.max(1.0e-4).recip();
        let text =
            format!("{rate:.0} images/s\n{objects} objets\n{:.1} M points", drawn as f32 / 1.0e6);
        hud.text(hud.at(Anchor::TopRight, 8.0), &text, &right);
    }
}

fn smooth(share: f32) -> f32 {
    let share = share.clamp(0.0, 1.0);
    share * share * (3.0 - 2.0 * share)
}

/// Pose ce qui ne bouge pas, et rend le monte-charge.
fn build(engine: &mut Engine) -> Result<ObjectId, Failure> {
    let place = |x: f64, y: f64, z: f64| Transform::at(DVec3::new(x, y, z));
    let hills = engine.add_model(&decor::hills())?;
    let relief = Solid::ground(0.3, decor::relief);
    engine.world.spawn(Object::new(hills, Transform::IDENTITY).solid(relief));
    let paving = engine.add_model(&decor::paving())?;
    // Les pavés dépassent de la surface qui les porte : on marche sur leur sommet.
    let relief = 0.055;
    let slab = Solid::cuboid(Vec3::new(YARD, 1.0, YARD));
    let slab = Solid { offset: Vec3::Y * (relief - 0.5), ..slab };
    let paved = Object::new(paving, place(0.0, f64::from(-relief), 0.0));
    engine.world.spawn(paved.solid(slab));

    let block = |engine: &mut Engine, size: Vec3, material: &str, coping: bool| {
        let model = engine.add_model(&decor::block(size, material, coping))?;
        Ok::<_, Failure>((model, Solid::cuboid(size)))
    };
    // Quatre murs, celui du sud percé d'un passage.
    let (half, thick) = (YARD * 0.5, 0.5);
    let whole = block(engine, Vec3::new(YARD, WALL, thick), "brique", true)?;
    let part = block(engine, Vec3::new(half - 1.6, WALL, thick), "brique", true)?;
    let height = f64::from(WALL * 0.5);
    let edge = f64::from(half);
    let side = f64::from((half + 1.6) * 0.5);
    let mut wall = |(model, solid): &(ModelId, Solid), at: Transform, turn: f32| {
        let object = Object::new(*model, at.rotated(Quat::from_rotation_y(turn)));
        engine.world.spawn(object.solid(solid.clone()));
    };
    wall(&whole, place(0.0, height, -edge), 0.0);
    wall(&whole, place(-edge, height, 0.0), FRAC_PI_2);
    wall(&whole, place(edge, height, 0.0), FRAC_PI_2);
    wall(&part, place(-side, height, edge), 0.0);
    wall(&part, place(side, height, edge), 0.0);

    // La terrasse et ses marches.
    let terrace = block(engine, Vec3::new(9.0, 1.2, 4.6), "roche", false)?;
    let stair = block(engine, Vec3::new(3.0, 0.3, 0.42), "roche", false)?;
    let mut put = |(model, solid): &(ModelId, Solid), at: Transform| {
        engine.world.spawn(Object::new(*model, at).solid(solid.clone()))
    };
    put(&terrace, place(0.0, 0.6, -10.4));
    for level in 0..3 {
        for under in 0..=level {
            let z = -7.9 + 0.42 * f64::from(2 - level);
            put(&stair, place(0.0, 0.15 + 0.3 * f64::from(under), z));
        }
    }

    let log = engine.add_model(&decor::log())?;
    let lying = Transform::at(DVec3::new(7.2, 0.28, 0.0));
    engine.world.spawn(Object::new(log, lying).solid(Solid::detailed(&decor::log(), 0.1)));

    let tree = engine.add_model(&decor::tree())?;
    let trunk = Solid::capsule(3.4, 0.27);
    engine.world.spawn(Object::new(tree, place(-9.0, 0.0, 6.5)).solid(trunk));
    for index in 0..40 {
        let turn = index as f32 * 2.399;
        let reach = 21.0 + 46.0 * (index as f32 / 40.0);
        let spot = DVec2::new(f64::from(turn.cos() * reach), f64::from(turn.sin() * reach));
        let scale = 0.9 + 0.7 * ((index * 7) % 10) as f32 / 10.0;
        let at = place(spot.x, decor::relief(spot) - 0.05, spot.y).scaled(scale);
        engine.world.spawn(Object::new(tree, at.rotated(Quat::from_rotation_y(turn * 3.0))));
    }

    let lantern = engine.add_model(&decor::lantern())?;
    let lamp = Lamp {
        position: DVec3::new(0.4, 2.1, 0.0),
        color: Vec3::new(1.0, 0.62, 0.3),
        intensity: 5.0,
        reach: 9.0,
        ..Lamp::default()
    };
    for (x, z, turn) in
        [(-3.6, -7.6, 0.0), (3.6, -7.6, PI), (-2.2, 12.0, PI), (2.2, 12.0, 0.0), (11.6, -4.0, PI)]
    {
        let post = Object::new(lantern, place(x, 0.0, z).rotated(Quat::from_rotation_y(turn)));
        let solid = Solid { offset: Vec3::Y * 1.25, ..Solid::cuboid(Vec3::new(0.12, 2.5, 0.12)) };
        engine.world.spawn(Object { lamp: Some(lamp), ..post }.solid(solid));
    }

    let lift = engine.add_model(&decor::lift())?;
    let lift = Object::new(lift, place(10.8, f64::from(LIFT.y * 0.5), -10.8));
    Ok(engine.world.spawn(lift.solid(Solid::cuboid(LIFT))))
}

fn main() -> Result<(), Failure> {
    let settings = Settings { shadow_distance: 70.0, ..Settings::default() };
    let config = Config { title: "La cour - DotEngine".into(), settings, ..Config::default() };
    let mut arguments = std::env::args().skip(1);
    if arguments.next().as_deref() != Some("--capture") {
        return run::<Court>(config);
    }
    let file = arguments.next().unwrap_or_else(|| "cour.png".into());
    let mut play = Headless::<Court>::start(Config { size: (1920, 1080), ..config })?;
    play.engine.audio.record();
    play.play(1.0);
    for _ in 0..3 {
        play.engine.input.press(Button::Left);
        play.play(0.1);
        play.engine.input.release(Button::Left);
        play.play(0.35);
    }
    if file.ends_with(".wav") {
        play.play(3.0);
        std::fs::write(&file, play.engine.audio.take_recording().to_wav())?;
    } else {
        play.shoot()?.save(&file)?;
    }
    println!("{file} : {} objets, {:?}", play.engine.world.len(), play.engine.renderer.stats());
    Ok(())
}
