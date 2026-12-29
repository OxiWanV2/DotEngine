//! Luciole, un jeu de plateforme en 2D : une nuit sans lumière, et des lucioles à ramener.
//!
//! ```text
//! cargo run --release -p dot-engine --example luciole
//! ```
//!
//! Avec `--capture image.png`, la démo enregistre une image sans ouvrir de fenêtre. On peut choisir
//! l'endroit : `--capture image.png x y`.
//! Avec `--capture son.wav`, elle enregistre ce qui s'est entendu.

mod art;
mod level;
mod noises;

use std::f32::consts::{PI, TAU};
use std::time::Instant;

use dot_engine::core::rng::{hash, unit};
use dot_engine::prelude::*;
use dot_engine::render::{FreeDot, Look, Settings};
use dot_engine::text_model;
use level::{Level, RAFT, RAFTS};
use noises::Noises;

/// Hauteur visible, en cases.
const VIEW: f32 = 12.5;
const SPEED: f32 = 6.6;
const JUMP: f32 = 2.75;
const RISING: f32 = 30.0;
const FALLING: f32 = 42.0;
/// Temps pendant lequel un saut demandé trop tôt reste valable.
const EAGER: f32 = 0.12;
const SPRING: f32 = 18.5;
/// Lucioles qu'il faut à l'arbre pour s'éveiller.
const NEEDED: usize = 22;
/// Couche des passerelles que le héros traverse.
const GHOST: u32 = 1 << 8;
const HELP: &str = "Q D ou flèches : marcher
Espace : sauter, plus haut en gardant appuyé
S ou bas : descendre d'une passerelle
Échap : pause   M : couper le son   H : cacher ce texte";

#[derive(Clone, Copy, PartialEq)]
enum Flight {
    Wild,
    /// Suit le héros, à son rang dans l'essaim.
    Following(usize),
    /// Posée dans le grand arbre.
    Landed(Vec3),
}

struct Firefly {
    id: ObjectId,
    home: DVec3,
    velocity: Vec3,
    flight: Flight,
}

struct Lantern {
    id: ObjectId,
    place: DVec3,
    is_lit: bool,
}

struct Shade {
    id: ObjectId,
    heading: f32,
    is_alive: bool,
}

struct Plank {
    id: ObjectId,
    top: f64,
    x: f64,
    is_ghost: bool,
}

struct Looks {
    core: Look,
    halo: Look,
}

struct Effects {
    dust: EffectId,
    shards: EffectId,
    sparks: EffectId,
    night: EffectId,
    motes: EffectId,
}

struct Night {
    level: Level,
    hero: ObjectId,
    sprite: ObjectId,
    sprites: [ModelId; 2],
    looks_left: bool,
    /// Temps restant à un saut demandé.
    eager: f32,
    /// Lancé par un champignon : il monte sans que l'on tienne le saut.
    is_sprung: bool,
    /// Temps restant avant de revenir à la dernière lanterne.
    lost: f32,
    gait: f32,
    sway: f32,
    start: DVec3,
    fireflies: Vec<Firefly>,
    lanterns: Vec<Lantern>,
    lantern_lit: ModelId,
    shades: Vec<Shade>,
    planks: Vec<Plank>,
    mushrooms: Vec<(ObjectId, f32)>,
    rafts: Vec<ObjectId>,
    crates: Vec<(ObjectId, DVec3)>,
    tree: ObjectId,
    perches: Vec<Vec3>,
    /// Instant de l'éveil de l'arbre, et durée de la partie.
    dawn: Option<f64>,
    vistas: Vec<(ObjectId, f32)>,
    view: Vec2,
    lead: f32,
    shake: f32,
    looks: Looks,
    effects: Effects,
    noises: Noises,
    shows_help: bool,
    last: Instant,
}

impl Game for Night {
    fn start(engine: &mut Engine) -> Result<Self, Failure> {
        let level = Level::read();
        set_mood(engine);
        let ground = engine.add_model(&art::earth(&level))?;
        engine.world.spawn(Object::new(ground, Transform::IDENTITY).solid(level.solid()));
        for model in [art::grass(&level), art::brambles(&level)] {
            let model = engine.add_model(&model)?;
            engine.world.spawn(Object::new(model, Transform::IDENTITY).shadowless());
        }
        let mut vistas = Vec::new();
        for (index, vista) in art::VISTAS.iter().enumerate() {
            let width = level.width as f32 * (1.0 - vista.follow) + 26.0;
            let model = engine.add_model(&vista.draw(width, index as u32))?;
            let place = Transform::at(DVec3::Z * f64::from(vista.depth));
            vistas.push((engine.world.spawn(Object::new(model, place).shadowless()), vista.follow));
        }
        let sky = engine.add_model(&art::sky())?;
        let sky = Object::new(sky, Transform::at(DVec3::Z * -40.0)).shadowless();
        vistas.push((engine.world.spawn(sky), 1.0));

        let start = level.places('@').first().copied().ok_or("carte sans départ")?;
        let sprites = [engine.add_model(&art::hero(false))?, engine.add_model(&art::hero(true))?];
        let walker = Walker {
            radius: 0.36,
            height: 1.0,
            stair: 0.2,
            gravity: RISING,
            grip: 70.0,
            steering: 45.0,
            filter: Filter { layers: !GHOST, ..Filter::default() },
            ..Walker::default()
        };
        let hero = Object { transform: Transform::at(start), ..Object::default() }.walker(walker);
        let hero = engine.world.spawn(hero);
        let sprite = Object::new(sprites[0], Transform::at(DVec3::Z * 0.15));
        let sprite = engine.world.spawn_in(hero, sprite);

        let (tree, perches) = art::great_tree();
        let tree = engine.add_model(&tree)?;
        let place = level.places('A').first().copied().ok_or("carte sans arbre")?;
        let tree = Object::new(tree, Transform::at(place - DVec3::new(0.0, 0.1, 0.9)));
        let lantern_lit = engine.add_model(&art::lantern(true))?;
        let mut night = Self {
            hero,
            sprite,
            sprites,
            looks_left: false,
            eager: 0.0,
            is_sprung: false,
            lost: 0.0,
            gait: 0.0,
            sway: 0.0,
            start,
            fireflies: Vec::new(),
            lanterns: Vec::new(),
            lantern_lit,
            shades: Vec::new(),
            planks: Vec::new(),
            mushrooms: Vec::new(),
            rafts: Vec::new(),
            crates: Vec::new(),
            tree: engine.world.spawn(tree.tinted([112, 126, 168])),
            perches,
            dawn: None,
            vistas,
            view: start.truncate().as_vec2(),
            lead: 0.0,
            shake: 0.0,
            looks: looks(engine)?,
            effects: effects(engine)?,
            noises: Noises::new(engine),
            shows_help: true,
            last: Instant::now(),
            level,
        };
        night.populate(engine)?;
        night.frame_view(engine, 1.0);
        engine.cut();
        Ok(night)
    }

    fn step(&mut self, engine: &mut Engine) {
        let delta = engine.clock.delta();
        self.move_rafts(engine);
        if self.lost > 0.0 {
            self.lost -= delta;
            if self.lost <= 0.0 {
                self.come_back(engine);
            }
        } else {
            self.lead_hero(engine, delta);
            self.meet(engine);
        }
        self.pose_hero(engine, delta);
        self.move_shades(engine, delta);
        self.fly(engine, delta);
        self.frame_view(engine, delta);
    }

    fn frame(&mut self, engine: &mut Engine) {
        let elapsed = self.last.elapsed().as_secs_f32().min(0.1);
        self.last = Instant::now();
        if engine.input.pressed(Key::Escape) || engine.input.pressed(Pad::Start) {
            engine.clock.speed = 1.0 - engine.clock.speed;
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
        if engine.clock.speed > 0.0 {
            let life = self.followers() as f32 / NEEDED as f32;
            let life = if self.dawn.is_some() { 1.0 } else { life };
            self.noises.sing(&mut engine.audio, engine.clock.time(), life);
            let around = engine.camera.position;
            engine.particles.stream(self.effects.motes, around, 14.0, elapsed);
        }
        self.draw_lights(engine);
        self.draw_hud(engine);
    }
}

/// Une nuit bleue : la lune éclaire de trois quarts, les lampes font le reste.
fn set_mood(engine: &mut Engine) {
    engine.environment = Environment {
        sun: Sun {
            direction: Vec3::new(0.5, 0.62, 0.9),
            color: Vec3::new(0.55, 0.72, 1.0),
            intensity: 0.5,
            size: 2.0,
            shadows: true,
        },
        ambient: 7.0,
        occlusion: 0.0,
        ..Environment::plain(Vec3::new(0.004, 0.006, 0.019))
    };
    engine.grade =
        Grade { adaptation: 0.0, bloom: 0.1, vignette: 0.25, saturation: 1.08, ..Grade::default() };
}

fn looks(engine: &mut Engine) -> Result<Looks, Failure> {
    let light =
        |emission| Material { lit: false, solid: false, emission, ..Material::new("luciole") };
    Ok(Looks {
        core: engine.renderer.add_look(&light(7.0), Shape::Round, 1.0)?,
        halo: engine.renderer.add_look(&light(0.6), Shape::Soft, 0.16)?,
    })
}

fn effects(engine: &mut Engine) -> Result<Effects, Failure> {
    let soft = Material { solid: false, ..Material::new("éclats") };
    let bright = Material { lit: false, emission: 3.0, ..soft.clone() };
    let matte = engine.renderer.add_look(&soft, Shape::Round, 1.0)?;
    let glow = engine.renderer.add_look(&bright, Shape::Round, 1.0)?;
    let burst = Effect { look: matte, area: 0.25, ..Effect::default() };
    let dust = Effect {
        life: [0.25, 0.5],
        speed: [0.4, 1.8],
        axis: Vec3::Y,
        spread: 80.0,
        area: 0.12,
        sizes: vec![0.12, 0.08, 0.0],
        colors: vec![[122, 176, 140], [74, 96, 110]],
        pull: Vec3::NEG_Y * 2.0,
        drag: 2.5,
        ..burst.clone()
    };
    let shards = Effect {
        life: [0.5, 1.0],
        speed: [2.0, 7.0],
        sizes: vec![0.12, 0.1, 0.0],
        colors: vec![[255, 222, 184], [146, 100, 204], [92, 62, 148]],
        pull: Vec3::NEG_Y * 9.0,
        ..burst.clone()
    };
    let sparks = Effect {
        look: glow,
        life: [0.3, 0.8],
        speed: [0.8, 3.4],
        sizes: vec![0.09, 0.05, 0.0],
        colors: vec![[255, 240, 170], [255, 180, 80]],
        pull: Vec3::Y * 1.2,
        drag: 3.0,
        ..burst.clone()
    };
    let night = Effect {
        colors: vec![[90, 60, 150], [30, 20, 60]],
        pull: Vec3::Y * 2.0,
        drag: 3.0,
        ..shards.clone()
    };
    let motes = Effect {
        look: glow,
        life: [3.0, 6.0],
        speed: [0.05, 0.4],
        area: 11.0,
        sizes: vec![0.0, 0.035, 0.035, 0.0],
        colors: vec![[120, 190, 230]],
        pull: Vec3::new(0.05, 0.03, 0.0),
        drag: 0.2,
        ..burst
    };
    let mut add = |effect| engine.particles.add(effect);
    Ok(Effects {
        dust: add(dust),
        shards: add(shards),
        sparks: add(sparks),
        night: add(night),
        motes: add(motes),
    })
}

impl Night {
    /// Pose tout ce que la carte marque d'une lettre.
    fn populate(&mut self, engine: &mut Engine) -> Result<(), Failure> {
        for (index, place) in self.level.places('=').into_iter().enumerate() {
            let model = engine.add_model(&art::plank(index as u32))?;
            let top = place + DVec3::Y;
            let solid =
                Solid { offset: Vec3::NEG_Y * 0.15, ..Solid::cuboid(Vec3::new(1.0, 0.3, 1.0)) };
            let id = engine.world.spawn(Object::new(model, Transform::at(top)).solid(solid));
            self.planks.push(Plank { id, top: top.y, x: top.x, is_ghost: false });
        }
        let raft = engine.add_model(&art::raft())?;
        for (from, _, _) in RAFTS {
            let place = Transform::at(from.extend(0.0).as_dvec3());
            self.rafts
                .push(engine.world.spawn(Object::new(raft, place).solid(Solid::cuboid(RAFT))));
        }
        let mushroom = engine.add_model(&art::mushroom())?;
        for place in self.level.places('M') {
            self.mushrooms
                .push((engine.world.spawn(Object::new(mushroom, Transform::at(place))), 1.0));
        }
        let boxed = engine.add_model(&art::crate_model())?;
        for place in self.level.places('C') {
            let place = place + DVec3::Y * 0.5;
            let body = Body { is_flat: true, mass: 12.0, ..Body::default() };
            let solid = Solid::cuboid(Vec3::new(0.96, 0.96, 0.96));
            let object = Object::new(boxed, Transform::at(place)).solid(solid).body(body);
            self.crates.push((engine.world.spawn(object), place));
        }
        let shade = engine.add_model(&art::shade())?;
        for place in self.level.places('S') {
            let id = engine.world.spawn(Object::new(shade, Transform::at(place + DVec3::Z * 0.1)));
            self.shades.push(Shade { id, heading: -1.0, is_alive: true });
        }
        let dark = engine.add_model(&art::lantern(false))?;
        for place in self.level.places('L') {
            let id = engine.world.spawn(Object::new(dark, Transform::at(place - DVec3::Z * 0.4)));
            self.lanterns.push(Lantern { id, place, is_lit: false });
        }
        for place in self.level.places('o') {
            let home = place + DVec3::new(0.0, 0.6, 0.4);
            let lamp = Lamp {
                position: DVec3::Z * 0.5,
                color: Vec3::new(1.0, 0.8, 0.42),
                intensity: 0.9,
                reach: 3.4,
                ..Lamp::default()
            };
            let object = Object { transform: Transform::at(home), ..Object::default() };
            let id = engine.world.spawn(Object { lamp: Some(lamp), ..object });
            self.fireflies.push(Firefly { id, home, velocity: Vec3::ZERO, flight: Flight::Wild });
        }
        let first = self.start + DVec3::new(3.0, 2.7, -0.6);
        for (text, shift) in
            [("← →  marcher", DVec3::ZERO), ("espace  sauter", DVec3::new(9.5, 0.4, 0.0))]
        {
            let mut sign = text_model(text, 0.1, [150, 200, 230, 255], Shape::Round);
            sign.materials[0].lit = false;
            let sign = engine.add_model(&sign)?;
            engine.world.spawn(Object::new(sign, Transform::at(first + shift)).shadowless());
        }
        Ok(())
    }

    fn followers(&self) -> usize {
        self.fireflies.iter().filter(|fly| matches!(fly.flight, Flight::Following(_))).count()
    }

    fn lead_hero(&mut self, engine: &mut Engine, delta: f32) {
        let input = &engine.input;
        let wish = input.direction();
        let jumps = [Key::Space, Key::ArrowUp, Key::KeyW];
        let asks = jumps.iter().any(|key| input.pressed(*key)) || input.pressed(Pad::South);
        let holds = jumps.iter().any(|key| input.held(*key)) || input.held(Pad::South);
        self.eager = if asks { EAGER } else { self.eager - delta };
        self.set_planks(engine, wish.y < -0.5);
        let is_over = self.dawn.is_some();
        let hero = &mut engine.world[self.hero];
        // Le jeu se passe dans un plan.
        hero.transform.position.z = 0.0;
        let feet = hero.transform.position;
        let Some(walker) = &mut hero.walker else { return };
        walker.wish = Vec3::X * if is_over { 0.0 } else { wish.x * SPEED };
        if walker.wish.x.abs() > 0.5 {
            self.looks_left = walker.wish.x < 0.0;
        }
        let is_rising = walker.velocity.y > 0.0;
        self.is_sprung &= is_rising;
        // Un appui bref donne un petit saut.
        walker.gravity = match (is_rising, holds || self.is_sprung) {
            (true, true) => RISING,
            (true, false) => RISING * 2.2,
            _ => FALLING,
        };
        if self.eager > 0.0 && !is_over {
            walker.gravity = RISING;
            if walker.jump(JUMP) {
                self.eager = 0.0;
                self.noises.jump(&mut engine.audio);
                engine.particles.burst(self.effects.dust, feet, 8);
            }
        }
        let walker = walker.clone();
        let was_falling = walker.velocity.y < -9.0;
        self.noises.step(&mut engine.audio, &walker, delta);
        if was_falling && walker.is_grounded() {
            engine.particles.burst(self.effects.dust, feet, 14);
        }
        for (id, bounce) in &mut self.mushrooms {
            let cap = engine.world.place(*id).position;
            let gap = feet - cap;
            let falls = walker.velocity.y < 0.5 && (0.3..1.1).contains(&gap.y);
            if falls && gap.x.abs() < 0.95 {
                *bounce = 0.6;
                if let Some(walker) = &mut engine.world[self.hero].walker {
                    walker.velocity.y = SPRING;
                    walker.gravity = RISING;
                    self.is_sprung = true;
                }
                self.noises.bounce(&mut engine.audio);
                engine.particles.burst(self.effects.sparks, cap + DVec3::Y * 0.9, 10);
            }
            if (*bounce - 1.0).abs() > 1.0e-3 {
                *bounce += (1.0 - *bounce) * 0.2;
                engine.world[*id].transform.scale = *bounce;
            }
        }
        if feet.y < -2.0 {
            self.lose(engine);
        }
    }

    /// Une passerelle ne porte que ce qui arrive par le dessus.
    fn set_planks(&mut self, engine: &mut Engine, wants_down: bool) {
        let feet = engine.world.place(self.hero).position;
        for plank in &mut self.planks {
            let is_near = (feet.x - plank.x).abs() < 4.0;
            let is_ghost = is_near && (wants_down || feet.y < plank.top - 0.06);
            if is_ghost != plank.is_ghost {
                plank.is_ghost = is_ghost;
                if let Some(solid) = &mut engine.world[plank.id].solid {
                    solid.layers = if is_ghost { GHOST } else { 1 };
                }
            }
        }
    }

    /// Ce que le héros touche : lucioles, lanternes, ronces, ombres et l'arbre.
    fn meet(&mut self, engine: &mut Engine) {
        let feet = engine.world.place(self.hero).position;
        let heart = feet + DVec3::Y * 0.5;
        let mut count = self.followers();
        for fly in self.fireflies.iter_mut().filter(|fly| fly.flight == Flight::Wild) {
            if engine.world.place(fly.id).position.truncate().distance(heart.truncate()) < 0.95 {
                fly.flight = Flight::Following(count);
                self.noises.catch(&mut engine.audio, count);
                engine.particles.burst(
                    self.effects.sparks,
                    engine.world.place(fly.id).position,
                    14,
                );
                count += 1;
            }
        }
        for lantern in self.lanterns.iter_mut().filter(|lantern| !lantern.is_lit) {
            if lantern.place.distance(feet) < 1.2 {
                lantern.is_lit = true;
                self.start = lantern.place;
                let object = &mut engine.world[lantern.id];
                object.model = Some(self.lantern_lit);
                object.lamp = Some(Lamp {
                    position: art::BELL.as_dvec3() + DVec3::new(0.0, -0.2, 1.4),
                    color: Vec3::new(1.0, 0.66, 0.3),
                    intensity: 3.2,
                    reach: 8.0,
                    ..Lamp::default()
                });
                self.noises.glow(&mut engine.audio);
                let bell = lantern.place + art::BELL.as_dvec3();
                engine.particles.burst(self.effects.sparks, bell, 60);
            }
        }
        let cell = (heart.x.floor() as i32, (feet.y + 0.3).floor() as i32);
        let is_pricked = self.level.at(cell.0, cell.1) == '^' && feet.y.fract() < 0.6;
        if is_pricked || self.face_shades(engine, feet) {
            self.lose(engine);
        }
        let tree = engine.world.place(self.tree).position;
        if self.dawn.is_none()
            && count >= NEEDED
            && (feet.x - tree.x).abs() < 4.0
            && feet.y > tree.y - 0.5
        {
            self.dawn = Some(engine.clock.time());
            for (fly, perch) in self.fireflies.iter_mut().zip(&self.perches) {
                if fly.flight != Flight::Wild {
                    fly.flight = Flight::Landed(*perch);
                }
            }
            self.noises.glow(&mut engine.audio);
        }
    }

    /// Fait éclater les ombres piétinées. Rend vrai si l'une d'elles a saisi le héros.
    fn face_shades(&mut self, engine: &mut Engine, feet: DVec3) -> bool {
        for shade in self.shades.iter_mut().filter(|shade| shade.is_alive) {
            let place = engine.world.place(shade.id).position;
            let gap = feet - place;
            if gap.x.abs() > 0.75 || !(-0.8..0.85).contains(&gap.y) {
                continue;
            }
            let Some(walker) = &mut engine.world[self.hero].walker else { continue };
            if walker.velocity.y > -1.0 || gap.y < 0.25 {
                return true;
            }
            walker.velocity.y = 11.0;
            shade.is_alive = false;
            engine.world[shade.id].visible = false;
            self.noises.pop(&mut engine.audio);
            engine.particles.burst(self.effects.night, place + DVec3::Y * 0.4, 60);
        }
        false
    }

    fn lose(&mut self, engine: &mut Engine) {
        self.lost = 0.8;
        self.shake = 0.35;
        let hero = &mut engine.world[self.hero];
        let place = hero.transform.position;
        hero.walker = hero.walker.take().map(|walker| Walker {
            velocity: Vec3::ZERO,
            wish: Vec3::ZERO,
            gravity: 0.0,
            ..walker
        });
        engine.world[self.sprite].visible = false;
        self.noises.sigh(&mut engine.audio);
        engine.particles.burst(self.effects.shards, place + DVec3::Y * 0.5, 90);
    }

    fn come_back(&mut self, engine: &mut Engine) {
        engine.world[self.hero].transform.position = self.start;
        engine.world[self.sprite].visible = true;
        engine.world.snap(self.hero);
        for (id, home) in &self.crates {
            engine.world[*id].transform = Transform::at(*home);
            engine.world[*id].body = Some(Body { is_flat: true, mass: 12.0, ..Body::default() });
        }
        for shade in &mut self.shades {
            shade.is_alive = true;
            engine.world[shade.id].visible = true;
        }
    }

    fn move_rafts(&mut self, engine: &mut Engine) {
        for (id, (from, to, period)) in self.rafts.iter().zip(RAFTS) {
            let turn = (engine.clock.time() / f64::from(period)).fract() as f32 * TAU;
            // Un sinus écrêté : le radeau s'attarde à chaque bout.
            let share = (0.5 - 0.65 * turn.cos()).clamp(0.0, 1.0);
            engine.world[*id].transform.position = from.lerp(to, share).extend(0.0).as_dvec3();
        }
    }

    fn move_shades(&mut self, engine: &mut Engine, delta: f32) {
        for shade in self.shades.iter_mut().filter(|shade| shade.is_alive) {
            let place = engine.world.place(shade.id).position;
            let ahead = (
                (place.x + f64::from(shade.heading) * 0.55).floor() as i32,
                place.y.round() as i32,
            );
            let is_blocked = self.level.is_earth(ahead.0, ahead.1)
                || self.level.at(ahead.0, ahead.1) == 'M'
                || !self.level.is_earth(ahead.0, ahead.1 - 1);
            if is_blocked {
                shade.heading = -shade.heading;
            }
            let transform = &mut engine.world[shade.id].transform;
            transform.position.x += f64::from(shade.heading * 1.5 * delta);
            let wobble = (place.x as f32 * 5.0).sin();
            transform.rotation = Quat::from_rotation_z(wobble * 0.09);
        }
    }

    /// Anime le héros d'après sa vitesse : pieds, corps, antenne et paupières.
    fn pose_hero(&mut self, engine: &mut Engine, delta: f32) {
        let time = engine.clock.time() as f32;
        let Some(walker) = &engine.world[self.hero].walker else { return };
        let (velocity, is_grounded) = (walker.velocity, walker.is_grounded());
        self.gait += velocity.x.abs() * delta * 5.2;
        self.sway += (velocity.x * 0.05 + velocity.y * 0.02 - self.sway) * 0.15;
        let pace = (velocity.x.abs() / SPEED).min(1.0);
        let side = if self.looks_left { -1.0 } else { 1.0 };
        let lift = |shift: f32| (self.gait + shift).sin();
        let foot = |shift: f32| {
            let (stride, rise) = if is_grounded {
                (lift(shift) * 0.13 * pace, (lift(shift + 1.57) * 0.12 * pace).max(0.0))
            } else {
                (if shift > 0.0 { -0.1 } else { 0.06 }, -0.03)
            };
            Joint {
                translation: Vec3::new(stride * side, rise, 0.0),
                rotation: Quat::from_rotation_z(stride * side * -2.0),
                scale: 1.0,
            }
        };
        let breath = if pace > 0.1 { lift(0.0).abs() * 0.05 } else { (time * 2.6).sin() * 0.012 };
        let lean = (velocity.x * -0.022).clamp(-0.2, 0.2);
        let blinks = (time * 0.31).fract() < 0.035;
        let still = Joint { translation: Vec3::ZERO, rotation: Quat::IDENTITY, scale: 1.0 };
        let body =
            Joint { translation: Vec3::Y * breath, rotation: Quat::from_rotation_z(lean), ..still };
        let antenna = Joint { rotation: Quat::from_rotation_z(self.sway), ..still };
        let eyes = Joint { scale: if blinks { 0.25 } else { 1.0 }, ..still };
        let model = self.sprites[usize::from(self.looks_left)];
        let object = &mut engine.world[self.sprite];
        object.model = Some(model);
        object.lamp = Some(Lamp {
            position: DVec3::new(f64::from(art::BULB.x * side), 1.2, 1.3),
            color: Vec3::new(1.0, 0.86, 0.55),
            intensity: 1.5,
            reach: 5.5,
            ..Lamp::default()
        });
        for (group, joint) in [body, eyes, foot(0.0), foot(PI), antenna].into_iter().enumerate() {
            object.animator.adjust(group as u16 + 1, joint);
        }
    }

    fn fly(&mut self, engine: &mut Engine, delta: f32) {
        let time = engine.clock.time() as f32;
        let hero = engine.world.place(self.hero).position + DVec3::new(0.0, 0.9, 0.4);
        let tree = engine.world.place(self.tree).position;
        let crowd = (self.followers() as f32).max(1.0).sqrt();
        for (index, fly) in self.fireflies.iter_mut().enumerate() {
            let phase = unit(hash(index as u32)) * TAU;
            let wander =
                Vec3::new((time * 1.3 + phase).sin(), (time * 1.7 + phase * 2.0).cos(), 0.0);
            let (goal, pull) = match fly.flight {
                Flight::Wild => (fly.home + (wander * 0.16).as_dvec3(), 9.0),
                Flight::Following(rank) => {
                    let turn = time * 0.9 + rank as f32 * 2.4;
                    let ring = 0.7 + 0.17 * (rank as f32).sqrt() * 1.6;
                    let swarm = Vec3::new(turn.cos() * ring, turn.sin() * ring * 0.55, 0.0);
                    (hero + (swarm + wander * 0.1).as_dvec3(), 14.0 / (1.0 + rank as f32 * 0.05))
                }
                Flight::Landed(perch) => (tree + (perch + wander * 0.08).as_dvec3(), 3.0),
            };
            let place = engine.world.place(fly.id).position;
            let gap = (goal - place).as_vec3().clamp_length_max(6.0);
            fly.velocity += (gap * pull - fly.velocity * 5.0) * delta;
            let object = &mut engine.world[fly.id];
            object.transform.position += (fly.velocity * delta).as_dvec3();
            if let Some(lamp) = &mut object.lamp {
                // Un essaim n'éblouit pas : chacune éclaire moins quand elles sont nombreuses.
                (lamp.intensity, lamp.reach) = match fly.flight {
                    Flight::Wild => (0.9, 3.4),
                    Flight::Following(_) => (0.9 / crowd, 3.4),
                    Flight::Landed(_) => (0.8, 5.0),
                };
            }
        }
        if let Some(dawn) = self.dawn {
            let share = ((engine.clock.time() - dawn) as f32 / 3.0).clamp(0.0, 1.0);
            let light = |from: f32| (from + (255.0 - from) * share) as u8;
            engine.world[self.tree].tint = [light(112.0), light(126.0), light(168.0)];
            if share < 1.0 {
                let spot = tree + DVec3::new(0.0, 8.0, 0.8);
                engine.particles.stream(self.effects.sparks, spot, 90.0, delta);
            }
        }
    }

    /// Suit le héros en regardant un peu devant lui, sans sortir de la carte.
    fn frame_view(&mut self, engine: &mut Engine, delta: f32) {
        let hero = engine.world.place(self.hero).position.truncate().as_vec2();
        let ahead = if self.looks_left { -1.8 } else { 1.8 };
        let ease = |rate: f32| 1.0 - (-delta * rate).exp();
        self.lead += (ahead - self.lead) * ease(1.6);
        let size = engine.window.size();
        let half = Vec2::new(VIEW * size.x / size.y.max(1.0), VIEW) * 0.5;
        let high = if self.dawn.is_some() { 4.6 } else { 2.5 };
        let goal = hero + Vec2::new(self.lead, high);
        self.view.x += (goal.x - self.view.x) * ease(7.0);
        self.view.y += (goal.y - self.view.y) * ease(3.5);
        // Une chute rapide ne sort jamais le héros de l'image.
        self.view.y = self.view.y.clamp(hero.y - half.y * 0.55, hero.y + half.y * 0.6);
        let edge = Vec2::new(self.level.width as f32, self.level.height as f32 + 4.0);
        let low = half.min(edge * 0.5);
        self.view = self.view.clamp(low, edge - low);
        self.shake = (self.shake - delta).max(0.0);
        let time = engine.clock.time() as f32;
        let jolt = Vec2::new((time * 71.0).sin(), (time * 53.0).cos()) * self.shake * 0.35;
        engine.camera = Camera::flat(self.view + jolt, VIEW);
        for (id, follow) in &self.vistas {
            let place = &mut engine.world[*id].transform.position;
            let low = if *follow < 1.0 { half } else { Vec2::ZERO };
            place.x = f64::from((self.view.x - low.x) * follow);
            // En hauteur, la forêt suit presque la caméra : elle ne disparaît jamais sous le sol.
            place.y = f64::from((self.view.y - low.y) * (1.0 - (1.0 - follow) * 0.3));
        }
    }

    /// Le cœur et le halo de chaque luciole.
    fn draw_lights(&self, engine: &mut Engine) {
        let time = engine.clock.time() as f32;
        engine.dots.clear();
        for (index, fly) in self.fireflies.iter().enumerate() {
            let phase = unit(hash(index as u32 + 40)) * TAU;
            let pulse = 0.82 + 0.18 * (time * 3.1 + phase).sin();
            let position = engine.world.shown(fly.id).position;
            let glow = |size: f32, color, look| FreeDot {
                position,
                size,
                color,
                look,
                ..FreeDot::default()
            };
            engine.dots.push(glow(0.15 * pulse, [255, 232, 150], self.looks.core));
            engine.dots.push(glow(1.15 * pulse, [255, 190, 90], self.looks.halo));
        }
    }

    fn draw_hud(&mut self, engine: &mut Engine) {
        let followers = self.followers();
        let tree = engine.world.place(self.tree).position;
        let hero = engine.world.place(self.hero).position;
        let time = engine.clock.time();
        let hud = &mut engine.hud;
        let shadow = Style::default();
        hud.dot(Vec2::splat(15.0), 11.0, [255, 176, 70, 90], Shape::Soft);
        hud.dot(Vec2::splat(15.0), 5.0, [255, 236, 160, 255], Shape::Round);
        let count = self.fireflies.iter().filter(|fly| fly.flight != Flight::Wild).count();
        hud.text(Vec2::new(24.0, 11.0), &format!("{count} / {}", self.fireflies.len()), &shadow);
        let bottom = Style::default().anchored(Anchor::Bottom);
        let near_tree = (hero.x - tree.x).abs() < 6.0 && hero.y > tree.y - 0.5;
        if near_tree && self.dawn.is_none() && followers < NEEDED {
            let text = format!(
                "L'arbre dort encore. Il lui faut {} lucioles de plus.",
                NEEDED - followers
            );
            hud.text(hud.at(Anchor::Bottom, 24.0), &text, &bottom);
        }
        if self.shows_help && time < 14.0 {
            hud.text(hud.at(Anchor::Bottom, 10.0), HELP, &bottom);
        }
        let centre = hud.at(Anchor::Centre, 0.0);
        if let Some(dawn) = self.dawn.filter(|dawn| time - dawn > 4.0) {
            let title = Style::default().anchored(Anchor::Centre).scaled(2.0);
            hud.text(centre - Vec2::Y * 58.0, "La forêt s'éveille", &title);
            let text = format!(
                "{count} lucioles sur {} en {} min {:02} s",
                self.fireflies.len(),
                dawn as u32 / 60,
                dawn as u32 % 60
            );
            let line = Style::default().anchored(Anchor::Centre);
            hud.text(centre - Vec2::Y * 38.0, &text, &line);
            if hud.button(&engine.input, centre - Vec2::Y * 16.0, 110.0, "Quitter") {
                engine.window.close();
            }
        } else if engine.clock.speed <= 0.0 {
            if hud.button(&engine.input, centre - Vec2::Y * 11.0, 110.0, "Reprendre") {
                engine.clock.speed = 1.0;
            }
            if hud.button(&engine.input, centre + Vec2::Y * 11.0, 110.0, "Quitter") {
                engine.window.close();
            }
        }
    }
}

fn capture(config: Config, file: &str, place: &[f64]) -> Result<(), Failure> {
    let mut play = Headless::<Night>::start(Config { size: (1920, 1080), ..config })?;
    play.game.shows_help = place.is_empty();
    if let [x, y, ..] = place {
        play.engine.world[play.game.hero].transform.position = DVec3::new(*x, *y, 0.0);
        play.engine.world.snap(play.game.hero);
        play.play(1.5);
        play.engine.cut();
    }
    if file.ends_with(".wav") {
        play.engine.audio.record();
        play.engine.input.press(Key::KeyD);
        play.play(12.0);
        std::fs::write(file, play.engine.audio.take_recording().to_wav())?;
    } else {
        play.play(0.6);
        play.shoot()?.save(file)?;
    }
    println!("{file} : {} objets, {:?}", play.engine.world.len(), play.engine.renderer.measure());
    Ok(())
}

fn main() -> Result<(), Failure> {
    let settings = Settings { shadow_distance: 40.0, ..Settings::default() };
    let config = Config { title: "Luciole - DotEngine".into(), settings, ..Config::default() };
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--capture", file, ref place @ ..] => {
            let place = place.iter().map(|text| text.parse()).collect::<Result<Vec<f64>, _>>()?;
            capture(config, file, &place)
        }
        ["--capture"] => capture(config, "luciole.png", &[]),
        _ => run::<Night>(config),
    }
}
