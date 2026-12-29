use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

use dot_core::Transform;
use dot_render::{Lamp, ModelId, Openness, Prepared, RenderError, Renderer};
use dot_voxel::{Glow, Patch, SIDE, Volume, key_of};
use glam::{DVec3, IVec3};

use crate::crew::{Crew, Pace};
use crate::solid::Solid;
use crate::world::{Object, ObjectId, World};

/// Morceaux nouveaux envoyés au GPU au plus par image. Ceux que le joueur vient de modifier
/// passent toujours.
const ARRIVALS: usize = 6;
/// Marge avant d'oublier un morceau, en côtés : la caméra peut revenir sur ses pas.
const HOLD: f64 = 2.0;
/// Distance au-delà de laquelle un bloc lumineux n'éclaire plus son entourage.
const LIT: f64 = 120.0;
/// Boîte où l'on mesure le jour qui entre sous terre, en cases, et pas de ses déplacements.
const DAYLIGHT: IVec3 = IVec3::new(128, 96, 128);
const DAYLIGHT_STEP: i32 = 16;
const PATIENCE: Duration = Duration::from_secs(60);
const NAME: &str = "blocs";

struct Part {
    prepared: Prepared,
    origin: DVec3,
    lamps: Vec<(DVec3, Glow)>,
}

struct Delivery {
    job: u64,
    parts: Vec<(IVec3, Result<Option<Part>, RenderError>)>,
}

#[derive(Debug, Default)]
struct Tile {
    shown: Option<(ObjectId, ModelId)>,
    lamps: Vec<Lamp>,
    /// Travail dont vient ce qui est affiché, nul tant qu'il n'y a rien eu.
    job: u64,
}

/// Mesure du jour autour de la caméra, refaite quand elle s'éloigne ou que le jeu change un bloc.
#[derive(Debug, Default)]
struct Daylight {
    /// Première case de la dernière boîte demandée.
    low: Option<IVec3>,
    is_stale: bool,
    next: Option<Receiver<Openness>>,
}

/// Monde en blocs affiché autour de la caméra.
///
/// Les morceaux sont fabriqués en tâche de fond. Une case modifiée change aussitôt pour la
/// physique, et une ou deux images plus tard à l'écran.
#[derive(Debug)]
pub struct Voxels {
    volume: Arc<Volume>,
    /// Distance de vue.
    pub reach: f64,
    /// Part de la lumière du ciel gardée au plus profond des grottes. Un, et elles ne
    /// s'assombrissent pas.
    pub gloom: f32,
    crew: Crew,
    sender: Sender<Delivery>,
    arrivals: Receiver<Delivery>,
    tiles: HashMap<IVec3, Tile>,
    /// Morceaux manquants, du moins au plus pressé.
    wanted: Vec<IVec3>,
    seen_from: Option<(IVec3, f64)>,
    ground: Option<ObjectId>,
    building: usize,
    job: u64,
    daylight: Daylight,
}

impl Voxels {
    pub fn new(volume: Volume) -> Self {
        let (sender, arrivals) = channel();
        Self {
            volume: Arc::new(volume),
            reach: 320.0,
            gloom: 0.015,
            crew: Crew::new("blocs"),
            sender,
            arrivals,
            tiles: HashMap::new(),
            wanted: Vec::new(),
            seen_from: None,
            ground: None,
            building: 0,
            job: 0,
            daylight: Daylight::default(),
        }
    }

    pub fn with_reach(self, reach: f64) -> Self {
        Self { reach, ..self }
    }

    pub fn volume(&self) -> &Arc<Volume> {
        &self.volume
    }

    /// Morceaux prêts, et morceaux encore en fabrication.
    pub fn progress(&self) -> (usize, usize) {
        let ready = self.tiles.values().filter(|tile| tile.job > 0).count();
        (ready, self.wanted.len() + self.building)
    }

    fn side(&self) -> f64 {
        f64::from(SIDE) * f64::from(self.volume.cell())
    }

    pub(crate) fn enter(&mut self, world: &mut World) {
        let volume = self.volume.clone();
        let blocks = dot_physics::Blocks::live(volume.cell(), volume.heights(), move |cell| {
            volume.is_solid(cell)
        });
        let solid = Solid::new(dot_physics::Shape::Blocks(blocks));
        self.ground = Some(world.spawn(Object::default().named(NAME).solid(solid)));
    }

    pub(crate) fn leave(&mut self, world: &mut World, renderer: &mut Renderer) {
        if let Some(ground) = self.ground.take() {
            world.remove(ground);
        }
        self.tiles.drain().for_each(|(_, tile)| clear(tile.shown, world, renderer));
        show_daylight(renderer, None);
    }

    /// Fabrique ce qui se voit d'un endroit, jusqu'à la part `share` de la distance de vue, et ne
    /// rend la main qu'ensuite.
    pub(crate) fn finish(
        &mut self,
        world: &mut World,
        renderer: &mut Renderer,
        eye: DVec3,
        share: f64,
    ) {
        let start = Instant::now();
        self.plan(world, renderer, eye);
        self.renew(world);
        let near = self.reach * share.clamp(0.0, 1.0);
        let split = self.wanted.partition_point(|key| self.distance(*key, eye) > near);
        for key in self.wanted.split_off(split) {
            self.build(vec![key], Pace::Blocking);
        }
        while self.building > 0 {
            match self.arrivals.recv_timeout(PATIENCE.saturating_sub(start.elapsed())) {
                Ok(delivery) => self.receive(delivery, world, renderer),
                Err(error) => {
                    log::warn!("blocs incomplets : {error}");
                    return;
                }
            }
        }
        // Une mesure en cours peut dater d'avant le déplacement : on attend aussi la suivante.
        for _ in 0..2 {
            self.measure_daylight(eye, Pace::Blocking);
            if let Some(next) = self.daylight.next.take() {
                show_daylight(renderer, next.recv_timeout(PATIENCE).ok());
            }
        }
    }

    pub(crate) fn follow(&mut self, world: &mut World, renderer: &mut Renderer, eye: DVec3) {
        let mut fresh = 0;
        while fresh < ARRIVALS
            && let Ok(delivery) = self.arrivals.try_recv()
        {
            fresh += delivery.parts.iter().filter(|(_, part)| matches!(part, Ok(Some(_)))).count();
            self.receive(delivery, world, renderer);
        }
        self.plan(world, renderer, eye);
        self.renew(world);
        while self.building < self.crew.stock(Pace::Smooth)
            && let Some(key) = self.wanted.pop()
        {
            self.build(vec![key], Pace::Smooth);
        }
        match self.daylight.next.as_ref().map(Receiver::try_recv) {
            Some(Err(TryRecvError::Empty)) => {}
            measured => {
                if let Some(measured) = measured {
                    show_daylight(renderer, measured.ok());
                }
                self.daylight.next = None;
                self.measure_daylight(eye, Pace::Smooth);
            }
        }
    }

    /// Lance la mesure du jour autour d'un endroit, si celle que l'on a ne vaut plus.
    fn measure_daylight(&mut self, eye: DVec3, pace: Pace) {
        let step = IVec3::splat(DAYLIGHT_STEP);
        let corner = self.volume.cell_at(eye) - DAYLIGHT / 2 + step / 2;
        let low = corner.div_euclid(step) * step;
        let is_known = self.daylight.low == Some(low) && !self.daylight.is_stale;
        if self.daylight.next.is_some() || is_known {
            return;
        }
        let (sender, next) = channel();
        self.daylight = Daylight { low: Some(low), is_stale: false, next: Some(next) };
        let volume = self.volume.clone();
        let least = (self.gloom.clamp(0.0, 1.0) * 255.0).round() as u8;
        let work = move || {
            let mut measured = volume.openness(low, DAYLIGHT);
            measured.values.iter_mut().for_each(|value| *value = least.max(*value));
            let cell = volume.cell();
            Openness {
                origin: measured.low.as_dvec3() * f64::from(cell),
                cell,
                size: measured.size.as_uvec3(),
                values: measured.values,
            }
        };
        // Le jeu a pu se fermer entre-temps.
        self.crew.launch(pace, work, move |measured| {
            let _ = measured.map(|measured| sender.send(measured));
        });
    }

    pub(crate) fn gather_lamps(&self, eye: DVec3, lamps: &mut Vec<Lamp>) {
        let all = self.tiles.values().flat_map(|tile| &tile.lamps);
        lamps.extend(all.filter(|lamp| lamp.position.distance_squared(eye) < LIT * LIT));
    }

    /// Distance de l'œil au morceau le plus proche de sa colonne, et de son étage.
    fn distance(&self, key: IVec3, eye: DVec3) -> f64 {
        let low = key.as_dvec3() * self.side();
        eye.clamp(low, low + self.side()).distance(eye)
    }

    /// Choisit les morceaux à garder quand la caméra change de morceau.
    fn plan(&mut self, world: &mut World, renderer: &mut Renderer, eye: DVec3) {
        let centre = key_of(self.volume.cell_at(eye));
        let reach = self.reach.clamp(1.0, self.side() * 64.0);
        if self.seen_from == Some((centre, reach)) {
            return;
        }
        self.seen_from = Some((centre, reach));
        // Compté depuis tout le morceau de la caméra, le choix ne dépend pas de sa place exacte.
        let side = self.side();
        let gap = move |key: IVec3| {
            let away = ((key - centre).abs() - 1).max(IVec3::ZERO);
            away.as_dvec3().length() * side
        };
        let farthest = reach + HOLD * side;
        let before = self.tiles.len();
        self.tiles.retain(|key, tile| {
            let stays = gap(*key) <= farthest;
            if !stays {
                clear(tile.shown.take(), world, renderer);
            }
            stays
        });
        if self.tiles.len() < before {
            self.volume.keep(|key| gap(key) <= farthest + side);
        }

        let span = (reach / side).ceil() as i32 + 1;
        let floors = self.volume.floors();
        let floors = floors.start.max(centre.y - span)..floors.end.min(centre.y + span + 1);
        self.wanted.clear();
        for z in centre.z - span..=centre.z + span {
            for x in centre.x - span..=centre.x + span {
                let keys = floors.clone().map(|y| IVec3::new(x, y, z));
                let is_missing = |key: &IVec3| gap(*key) <= reach && !self.tiles.contains_key(key);
                self.wanted.extend(keys.filter(is_missing));
            }
        }
        let urgency = |key: &IVec3| {
            let low = key.as_dvec3() * side;
            eye.clamp(low, low + side).distance_squared(eye)
        };
        self.wanted.sort_by(|a, b| urgency(b).total_cmp(&urgency(a)));
    }

    /// Refait ensemble les morceaux que le jeu vient de modifier : séparés, ils laisseraient voir
    /// un trou entre eux le temps d'une image.
    fn renew(&mut self, world: &mut World) {
        let changed = self.volume.take_changed();
        if changed.is_empty() {
            return;
        }
        self.daylight.is_stale = true;
        let side = self.side();
        for key in &changed {
            let centre = (key.as_dvec3() + 0.5) * side;
            world.stir(centre, (side * 0.5) as f32 + self.volume.cell());
        }
        let known = changed.into_iter().filter(|key| self.tiles.contains_key(key)).collect();
        self.build(known, Pace::Blocking);
    }

    fn build(&mut self, keys: Vec<IVec3>, pace: Pace) {
        if keys.is_empty() {
            return;
        }
        self.job += 1;
        self.building += 1;
        for key in &keys {
            self.tiles.entry(*key).or_default();
        }
        let (volume, sender, job) = (self.volume.clone(), self.sender.clone(), self.job);
        let work = move || {
            let prepare = |patch: Patch| {
                let prepared = Prepared::among(&patch.model, &|cell, next| patch.hides(cell, next));
                let Patch { origin, lamps, .. } = patch;
                prepared.map(|prepared| Part { prepared, origin, lamps })
            };
            keys.into_iter().map(|key| (key, volume.patch(key).map(prepare).transpose())).collect()
        };
        // Le jeu a pu se fermer entre-temps.
        self.crew.launch(pace, work, move |parts: Option<Vec<_>>| {
            let _ = sender.send(Delivery { job, parts: parts.unwrap_or_default() });
        });
    }

    fn receive(&mut self, delivery: Delivery, world: &mut World, renderer: &mut Renderer) {
        self.building -= 1;
        for (key, part) in delivery.parts {
            // Oublié depuis, ou déjà remplacé par un travail lancé plus tard.
            let Some(tile) = self.tiles.get_mut(&key).filter(|tile| tile.job < delivery.job) else {
                continue;
            };
            tile.job = delivery.job;
            let old = tile.shown.take();
            tile.lamps.clear();
            let shown = part.and_then(|part| {
                let Some(part) = part else { return Ok(None) };
                let model = renderer.add_prepared(&part.prepared)?;
                Ok(Some((part, model)))
            });
            match shown {
                Ok(Some((part, model))) => {
                    let cell = self.volume.cell();
                    tile.lamps.extend(part.lamps.iter().map(|(position, glow)| Lamp {
                        position: *position,
                        color: glow.color,
                        intensity: glow.intensity,
                        reach: glow.reach * cell,
                        cone: None,
                    }));
                    let object = Object::new(model, Transform::at(part.origin)).named(NAME);
                    tile.shown = Some((world.spawn(object), model));
                }
                Ok(None) => {}
                Err(error) => log::warn!("morceau de monde impossible à afficher : {error}"),
            }
            clear(old, world, renderer);
        }
    }
}

fn show_daylight(renderer: &mut Renderer, openness: Option<Openness>) {
    if let Err(error) = renderer.set_openness(openness.as_ref()) {
        log::warn!("jour souterrain ignoré : {error}");
    }
}

fn clear(shown: Option<(ObjectId, ModelId)>, world: &mut World, renderer: &mut Renderer) {
    if let Some((object, model)) = shown {
        world.remove(object);
        renderer.remove_model(model);
    }
}
