use std::collections::HashSet;

use dot_format::{Limits, MAX_MATERIALS, Material, Model, Motion};
use dot_material::{MaterialError, Program};
use glam::Vec3;

use crate::error::{Result, VoxelError};

/// Sortes de blocs qu'un monde peut mêler.
pub const MAX_KINDS: usize = 254;
const MAX_NAME: usize = 64;
/// Polices propres aux modèles que tous les blocs réunis peuvent utiliser.
const MAX_SHAPES: usize = 224;
/// Points d'un petit modèle, répété partout où son bloc est posé.
const MAX_DOTS: usize = 4096;

/// Sorte de bloc.
#[derive(Clone, Debug, PartialEq)]
pub struct Kind {
    pub name: String,
    pub look: Look,
    /// Arrête les personnages et les corps.
    pub is_solid: bool,
    /// Cache entièrement ce qui le touche.
    pub is_opaque: bool,
    /// Deux blocs voisins de cette sorte n'ont pas de face entre eux, comme les vitres d'une baie.
    pub joins: bool,
    pub glow: Option<Glow>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Look {
    /// Cube dont la règle de matière dessine les faces.
    Cube { material: Material, color: [u8; 4] },
    /// Surface horizontale, seulement là où rien ne la recouvre.
    Liquid {
        material: Material,
        shallow: [u8; 3],
        deep: [u8; 3],
        /// Profondeur à laquelle le fond disparaît, en cases.
        clarity: f32,
    },
    /// Petit modèle posé au centre du bas de la case, dont le côté mesure un.
    Model { model: Model, is_scattered: bool },
}

/// Lumière d'un bloc.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glow {
    pub color: Vec3,
    pub intensity: f32,
    /// Portée, en cases.
    pub reach: f32,
}

impl Kind {
    fn new(name: impl Into<String>, look: Look) -> Self {
        Self { name: name.into(), look, is_solid: true, is_opaque: true, joins: false, glow: None }
    }

    /// Bloc plein dont les faces suivent une règle de matière.
    pub fn cube(name: impl Into<String>, rule: impl Into<String>) -> Self {
        let name = name.into();
        let material = Material { rule: Some(rule.into()), ..Material::new(name.clone()) };
        Self::of(name, material)
    }

    /// Bloc plein d'une matière.
    pub fn of(name: impl Into<String>, material: Material) -> Self {
        Self::new(name, Look::Cube { material, color: [128, 128, 128, 255] })
    }

    /// Eau dormante : on y entre, et elle ne coule pas.
    pub fn water(name: impl Into<String>) -> Self {
        let material = Material {
            roughness: 0.06,
            motion: Motion::Wave,
            motion_strength: 0.03,
            // Vue d'en dessous, elle laisse encore passer le jour.
            translucency: 0.7,
            solid: false,
            ..Material::new("eau")
        };
        let look =
            Look::Liquid { material, shallow: [50, 136, 130], deep: [8, 32, 44], clarity: 2.4 };
        Self { is_solid: false, is_opaque: false, joins: true, ..Self::new(name, look) }
    }

    /// Petit objet que l'on traverse : fleur, touffe, champignon. `model` tient dans une case de
    /// côté un, son origine au centre du bas.
    pub fn plant(name: impl Into<String>, model: Model) -> Self {
        let look = Look::Model { model, is_scattered: true };
        Self { is_solid: false, is_opaque: false, ..Self::new(name, look) }
    }

    /// Laisse voir à travers, sans face entre deux blocs voisins de cette sorte.
    pub fn glassy(self) -> Self {
        Self { is_opaque: false, joins: true, ..self }
    }

    /// Laisse voir à travers, en montrant aussi les faces intérieures.
    pub fn leafy(self) -> Self {
        Self { is_opaque: false, joins: false, ..self }
    }

    pub fn passable(self) -> Self {
        Self { is_solid: false, ..self }
    }

    pub fn glowing(self, color: Vec3, intensity: f32, reach: f32) -> Self {
        Self { glow: Some(Glow { color, intensity, reach }), ..self }
    }

    pub fn is_liquid(&self) -> bool {
        matches!(self.look, Look::Liquid { .. })
    }

    fn materials(&self) -> &[Material] {
        match &self.look {
            Look::Cube { material, .. } | Look::Liquid { material, .. } => {
                std::slice::from_ref(material)
            }
            Look::Model { model, .. } => &model.materials,
        }
    }
}

/// Vérifie tout ce qui ferait échouer plus tard la fabrication d'un morceau.
pub(crate) fn check(kinds: &[Kind]) -> Result<()> {
    if kinds.len() > MAX_KINDS {
        return Err(VoxelError::TooManyKinds(kinds.len()));
    }
    let mut names = HashSet::new();
    let (mut materials, mut shapes) = (0, 0);
    for kind in kinds {
        let name = &kind.name;
        if name.is_empty() || name.len() > MAX_NAME || name.chars().any(char::is_control) {
            return Err(VoxelError::Name(name.escape_default().take(MAX_NAME).collect()));
        }
        if !names.insert(name.as_str()) {
            return Err(VoxelError::Duplicate(name.clone()));
        }
        if let Look::Model { model, .. } = &kind.look {
            let limits = Limits { max_dots: MAX_DOTS as u32, ..Limits::default() };
            model
                .validate(&limits)
                .map_err(|source| VoxelError::Model { name: name.clone(), source })?;
            shapes += model.shapes.len();
        }
        for material in kind.materials() {
            if let Some(rule) = &material.rule {
                let error = |error| MaterialError { material: material.name.clone(), error };
                Program::compile(rule, &material.into()).map_err(error)?;
            }
        }
        materials += kind.materials().len();
    }
    match (materials > MAX_MATERIALS, shapes > MAX_SHAPES) {
        (true, _) => Err(VoxelError::TooMany("matières")),
        (_, true) => Err(VoxelError::TooMany("polices")),
        _ => Ok(()),
    }
}
