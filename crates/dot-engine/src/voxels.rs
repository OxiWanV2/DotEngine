use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use dot_core::Transform;
use dot_render::{Lamp, ModelId, Prepared, RenderError, Renderer};
use dot_voxel::{Glow, Patch, SIDE, Volume, key_of};
use glam::{DVec3, IVec3};
use rayon::ThreadPool;

use crate::solid::Solid;
use crate::world::{Object, ObjectId, World};

/// Morceaux nouveaux envoyés au GPU au plus par image. Ceux que le joueur vient de modifier
/// passent toujours.
const ARRIVALS: usize = 6;
/// Marge avant d'oublier un morceau, en côtés : la caméra peut revenir sur ses pas.
const HOLD: f64 = 2.0;
/// Distance au-delà de laquelle un bloc lumineux n'éclaire plus son entourage.
const LIT: f64 = 120.0;
const PATIENCE: Duration = Duration::from_secs(60);
const NAME: &str = "blocs";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pace {
    /// Sans ralentir le jeu.
    Smooth,
    /// Avec tout le processeur.
    Blocking,
}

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

/// Monde en blocs affiché autour de la caméra.
///
/// Les morceaux sont fabriqués en tâche de fond. Une case modifiée change aussitôt pour la
/// physique, et une ou deux images plus tard à l'écran.
#[derive(Debug)]
pub struct Voxels {
    volume: Arc<Volume>,
    /// Distance de vue.
    pub reach: f64,
    pool: Option<ThreadPool>,
    sender: Sender<Delivery>,
    arrivals: Receiver<Delivery>,
    tiles: HashMap<IVec3, Tile>,
    /// Morceaux manquants, du moins au plus pressé.
    wanted: Vec<IVec3>,
    seen_from: Option<(IVec3, f64)>,
    ground: Option<ObjectId>,
    building: usize,
    job: u64,
}

impl Voxels {
    pub fn new(volume: Volume) -> Self {
        let threads = std::thread::available_parallelism().map_or(4, usize::from);
        // Un groupe à part : le jeu ne doit pas attendre derrière la fabrication du décor.
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads((threads / 3).clamp(1, 8))
            .thread_name(|index| format!("blocs {index}"))
            .build()
            .inspect_err(|error| log::warn!("blocs fabriqués sans fil à part : {error}"))
            .ok();
        let (sender, arrivals) = channel();
        Self {
            volume: Arc::new(volume),
            reach: 320.0,
            pool,
            sender,
            arrivals,
            tiles: HashMap::new(),
            wanted: Vec::new(),
            seen_from: None,
            ground: None,
            building: 0,
            job: 0,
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
        let workers = self.pool.as_ref().map_or(1, ThreadPool::current_num_threads);
        while self.building < workers * 2
            && let Some(key) = self.wanted.pop()
        {
            self.build(vec![key], Pace::Smooth);
        }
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
        let side = self.side();
        for key in &changed {
            let centre = (key.as_dvec3() + 0.5) * side;
            world.stir(centre, (side * 0.5) as f32 + self.volume.cell());
        }
        let known = changed.into_iter().filter(|key| self.tiles.contains_key(key)).collect();
        self.build(known, Pace::Smooth);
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
            let parts = keys
                .into_iter()
                .map(|key| (key, volume.patch(key).map(prepare).transpose()))
                .collect();
            // Le jeu a pu se fermer entre-temps.
            let _ = sender.send(Delivery { job, parts });
        };
        match self.pool.as_ref().filter(|_| pace == Pace::Smooth) {
            Some(pool) => pool.spawn(work),
            None => rayon::spawn(work),
        }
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

fn clear(shown: Option<(ObjectId, ModelId)>, world: &mut World, renderer: &mut Renderer) {
    if let Some((object, model)) = shown {
        world.remove(object);
        renderer.remove_model(model);
    }
}
