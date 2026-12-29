use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Weak};

use dot_core::Transform;
use glam::{DVec3, Vec3};
use rayon::prelude::*;

use crate::manifold::{Build, Meeting, meet, thin};
use crate::shape::Shape;
use crate::solver::{Contact, HELD, Motion, solve};
use crate::space::{Collider, ColliderId, Filter, Shock, Space};
use crate::walker::Walker;

/// Écart, en part de l'épaisseur du corps puis en unités, en deçà duquel il est jugé immobile, et
/// temps qu'il met alors à s'endormir.
const STRAY: f32 = 0.04;
const MOST_STRAY: f32 = 0.01;
const DOZING: f32 = 0.5;
/// Vitesse à partir de laquelle un corps réveille tout ce qu'il approche. Plus lent, il ne
/// réveille que ce qu'il porte.
const LIVELY: f32 = 0.5;
/// Vitesse d'approche à partir de laquelle un contact est un choc.
const SHOCKING: f32 = 0.6;
/// Rotation la plus rapide, en radians par seconde.
const FASTEST_SPIN: f32 = 80.0;
/// Résistance d'une boule au roulement, en part de son rayon et du frottement.
const ROLLING: f32 = 0.05;

/// Mouvement d'un solide libre : il tombe, roule, s'empile et s'endort.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Body {
    pub velocity: Vec3,
    /// Rotation en radians par seconde, autour de l'axe donné par sa direction.
    pub spin: Vec3,
    pub mass: f32,
    /// Multiplie la pesanteur de l'espace.
    pub gravity: f32,
    /// Part de la vitesse, puis de la rotation, perdue en une seconde.
    pub drag: f32,
    pub spin_drag: f32,
    /// Pour un jeu en 2D : le corps reste dans son plan XY et ne tourne qu'autour de Z.
    pub is_flat: bool,
}

impl Default for Body {
    fn default() -> Self {
        Self {
            velocity: Vec3::ZERO,
            spin: Vec3::ZERO,
            mass: 1.0,
            gravity: 1.0,
            drag: 0.05,
            spin_drag: 0.4,
            is_flat: false,
        }
    }
}

impl Body {
    pub fn with_mass(mass: f32) -> Self {
        Self { mass, ..Self::default() }
    }
}

#[derive(Debug)]
struct Entry {
    id: ColliderId,
    body: Body,
    build: Arc<Build>,
    /// Version du solide dont `build` est tiré.
    version: u32,
    /// Dernier endroit d'où le corps s'est vraiment écarté, et temps passé près de lui.
    anchor: Transform,
    calm: f32,
    is_asleep: bool,
    /// Corps endormis contre celui-ci, à réveiller s'il s'en va.
    riders: Vec<ColliderId>,
}

/// Efforts du pas précédent, qui donnent un bon départ au suivant.
#[derive(Clone, Copy, Debug)]
struct Memory {
    mark: u32,
    normal: Vec3,
    push: f32,
    rub: Vec3,
    brake: Vec3,
}

#[derive(Debug, Default)]
pub(crate) struct Bodies {
    entries: Vec<Entry>,
    places: HashMap<ColliderId, usize>,
    /// Une forme partagée par plusieurs corps n'est étudiée qu'une fois.
    builds: HashMap<usize, (Weak<Shape>, Arc<Build>)>,
    memory: Vec<Memory>,
    spans: HashMap<(ColliderId, ColliderId), Range<usize>>,
    /// Corps endormis dont l'appui a glissé.
    unsettled: Vec<ColliderId>,
    gravity: Vec3,
    pub moved: Vec<ColliderId>,
    pub shocks: Vec<Shock>,
}

/// Deux solides assez proches pour se toucher pendant le pas. Le second est libre et éveillé si
/// `b` est donné.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pair {
    a: usize,
    b: Option<usize>,
    other: ColliderId,
}

impl Entry {
    fn wake(&mut self) {
        (self.is_asleep, self.calm) = (false, 0.0);
    }

    fn rouse(&mut self) {
        if self.is_asleep {
            self.wake();
        }
    }

    /// Vrai si le corps s'est écarté de son dernier point d'ancrage, qui est alors déplacé.
    fn has_strayed(&mut self, place: &Transform) -> bool {
        let turned = place.rotation.angle_between(self.anchor.rotation) * self.build.reach;
        let moved = place.position.distance(self.anchor.position) as f32;
        let limit = (self.build.core * place.scale * STRAY).min(MOST_STRAY);
        let has_strayed = moved + turned * place.scale > limit;
        if has_strayed {
            self.anchor = *place;
        }
        has_strayed
    }

    /// Vitesse du point le plus rapide du corps.
    fn speed(&self, scale: f32) -> f32 {
        self.body.velocity.length() + self.body.spin.length() * self.build.reach * scale
    }

    fn margin(&self, scale: f32, delta: f32) -> f32 {
        let build = &self.build;
        (self.speed(scale) * delta * 1.2).min(build.girth * scale) + build.slop * scale * 2.0
    }
}

impl Bodies {
    pub fn set(&mut self, id: ColliderId, collider: &Collider, version: u32, body: Body) {
        if let Some(index) = self.places.get(&id) {
            let entry = &mut self.entries[*index];
            entry.body = body;
            entry.wake();
            return;
        }
        let build = self.build(&collider.shape);
        self.places.insert(id, self.entries.len());
        let anchor = collider.place;
        self.entries.push(Entry {
            id,
            body,
            build,
            version,
            anchor,
            calm: 0.0,
            is_asleep: false,
            riders: Vec::new(),
        });
    }

    fn build(&mut self, shape: &Arc<Shape>) -> Arc<Build> {
        // Tant qu'une référence faible existe, l'adresse ne peut pas resservir à une autre forme.
        let key = Arc::as_ptr(shape) as usize;
        if let Some((_, build)) = self.builds.get(&key) {
            return build.clone();
        }
        self.builds.retain(|_, (shape, _)| shape.strong_count() > 0);
        let build = Arc::new(Build::of(shape));
        self.builds.insert(key, (Arc::downgrade(shape), build.clone()));
        build
    }

    pub fn remove(&mut self, id: ColliderId) {
        if let Some(index) = self.places.remove(&id) {
            self.entries.swap_remove(index);
            if let Some(moved) = self.entries.get(index) {
                self.places.insert(moved.id, index);
            }
        }
    }

    pub fn get(&self, id: ColliderId) -> Option<&Body> {
        self.places.get(&id).map(|index| &self.entries[*index].body)
    }

    pub fn get_mut(&mut self, id: ColliderId) -> Option<&mut Body> {
        let entry = &mut self.entries[*self.places.get(&id)?];
        entry.wake();
        Some(&mut entry.body)
    }

    pub fn is_asleep(&self, id: ColliderId) -> bool {
        self.places.get(&id).is_some_and(|index| self.entries[*index].is_asleep)
    }

    pub fn iter(&self) -> impl Iterator<Item = (ColliderId, &Body, bool)> {
        self.entries.iter().map(|entry| (entry.id, &entry.body, entry.is_asleep))
    }

    pub fn push(&mut self, id: ColliderId, place: &Transform, point: DVec3, impulse: Vec3) {
        let Some(index) = self.places.get(&id) else {
            return;
        };
        let entry = &mut self.entries[*index];
        let motion = Motion::of(&entry.body, &entry.build, place);
        let arm = (point - entry.build.centre_in(place)).as_vec3();
        entry.body.velocity += motion.lightness * impulse;
        entry.body.spin += motion.looseness * arm.cross(impulse);
        entry.wake();
    }

    pub fn shove(&mut self, space: &Space, walker: &Walker, delta: f32) {
        for (id, point, way) in walker.pressed() {
            if let (Some(body), Some(collider)) = (self.get(*id), space.get(*id)) {
                let toward = way.normalize_or_zero();
                let missing = way.length() - body.velocity.dot(toward);
                let impulse = (missing * body.mass).clamp(0.0, walker.strength.max(0.0) * delta);
                if impulse > 0.0 {
                    let place = collider.place;
                    self.push(*id, &place, *point, toward * impulse);
                }
            }
        }
    }

    pub fn step(&mut self, space: &mut Space, delta: f32) {
        self.stir(space);
        let mut motions: Vec<Motion> = self
            .entries
            .iter()
            .map(|entry| match space.get(entry.id) {
                Some(collider) if !entry.is_asleep => {
                    Motion::of(&entry.body, &entry.build, &collider.place)
                }
                _ => HELD,
            })
            .collect();
        let pairs = self.pairs(space, delta);
        let mut contacts: Vec<Contact> = pairs
            .par_chunks(16)
            .map(|pairs| {
                let mut contacts = Vec::new();
                pairs.iter().for_each(|pair| self.contacts(space, pair, delta, &mut contacts));
                contacts
            })
            .flatten_iter()
            .collect();
        solve(&mut motions, &mut contacts, space.gravity, delta);
        self.remember(&contacts);
        self.listen(space, &contacts);
        let dozed = self.settle(space, &motions, delta);
        let up = -space.gravity.normalize_or_zero();
        for contact in contacts.iter().filter(|contact| contact.push > 0.0) {
            let Some(b) = self.places.get(&contact.key.1).copied() else {
                continue;
            };
            // Vrai si l'un repose sur l'autre, ou s'y appuie.
            let lift = contact.normal.dot(up);
            for (rider, bearer, is_borne) in
                [(contact.a, b, lift > -0.2), (b, contact.a, lift < 0.2)]
            {
                let id = self.entries[rider].id;
                let riders = &mut self.entries[bearer].riders;
                if dozed[rider] && is_borne && !riders.contains(&id) {
                    riders.push(id);
                }
            }
        }
    }

    /// Réveille les corps près desquels quelque chose a bougé, est apparu ou a disparu.
    fn stir(&mut self, space: &mut Space) {
        let is_turned = std::mem::replace(&mut self.gravity, space.gravity) != space.gravity;
        for index in 0..self.entries.len() {
            let entry = &mut self.entries[index];
            if is_turned {
                entry.wake();
            }
            let version = space.version(entry.id);
            if entry.version != version
                && let Some(collider) = space.get(entry.id)
            {
                entry.version = version;
                entry.wake();
                self.entries[index].build = self.build(&collider.shape);
            }
        }
        for id in std::mem::take(&mut self.unsettled) {
            if let Some(index) = self.places.get(&id) {
                self.entries[*index].rouse();
            }
        }
        let areas = std::mem::take(&mut space.disturbed);
        if self.entries.iter().any(|entry| entry.is_asleep) {
            for area in areas {
                space.near(&area, &Filter::default(), &mut |id, _| {
                    if let Some(index) = self.places.get(&id) {
                        self.entries[*index].rouse();
                    }
                });
            }
        }
    }

    fn pairs(&self, space: &Space, delta: f32) -> Vec<Pair> {
        let around = |index: usize| {
            let entry = &self.entries[index];
            let mut pairs = Vec::new();
            let collider = space.get(entry.id).filter(|collider| !collider.is_sensor);
            let Some(collider) = collider.filter(|_| !entry.is_asleep) else {
                return pairs;
            };
            let filter =
                Filter { layers: collider.layers, ignored: Some(entry.id), ..Filter::default() };
            let area = space.bounds(entry.id).grown(entry.margin(collider.place.scale, delta));
            space.near(&area, &filter, &mut |id, _| {
                let known = self.places.get(&id).copied();
                pairs.push(match known.filter(|other| !self.entries[*other].is_asleep) {
                    None => Pair { a: index, b: None, other: id },
                    Some(other) => {
                        // Le premier est celui dont les sondes décrivent le mieux la forme.
                        let rank = |index: usize| (self.entries[index].build.rank, index);
                        let (a, b) =
                            if rank(index) < rank(other) { (index, other) } else { (other, index) };
                        Pair { a, b: Some(b), other: self.entries[b].id }
                    }
                });
            });
            pairs
        };
        let mut pairs: Vec<Pair> = (0..self.entries.len())
            .into_par_iter()
            .with_min_len(32)
            .flat_map_iter(around)
            .collect();
        // Le décor est traité en dernier : c'est lui qui ne doit jamais céder.
        pairs.par_sort_unstable_by_key(|pair| (pair.b.is_none(), pair.a, pair.other));
        pairs.dedup();
        pairs
    }

    fn contacts(&self, space: &Space, pair: &Pair, delta: f32, contacts: &mut Vec<Contact>) {
        let entry = &self.entries[pair.a];
        let (Some(a), Some(b)) = (space.get(entry.id), space.get(pair.other)) else {
            return;
        };
        let centre = entry.build.centre_in(&a.place);
        let second = self.places.get(&pair.other).map(|index| &self.entries[*index]);
        let margin = entry.margin(a.place.scale, delta)
            + second.map_or(0.0, |entry| entry.margin(b.place.scale, delta));
        let mut found: Vec<Meeting> = Vec::new();
        let other = second.map(|entry| &*entry.build);
        let known = self.spans.get(&(entry.id, pair.other)).cloned().unwrap_or(0..0);
        let known = &self.memory[known];
        let last = known.first().map(|old| old.normal);
        meet((a, &entry.build), centre, (b, other), margin, last, &mut found);
        let slop = entry.build.slop * a.place.scale;
        let recall = |meeting: &Meeting| {
            let is_same =
                |old: &&Memory| old.mark == meeting.mark && old.normal.dot(meeting.normal) > 0.9;
            known.iter().find(is_same)
        };
        for meeting in &mut found {
            meeting.is_known = recall(meeting).is_some();
        }
        thin(&mut found, slop);
        let friction = (a.friction * b.friction).max(0.0).sqrt();
        let roundness = |build: &Build| if build.rank < 2 { build.core } else { f32::INFINITY };
        let radius = roundness(&entry.build).min(other.map_or(f32::INFINITY, roundness));
        let rolling = if radius.is_finite() { radius * friction * ROLLING } else { 0.0 };
        let offset = second.map(|entry| (centre - entry.build.centre_in(&b.place)).as_vec3());
        for meeting in &found {
            let old = recall(meeting);
            let carrier = match second {
                Some(_) => Vec3::ZERO,
                None => space.carry(pair.other, centre + meeting.point.as_dvec3()) / delta,
            };
            contacts.push(Contact {
                a: pair.a,
                b: pair.b,
                normal: meeting.normal,
                arm_a: meeting.point,
                arm_b: offset.map_or(Vec3::ZERO, |offset| meeting.point + offset),
                gap: slop - meeting.depth,
                carrier,
                friction,
                bounce: a.bounce.max(b.bounce),
                rolling,
                push: old.map_or(0.0, |old| old.push),
                rub: old.map_or(Vec3::ZERO, |old| old.rub.reject_from(meeting.normal)),
                brake: old.map_or(Vec3::ZERO, |old| old.brake),
                hardest: 0.0,
                approach: 0.0,
                is_new: old.is_none_or(|old| old.push <= 0.0),
                key: (entry.id, pair.other),
                mark: meeting.mark,
            });
        }
    }

    fn remember(&mut self, contacts: &[Contact]) {
        self.memory.clear();
        self.spans.clear();
        for group in contacts.chunk_by(|a, b| a.key == b.key) {
            let start = self.memory.len();
            self.memory.extend(group.iter().map(|contact| Memory {
                mark: contact.mark,
                normal: contact.normal,
                push: contact.push,
                rub: contact.rub,
                brake: contact.brake,
            }));
            self.spans.insert(group[0].key, start..self.memory.len());
        }
    }

    /// Relève le choc le plus fort de chaque paire.
    fn listen(&mut self, space: &Space, contacts: &[Contact]) {
        self.shocks.clear();
        for group in contacts.chunk_by(|a, b| a.key == b.key) {
            let struck = group.iter().filter(|contact| contact.is_new && contact.hardest > 0.0);
            let Some(hardest) = struck.min_by(|a, b| a.approach.total_cmp(&b.approach)) else {
                continue;
            };
            let entry = &self.entries[hardest.a];
            let place = space.get(entry.id).map(|collider| collider.place);
            if let Some(place) = place.filter(|_| hardest.approach < -SHOCKING) {
                self.shocks.push(Shock {
                    a: hardest.key.0,
                    b: hardest.key.1,
                    point: entry.build.centre_in(&place) + hardest.arm_a.as_dvec3(),
                    speed: -hardest.approach,
                });
            }
        }
    }

    /// Déplace les corps et endort les plus calmes. Rend vrai pour ceux qui viennent de s'endormir.
    fn settle(&mut self, space: &mut Space, motions: &[Motion], delta: f32) -> Vec<bool> {
        let mut dozed = vec![false; self.entries.len()];
        self.moved.clear();
        for ((entry, motion), dozed) in self.entries.iter_mut().zip(motions).zip(&mut dozed) {
            let Some(collider) = space.get(entry.id).filter(|_| !entry.is_asleep) else {
                continue;
            };
            let place = collider.place;
            let centre = entry.build.centre_in(&place);
            let shift = guard(space, entry, collider, centre, motion.shift);
            let rotation = (motion.turn * place.rotation).normalize();
            let offset = rotation * entry.build.centre * place.scale;
            let position = centre + (shift - offset).as_dvec3();
            if !(position.is_finite() && rotation.is_finite() && motion.velocity.is_finite()) {
                (entry.body.velocity, entry.body.spin) = (Vec3::ZERO, Vec3::ZERO);
                continue;
            }
            entry.body.velocity = motion.velocity;
            entry.body.spin = motion.spin.clamp_length_max(FASTEST_SPIN);
            let place = Transform { position, rotation, ..place };
            self.moved.push(entry.id);
            let has_strayed = entry.has_strayed(&place);
            if has_strayed {
                self.unsettled.append(&mut entry.riders);
            }
            entry.calm = if has_strayed { 0.0 } else { entry.calm + delta };
            if entry.calm > DOZING {
                (*dozed, entry.is_asleep) = (true, true);
                (entry.body.velocity, entry.body.spin) = (Vec3::ZERO, Vec3::ZERO);
            } else {
                let is_lively = has_strayed && entry.speed(place.scale) > LIVELY;
                let reach = entry.margin(place.scale, delta);
                space.shift(entry.id, place, is_lively.then_some(reach));
            }
        }
        dozed
    }
}

/// Raccourcit le trajet d'un corps très rapide qui traverserait un obstacle.
fn guard(space: &Space, entry: &Entry, collider: &Collider, centre: DVec3, shift: Vec3) -> Vec3 {
    let core = entry.build.core * collider.place.scale;
    let length = shift.length();
    if length <= core || collider.is_sensor {
        return shift;
    }
    let filter = Filter { layers: collider.layers, ignored: Some(entry.id), ..Filter::default() };
    let Some(hit) = space.raycast(centre, shift, length + core * 0.5, &filter) else {
        return shift;
    };
    // Arrêté juste avant de toucher, le corps est retenu par un contact ferme. Déjà enfoncé, il
    // pourrait finir de l'autre côté d'une paroi fine.
    let slant = (-shift.dot(hit.normal) / length).max(1.0e-3);
    let before = (hit.distance * slant - core * 1.01) / slant;
    let reach = if before > 0.0 { before } else { hit.distance - core * 0.5 };
    shift * (reach / length).clamp(0.0, 1.0)
}
