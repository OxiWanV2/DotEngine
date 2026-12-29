use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use dot_core::spacing::SpacingField;
use dot_format::{
    Dot, FIRST_CUSTOM_SHAPE, FormatError, Group, Limits, MAX_MATERIALS, Model, Shape,
};
use glam::{IVec3, Vec3};

/// Groupe et case d'un morceau.
pub type Key = (u16, [i32; 3]);

/// Écarts entre points sur le côté d'une case : un morceau garde quelques milliers de points.
const CELL_DOTS: f32 = 48.0;
const MOST_UNDO: usize = 200;

/// Points voisins d'un même groupe.
#[derive(Clone, Debug, Default)]
pub struct Chunk {
    pub dots: Vec<Dot>,
    /// Points sélectionnés, un par point.
    pub chosen: Vec<bool>,
    /// Encombrement, points entiers compris.
    pub low: Vec3,
    pub high: Vec3,
}

impl Chunk {
    fn push(&mut self, dot: Dot, chosen: bool) {
        self.dots.push(dot);
        self.chosen.push(chosen);
    }

    fn measure(&mut self) {
        (self.low, self.high) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for dot in &self.dots {
            let (place, reach) = (Vec3::from(dot.position), dot.size * 0.5);
            // Un cube dépasse d'un disque de même taille par ses coins, pas par ses faces.
            self.low = self.low.min(place - reach);
            self.high = self.high.max(place + reach);
        }
    }

    pub fn meets(&self, centre: Vec3, radius: f32) -> bool {
        centre.clamp(self.low, self.high).distance_squared(centre) <= radius * radius
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Dot, bool)> {
        self.dots.iter().zip(self.chosen.iter().copied())
    }
}

/// Contenu du document à un instant donné. Le copier ne copie aucun point : les morceaux sont
/// partagés jusqu'à ce que l'un d'eux change.
#[derive(Clone, Debug)]
pub struct State {
    id: u64,
    /// Groupes, matières, polices et animations, sans aucun point.
    pub frame: Arc<Model>,
    pub chunks: BTreeMap<Key, Arc<Chunk>>,
}

impl State {
    pub fn dots(&self) -> impl Iterator<Item = (&Dot, bool)> {
        self.chunks.values().flat_map(|chunk| chunk.iter())
    }

    pub fn len(&self) -> usize {
        self.chunks.values().map(|chunk| chunk.dots.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    pub fn chosen(&self) -> usize {
        let count = |chunk: &Arc<Chunk>| chunk.chosen.iter().filter(|chosen| **chosen).count();
        self.chunks.values().map(count).sum()
    }

    /// Un groupe masqué cache aussi ses enfants.
    pub fn is_shown(&self, group: u16) -> bool {
        let mut next = Some(group);
        while let Some(group) = next.and_then(|index| self.frame.groups.get(usize::from(index))) {
            if !group.visible {
                return false;
            }
            next = group.parent;
        }
        true
    }

    /// Identique pour deux états au même contenu, différent après toute modification.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Modèle complet, prêt à être enregistré.
    pub fn to_model(&self) -> Model {
        let mut model = (*self.frame).clone();
        model.dots = self.dots().map(|(dot, _)| *dot).collect();
        dot_core::build_tree(&mut model);
        model
    }
}

/// Ce que devient un point après une retouche.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    Keep,
    Remove,
}

/// Modèle en cours d'édition, avec tout ce qu'il faut pour revenir en arrière.
#[derive(Debug)]
pub struct Document {
    state: State,
    cell: f32,
    past: Vec<State>,
    future: Vec<State>,
    /// État avant le geste en cours.
    before: Option<State>,
    saved: u64,
    next: u64,
    pub path: Option<PathBuf>,
}

impl Default for Document {
    fn default() -> Self {
        Self::new(Model::default())
    }
}

impl Document {
    pub fn new(mut model: Model) -> Self {
        let dots = std::mem::take(&mut model.dots);
        model.tree = None;
        let state = State { id: 0, frame: Arc::new(model), chunks: BTreeMap::new() };
        let mut document = Self {
            state,
            cell: cell_for(&dots),
            past: Vec::new(),
            future: Vec::new(),
            before: None,
            saved: 0,
            next: 1,
            path: None,
        };
        document.insert(dots.into_iter().map(|dot| (dot, false)));
        (document.before, document.saved) = (None, document.state.id);
        document
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn frame(&self) -> &Model {
        &self.state.frame
    }

    /// État avant le geste en cours, ou l'état présent s'il n'y en a pas.
    pub fn before(&self) -> &State {
        self.before.as_ref().unwrap_or(&self.state)
    }

    pub fn is_modified(&self) -> bool {
        self.state.id != self.saved
    }

    /// Retient que le fichier contient l'état qui portait ce numéro.
    pub fn mark_saved(&mut self, id: u64) {
        self.saved = id;
    }

    pub fn to_model(&self) -> Model {
        self.state.to_model()
    }

    fn touch(&mut self) {
        if self.before.is_none() {
            self.before = Some(self.state.clone());
        }
        self.state.id = self.next;
        self.next += 1;
    }

    /// Termine un geste : tout ce qui a changé depuis le précédent s'annule d'un coup.
    pub fn commit(&mut self) {
        let Some(before) = self.before.take().filter(|before| before.id != self.state.id) else {
            return;
        };
        self.past.push(before);
        self.future.clear();
        if self.past.len() > MOST_UNDO {
            self.past.remove(0);
        }
    }

    /// Abandonne le geste en cours.
    pub fn cancel(&mut self) {
        if let Some(before) = self.before.take() {
            self.state = before;
        }
    }

    pub fn undo(&mut self) -> bool {
        self.commit();
        let Some(state) = self.past.pop() else { return false };
        self.future.push(std::mem::replace(&mut self.state, state));
        true
    }

    pub fn redo(&mut self) -> bool {
        self.commit();
        let Some(state) = self.future.pop() else { return false };
        self.past.push(std::mem::replace(&mut self.state, state));
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty() || self.before.is_some()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    /// Modifie les groupes, les matières ou les animations.
    pub fn edit_frame(&mut self, change: impl FnOnce(&mut Model)) {
        let mut frame = self.state.frame.clone();
        change(Arc::make_mut(&mut frame));
        if *frame != *self.state.frame {
            self.touch();
            self.state.frame = frame;
        }
    }

    fn key(&self, dot: &Dot) -> Key {
        let cell = (Vec3::from(dot.position) / self.cell).floor();
        (dot.group, cell.clamp(Vec3::splat(-1.0e9), Vec3::splat(1.0e9)).as_ivec3().to_array())
    }

    pub fn insert(&mut self, dots: impl IntoIterator<Item = (Dot, bool)>) {
        let mut sorted: BTreeMap<Key, Vec<(Dot, bool)>> = BTreeMap::new();
        for (dot, chosen) in dots {
            sorted.entry(self.key(&dot)).or_default().push((dot, chosen));
        }
        if sorted.is_empty() {
            return;
        }
        self.touch();
        for (key, dots) in sorted {
            let chunk = Arc::make_mut(self.state.chunks.entry(key).or_default());
            dots.into_iter().for_each(|(dot, chosen)| chunk.push(dot, chosen));
            chunk.measure();
        }
    }

    /// Passe en revue les points des morceaux retenus. Rend le nombre de points changés ou retirés.
    pub fn edit(
        &mut self,
        concerns: impl Fn(&Key, &Chunk) -> bool,
        mut change: impl FnMut(&mut Dot, &mut bool) -> Fate,
    ) -> usize {
        let keys: Vec<Key> =
            self.state.chunks.iter().filter(|(k, c)| concerns(k, c)).map(|(k, _)| *k).collect();
        let (mut changed, mut moved) = (0, Vec::new());
        for key in keys {
            let Some(old) = self.state.chunks.get(&key).cloned() else { continue };
            let (mut chunk, before) = (Chunk::default(), changed);
            for (dot, chosen) in old.iter() {
                let (mut new, mut picked) = (*dot, chosen);
                let fate = change(&mut new, &mut picked);
                changed += usize::from(fate == Fate::Remove || new != *dot || picked != chosen);
                match fate {
                    Fate::Keep if self.key(&new) == key => chunk.push(new, picked),
                    Fate::Keep => moved.push((new, picked)),
                    Fate::Remove => {}
                }
            }
            if changed == before {
                continue;
            }
            self.touch();
            if chunk.dots.is_empty() {
                self.state.chunks.remove(&key);
            } else {
                chunk.measure();
                self.state.chunks.insert(key, Arc::new(chunk));
            }
        }
        self.insert(moved);
        changed
    }

    pub fn edit_all(&mut self, change: impl FnMut(&mut Dot, &mut bool) -> Fate) -> usize {
        self.edit(|_, _| true, change)
    }

    pub fn add_group(&mut self, name: &str, parent: Option<u16>) -> u16 {
        let index = self.frame().groups.len().min(usize::from(u16::MAX)) as u16;
        let parent = parent.filter(|parent| *parent < index);
        self.edit_frame(|frame| frame.groups.push(Group { parent, ..Group::new(name) }));
        index
    }

    /// Range les groupes dans un nouvel ordre. Un groupe absent de `order` disparaît, et ses points
    /// avec lui.
    fn arrange(&mut self, order: &[u16]) {
        let mut place = vec![None; self.frame().groups.len()];
        for (new, old) in order.iter().enumerate() {
            place[usize::from(*old)] = Some(new as u16);
        }
        self.edit_frame(|frame| {
            let old = std::mem::take(&mut frame.groups);
            frame.groups = order.iter().map(|index| old[usize::from(*index)].clone()).collect();
            for group in &mut frame.groups {
                group.parent = group.parent.and_then(|parent| place[usize::from(parent)]);
            }
            for clip in &mut frame.clips {
                clip.tracks.retain_mut(|track| {
                    let new = place[usize::from(track.group)];
                    track.group = new.unwrap_or(track.group);
                    new.is_some()
                });
            }
        });
        let is_moved = |key: &Key| place[usize::from(key.0)] != Some(key.0);
        self.edit(
            |key, _| is_moved(key),
            |dot, _| match place[usize::from(dot.group)] {
                Some(group) => {
                    dot.group = group;
                    Fate::Keep
                }
                None => Fate::Remove,
            },
        );
    }

    /// Ajoute un autre modèle à celui-ci, rangé dans un groupe à son nom. Rend ce groupe, ou rien
    /// si les deux ne tiennent pas ensemble.
    pub fn merge(&mut self, name: &str, model: Model) -> Option<u16> {
        let frame = self.frame();
        let (groups, materials, shapes) =
            (frame.groups.len(), frame.materials.len(), frame.shapes.len());
        let limits = Limits::default();
        let has_room = groups + 1 + model.groups.len() <= limits.max_groups as usize
            && materials + model.materials.len() <= MAX_MATERIALS
            && shapes + model.shapes.len() <= limits.max_shapes as usize
            && frame.clips.len() + model.clips.len() <= limits.max_clips as usize;
        if !has_room {
            return None;
        }
        let root = groups as u16;
        let shift = root + 1;
        let Model { groups, materials: new_materials, shapes: new_shapes, clips, dots, .. } = model;
        self.edit_frame(|frame| {
            frame.groups.push(Group::new(name));
            frame.groups.extend(groups.into_iter().map(|group| Group {
                parent: Some(group.parent.map_or(root, |parent| parent + shift)),
                ..group
            }));
            frame.materials.extend(new_materials);
            frame.shapes.extend(new_shapes);
            frame.clips.extend(clips.into_iter().map(|mut clip| {
                clip.tracks.iter_mut().for_each(|track| track.group += shift);
                clip
            }));
        });
        self.insert(dots.into_iter().map(|mut dot| {
            dot.group += shift;
            dot.material += materials as u8;
            if dot.shape >= FIRST_CUSTOM_SHAPE {
                dot.shape += shapes as u8;
            }
            (dot, false)
        }));
        Some(root)
    }

    /// Le groupe et toute sa descendance.
    pub fn family(&self, group: u16) -> Vec<u16> {
        let groups = &self.frame().groups;
        let mut inside = vec![false; groups.len()];
        for (index, one) in groups.iter().enumerate() {
            let from_parent = one.parent.is_some_and(|parent| inside[usize::from(parent)]);
            inside[index] = index == usize::from(group) || from_parent;
        }
        (0..groups.len() as u16).filter(|index| inside[usize::from(*index)]).collect()
    }

    /// Retire un groupe, sa descendance et leurs points. Il en reste toujours un.
    pub fn remove_group(&mut self, group: u16) -> bool {
        let gone = self.family(group);
        let kept: Vec<u16> =
            (0..self.frame().groups.len() as u16).filter(|index| !gone.contains(index)).collect();
        if kept.is_empty() {
            return false;
        }
        self.arrange(&kept);
        true
    }

    /// Change le parent d'un groupe. Un parent doit précéder ses enfants dans le fichier. Rend le
    /// nouveau numéro du groupe, ou rien si le lien ferait une boucle.
    pub fn set_parent(&mut self, group: u16, parent: Option<u16>) -> Option<u16> {
        let family = self.family(group);
        if parent.is_some_and(|parent| family.contains(&parent)) {
            return None;
        }
        let mut parents: Vec<Option<u16>> = self.frame().groups.iter().map(|g| g.parent).collect();
        *parents.get_mut(usize::from(group))? = parent;
        let mut order: Vec<u16> = Vec::with_capacity(parents.len());
        while order.len() < parents.len() {
            let ready = |index: &u16| {
                !order.contains(index)
                    && parents[usize::from(*index)].is_none_or(|parent| order.contains(&parent))
            };
            let next: Vec<u16> = (0..parents.len() as u16).filter(ready).collect();
            order.extend(next);
        }
        self.edit_frame(|frame| frame.groups[usize::from(group)].parent = parent);
        self.arrange(&order);
        order.iter().position(|index| *index == group).map(|index| index as u16)
    }

    /// Retire une matière. Ses points prennent la première qui reste.
    pub fn remove_material(&mut self, material: u8) -> bool {
        if self.frame().materials.len() < 2 || usize::from(material) >= self.frame().materials.len()
        {
            return false;
        }
        self.edit_frame(|frame| {
            frame.materials.remove(usize::from(material));
        });
        self.edit_all(|dot, _| {
            dot.material = match dot.material.cmp(&material) {
                std::cmp::Ordering::Less => dot.material,
                std::cmp::Ordering::Equal => 0,
                std::cmp::Ordering::Greater => dot.material - 1,
            };
            Fate::Keep
        });
        true
    }

    /// Vérifie que le document peut être enregistré puis relu.
    pub fn check(&self) -> Result<(), FormatError> {
        self.to_model().validate(&Limits::default())
    }
}

/// Côté des cases qui convient à la finesse des points.
fn cell_for(dots: &[Dot]) -> f32 {
    if dots.is_empty() {
        return 1.0;
    }
    let is_cube = dots[0].shape == Shape::Cube.id();
    let spacing = if is_cube {
        dots[0].size
    } else {
        let places: Vec<Vec3> = dots.iter().map(|dot| dot.position.into()).collect();
        SpacingField::new(&places).typical()
    };
    let side = if is_cube { 14.0 } else { CELL_DOTS };
    if spacing.is_finite() && spacing > 0.0 { (spacing * side).clamp(1.0e-3, 1.0e4) } else { 1.0 }
}

/// Case d'une grille qui contient un point.
pub fn cell_of(point: Vec3, origin: Vec3, cell: f32) -> IVec3 {
    ((point - origin) / cell).floor().clamp(Vec3::splat(-1.0e9), Vec3::splat(1.0e9)).as_ivec3()
}
