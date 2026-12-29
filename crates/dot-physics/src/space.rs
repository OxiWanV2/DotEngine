use std::sync::Arc;

use dot_core::Transform;
use glam::{DVec3, Mat3, Vec3};

use crate::bodies::{Bodies, Body};
use crate::probe::{Contact, Probe};
use crate::shape::Shape;
use crate::tree::{Aabb, Ray, Tree};
use crate::walker::Walker;

/// Pas sans bouger après lesquels un solide est de nouveau rangé avec le décor.
const SETTLED: u32 = 60;
/// Solides en attente de rangement tolérés, en plus d'une part de ceux qui sont rangés.
const WAITING: usize = 16;

/// Désigne un solide. Une fois retiré, son identifiant ne désigne plus jamais rien.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ColliderId {
    index: u32,
    generation: u32,
}

/// Solide placé dans l'espace.
#[derive(Clone, Debug)]
pub struct Collider {
    pub shape: Arc<Shape>,
    pub place: Transform,
    /// Couches du solide, une par bit : une recherche ne voit que celles qu'elle demande.
    pub layers: u32,
    /// Détecte ce qui le traverse sans l'arrêter.
    pub is_sensor: bool,
    pub friction: f32,
    /// Part de la vitesse rendue par un choc.
    pub bounce: f32,
    /// Libre d'emploi, rendu avec chaque contact.
    pub owner: u64,
}

impl Collider {
    pub fn new(shape: impl Into<Arc<Shape>>, place: Transform) -> Self {
        Self {
            shape: shape.into(),
            place,
            layers: 1,
            is_sensor: false,
            friction: 0.6,
            bounce: 0.0,
            owner: 0,
        }
    }

    /// Rencontres d'une sonde placée par rapport à `base`, dans l'orientation du monde.
    pub(crate) fn touch(
        &self,
        base: DVec3,
        probe: &Probe,
        margin: f32,
        visit: &mut dyn FnMut(Contact),
    ) {
        let place = &self.place;
        let turn = place.rotation.conjugate();
        let shrink = place.scale.recip();
        let local = Probe {
            a: turn * probe.a * shrink,
            b: turn * probe.b * shrink,
            radius: probe.radius * shrink,
        };
        let origin = place.inverse_apply(base);
        self.shape.touch(origin, &local, margin * shrink, &mut |contact| {
            visit(Contact {
                point: place.rotation * contact.point * place.scale,
                normal: place.rotation * contact.normal,
                depth: contact.depth * place.scale,
                is_face: contact.is_face,
            });
        });
    }
}

/// Ce que cherche une requête.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Filter {
    pub layers: u32,
    pub ignored: Option<ColliderId>,
    pub sensors: bool,
}

impl Default for Filter {
    fn default() -> Self {
        Self { layers: u32::MAX, ignored: None, sensors: false }
    }
}

/// Contact dans le monde.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Touch {
    pub collider: ColliderId,
    pub owner: u64,
    pub point: DVec3,
    /// Direction qui sort du solide.
    pub normal: Vec3,
    /// Longueur à parcourir le long de la normale pour ne plus se toucher.
    pub depth: f32,
}

/// Premier solide rencontré par un rayon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub collider: ColliderId,
    pub owner: u64,
    pub point: DVec3,
    pub normal: Vec3,
    pub distance: f32,
}

/// Deux solides qui viennent de se heurter, dont au moins un corps libre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shock {
    pub a: ColliderId,
    pub b: ColliderId,
    pub point: DVec3,
    /// Vitesse à laquelle ils se rapprochaient.
    pub speed: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Home {
    Still,
    Moving,
    Loose,
    Endless,
    Empty,
}

#[derive(Debug)]
struct Entry {
    collider: Collider,
    before: Transform,
    bounds: Aabb,
    home: Home,
    /// Pas écoulés depuis le dernier déplacement.
    rest: u32,
    /// Change avec la forme.
    version: u32,
}

#[derive(Debug, Default)]
struct Slot {
    generation: u32,
    entry: Option<Entry>,
}

/// Ensemble des solides, rangés pour être retrouvés vite.
#[derive(Debug)]
pub struct Space {
    /// Pesanteur des corps libres.
    pub gravity: Vec3,
    slots: Vec<Slot>,
    free: Vec<u32>,
    still: Tree,
    still_count: usize,
    moving: Tree,
    loose: Vec<u32>,
    endless: Vec<u32>,
    movers: Vec<u32>,
    bodies: Bodies,
    /// Zones où quelque chose a changé, à réveiller au prochain pas.
    pub(crate) disturbed: Vec<Aabb>,
}

impl Default for Space {
    fn default() -> Self {
        Self {
            gravity: Vec3::new(0.0, -9.81, 0.0),
            slots: Vec::new(),
            free: Vec::new(),
            still: Tree::default(),
            still_count: 0,
            moving: Tree::default(),
            loose: Vec::new(),
            endless: Vec::new(),
            movers: Vec::new(),
            bodies: Bodies::default(),
            disturbed: Vec::new(),
        }
    }
}

impl Space {
    pub fn add(&mut self, collider: Collider) -> ColliderId {
        let index = self.free.pop().unwrap_or_else(|| {
            self.slots.push(Slot::default());
            self.slots.len() as u32 - 1
        });
        let entry = Entry {
            before: collider.place,
            bounds: Aabb::NOWHERE,
            home: Home::Empty,
            rest: SETTLED,
            version: 0,
            collider,
        };
        self.slots[index as usize].entry = Some(entry);
        self.file(index);
        self.disturb(index, 0.0);
        ColliderId { index, generation: self.slots[index as usize].generation }
    }

    pub fn remove(&mut self, id: ColliderId) {
        if self.get(id).is_some() {
            self.disturb(id.index, 0.0);
            self.bodies.remove(id);
            let slot = &mut self.slots[id.index as usize];
            slot.generation = slot.generation.wrapping_add(1);
            slot.entry = None;
            for list in [&mut self.loose, &mut self.endless, &mut self.movers] {
                list.retain(|index| *index != id.index);
            }
            self.free.push(id.index);
        }
    }

    pub fn get(&self, id: ColliderId) -> Option<&Collider> {
        self.entry(id).map(|entry| &entry.collider)
    }

    fn entry(&self, id: ColliderId) -> Option<&Entry> {
        let slot = self.slots.get(id.index as usize)?;
        slot.entry.as_ref().filter(|_| slot.generation == id.generation)
    }

    pub fn len(&self) -> usize {
        self.slots.len() - self.free.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Déplace un solide en emportant ce qui repose dessus.
    pub fn move_to(&mut self, id: ColliderId, place: Transform) {
        if self.get(id).is_some_and(|collider| collider.place != place) {
            self.disturb(id.index, 0.0);
            self.shift(id, place, Some(0.0));
        }
    }

    /// Déplace un solide, et réveille ce qui en est plus proche que `disturbs`.
    pub(crate) fn shift(&mut self, id: ColliderId, place: Transform, disturbs: Option<f32>) {
        let Some(entry) = self.entry_mut(id) else {
            return;
        };
        entry.collider.place = place;
        if std::mem::replace(&mut entry.rest, 0) >= SETTLED {
            self.movers.push(id.index);
        }
        self.file(id.index);
        if let Some(margin) = disturbs {
            self.disturb(id.index, margin);
        }
    }

    /// Modifie un solide sans rien emporter : forme, couches, téléportation.
    pub fn change(&mut self, id: ColliderId, edit: impl FnOnce(&mut Collider)) {
        self.alter(id, |collider| {
            let before = Arc::as_ptr(&collider.shape);
            edit(collider);
            !std::ptr::eq(before, Arc::as_ptr(&collider.shape))
        });
    }

    /// Réveille les corps proches d'un endroit dont le décor vient de changer.
    pub fn stir(&mut self, place: DVec3, reach: f32) {
        self.disturbed.push(Aabb::in_world(place, Vec3::splat(reach)));
    }

    /// `edit` rend vrai si la forme a changé.
    fn alter(&mut self, id: ColliderId, edit: impl FnOnce(&mut Collider) -> bool) {
        if self.get(id).is_none() {
            return;
        }
        self.disturb(id.index, 0.0);
        if let Some(entry) = self.entry_mut(id)
            && edit(&mut entry.collider)
        {
            entry.version = entry.version.wrapping_add(1);
        }
        self.file(id.index);
        self.disturb(id.index, 0.0);
    }

    fn disturb(&mut self, index: u32, margin: f32) {
        if let Some(entry) = &self.slots[index as usize].entry
            && !entry.collider.is_sensor
            && entry.home != Home::Empty
        {
            let area = match entry.home {
                Home::Endless => Aabb::EVERYWHERE,
                _ => entry.bounds.grown(margin + 1.0e-2),
            };
            self.disturbed.push(area);
        }
    }

    /// Laisse un solide tomber et rouler librement, ou le fige de nouveau.
    pub fn set_body(&mut self, id: ColliderId, body: Option<Body>) {
        match (body, self.get(id).cloned()) {
            (Some(body), Some(collider)) => {
                self.bodies.set(id, &collider, self.version(id), body);
            }
            _ => self.bodies.remove(id),
        }
    }

    pub fn body(&self, id: ColliderId) -> Option<&Body> {
        self.bodies.get(id)
    }

    /// Accès en écriture, qui réveille le corps.
    pub fn body_mut(&mut self, id: ColliderId) -> Option<&mut Body> {
        self.bodies.get_mut(id)
    }

    /// Corps libres, avec vrai pour ceux qui dorment.
    pub fn bodies(&self) -> impl Iterator<Item = (ColliderId, &Body, bool)> {
        self.bodies.iter()
    }

    pub fn is_asleep(&self, id: ColliderId) -> bool {
        self.bodies.is_asleep(id)
    }

    /// Donne un choc à un corps, en un point du monde.
    pub fn push(&mut self, id: ColliderId, point: DVec3, impulse: Vec3) {
        if let Some(place) = self.get(id).map(|collider| collider.place) {
            self.bodies.push(id, &place, point, impulse);
        }
    }

    pub(crate) fn shove(&mut self, walker: &Walker, delta: f32) {
        let mut bodies = std::mem::take(&mut self.bodies);
        bodies.shove(self, walker, delta);
        self.bodies = bodies;
    }

    /// Corps déplacés ou endormis par le dernier pas.
    pub fn moved(&self) -> &[ColliderId] {
        &self.bodies.moved
    }

    /// Chocs du dernier pas, pour un bruit, une poussière ou des dégâts.
    pub fn shocks(&self) -> &[Shock] {
        &self.bodies.shocks
    }

    /// Avance les corps libres d'un pas, à appeler entre `start_step` et `end_step`, une fois le
    /// décor mobile déplacé.
    pub fn simulate(&mut self, delta: f32) {
        if delta > 0.0 {
            let mut bodies = std::mem::take(&mut self.bodies);
            bodies.step(self, delta);
            self.bodies = bodies;
        }
    }

    /// Modifie des cases d'une grille solide.
    pub fn edit_blocks(&mut self, id: ColliderId, edit: impl FnOnce(&mut crate::Blocks)) {
        self.alter(id, |collider| {
            if let Shape::Blocks(blocks) = Arc::make_mut(&mut collider.shape) {
                edit(blocks);
            }
            true
        });
    }

    /// À appeler avant les déplacements d'un pas : ils se mesurent à partir de là.
    pub fn start_step(&mut self) {
        let (slots, loose) = (&mut self.slots, &mut self.loose);
        self.movers.retain(|index| {
            let Some(entry) = &mut slots[*index as usize].entry else {
                return false;
            };
            entry.before = entry.collider.place;
            entry.rest += 1;
            let is_moving = entry.rest < SETTLED;
            if !is_moving && entry.home == Home::Moving {
                entry.home = Home::Loose;
                loose.push(*index);
            }
            is_moving
        });
    }

    /// À appeler après les déplacements d'un pas, pour que les recherches restent rapides.
    pub fn end_step(&mut self) {
        for index in &self.movers {
            if let Some(entry) = &mut self.slots[*index as usize].entry
                && entry.home == Home::Loose
            {
                entry.home = Home::Moving;
            }
        }
        let slots = &self.slots;
        self.loose.retain(|index| slots[*index as usize].is_in(Home::Loose));
        self.moving = plant(slots, self.movers.iter().copied(), Home::Moving);
        if self.loose.len() > WAITING + self.still_count / 16 {
            for index in self.loose.drain(..) {
                if let Some(entry) = &mut self.slots[index as usize].entry {
                    entry.home = Home::Still;
                }
            }
            self.still = plant(&self.slots, 0..self.slots.len() as u32, Home::Still);
            self.still_count = self.still.len();
        }
    }

    /// Premier solide sur le chemin d'un rayon.
    pub fn raycast(
        &self,
        origin: DVec3,
        direction: Vec3,
        reach: f32,
        filter: &Filter,
    ) -> Option<Hit> {
        let direction = direction.try_normalize()?;
        let mut found: Option<Hit> = None;
        let mut test = |index: u32, entry: &Entry| {
            let nearest = found.map_or(reach, |hit| hit.distance);
            let place = &entry.collider.place;
            let local = place.rotation.conjugate() * direction;
            let base = place.inverse_apply(origin);
            let limit = nearest / place.scale;
            if let Some((distance, normal)) = entry.collider.shape.cast(base, local, limit) {
                let distance = distance * place.scale;
                if distance <= nearest {
                    found = Some(Hit {
                        collider: self.id_of(index),
                        owner: entry.collider.owner,
                        point: origin + direction.as_dvec3() * f64::from(distance),
                        normal: place.rotation * normal,
                        distance,
                    });
                }
            }
            found.map_or(reach, |hit| hit.distance)
        };
        let ray = Ray::new(origin.as_vec3(), direction);
        for (tree, home) in [(&self.still, Home::Still), (&self.moving, Home::Moving)] {
            tree.along(&ray, reach, &mut |index| match self.seen(index, home, filter) {
                Some(entry) => test(index, entry),
                None => reach,
            });
        }
        for index in &self.loose {
            if let Some(entry) = self.seen(*index, Home::Loose, filter)
                && entry.bounds.entry(&ray).is_some_and(|start| start <= reach)
            {
                test(*index, entry);
            }
        }
        for index in &self.endless {
            if let Some(entry) = self.seen(*index, Home::Endless, filter) {
                test(*index, entry);
            }
        }
        found
    }

    /// Premier solide rencontré par une boule en mouvement : projectile, recul d'une caméra. Le
    /// point rendu est le centre de la boule à l'arrêt.
    pub fn sweep(&self, centre: DVec3, radius: f32, motion: Vec3, filter: &Filter) -> Option<Hit> {
        let probe = Probe::ball(Vec3::ZERO, radius);
        let length = motion.length();
        let count = (length / (radius * 0.5)).ceil().clamp(1.0, 4096.0);
        let at = |share: f32| centre + (motion * share).as_dvec3();
        // Ce dont on s'éloigne déjà n'arrête pas.
        let blocker = |share: f32| {
            let mut found: Option<Touch> = None;
            self.touch(at(share), &probe, 0.0, filter, &mut |touch| {
                let is_ahead = touch.normal.dot(motion) < 0.0;
                if touch.depth > 0.0
                    && is_ahead
                    && found.is_none_or(|best| touch.depth > best.depth)
                {
                    found = Some(touch);
                }
            });
            found
        };
        let (index, mut touch) =
            (0..=count as u32).find_map(|index| Some((index, blocker(index as f32 / count)?)))?;
        let (mut free, mut stuck) = (index.saturating_sub(1) as f32 / count, index as f32 / count);
        for _ in 0..12 {
            let middle = (free + stuck) * 0.5;
            match blocker(middle) {
                Some(closer) => (stuck, touch) = (middle, closer),
                None => free = middle,
            }
        }
        Some(Hit {
            collider: touch.collider,
            owner: touch.owner,
            point: at(free),
            normal: touch.normal,
            distance: length * free,
        })
    }

    /// Solides touchés par une boule, capteurs compris si le filtre le demande.
    pub fn touching(&self, centre: DVec3, radius: f32, filter: &Filter) -> Vec<Touch> {
        let mut found: Vec<Touch> = Vec::new();
        self.touch(centre, &Probe::ball(Vec3::ZERO, radius), 0.0, filter, &mut |touch| match found
            .iter_mut()
            .find(|known| known.collider == touch.collider)
        {
            Some(known) if known.depth < touch.depth => *known = touch,
            Some(_) => {}
            None => found.push(touch),
        });
        found
    }

    /// Déplacement, au cours du dernier pas, d'un point solidaire d'un solide.
    pub fn carry(&self, id: ColliderId, point: DVec3) -> Vec3 {
        let entry = self.entry(id).filter(|entry| entry.before != entry.collider.place);
        entry.map_or(Vec3::ZERO, |entry| {
            let held = entry.before.inverse_apply(point);
            (entry.collider.place.apply(held) - point).as_vec3()
        })
    }

    pub(crate) fn bounds(&self, id: ColliderId) -> Aabb {
        self.entry(id).map_or(Aabb::NOWHERE, |entry| entry.bounds)
    }

    pub(crate) fn version(&self, id: ColliderId) -> u32 {
        self.entry(id).map_or(0, |entry| entry.version)
    }

    /// Rencontres d'une sonde placée par rapport à `base`.
    pub(crate) fn touch(
        &self,
        base: DVec3,
        probe: &Probe,
        margin: f32,
        filter: &Filter,
        visit: &mut dyn FnMut(Touch),
    ) {
        let spot = probe.bounds(margin);
        let area = Aabb::in_world(base + spot.centre().as_dvec3(), spot.half());
        self.near(&area, filter, &mut |id, collider| {
            collider.touch(base, probe, margin, &mut |contact| {
                visit(Touch {
                    collider: id,
                    owner: collider.owner,
                    point: base + contact.point.as_dvec3(),
                    normal: contact.normal,
                    depth: contact.depth,
                });
            });
        });
    }

    /// Solides dont la boîte croise une zone.
    pub(crate) fn near(
        &self,
        area: &Aabb,
        filter: &Filter,
        visit: &mut dyn FnMut(ColliderId, &Collider),
    ) {
        for (tree, home) in [(&self.still, Home::Still), (&self.moving, Home::Moving)] {
            tree.overlaps(area, &mut |index| {
                if let Some(entry) = self.seen(index, home, filter) {
                    visit(self.id_of(index), &entry.collider);
                }
            });
        }
        for index in &self.loose {
            if let Some(entry) = self.seen(*index, Home::Loose, filter)
                && entry.bounds.overlaps(area)
            {
                visit(self.id_of(*index), &entry.collider);
            }
        }
        for index in &self.endless {
            if let Some(entry) = self.seen(*index, Home::Endless, filter) {
                visit(self.id_of(*index), &entry.collider);
            }
        }
    }

    fn seen(&self, index: u32, home: Home, filter: &Filter) -> Option<&Entry> {
        self.slots[index as usize].entry.as_ref().filter(|entry| {
            entry.home == home
                && entry.collider.layers & filter.layers != 0
                && (filter.sensors || !entry.collider.is_sensor)
                && filter.ignored != Some(self.id_of(index))
        })
    }

    fn id_of(&self, index: u32) -> ColliderId {
        ColliderId { index, generation: self.slots[index as usize].generation }
    }

    fn entry_mut(&mut self, id: ColliderId) -> Option<&mut Entry> {
        let slot = self.slots.get_mut(id.index as usize)?;
        slot.entry.as_mut().filter(|_| slot.generation == id.generation)
    }

    /// Range un solide là où les recherches le trouveront d'ici la fin du pas.
    fn file(&mut self, index: u32) {
        let Some(entry) = &mut self.slots[index as usize].entry else {
            return;
        };
        let was = entry.home;
        entry.bounds = Aabb::NOWHERE;
        entry.home = match entry.collider.shape.bounds() {
            None => Home::Empty,
            Some(_) if entry.collider.shape.is_endless() => Home::Endless,
            Some(bounds) => {
                entry.bounds = place_bounds(&entry.collider.place, &bounds);
                Home::Loose
            }
        };
        let now = entry.home;
        if was != now {
            if was == Home::Loose {
                self.loose.retain(|known| *known != index);
            }
            if was == Home::Endless {
                self.endless.retain(|known| *known != index);
            }
            match now {
                Home::Loose => self.loose.push(index),
                Home::Endless => self.endless.push(index),
                _ => {}
            }
        }
    }
}

fn plant(slots: &[Slot], indices: impl Iterator<Item = u32>, home: Home) -> Tree {
    let boxes = indices.filter_map(|index| {
        let entry = slots[index as usize].entry.as_ref()?;
        (entry.home == home).then_some((entry.bounds, index))
    });
    Tree::new(boxes.collect())
}

impl Slot {
    fn is_in(&self, home: Home) -> bool {
        self.entry.as_ref().is_some_and(|entry| entry.home == home)
    }
}

fn place_bounds(place: &Transform, bounds: &Aabb) -> Aabb {
    let turn = Mat3::from_quat(place.rotation);
    let half = bounds.half() * place.scale;
    let reach =
        turn.x_axis.abs() * half.x + turn.y_axis.abs() * half.y + turn.z_axis.abs() * half.z;
    Aabb::in_world(place.apply(bounds.centre().as_dvec3()), reach)
}
