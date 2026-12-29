use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use dot_core::Transform;
use dot_format::Model;
use dot_nature::{Land, MERGED, Rooted, TileKey};
use dot_render::{ModelId, Prepared, RenderError, Renderer};
use glam::{DVec2, DVec3};
use rayon::ThreadPool;

use crate::error::Result;
use crate::solid::Solid;
use crate::world::{Object, ObjectId, World};

/// Tuiles envoyées au GPU au plus par image.
const ARRIVALS: usize = 2;
/// Images pendant lesquelles une tuile cachée reste en mémoire.
const MEMORY: u64 = 600;
/// Une tuile découpée le reste un peu plus loin : la caméra peut hésiter sur la limite.
const HOLD: f64 = 1.12;
const COARSEST: u8 = 16;
const PATIENCE: Duration = Duration::from_secs(60);
const TILE_NAME: &str = "paysage";

type Parts = Vec<Prepared>;
type Arrival = (TileKey, std::result::Result<Parts, RenderError>);

#[derive(Debug)]
enum State {
    Building,
    Broken,
    Ready { models: Vec<ModelId>, seen: u64 },
}

/// Plantes de chaque grand carré proche, calculées une seule fois, en même temps que son sol.
#[derive(Debug, Default)]
struct Nursery(Mutex<HashMap<TileKey, Arc<OnceLock<Vec<Rooted>>>>>);

impl Nursery {
    fn grow(&self, land: &Land, key: TileKey) -> Arc<OnceLock<Vec<Rooted>>> {
        let bed = {
            let mut beds = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            beds.entry(key).or_default().clone()
        };
        bed.get_or_init(|| land.rooted(key));
        bed
    }

    fn keep(&self, useful: impl Fn(&TileKey) -> bool) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).retain(|key, _| useful(key));
    }
}

/// Grand carré qui porte les plantes d'un carré proche.
fn grove_of(key: TileKey) -> Option<TileKey> {
    let up = |key: &TileKey| (key.level + 1 < MERGED).then(|| key.parent());
    (key.level < MERGED).then(|| std::iter::successors(Some(key), up).last()).flatten()
}

/// Paysage sans bords affiché autour de la caméra.
///
/// Des carrés de sol de plus en plus grands couvrent l'horizon. Ils sont fabriqués en tâche de
/// fond, et l'ancien reste affiché jusqu'à ce que le nouveau soit prêt.
#[derive(Debug)]
pub struct Landscape {
    land: Arc<Land>,
    /// Distance de vue.
    pub reach: f64,
    /// Finesse : distance, en côtés de carré, à laquelle un carré est découpé en quatre.
    pub quality: f64,
    /// Forme de chaque modèle de chaque espèce, si on ne la traverse pas.
    solids: Vec<Vec<Solid>>,
    pool: Option<ThreadPool>,
    sender: Sender<Arrival>,
    arrivals: Receiver<Arrival>,
    tiles: HashMap<TileKey, State>,
    shown: HashMap<TileKey, Vec<ObjectId>>,
    groves: HashMap<TileKey, Vec<ObjectId>>,
    nursery: Arc<Nursery>,
    plants: Vec<Vec<ModelId>>,
    ground: Option<ObjectId>,
    building: usize,
    frame: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pace {
    /// Sans ralentir le jeu, quitte à montrer d'abord des morceaux plus grossiers.
    Smooth,
    /// Avec tout le processeur, et seulement les morceaux définitifs.
    Blocking,
}

struct Plan {
    eye: DVec3,
    pace: Pace,
    show: Vec<TileKey>,
    /// Carrés manquants, du plus au moins pressé.
    wanted: Vec<(f64, TileKey)>,
}

impl Landscape {
    pub fn new(land: Land) -> Self {
        let threads = std::thread::available_parallelism().map_or(4, usize::from);
        // Un groupe à part : le jeu ne doit pas attendre derrière la fabrication du décor.
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads((threads / 3).clamp(1, 8))
            .thread_name(|index| format!("paysage {index}"))
            .build()
            .inspect_err(|error| log::warn!("paysage fabriqué sans fil à part : {error}"))
            .ok();
        let (sender, arrivals) = channel();
        Self {
            solids: vec![Vec::new(); land.plants.len()],
            land: Arc::new(land),
            reach: 6000.0,
            quality: 1.0,
            pool,
            sender,
            arrivals,
            tiles: HashMap::new(),
            shown: HashMap::new(),
            groves: HashMap::new(),
            nursery: Arc::default(),
            plants: Vec::new(),
            ground: None,
            building: 0,
            frame: 0,
        }
    }

    /// Rend solides les plantes d'une espèce, désignée par son rang dans `Land::plants`. `solid`
    /// donne la forme de chacun de ses modèles, qui suit ensuite la taille de chaque plante.
    pub fn with_solid(mut self, plant: usize, solid: impl Fn(&Model) -> Solid) -> Self {
        if let (Some(slot), Some(plant)) = (self.solids.get_mut(plant), self.land.plants.get(plant))
        {
            *slot = plant.models.iter().map(|model| solid(model)).collect();
        }
        self
    }

    pub fn with_reach(self, reach: f64) -> Self {
        Self { reach, ..self }
    }

    pub fn land(&self) -> &Land {
        &self.land
    }

    /// Carrés de sol affichés, et carrés encore en fabrication.
    pub fn progress(&self) -> (usize, usize) {
        (self.shown.len(), self.building)
    }

    pub(crate) fn enter(&mut self, world: &mut World, renderer: &mut Renderer) -> Result<()> {
        for plant in &self.land.plants {
            let models = plant.models.iter().map(|model| renderer.add_model(model));
            self.plants.push(models.collect::<std::result::Result<_, _>>()?);
        }
        let land = self.land.clone();
        let solid = Solid::ground(0.25, move |place| land.height(place));
        let ground = Object::default().named(TILE_NAME).solid(solid);
        self.ground = Some(world.spawn(ground));
        Ok(())
    }

    pub(crate) fn leave(&mut self, world: &mut World, renderer: &mut Renderer) {
        let objects = self.shown.drain().chain(self.groves.drain());
        objects.flat_map(|(_, objects)| objects).for_each(|id| world.remove(id));
        if let Some(ground) = self.ground.take() {
            world.remove(ground);
        }
        for (_, state) in self.tiles.drain() {
            if let State::Ready { models, .. } = state {
                models.into_iter().for_each(|model| renderer.remove_model(model));
            }
        }
        self.plants.drain(..).flatten().for_each(|model| renderer.remove_model(model));
    }

    /// Fabrique tout ce qui se voit d'un endroit, et ne rend la main qu'ensuite. `share` est la
    /// part de la finesse demandée dont on se contente.
    pub(crate) fn finish(
        &mut self,
        world: &mut World,
        renderer: &mut Renderer,
        eye: DVec3,
        share: f64,
    ) {
        let start = Instant::now();
        let wanted = self.quality;
        self.quality *= share;
        while self.update(world, renderer, eye, Pace::Blocking) > 0 {
            if start.elapsed() > PATIENCE {
                log::warn!("paysage incomplet après {PATIENCE:?}");
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        self.quality = wanted;
    }

    pub(crate) fn follow(&mut self, world: &mut World, renderer: &mut Renderer, eye: DVec3) {
        self.update(world, renderer, eye, Pace::Smooth);
    }

    /// Rend le nombre de carrés qui manquent encore.
    fn update(
        &mut self,
        world: &mut World,
        renderer: &mut Renderer,
        eye: DVec3,
        pace: Pace,
    ) -> usize {
        self.frame += 1;
        let arrivals = if pace == Pace::Blocking { usize::MAX } else { ARRIVALS };
        for (key, parts) in self.arrivals.try_iter().take(arrivals) {
            self.building -= 1;
            let models = parts
                .and_then(|parts| parts.iter().map(|part| renderer.add_prepared(part)).collect());
            let state = match models {
                Ok(models) => State::Ready { models, seen: self.frame },
                Err(error) => {
                    log::warn!("morceau de paysage impossible à afficher : {error}");
                    State::Broken
                }
            };
            self.tiles.insert(key, state);
        }

        let plan = self.plan(eye, pace);
        self.show(world, &plan.show);
        let missing = plan.wanted.len() + self.building;
        self.request(plan.wanted, pace);
        self.forget(renderer);
        missing
    }

    fn plan(&mut self, eye: DVec3, pace: Pace) -> Plan {
        let over = eye.y - self.land.height(DVec2::new(eye.x, eye.z));
        let eye = DVec3::new(eye.x, over.max(0.0), eye.z);
        let mut plan = Plan { eye, pace, show: Vec::new(), wanted: Vec::new() };
        let reach = self.reach.clamp(1.0, 1.0e6);
        let top = (0..COARSEST).find(|&level| self.land.side(level) * 2.0 >= reach);
        let top = top.unwrap_or(COARSEST);
        let side = self.land.side(top);
        let cell = |value: f64| (value / side).floor() as i32;
        for z in cell(eye.z - reach)..=cell(eye.z + reach) {
            for x in cell(eye.x - reach)..=cell(eye.x + reach) {
                let key = TileKey { level: top, x, z };
                if self.distance(key, eye) < reach {
                    let mut parts = Vec::new();
                    self.cover(key, &mut plan, &mut parts);
                    plan.show.extend(parts);
                }
            }
        }
        plan.wanted.sort_by(|a, b| a.0.total_cmp(&b.0));
        plan
    }

    /// Distance de l'œil au carré, hauteur comprise.
    fn distance(&self, key: TileKey, eye: DVec3) -> f64 {
        let side = self.land.side(key.level);
        let low = DVec2::new(f64::from(key.x), f64::from(key.z)) * side;
        let flat = DVec2::new(eye.x, eye.z);
        let nearest = flat.clamp(low, low + side);
        nearest.extend(0.0).distance(flat.extend(eye.y))
    }

    /// Choisit de quoi couvrir un carré. Rend faux s'il reste un trou.
    fn cover(&mut self, key: TileKey, plan: &mut Plan, parts: &mut Vec<TileKey>) -> bool {
        let side = self.land.side(key.level);
        let distance = self.distance(key, plan.eye);
        let hold = if self.shown.contains_key(&key) { 1.0 } else { HOLD };
        let is_split = key.level > 0 && distance < self.quality.clamp(0.2, 8.0) * side * hold;
        let is_ready = match self.tiles.get_mut(&key) {
            Some(State::Ready { seen, .. }) => {
                *seen = self.frame;
                true
            }
            // Rien ne viendra jamais : autant ne pas bloquer ce qui l'entoure.
            Some(State::Broken) => true,
            _ => false,
        };
        let urgency = distance / side - f64::from(key.level) * 0.05;
        if is_split {
            let mut finer = Vec::new();
            let mut is_whole = true;
            for child in key.children() {
                is_whole &= self.cover(child, plan, &mut finer);
            }
            if is_whole {
                parts.append(&mut finer);
                return true;
            }
            if is_ready {
                parts.push(key);
                return true;
            }
            if plan.pace == Pace::Smooth {
                plan.wanted.push((urgency - 1.0, key));
            }
            parts.append(&mut finer);
            return false;
        }
        if is_ready {
            parts.push(key);
            return true;
        }
        plan.wanted.push((urgency, key));
        // En s'éloignant, les anciens morceaux plus fins restent en attendant.
        let old: Vec<TileKey> = if key.level > 0 { key.children().to_vec() } else { Vec::new() };
        let old: Vec<TileKey> =
            old.into_iter().filter(|child| self.shown.contains_key(child)).collect();
        let is_whole = old.len() == 4;
        for child in &old {
            if let Some(State::Ready { seen, .. }) = self.tiles.get_mut(child) {
                *seen = self.frame;
            }
        }
        parts.extend(old);
        is_whole
    }

    fn show(&mut self, world: &mut World, show: &[TileKey]) {
        let wanted: HashSet<TileKey> = show.iter().copied().collect();
        self.shown.retain(|key, objects| {
            let stays = wanted.contains(key);
            if !stays {
                objects.drain(..).for_each(|id| world.remove(id));
            }
            stays
        });
        for key in show {
            if self.shown.contains_key(key) {
                continue;
            }
            let Some(State::Ready { models, .. }) = self.tiles.get(key) else {
                self.shown.insert(*key, Vec::new());
                continue;
            };
            let place = |model: &ModelId| {
                world.spawn(Object::new(*model, Transform::IDENTITY).named(TILE_NAME))
            };
            self.shown.insert(*key, models.iter().map(place).collect());
        }

        let near: HashSet<TileKey> = show.iter().copied().filter_map(grove_of).collect();
        self.groves.retain(|key, plants| {
            let stays = near.contains(key);
            if !stays {
                plants.drain(..).for_each(|id| world.remove(id));
            }
            stays
        });
        for key in near {
            if !self.groves.contains_key(&key) {
                let plants = self.plant(world, key);
                self.groves.insert(key, plants);
            }
        }
    }

    fn plant(&self, world: &mut World, key: TileKey) -> Vec<ObjectId> {
        let root = |rooted: &Rooted| {
            let model = *self.plants.get(rooted.plant)?.get(rooted.model)?;
            let solid = self.solids[rooted.plant].get(rooted.model).cloned();
            let object = Object::new(model, rooted.transform).tinted(rooted.tint);
            Some(world.spawn(Object { solid, ..object }))
        };
        let bed = self.nursery.grow(&self.land, key);
        bed.get().into_iter().flatten().filter_map(root).collect()
    }

    fn request(&mut self, wanted: Vec<(f64, TileKey)>, pace: Pace) {
        let pool = self.pool.as_ref().filter(|_| pace == Pace::Smooth);
        let workers = pool.map_or_else(rayon::current_num_threads, ThreadPool::current_num_threads);
        for (_, key) in wanted {
            if self.building >= workers * 2 {
                return;
            }
            if self.tiles.contains_key(&key) {
                continue;
            }
            self.tiles.insert(key, State::Building);
            self.building += 1;
            let (land, sender) = (self.land.clone(), self.sender.clone());
            let nursery = self.nursery.clone();
            let build = move || {
                if let Some(grove) = grove_of(key) {
                    nursery.grow(&land, grove);
                }
                let tile = land.tile(key);
                let parts = [Some(tile.ground), tile.cover, tile.water];
                let filled = parts.into_iter().flatten().filter(|model| !model.dots.is_empty());
                let prepared = filled.map(|model| Prepared::new(&model)).collect();
                // Le jeu a pu se fermer entre-temps.
                let _ = sender.send((key, prepared));
            };
            match pool {
                Some(pool) => pool.spawn(build),
                None => rayon::spawn(build),
            }
        }
    }

    fn forget(&mut self, renderer: &mut Renderer) {
        let (frame, shown, before) = (self.frame, &self.shown, self.tiles.len());
        self.tiles.retain(|key, state| match state {
            State::Ready { models, seen } if frame - *seen > MEMORY && !shown.contains_key(key) => {
                models.drain(..).for_each(|model| renderer.remove_model(model));
                false
            }
            _ => true,
        });
        if self.tiles.len() < before {
            let useful: HashSet<TileKey> =
                self.tiles.keys().copied().filter_map(grove_of).collect();
            self.nursery.keep(|key| useful.contains(key));
        }
    }
}
