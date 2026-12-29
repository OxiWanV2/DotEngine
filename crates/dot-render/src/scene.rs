use std::sync::Arc;

use dot_core::Transform;
use glam::{Affine3A, DVec3, Vec3};

use crate::camera::Camera;
use crate::environment::{Environment, Lamp};
use crate::overlay::Mark;

/// Modèle envoyé au GPU.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ModelId {
    pub(crate) index: u32,
    pub(crate) generation: u32,
}

/// Matrices des groupes d'un modèle animé, à l'image courante et à la précédente.
#[derive(Clone, Debug, PartialEq)]
pub struct Pose {
    pub now: Vec<Affine3A>,
    pub past: Vec<Affine3A>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Instance {
    pub model: ModelId,
    pub transform: Transform,
    /// Placement à l'image précédente, pour que le lissage temporel suive le mouvement.
    pub past: Transform,
    pub pose: Option<Arc<Pose>>,
    /// Multiplie la couleur des points.
    pub tint: [u8; 3],
    pub seed: u32,
    /// Fait de l'ombre au soleil.
    pub shadow: bool,
}

impl Instance {
    pub fn new(model: ModelId, transform: Transform) -> Self {
        Self {
            model,
            transform,
            past: transform,
            pose: None,
            tint: [255; 3],
            seed: 0,
            shadow: true,
        }
    }
}

/// Point libre, sans modèle : particules, effets, interface dans le monde.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FreeDot {
    pub position: DVec3,
    pub velocity: Vec3,
    pub size: f32,
    pub color: [u8; 3],
    pub normal: Option<Vec3>,
    pub look: Look,
}

impl Default for FreeDot {
    fn default() -> Self {
        Self {
            position: DVec3::ZERO,
            velocity: Vec3::ZERO,
            size: 0.1,
            color: [255; 3],
            normal: None,
            look: Look::default(),
        }
    }
}

/// Aspect d'un point libre, à créer avec `Renderer::add_look`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Look(pub(crate) u32);

/// Étalonnage de l'image finale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grade {
    pub exposure: f32,
    /// Part de l'obscurité rattrapée la nuit, comme par un œil qui s'habitue : de 0 à 1.
    pub adaptation: f32,
    pub contrast: f32,
    pub saturation: f32,
    /// Comprime les hautes lumières au lieu de les couper.
    pub tone: bool,
    /// Part du halo autour des zones très lumineuses.
    pub bloom: f32,
    /// Assombrissement des bords de l'image.
    pub vignette: f32,
}

impl Default for Grade {
    fn default() -> Self {
        Self {
            exposure: 1.0,
            adaptation: 0.62,
            contrast: 1.0,
            saturation: 1.0,
            tone: true,
            bloom: 0.04,
            vignette: 0.0,
        }
    }
}

/// Tout ce qu'il faut pour afficher une image.
#[derive(Clone, Debug, Default)]
pub struct Scene {
    pub camera: Camera,
    pub instances: Vec<Instance>,
    pub dots: Vec<FreeDot>,
    /// Interface, dessinée par-dessus l'image dans l'ordre de la liste.
    pub marks: Vec<Mark>,
    pub lamps: Vec<Lamp>,
    pub environment: Environment,
    pub grade: Grade,
    /// Temps en secondes, qui fait vivre le vent et l'eau.
    pub time: f64,
}
