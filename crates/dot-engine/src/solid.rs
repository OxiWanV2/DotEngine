use std::sync::Arc;

use dot_core::Transform;
use dot_format::Model;
use dot_physics::{Collider, Ground, Shape, Shell};
use glam::{DVec2, Vec3};

/// Finesse d'une forme tirée de points : morceaux le long de sa diagonale, taille la plus grande
/// d'un morceau, et la plus petite en nombre de points.
const PARTS: f32 = 20.0;
const COARSEST: f32 = 0.25;
const FINEST: f32 = 3.0;

/// Rend un objet solide : il arrête les personnages, les corps et les rayons.
#[derive(Clone, Debug)]
pub struct Solid {
    pub shape: Arc<Shape>,
    /// Origine de la forme dans le repère de l'objet.
    pub offset: Vec3,
    pub friction: f32,
    /// Part de la vitesse rendue par un choc.
    pub bounce: f32,
    /// Couches du solide, une par bit.
    pub layers: u32,
    /// Détecte ce qui le traverse sans l'arrêter.
    pub is_sensor: bool,
}

impl PartialEq for Solid {
    fn eq(&self, other: &Self) -> bool {
        let settings = |solid: &Self| {
            (solid.offset, solid.friction, solid.bounce, solid.layers, solid.is_sensor)
        };
        Arc::ptr_eq(&self.shape, &other.shape) && settings(self) == settings(other)
    }
}

impl Solid {
    pub fn new(shape: impl Into<Arc<Shape>>) -> Self {
        Self {
            shape: shape.into(),
            offset: Vec3::ZERO,
            friction: 0.6,
            bounce: 0.0,
            layers: 1,
            is_sensor: false,
        }
    }

    /// Boîte centrée sur l'origine de l'objet.
    pub fn cuboid(size: Vec3) -> Self {
        Self::new(Shape::cuboid(size))
    }

    pub fn ball(radius: f32) -> Self {
        Self::new(Shape::Ball { radius })
    }

    /// Cylindre debout aux bouts arrondis, posé sur l'origine de l'objet : la forme d'un
    /// personnage.
    pub fn capsule(height: f32, radius: f32) -> Self {
        let half = (height * 0.5 - radius).max(0.0);
        let shape = Shape::Capsule { half, radius };
        Self { offset: Vec3::Y * (half + radius), ..Self::new(shape) }
    }

    /// Forme d'un modèle, avec une finesse choisie d'après sa taille et ses points.
    pub fn of(model: &Model) -> Self {
        let solid = |dot: &&dot_format::Dot| model.materials[usize::from(dot.material)].solid;
        let (count, sizes) =
            model.dots.iter().filter(solid).fold((0u32, 0.0), |(count, sizes), dot| {
                (count.saturating_add(1), sizes + dot.size)
            });
        let long = model
            .bounds()
            .map_or(0.0, |bounds| Vec3::from(bounds.max).distance(Vec3::from(bounds.min)));
        let detail = (long / PARTS).min(COARSEST).max(sizes / count.max(1) as f32 * FINEST);
        Self::detailed(model, detail)
    }

    /// Forme d'un modèle dont la surface est résumée par des morceaux de la taille `detail`. Un
    /// modèle posé sur une grille garde ses cases exactes.
    pub fn detailed(model: &Model, detail: f32) -> Self {
        Self::new(match model.grid {
            Some(_) => Shape::of(model, detail),
            None => Shape::Shell(Shell::of(model, detail)),
        })
    }

    /// Sol sans limites, donné par sa hauteur en chaque point du plan XZ. `detail` est la taille
    /// des plus petits reliefs à ressentir.
    pub fn ground(detail: f32, height: impl Fn(DVec2) -> f64 + Send + Sync + 'static) -> Self {
        Self::new(Shape::Ground(Ground::new(detail, height)))
    }

    /// Le même solide, qui détecte sans arrêter.
    pub fn sensor(self) -> Self {
        Self { is_sensor: true, ..self }
    }

    pub(crate) fn placed(&self, object: &Transform, owner: u64) -> Collider {
        Collider {
            layers: self.layers,
            is_sensor: self.is_sensor,
            friction: self.friction,
            bounce: self.bounce,
            owner,
            ..Collider::new(self.shape.clone(), object.then(&Transform::at(self.offset.as_dvec3())))
        }
    }

    /// Placement de l'objet dont le solide est en `place`.
    pub(crate) fn bearer(&self, place: &Transform) -> Transform {
        let offset = place.rotation * self.offset * place.scale;
        Transform { position: place.position - offset.as_dvec3(), ..*place }
    }

    pub(crate) fn matches(&self, collider: &Collider) -> bool {
        Arc::ptr_eq(&self.shape, &collider.shape)
            && (self.layers, self.is_sensor) == (collider.layers, collider.is_sensor)
            && (self.friction, self.bounce) == (collider.friction, collider.bounce)
    }
}
