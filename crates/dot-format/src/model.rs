use std::collections::BTreeMap;

use crate::error::{FormatError, Result, check_limit};
use crate::tree::{Tree, validate_tree};
use crate::{Dot, FIRST_CUSTOM_SHAPE, Limits, MAX_COORDINATE, MAX_DOT_SIZE, Shape};

pub const SHAPE_RESOLUTION: usize = 64;
pub const MAX_MATERIALS: usize = 256;
pub(crate) const MAX_NAME: usize = 255;

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub name: String,
    pub parent: Option<u16>,
    pub pivot: [f32; 3],
    pub translation: [f32; 3],
    pub rotation: [f32; 4],
    pub scale: f32,
    pub visible: bool,
}

impl Group {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            parent: None,
            pivot: [0.0; 3],
            translation: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: 1.0,
            visible: true,
        }
    }
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Facing {
    #[default]
    Surface = 0,
    Camera = 1,
    /// Debout dans le modèle, mais tourné vers l'observateur : herbe, roseaux, flammes. Sa normale
    /// ne sert qu'à la lumière.
    Upright = 2,
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Motion {
    #[default]
    Still = 0,
    Sway = 1,
    Wave = 2,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    pub name: String,
    pub roughness: f32,
    pub metallic: f32,
    pub emission: f32,
    pub translucency: f32,
    pub facing: Facing,
    pub motion: Motion,
    pub motion_strength: f32,
    pub lit: bool,
    /// Les points forment une surface fermée : ceux de dos sont écartés et les trous comblés.
    pub solid: bool,
    pub rule: Option<String>,
}

impl Material {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            roughness: 0.8,
            metallic: 0.0,
            emission: 0.0,
            translucency: 0.0,
            facing: Facing::Surface,
            motion: Motion::Still,
            motion_strength: 0.0,
            lit: true,
            solid: true,
            rule: None,
        }
    }
}

/// Police propre à un modèle : champ de distance signé, 128 sur le contour, plus grand à
/// l'intérieur.
#[derive(Clone, Debug, PartialEq)]
pub struct CustomShape {
    pub name: String,
    pub field: Vec<u8>,
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Translation = 0,
    Rotation = 1,
    Scale = 2,
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Interpolation {
    Step = 0,
    #[default]
    Linear = 1,
    Smooth = 2,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Key {
    pub time: f32,
    pub value: [f32; 4],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub group: u16,
    pub channel: Channel,
    pub interpolation: Interpolation,
    pub keys: Vec<Key>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub name: String,
    pub duration: f32,
    pub looping: bool,
    pub tracks: Vec<Track>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub origin: [f32; 3],
    pub cell: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub meta: BTreeMap<String, String>,
    pub groups: Vec<Group>,
    pub materials: Vec<Material>,
    pub shapes: Vec<CustomShape>,
    pub clips: Vec<Clip>,
    pub grid: Option<Grid>,
    pub dots: Vec<Dot>,
    /// Hiérarchie de niveaux de détail. Elle décrit l'ordre de `dots` : toute modification
    /// des points impose de la reconstruire.
    pub tree: Option<Tree>,
}

impl Default for Model {
    fn default() -> Self {
        Self {
            meta: BTreeMap::new(),
            groups: vec![Group::new("racine")],
            materials: vec![Material::new("défaut")],
            shapes: Vec::new(),
            clips: Vec::new(),
            grid: None,
            dots: Vec::new(),
            tree: None,
        }
    }
}

impl Model {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_dots(dots: Vec<Dot>) -> Self {
        Self { dots, ..Self::default() }
    }

    pub fn bounds(&self) -> Option<Bounds> {
        bounds_of(&self.dots)
    }

    pub fn validate(&self, limits: &Limits) -> Result<()> {
        self.validate_skeleton(limits)?;
        check_limit("nombre de points", self.dots.len() as u64, limits.max_dots.into())?;
        validate_dots(&self.dots, 0, self)?;
        if let Some(tree) = &self.tree {
            validate_tree(tree, self.dots.len(), self.groups.len(), limits)?;
        }
        Ok(())
    }

    pub(crate) fn validate_skeleton(&self, limits: &Limits) -> Result<()> {
        check_limit("métadonnées", self.meta.len() as u64, limits.max_meta.into())?;
        for (key, value) in &self.meta {
            check_name("métadonnée", 0, key)?;
            check_limit("taille d'une métadonnée", value.len() as u64, limits.max_text.into())?;
        }

        check_limit("nombre de groupes", self.groups.len() as u64, limits.max_groups.into())?;
        if self.groups.is_empty() || self.materials.is_empty() {
            return Err(FormatError::Corrupt("il faut au moins un groupe et une matière"));
        }
        for (index, group) in self.groups.iter().enumerate() {
            validate_group(group, index)?;
        }

        check_limit("nombre de matières", self.materials.len() as u64, MAX_MATERIALS as u64)?;
        for (index, material) in self.materials.iter().enumerate() {
            validate_material(material, index, limits)?;
        }

        check_limit("nombre de polices", self.shapes.len() as u64, limits.max_shapes.into())?;
        for (index, shape) in self.shapes.iter().enumerate() {
            check_name("police", index, &shape.name)?;
            if shape.field.len() != SHAPE_RESOLUTION * SHAPE_RESOLUTION {
                return Err(invalid("police", index, "champ de distance de mauvaise taille"));
            }
        }

        self.validate_clips(limits)?;

        if let Some(grid) = &self.grid
            && (!coordinates_ok(&grid.origin) || !size_ok(grid.cell))
        {
            return Err(FormatError::Corrupt("grille invalide"));
        }
        Ok(())
    }

    fn validate_clips(&self, limits: &Limits) -> Result<()> {
        check_limit("nombre d'animations", self.clips.len() as u64, limits.max_clips.into())?;
        let keys: usize = self.clips.iter().flat_map(|c| &c.tracks).map(|t| t.keys.len()).sum();
        check_limit("nombre de clés d'animation", keys as u64, limits.max_keys.into())?;

        for (index, clip) in self.clips.iter().enumerate() {
            let fail = |reason| Err(invalid("animation", index, reason));
            check_name("animation", index, &clip.name)?;
            if !(clip.duration > 0.0 && clip.duration <= 86_400.0) {
                return fail("durée hors limites");
            }
            if clip.tracks.len() > usize::from(u16::MAX) {
                return fail("trop de pistes");
            }
            for track in &clip.tracks {
                if usize::from(track.group) >= self.groups.len() {
                    return fail("groupe inexistant");
                }
                if track.keys.is_empty() {
                    return fail("piste vide");
                }
                if !track.keys.is_sorted_by(|a, b| a.time < b.time) {
                    return fail("clés non triées");
                }
                if !track.keys.iter().all(|key| key_ok(key, track.channel)) {
                    return fail("clé hors limites");
                }
            }
        }
        Ok(())
    }

    pub(crate) fn has_shape(&self, id: u8) -> bool {
        match id.checked_sub(FIRST_CUSTOM_SHAPE) {
            Some(custom) => usize::from(custom) < self.shapes.len(),
            None => Shape::from_id(id).is_some(),
        }
    }
}

pub fn bounds_of(dots: &[Dot]) -> Option<Bounds> {
    let first = dots.first()?.position;
    let mut bounds = Bounds { min: first, max: first };
    for dot in dots {
        for axis in 0..3 {
            bounds.min[axis] = bounds.min[axis].min(dot.position[axis]);
            bounds.max[axis] = bounds.max[axis].max(dot.position[axis]);
        }
    }
    Some(bounds)
}

pub(crate) fn validate_dots(dots: &[Dot], first: usize, model: &Model) -> Result<()> {
    let shapes: [bool; 256] = std::array::from_fn(|id| model.has_shape(id as u8));
    for (offset, dot) in dots.iter().enumerate() {
        let reason = if !coordinates_ok(&dot.position) {
            "position hors limites"
        } else if !size_ok(dot.size) {
            "taille hors limites"
        } else if usize::from(dot.group) >= model.groups.len() {
            "groupe inexistant"
        } else if usize::from(dot.material) >= model.materials.len() {
            "matière inexistante"
        } else if !shapes[usize::from(dot.shape)] {
            "police inexistante"
        } else {
            continue;
        };
        return Err(invalid("point", first + offset, reason));
    }
    Ok(())
}

fn validate_group(group: &Group, index: usize) -> Result<()> {
    check_name("groupe", index, &group.name)?;
    let fail = |reason| Err(invalid("groupe", index, reason));
    // Un parent toujours placé avant ses enfants rend les cycles impossibles.
    if group.parent.is_some_and(|parent| usize::from(parent) >= index) {
        return fail("le parent doit précéder ses enfants");
    }
    if !coordinates_ok(&group.pivot) || !coordinates_ok(&group.translation) {
        return fail("pivot ou translation hors limites");
    }
    if !rotation_ok(&group.rotation) {
        return fail("rotation invalide");
    }
    if !scale_ok(group.scale) {
        return fail("échelle invalide");
    }
    Ok(())
}

fn validate_material(material: &Material, index: usize, limits: &Limits) -> Result<()> {
    check_name("matière", index, &material.name)?;
    let unit = |value: f32| (0.0..=1.0).contains(&value);
    if !unit(material.roughness) || !unit(material.metallic) || !unit(material.translucency) {
        return Err(invalid("matière", index, "rugosité, métal ou translucidité hors de [0, 1]"));
    }
    if !(0.0..=10_000.0).contains(&material.emission) {
        return Err(invalid("matière", index, "émission hors limites"));
    }
    if !(0.0..=100.0).contains(&material.motion_strength) {
        return Err(invalid("matière", index, "amplitude de mouvement hors limites"));
    }
    let rule = material.rule.as_ref().map_or(0, String::len);
    check_limit("taille d'une règle de matière", rule as u64, limits.max_text.into())
}

fn key_ok(key: &Key, channel: Channel) -> bool {
    let [x, y, z, _] = key.value;
    let value_ok = match channel {
        Channel::Translation => coordinates_ok(&[x, y, z]),
        Channel::Rotation => rotation_ok(&key.value),
        Channel::Scale => scale_ok(x),
    };
    value_ok && key.time.is_finite() && key.time >= 0.0 && key.value.iter().all(|v| v.is_finite())
}

fn coordinates_ok(values: &[f32; 3]) -> bool {
    values.iter().all(|v| v.abs() <= MAX_COORDINATE)
}

fn size_ok(size: f32) -> bool {
    size > 0.0 && size <= MAX_DOT_SIZE
}

fn scale_ok(scale: f32) -> bool {
    (1.0e-6..=1.0e6).contains(&scale)
}

fn rotation_ok(rotation: &[f32; 4]) -> bool {
    let norm: f32 = rotation.iter().map(|v| v * v).sum();
    (0.5..=2.0).contains(&norm)
}

fn check_name(kind: &'static str, index: usize, name: &str) -> Result<()> {
    if name.is_empty() || name.len() > MAX_NAME {
        return Err(invalid(kind, index, "nom vide ou trop long"));
    }
    if name.chars().any(char::is_control) {
        return Err(invalid(kind, index, "nom contenant des caractères de contrôle"));
    }
    Ok(())
}

fn invalid(kind: &'static str, index: usize, reason: &'static str) -> FormatError {
    FormatError::Invalid { kind, index, reason }
}
