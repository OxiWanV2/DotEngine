use std::ops::{Index, IndexMut};
use std::sync::Arc;

use dot_core::Transform;
use dot_core::rng::hash;
use dot_physics::{Blocks, Body, ColliderId, Filter, Shape, Space, Walker};
use dot_render::{Instance, Lamp, ModelId, Pose};
use glam::{Affine3A, DVec3, Quat, Vec3};
use rayon::prelude::*;

use crate::animator::Animator;
use crate::models::{ModelInfo, Models};
use crate::solid::Solid;

/// Désigne un objet. Une fois l'objet retiré, son identifiant ne désigne plus jamais rien.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ObjectId {
    index: u32,
    generation: u32,
}

impl ObjectId {
    /// Numéro porté par le solide de l'objet. Zéro désigne un solide sans objet.
    fn owner(self) -> u64 {
        (u64::from(self.generation) << 32 | u64::from(self.index)).wrapping_add(1)
    }

    fn of_owner(owner: u64) -> Option<Self> {
        let number = owner.checked_sub(1)?;
        Some(Self { index: number as u32, generation: (number >> 32) as u32 })
    }
}

/// Premier solide rencontré par un rayon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Impact {
    /// Rien si le solide n'appartient à aucun objet.
    pub object: Option<ObjectId>,
    pub point: DVec3,
    /// Direction qui sort du solide.
    pub normal: Vec3,
    pub distance: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Object {
    pub name: String,
    /// Placement par rapport au parent, ou au monde sans parent.
    pub transform: Transform,
    pub model: Option<ModelId>,
    /// Un objet masqué masque aussi ses enfants.
    pub visible: bool,
    /// Multiplie la couleur des points.
    pub tint: [u8; 3],
    /// Fait varier les détails d'un objet à l'autre. Choisie toute seule si elle vaut zéro.
    pub seed: u32,
    /// Fait de l'ombre au soleil.
    pub shadow: bool,
    /// Lampe portée par l'objet, placée dans son repère.
    pub lamp: Option<Lamp>,
    pub animator: Animator,
    pub solid: Option<Solid>,
    /// Laisse un objet solide et sans parent tomber, rouler et se faire pousser.
    pub body: Option<Body>,
    /// Fait de l'objet un personnage, dont l'origine est entre les pieds. Il faut `wish` pour le
    /// faire marcher.
    pub walker: Option<Walker>,
}

impl Default for Object {
    fn default() -> Self {
        Self {
            name: String::new(),
            transform: Transform::IDENTITY,
            model: None,
            visible: true,
            tint: [255; 3],
            seed: 0,
            shadow: true,
            lamp: None,
            animator: Animator::default(),
            solid: None,
            body: None,
            walker: None,
        }
    }
}

impl Object {
    pub fn new(model: ModelId, transform: Transform) -> Self {
        Self { model: Some(model), transform, ..Self::default() }
    }

    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    pub fn tinted(mut self, tint: [u8; 3]) -> Self {
        self.tint = tint;
        self
    }

    /// Ne fait pas d'ombre : nuage, halo, décor trop lointain.
    pub fn shadowless(mut self) -> Self {
        self.shadow = false;
        self
    }

    pub fn solid(mut self, solid: Solid) -> Self {
        self.solid = Some(solid);
        self
    }

    pub fn body(mut self, body: Body) -> Self {
        self.body = Some(body);
        self
    }

    pub fn walker(mut self, walker: Walker) -> Self {
        self.walker = Some(walker);
        self
    }
}

#[derive(Clone, Copy, Debug)]
struct Parent {
    index: u32,
    group: Option<u16>,
}

/// Solide tenu par un objet, et derniers réglages accordés avec lui : ce qui en diffère a été
/// changé par le jeu.
#[derive(Clone, Copy, Debug)]
struct Hold {
    id: ColliderId,
    place: Transform,
    offset: Vec3,
    body: Option<Body>,
}

#[derive(Debug)]
struct Entry {
    object: Object,
    parent: Option<Parent>,
    children: Vec<u32>,
    depth: u32,
    before: Transform,
    now: Transform,
    is_shown: bool,
    instance: Option<u32>,
    hold: Option<Hold>,
    /// Modifié depuis le dernier pas.
    is_stale: bool,
    /// À montrer directement à sa place, sans glisser depuis la précédente.
    is_snapped: bool,
}

impl Entry {
    fn know_body(&mut self, body: Option<Body>) {
        self.object.body = body;
        if let Some(hold) = &mut self.hold {
            hold.body = body;
        }
    }

    fn shown(&self, blend: f32) -> Transform {
        if self.before == self.now { self.now } else { self.before.lerp(&self.now, blend) }
    }
}

#[derive(Debug, Default)]
struct Slot {
    generation: u32,
    entry: Option<Box<Entry>>,
    is_awake: bool,
    is_lit: bool,
    is_walking: bool,
}

/// Objets de la scène.
///
/// Un objet immobile ne coûte rien : seuls ceux qui bougent, s'animent ou viennent d'être modifiés
/// sont recalculés.
#[derive(Debug, Default)]
pub struct World {
    /// Solides du monde. Ceux des objets suivent tout seuls à la fin de chaque pas ; un jeu peut y
    /// ajouter les siens.
    pub space: Space,
    pub(crate) models: Models,
    slots: Vec<Slot>,
    free: Vec<u32>,
    awake: Vec<u32>,
    lit: Vec<u32>,
    walkers: Vec<u32>,
    levels: Vec<Vec<u32>>,
    pub(crate) instances: Vec<Instance>,
    owners: Vec<u32>,
    pub(crate) blend: f32,
}

impl World {
    pub fn spawn(&mut self, mut object: Object) -> ObjectId {
        let index = self.free.pop().unwrap_or_else(|| {
            self.slots.push(Slot::default());
            self.slots.len() as u32 - 1
        });
        if object.seed == 0 {
            object.seed = hash(index + 1).max(1);
        }
        let place = object.transform;
        let is_shown = object.visible;
        let slot = &mut self.slots[index as usize];
        slot.entry = Some(Box::new(Entry {
            object,
            parent: None,
            children: Vec::new(),
            depth: 0,
            before: place,
            now: place,
            is_shown,
            instance: None,
            hold: None,
            is_stale: true,
            is_snapped: true,
        }));
        let id = ObjectId { index, generation: slot.generation };
        self.wake(index);
        id
    }

    /// Crée un objet attaché à un autre. Le parent doit exister.
    pub fn spawn_in(&mut self, parent: ObjectId, object: Object) -> ObjectId {
        let child = self.spawn(object);
        self.attach(child, parent);
        child
    }

    /// Retire un objet et tous ses enfants.
    pub fn remove(&mut self, id: ObjectId) {
        let Some(entry) = self.entry(id) else {
            return;
        };
        if let Some(parent) = entry.parent
            && let Some(parent) = self.slots[parent.index as usize].entry.as_mut()
        {
            parent.children.retain(|child| *child != id.index);
        }
        let mut doomed = vec![id.index];
        while let Some(index) = doomed.pop() {
            let slot = &mut self.slots[index as usize];
            slot.generation = slot.generation.wrapping_add(1);
            if let Some(entry) = slot.entry.take() {
                doomed.extend(entry.children);
                self.free.push(index);
                if let Some(instance) = entry.instance {
                    self.drop_instance(instance);
                }
                if let Some(hold) = entry.hold {
                    self.space.remove(hold.id);
                }
            }
        }
    }

    pub fn contains(&self, id: ObjectId) -> bool {
        self.entry(id).is_some()
    }

    pub fn get(&self, id: ObjectId) -> Option<&Object> {
        self.entry(id).map(|entry| &entry.object)
    }

    pub fn get_mut(&mut self, id: ObjectId) -> Option<&mut Object> {
        self.entry(id)?;
        self.wake(id.index);
        let entry = self.slots[id.index as usize].entry.as_mut()?;
        entry.is_stale = true;
        Some(&mut entry.object)
    }

    pub fn len(&self) -> usize {
        self.slots.len() - self.free.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn iter(&self) -> impl Iterator<Item = (ObjectId, &Object)> {
        self.slots.iter().enumerate().filter_map(|(index, slot)| {
            let id = ObjectId { index: index as u32, generation: slot.generation };
            slot.entry.as_ref().map(|entry| (id, &entry.object))
        })
    }

    pub fn find(&self, name: &str) -> Option<ObjectId> {
        self.iter().find(|(_, object)| object.name == name).map(|(id, _)| id)
    }

    pub fn parent(&self, id: ObjectId) -> Option<ObjectId> {
        self.entry(id)?.parent.map(|parent| self.id_of(parent.index))
    }

    pub fn children(&self, id: ObjectId) -> impl Iterator<Item = ObjectId> {
        let children = self.entry(id).map_or(&[][..], |entry| &entry.children);
        children.iter().map(|index| self.id_of(*index))
    }

    /// Attache un objet à un autre, dont il suit alors les mouvements. Son placement est désormais
    /// lu dans le repère du parent. Rend faux si l'un des deux n'existe plus ou si le lien
    /// formerait une boucle.
    pub fn attach(&mut self, child: ObjectId, parent: ObjectId) -> bool {
        self.link(child, parent, None)
    }

    /// Attache un objet au pivot d'un groupe du parent, par exemple un outil dans une main.
    pub fn attach_to_group(&mut self, child: ObjectId, parent: ObjectId, group: u16) -> bool {
        self.link(child, parent, Some(group))
    }

    /// Détache un objet de son parent sans le déplacer.
    pub fn detach(&mut self, id: ObjectId) {
        let place = self.place(id);
        let Some(entry) = self.entry_mut(id) else {
            return;
        };
        entry.object.transform = place;
        if let Some(parent) = entry.parent.take()
            && let Some(parent) = self.slots[parent.index as usize].entry.as_mut()
        {
            parent.children.retain(|child| *child != id.index);
        }
        self.set_depth(id.index, 0);
        self.get_mut(id);
    }

    /// Placement exact d'un objet dans le monde, à l'instant du calcul.
    pub fn place(&self, id: ObjectId) -> Transform {
        self.entry(id).map_or(Transform::IDENTITY, |entry| self.locate(entry).0)
    }

    /// Placement affiché, entre les deux derniers pas : celui que doit suivre une caméra.
    pub fn shown(&self, id: ObjectId) -> Transform {
        self.entry(id).map_or(Transform::IDENTITY, |entry| {
            if entry.is_snapped { self.locate(entry).0 } else { entry.shown(self.blend) }
        })
    }

    /// Montre un objet et ses enfants directement à leur place actuelle, sans glissement depuis
    /// la précédente : téléportation, objet tenu devant la caméra.
    pub fn snap(&mut self, id: ObjectId) {
        if !self.contains(id) {
            return;
        }
        let mut pending = vec![id.index];
        while let Some(index) = pending.pop() {
            self.wake(index);
            if let Some(entry) = &mut self.slots[index as usize].entry {
                entry.is_snapped = true;
                pending.extend(&entry.children);
            }
        }
    }

    /// Solide d'un objet dans l'espace, par exemple pour qu'une recherche l'ignore.
    pub fn collider(&self, id: ObjectId) -> Option<ColliderId> {
        self.entry(id)?.hold.map(|hold| hold.id)
    }

    pub fn object_of(&self, collider: ColliderId) -> Option<ObjectId> {
        let id = ObjectId::of_owner(self.space.get(collider)?.owner)?;
        (self.collider(id) == Some(collider)).then_some(id)
    }

    /// Premier solide sur le chemin d'un rayon.
    pub fn raycast(
        &self,
        origin: DVec3,
        direction: Vec3,
        reach: f32,
        filter: &Filter,
    ) -> Option<Impact> {
        let hit = self.space.raycast(origin, direction, reach, filter)?;
        Some(Impact {
            object: self.object_of(hit.collider),
            point: hit.point,
            normal: hit.normal,
            distance: hit.distance,
        })
    }

    /// Donne un choc à un corps, en un point du monde.
    pub fn push(&mut self, id: ObjectId, point: DVec3, impulse: Vec3) {
        if let Some(collider) = self.solidify(id) {
            self.space.push(collider, point, impulse);
            let body = self.space.body(collider).copied();
            if let Some(entry) = self.entry_mut(id) {
                entry.know_body(body);
            }
        }
    }

    /// Réveille les corps proches d'un endroit dont le décor vient de changer.
    pub fn stir(&mut self, place: DVec3, reach: f32) {
        self.space.stir(place, reach);
    }

    /// Modifie les cases d'un objet dont le solide est une grille.
    pub fn edit_blocks(&mut self, id: ObjectId, edit: impl FnOnce(&mut Blocks)) {
        let Some(collider) = self.solidify(id) else {
            return;
        };
        // Avec une seconde référence sur la forme, toutes ses cases seraient copiées.
        let empty = Arc::new(Shape::Ball { radius: 0.0 });
        let solid = self.entry_mut(id).and_then(|entry| entry.object.solid.as_mut());
        if let Some(solid) = solid {
            solid.shape = empty;
        }
        self.space.edit_blocks(collider, edit);
        let shape = self.space.get(collider).map(|collider| collider.shape.clone());
        let solid = self.entry_mut(id).and_then(|entry| entry.object.solid.as_mut());
        if let (Some(solid), Some(shape)) = (solid, shape) {
            solid.shape = shape;
        }
    }

    fn entry(&self, id: ObjectId) -> Option<&Entry> {
        let slot = self.slots.get(id.index as usize)?;
        slot.entry.as_deref().filter(|_| slot.generation == id.generation)
    }

    fn entry_mut(&mut self, id: ObjectId) -> Option<&mut Entry> {
        let slot = self.slots.get_mut(id.index as usize)?;
        slot.entry.as_deref_mut().filter(|_| slot.generation == id.generation)
    }

    fn at(&self, index: u32) -> Option<&Entry> {
        self.slots[index as usize].entry.as_deref()
    }

    fn id_of(&self, index: u32) -> ObjectId {
        ObjectId { index, generation: self.slots[index as usize].generation }
    }

    fn wake(&mut self, index: u32) {
        let slot = &mut self.slots[index as usize];
        if !slot.is_awake {
            slot.is_awake = true;
            self.awake.push(index);
        }
    }

    fn link(&mut self, child: ObjectId, parent: ObjectId, group: Option<u16>) -> bool {
        if !self.contains(child) || !self.contains(parent) {
            return false;
        }
        let mut above = Some(parent.index);
        while let Some(index) = above {
            if index == child.index {
                return false;
            }
            above = self.at(index).and_then(|entry| entry.parent).map(|parent| parent.index);
        }
        let old = self.entry(child).and_then(|entry| entry.parent);
        if let Some(old) = old.and_then(|old| self.slots[old.index as usize].entry.as_mut()) {
            old.children.retain(|known| *known != child.index);
        }
        let mut depth = 0;
        if let Some(entry) = self.entry_mut(parent) {
            entry.children.push(child.index);
            depth = entry.depth + 1;
        }
        if let Some(entry) = self.entry_mut(child) {
            entry.parent = Some(Parent { index: parent.index, group });
        }
        self.set_depth(child.index, depth);
        self.get_mut(child);
        self.snap(child);
        true
    }

    fn set_depth(&mut self, index: u32, depth: u32) {
        let mut pending = vec![(index, depth)];
        while let Some((index, depth)) = pending.pop() {
            if let Some(entry) = &mut self.slots[index as usize].entry {
                entry.depth = depth;
                pending.extend(entry.children.iter().map(|child| (*child, depth + 1)));
            }
        }
    }

    fn info(&self, entry: &Entry) -> Option<&Arc<ModelInfo>> {
        self.models.get(entry.object.model?)
    }

    /// Placement et visibilité d'un objet, d'après l'état actuel de tous ses parents.
    fn locate(&self, entry: &Entry) -> (Transform, bool) {
        let above = entry.parent.and_then(|parent| Some((self.at(parent.index)?, parent.group)));
        let Some((parent, group)) = above else {
            return (entry.object.transform, entry.object.visible);
        };
        let (place, is_shown) = self.locate(parent);
        (self.stand_on(parent, place, group, entry), is_shown && entry.object.visible)
    }

    fn stand_on(
        &self,
        parent: &Entry,
        place: Transform,
        group: Option<u16>,
        entry: &Entry,
    ) -> Transform {
        let socket = group.and_then(|group| {
            let info = self.info(parent)?;
            let matrix = *parent.object.animator.pose(info, 0.0).get(usize::from(group))?;
            let pivot = Vec3::from(info.groups[usize::from(group)].pivot);
            Some(rigid(&(matrix * Affine3A::from_translation(pivot))))
        });
        let base = socket.map_or(place, |socket| place.then(&socket));
        base.then(&entry.object.transform)
    }

    /// Fait avancer les animations, les corps et les personnages, et fige le placement de chaque
    /// objet pour ce pas.
    pub(crate) fn step(&mut self, delta: f32) {
        self.space.start_step();
        self.place_all(delta);
        self.space.simulate(delta);
        for collider in self.space.moved().to_vec() {
            self.follow(collider);
        }
        if delta > 0.0 {
            let mut walkers = std::mem::take(&mut self.walkers);
            walkers.retain(|index| self.walk(*index, delta));
            self.walkers = walkers;
        }
        self.space.end_step();
    }

    fn place_all(&mut self, delta: f32) {
        let mut levels = std::mem::take(&mut self.levels);
        for index in std::mem::take(&mut self.awake) {
            match &self.slots[index as usize].entry {
                Some(entry) => push_at(&mut levels, entry.depth, index),
                None => self.slots[index as usize].is_awake = false,
            }
        }
        let mut depth = 0;
        while depth < levels.len() {
            for index in std::mem::take(&mut levels[depth]) {
                self.awake.push(index);
                let is_leading = self.step_object(index, delta);
                self.settle_solid(index);
                if is_leading {
                    let entry = self.slots[index as usize].entry.as_mut();
                    let children = entry.map(|entry| std::mem::take(&mut entry.children));
                    let children = children.unwrap_or_default();
                    for child in &children {
                        let slot = &mut self.slots[*child as usize];
                        if !std::mem::replace(&mut slot.is_awake, true) {
                            push_at(&mut levels, depth as u32 + 1, *child);
                        }
                    }
                    if let Some(entry) = &mut self.slots[index as usize].entry {
                        entry.children = children;
                    }
                }
            }
            depth += 1;
        }
        self.levels = levels;
    }

    /// Rend vrai si les enfants de l'objet doivent suivre.
    fn step_object(&mut self, index: u32, delta: f32) -> bool {
        let Some(mut entry) = self.slots[index as usize].entry.take() else {
            return false;
        };
        if let Some(info) = self.info(&entry).cloned() {
            entry.object.animator.advance(delta, &info);
        }
        let above = entry.parent.and_then(|parent| Some((self.at(parent.index)?, parent.group)));
        let (place, is_shown) = match above {
            Some((parent, group)) => (
                self.stand_on(parent, parent.now, group, &entry),
                parent.is_shown && entry.object.visible,
            ),
            None => (entry.object.transform, entry.object.visible),
        };
        let follows = entry.is_stale
            || entry.now != place
            || entry.is_shown != is_shown
            || entry.object.animator.is_moving();
        entry.before = if entry.is_snapped { place } else { entry.now };
        entry.now = place;
        entry.is_shown = is_shown;
        entry.is_stale = false;
        self.slots[index as usize].entry = Some(entry);
        follows
    }

    /// Accorde tout de suite le solide d'un objet avec ses réglages actuels.
    fn solidify(&mut self, id: ObjectId) -> Option<ColliderId> {
        let place = self.place(id);
        let entry = self.entry_mut(id)?;
        entry.now = place;
        self.settle_solid(id.index);
        self.collider(id)
    }

    fn settle_solid(&mut self, index: u32) {
        let owner = self.id_of(index).owner();
        let slot = &mut self.slots[index as usize];
        let Some(entry) = &mut slot.entry else {
            return;
        };
        if entry.object.walker.is_some() && !std::mem::replace(&mut slot.is_walking, true) {
            self.walkers.push(index);
        }
        let place = entry.now;
        let is_sound = place.position.is_finite()
            && place.rotation.is_finite()
            && place.scale.is_finite()
            && place.scale > 0.0;
        let Some(solid) = entry.object.solid.as_ref().filter(|_| is_sound) else {
            if let Some(hold) = entry.hold.take() {
                self.space.remove(hold.id);
            }
            return;
        };
        let body = entry.object.body.filter(|_| entry.parent.is_none());
        let hold = entry.hold.filter(|hold| self.space.get(hold.id).is_some());
        let id = match hold {
            None => self.space.add(solid.placed(&place, owner)),
            Some(hold) => {
                let is_same = hold.offset == solid.offset
                    && self.space.get(hold.id).is_some_and(|known| solid.matches(known));
                // Une téléportation n'emporte pas ce qui repose dessus.
                let is_abrupt = entry.is_snapped || body.is_some();
                if !is_same || (hold.place != place && is_abrupt) {
                    self.space.change(hold.id, |known| *known = solid.placed(&place, owner));
                } else if hold.place != place {
                    self.space.move_to(hold.id, solid.placed(&place, owner).place);
                }
                hold.id
            }
        };
        let is_known = hold.is_some_and(|hold| hold.body == body);
        entry.hold = Some(Hold { id, place, offset: solid.offset, body });
        if !is_known {
            self.space.set_body(id, body);
        }
    }

    /// Replace un objet là où son corps est arrivé.
    fn follow(&mut self, collider: ColliderId) {
        let place = self.space.get(collider).map(|collider| collider.place);
        let body = self.space.body(collider).copied();
        if let (Some(id), Some(place)) = (self.object_of(collider), place)
            && let Some(entry) = self.entry_mut(id)
        {
            entry.know_body(body);
            let place = entry.object.solid.as_ref().map_or(place, |solid| solid.bearer(&place));
            if let Some(hold) = &mut entry.hold {
                hold.place = place;
            }
            self.relocate(id.index, place);
        }
    }

    /// Rend vrai tant que l'objet est un personnage.
    fn walk(&mut self, index: u32, delta: f32) -> bool {
        let slot = &mut self.slots[index as usize];
        let entry = slot.entry.as_mut();
        let found = entry.and_then(|entry| Some((entry.object.walker.take()?, entry)));
        let Some((mut walker, entry)) = found else {
            slot.is_walking = false;
            return false;
        };
        let place = entry.now;
        let is_free = entry.parent.is_none();
        if is_free {
            walker.position = place.position;
            walker.filter.ignored = entry.hold.map(|hold| hold.id).or(walker.filter.ignored);
            walker.step(&mut self.space, delta);
        }
        let position = walker.position;
        entry.object.walker = Some(walker);
        if is_free && position != place.position {
            self.relocate(index, Transform { position, ..place });
            self.settle_solid(index);
        }
        true
    }

    /// Déplace un objet sans parent en cours de pas, avec tout ce qu'il porte.
    fn relocate(&mut self, index: u32, place: Transform) {
        let Some(entry) = &mut self.slots[index as usize].entry else {
            return;
        };
        entry.object.transform = place;
        if std::mem::replace(&mut entry.now, place) == place {
            return;
        }
        let mut pending = entry.children.clone();
        self.wake(index);
        while let Some(index) = pending.pop() {
            let Some(mut entry) = self.slots[index as usize].entry.take() else {
                continue;
            };
            let parent = entry.parent.and_then(|link| Some((self.at(link.index)?, link.group)));
            if let Some((parent, group)) = parent {
                entry.now = self.stand_on(parent, parent.now, group, &entry);
            }
            pending.extend(&entry.children);
            self.slots[index as usize].entry = Some(entry);
            self.wake(index);
            self.settle_solid(index);
        }
    }

    /// Met à jour ce qui sera dessiné, `lag` secondes avant l'état du dernier pas.
    pub(crate) fn refresh(&mut self, lag: f32) {
        let mut awake = std::mem::take(&mut self.awake);
        let world = &*self;
        let poses: Vec<Option<Arc<Pose>>> = awake
            .par_iter()
            .with_min_len(32)
            .map(|index| world.pose(world.at(*index)?, lag))
            .collect();
        let mut poses = poses.into_iter();
        awake.retain(|index| {
            let stays = self.show(*index, poses.next().flatten());
            self.slots[*index as usize].is_awake = stays;
            stays
        });
        self.awake = awake;
    }

    fn pose(&self, entry: &Entry, lag: f32) -> Option<Arc<Pose>> {
        let info = self.info(entry)?;
        let last = entry.instance.and_then(|index| self.instances[index as usize].pose.as_ref());
        if !entry.object.animator.is_posed() && last.is_none() {
            return None;
        }
        let now = entry.object.animator.pose(info, lag);
        let past = last.filter(|last| last.now.len() == now.len()).map(|last| last.now.clone());
        Some(Arc::new(Pose { past: past.unwrap_or_else(|| now.clone()), now }))
    }

    /// Rend vrai tant que l'objet peut encore changer d'aspect sans qu'on y touche.
    fn show(&mut self, index: u32, pose: Option<Arc<Pose>>) -> bool {
        let Some(mut entry) = self.slots[index as usize].entry.take() else {
            return false;
        };
        let was_snapped = std::mem::replace(&mut entry.is_snapped, false);
        if was_snapped {
            (entry.now, entry.is_shown) = self.locate(&entry);
            entry.before = entry.now;
        }
        let transform = entry.shown(self.blend);
        let is_posed = pose.as_ref().is_some_and(|pose| pose.now != pose.past);
        let mut is_steady = !entry.is_stale
            && entry.before == entry.now
            && !entry.object.animator.is_moving()
            && !is_posed;
        match entry.object.model.filter(|_| entry.is_shown) {
            Some(model) => {
                let slot = entry.instance.unwrap_or_else(|| {
                    self.owners.push(index);
                    self.instances.push(Instance::new(model, transform));
                    self.instances.len() as u32 - 1
                });
                entry.instance = Some(slot);
                let instance = &mut self.instances[slot as usize];
                let past = if was_snapped { transform } else { instance.transform };
                is_steady &= past == transform;
                let Object { tint, seed, shadow, .. } = entry.object;
                *instance = Instance { model, transform, past, pose, tint, seed, shadow };
            }
            None => {
                if let Some(slot) = entry.instance.take() {
                    self.drop_instance(slot);
                }
            }
        }
        let has_lamp = entry.object.lamp.is_some();
        let slot = &mut self.slots[index as usize];
        slot.entry = Some(entry);
        if has_lamp && !slot.is_lit {
            slot.is_lit = true;
            self.lit.push(index);
        }
        !is_steady
    }

    fn drop_instance(&mut self, slot: u32) {
        self.instances.swap_remove(slot as usize);
        self.owners.swap_remove(slot as usize);
        if let Some(owner) = self.owners.get(slot as usize)
            && let Some(entry) = &mut self.slots[*owner as usize].entry
        {
            entry.instance = Some(slot);
        }
    }

    /// Ajoute les lampes portées par les objets visibles.
    pub(crate) fn gather_lamps(&mut self, lamps: &mut Vec<Lamp>) {
        let (slots, blend) = (&mut self.slots, self.blend);
        self.lit.retain(|index| {
            let slot = &mut slots[*index as usize];
            let entry = slot.entry.as_ref();
            let found = entry.and_then(|entry| Some((entry, entry.object.lamp?)));
            slot.is_lit = found.is_some();
            if let Some((entry, lamp)) = found
                && entry.is_shown
            {
                let place = entry.shown(blend);
                lamps.push(Lamp {
                    position: place.apply(lamp.position),
                    cone: lamp.cone.map(|(axis, angle)| (place.rotation * axis, angle)),
                    ..lamp
                });
            }
            found.is_some()
        });
    }
}

impl Index<ObjectId> for World {
    type Output = Object;

    fn index(&self, id: ObjectId) -> &Object {
        self.get(id).expect("objet retiré du monde")
    }
}

impl IndexMut<ObjectId> for World {
    fn index_mut(&mut self, id: ObjectId) -> &mut Object {
        self.get_mut(id).expect("objet retiré du monde")
    }
}

fn push_at(levels: &mut Vec<Vec<u32>>, depth: u32, index: u32) {
    let depth = depth as usize;
    if levels.len() <= depth {
        levels.resize_with(depth + 1, Vec::new);
    }
    levels[depth].push(index);
}

fn rigid(matrix: &Affine3A) -> Transform {
    let scale = matrix.matrix3.x_axis.length();
    let rotation = Quat::from_mat3a(&(matrix.matrix3 * scale.max(1.0e-6).recip())).normalize();
    Transform { position: matrix.translation.as_dvec3(), rotation, scale }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::f32::consts::FRAC_PI_2;

    use dot_core::rng::Rng;
    use dot_core::{Joint, Transform};
    use dot_format::{Grid, Group, Model};
    use dot_physics::{Blocks, Body, Collider, Filter, Ground, Shape, Walker};
    use glam::{DVec3, IVec3, Quat, Vec3};

    use super::{Object, ObjectId, World};
    use crate::solid::Solid;

    fn empty(x: f64, y: f64, z: f64) -> Object {
        Object { transform: Transform::at(DVec3::new(x, y, z)), ..Object::default() }
    }

    fn tick(world: &mut World) {
        world.step(1.0 / 60.0);
        world.refresh(0.0);
    }

    fn close(a: DVec3, b: DVec3) -> bool {
        a.distance(b) < 1.0e-5
    }

    #[test]
    fn un_enfant_suit_son_parent() {
        let mut world = World::default();
        let parent = world.spawn(empty(10.0, 0.0, 0.0));
        let child = world.spawn_in(parent, empty(1.0, 0.0, 0.0));
        let leaf = world.spawn_in(child, empty(0.0, 2.0, 0.0));
        tick(&mut world);
        assert!(close(world.shown(leaf).position, DVec3::new(11.0, 2.0, 0.0)));
        world[parent].transform.rotation = Quat::from_rotation_z(FRAC_PI_2);
        assert!(close(world.place(leaf).position, DVec3::new(8.0, 1.0, 0.0)));
        tick(&mut world);
        world.blend = 1.0;
        assert!(close(world.shown(leaf).position, DVec3::new(8.0, 1.0, 0.0)));
        world.detach(child);
        world.remove(parent);
        assert!(close(world.place(leaf).position, DVec3::new(8.0, 1.0, 0.0)));
        assert_eq!(world.len(), 2);
    }

    #[test]
    fn un_objet_glisse_d_un_pas_a_l_autre_sauf_a_sa_naissance() {
        let mut world = World::default();
        let id = world.spawn(Object::default());
        world[id].transform.position.x = 100.0;
        tick(&mut world);
        world.blend = 0.25;
        assert_eq!(world.shown(id).position.x, 100.0);
        world[id].transform.position.x = 104.0;
        world.step(0.0);
        assert_eq!(world.shown(id).position.x, 101.0);
        world[id].transform.position.x = 0.0;
        world.snap(id);
        assert_eq!(world.shown(id).position.x, 0.0);
        world.step(0.0);
        assert_eq!(world.shown(id).position.x, 0.0);
    }

    #[test]
    fn un_identifiant_retire_ne_designe_plus_rien() {
        let mut world = World::default();
        let first = world.spawn(Object::default());
        let child = world.spawn_in(first, Object::default().named("enfant"));
        world.remove(first);
        assert!(!world.contains(first) && !world.contains(child) && world.is_empty());
        let second = world.spawn(Object::default());
        assert!(world.get(first).is_none() && world.get(child).is_none());
        assert!(world.contains(second) && second != first && second != child);
        world.remove(first);
        assert_eq!(world.len(), 1);
    }

    #[test]
    fn un_lien_en_boucle_est_refuse() {
        let mut world = World::default();
        let ids: Vec<ObjectId> = (0..3).map(|_| world.spawn(Object::default())).collect();
        assert!(world.attach(ids[1], ids[0]) && world.attach(ids[2], ids[1]));
        assert!(!world.attach(ids[0], ids[2]) && !world.attach(ids[0], ids[0]));
        assert_eq!(world.parent(ids[2]), Some(ids[1]));
        assert!(world.attach(ids[2], ids[0]));
        assert_eq!(world.children(ids[0]).count(), 2);
        assert_eq!(world.children(ids[1]).count(), 0);
    }

    #[test]
    fn les_objets_immobiles_s_endorment() {
        let mut world = World::default();
        let ids: Vec<ObjectId> =
            (0..100).map(|i| world.spawn(empty(f64::from(i), 0.0, 0.0))).collect();
        (0..3).for_each(|_| tick(&mut world));
        assert!(world.awake.is_empty());
        world[ids[7]].transform.position.y = 1.0;
        tick(&mut world);
        assert_eq!(world.awake.len(), 1);
        (0..3).for_each(|_| tick(&mut world));
        assert!(world.awake.is_empty());
        assert_eq!(world.shown(ids[7]).position.y, 1.0);
    }

    #[test]
    fn un_objet_tenu_suit_le_groupe_de_son_porteur() {
        let mut model = Model::new();
        let arm = Group { parent: Some(0), pivot: [0.0, 1.0, 0.0], ..Group::new("bras") };
        model.groups.push(arm);
        let mut world = World::default();
        let id = dot_render::ModelId::default();
        world.models.insert(id, &model, None);
        let bearer = world.spawn(Object::new(id, Transform::at(DVec3::X * 5.0)));
        let tool = world.spawn(empty(1.0, 0.0, 0.0));
        assert!(world.attach_to_group(tool, bearer, 1));
        assert!(close(world.place(tool).position, DVec3::new(6.0, 1.0, 0.0)));
        let turn = Quat::from_rotation_z(FRAC_PI_2);
        let joint = Joint { translation: Vec3::ZERO, rotation: turn, scale: 1.0 };
        world[bearer].animator.adjust(1, joint);
        tick(&mut world);
        world.blend = 1.0;
        assert!(close(world.shown(tool).position, DVec3::new(5.0, 2.0, 0.0)));
    }

    fn grounded() -> World {
        let mut world = World::default();
        let ground = Shape::Ground(Ground::new(0.1, |_| 0.0));
        world.space.add(Collider::new(ground, Transform::IDENTITY));
        world
    }

    #[test]
    fn un_corps_tombe_avec_ce_qu_il_porte_puis_ne_coute_plus_rien() {
        let mut world = grounded();
        let model = dot_render::ModelId::default();
        let mut falling = Object::new(model, Transform::at(DVec3::Y * 2.0));
        falling = falling.solid(Solid::cuboid(Vec3::ONE)).body(Body::default());
        let id = world.spawn(falling);
        let cargo = world.spawn_in(id, empty(0.0, 1.0, 0.0));
        world.spawn_in(cargo, empty(0.0, 1.0, 0.0).solid(Solid::ball(0.2).sensor()));
        (0..30).for_each(|_| tick(&mut world));
        assert!(world[id].body.unwrap().velocity.y < -3.0);
        assert_eq!(world.instances[0].transform, world.shown(id));
        (0..200).for_each(|_| tick(&mut world));
        assert!((world.place(id).position.y - 0.5).abs() < 0.01, "{:?}", world.place(id));
        assert!((world.place(cargo).position.y - 1.5).abs() < 0.01);
        assert_eq!(world[id].body.unwrap().velocity, Vec3::ZERO);
        assert!(world.awake.is_empty() && world.space.moved().is_empty());

        // Le jeu reprend la main : une vitesse donnée, puis une téléportation.
        world[id].body.as_mut().unwrap().velocity = Vec3::Y * 8.0;
        (0..20).for_each(|_| tick(&mut world));
        assert!(world.place(id).position.y > 2.0);
        world[id].transform.position = DVec3::new(50.0, 4.0, 0.0);
        tick(&mut world);
        assert!(world.place(id).position.distance(DVec3::new(50.0, 4.0, 0.0)) < 0.2);
    }

    #[test]
    fn une_plateforme_emporte_sans_retard_ce_qu_elle_porte() {
        let mut world = grounded();
        let slab = Solid::cuboid(Vec3::new(6.0, 0.4, 6.0));
        let lift = world.spawn(empty(0.0, 1.0, 0.0).solid(slab));
        let load = Object { body: Some(Body::default()), ..empty(1.5, 1.7, 0.0) };
        let load = world.spawn(load.solid(Solid::cuboid(Vec3::ONE)));
        let walker = Object { walker: Some(Walker::default()), ..empty(-1.5, 1.2, 0.0) };
        let hero = world.spawn(walker.solid(Solid::capsule(1.75, 0.3)));
        (0..60).for_each(|_| tick(&mut world));
        let gaps = |world: &World| {
            [load, hero].map(|id| world.place(id).position - world.place(lift).position)
        };
        let before = gaps(&world);
        for step in 0..180 {
            let turn = f64::from(step) / 60.0;
            world[lift].transform.position = DVec3::new(turn.sin(), 1.0 + turn * 0.5, 0.0);
            tick(&mut world);
            let hero = gaps(&world)[1];
            assert!(hero.distance(before[1]) < 5.0e-3, "{step} : {hero} et {}", before[1]);
        }
        let after = gaps(&world);
        assert!(after[0].distance(before[0]) < 0.05, "{} et {}", after[0], before[0]);
        assert!(world[hero].walker.as_ref().unwrap().is_grounded());
    }

    #[test]
    fn un_personnage_marche_et_pousse_une_caisse() {
        let mut world = grounded();
        let walker = Walker { wish: Vec3::X * 3.0, ..Walker::default() };
        let hero = world.spawn(empty(0.0, 0.0, 0.0).walker(walker));
        let load = Object { body: Some(Body::with_mass(5.0)), ..empty(2.0, 0.5, 0.0) };
        let load = world.spawn(load.solid(Solid::cuboid(Vec3::ONE)));
        (0..180).for_each(|_| tick(&mut world));
        let (hero_x, load_x) = (world.place(hero).position.x, world.place(load).position.x);
        assert!(hero_x > 4.0 && load_x - hero_x > 0.7, "{hero_x} et {load_x}");
        world[hero].transform.position = DVec3::new(0.0, 0.0, 20.0);
        tick(&mut world);
        assert!(world.place(hero).position.z > 19.9);
        world[hero].walker = None;
        (0..3).for_each(|_| tick(&mut world));
        assert!(world.walkers.is_empty());
    }

    #[test]
    fn un_rayon_rend_l_objet_touche() {
        let mut world = grounded();
        let id = world.spawn(empty(5.0, 1.0, 0.0).solid(Solid::ball(0.5)));
        let look = |world: &World| world.raycast(DVec3::Y, Vec3::X, 100.0, &Filter::default());
        assert!(look(&world).is_none());
        tick(&mut world);
        let impact = look(&world).unwrap();
        assert_eq!(impact.object, Some(id));
        assert!((impact.distance - 4.5).abs() < 1.0e-3 && impact.normal.x < -0.99);
        let below = world.raycast(DVec3::Y, Vec3::NEG_Y, 10.0, &Filter::default()).unwrap();
        assert_eq!(below.object, None);
        world[id].solid.as_mut().unwrap().offset.y = 1.0;
        tick(&mut world);
        assert!(look(&world).is_none());
        world[id].solid.as_mut().unwrap().offset.y = 0.0;
        tick(&mut world);
        assert!(look(&world).is_some());
        world.remove(id);
        assert!(look(&world).is_none());
    }

    #[test]
    fn un_objet_a_peine_cree_se_pousse_et_se_creuse() {
        let mut world = World::default();
        world.space.gravity = Vec3::ZERO;
        let mut blocks = Blocks::new(Grid { cell: 1.0, origin: [0.0; 3] });
        (0..3).for_each(|x| blocks.set(IVec3::new(x, 0, 0), true));
        let row = Object { body: Some(Body::default()), ..Object::default() };
        let row = world.spawn(row.solid(Solid::new(Shape::Blocks(blocks))));
        world.push(row, DVec3::new(1.5, 0.5, 0.5), Vec3::Z * 2.0);
        assert_eq!(world[row].body.unwrap().velocity, Vec3::Z * 2.0);
        world.edit_blocks(row, |blocks| blocks.set(IVec3::ZERO, false));
        let hits = |world: &World, x: f64| {
            let from = world.place(row).position + DVec3::new(x, 5.0, 0.5);
            world.raycast(from, Vec3::NEG_Y, 9.0, &Filter::default()).is_some()
        };
        assert!(!hits(&world, 0.5) && hits(&world, 1.5));
        (0..60).for_each(|_| tick(&mut world));
        assert!((world.place(row).position.z - 2.0).abs() < 0.1, "{:?}", world.place(row));
        assert!(!hits(&world, 0.5) && hits(&world, 1.5));
        let Shape::Blocks(blocks) = &*world[row].solid.as_ref().unwrap().shape else { panic!() };
        assert!(!blocks.is_filled(IVec3::ZERO) && blocks.is_filled(IVec3::X));
    }

    #[test]
    fn chaque_objet_visible_a_une_seule_instance() {
        let mut world = World::default();
        let model = dot_render::ModelId::default();
        let mut rng = Rng::new(3);
        let mut ids: Vec<ObjectId> = Vec::new();
        for _ in 0..2000 {
            match rng.below(5) {
                0 | 1 => ids.push(world.spawn(Object::new(model, Transform::IDENTITY))),
                2 if !ids.is_empty() => {
                    let id = ids[rng.below(ids.len() as u32) as usize];
                    world.remove(id);
                }
                3 if ids.len() > 1 => {
                    let pick = |rng: &mut Rng| ids[rng.below(ids.len() as u32) as usize];
                    let (child, parent) = (pick(&mut rng), pick(&mut rng));
                    world.attach(child, parent);
                }
                _ => {
                    if let Some(id) = ids.last().filter(|id| world.contains(**id)) {
                        world[*id].visible = rng.unit() < 0.5;
                        world[*id].transform.position.x = f64::from(rng.unit());
                    }
                }
            }
            ids.retain(|id| world.contains(*id));
            tick(&mut world);
            tick(&mut world);
            assert_eq!(world.len(), ids.len());
            let shown = ids.iter().filter(|id| world.locate(world.entry(**id).unwrap()).1).count();
            assert_eq!(world.instances.len(), shown);
            for (slot, owner) in world.owners.iter().enumerate() {
                assert_eq!(world.at(*owner).unwrap().instance, Some(slot as u32));
            }
        }
    }
}
