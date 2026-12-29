use std::f32::consts::{FRAC_PI_2, PI, TAU};

use dot_render::{Camera, Projection};
use glam::{Quat, Vec2, Vec3};

use crate::pick::Ray;

/// Champ vertical, en radians.
const FIELD: f32 = 0.7;
const NEAREST: f32 = 1.0e-3;
const FARTHEST: f32 = 1.0e5;
/// Vitesse à laquelle la vue rejoint celle demandée.
const HASTE: f32 = 14.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aim {
    pub focus: Vec3,
    /// Tour autour de la verticale, nul quand on regarde vers -Z.
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Front,
    Back,
    Left,
    Right,
    Top,
    Bottom,
}

impl Side {
    pub const ALL: [Side; 6] =
        [Side::Front, Side::Back, Side::Left, Side::Right, Side::Top, Side::Bottom];

    pub fn name(self) -> &'static str {
        match self {
            Side::Front => "Face",
            Side::Back => "Dos",
            Side::Left => "Gauche",
            Side::Right => "Droite",
            Side::Top => "Dessus",
            Side::Bottom => "Dessous",
        }
    }

    /// Direction dans laquelle se trouve l'œil.
    pub fn way(self) -> Vec3 {
        match self {
            Side::Front => Vec3::Z,
            Side::Back => Vec3::NEG_Z,
            Side::Left => Vec3::NEG_X,
            Side::Right => Vec3::X,
            Side::Top => Vec3::Y,
            Side::Bottom => Vec3::NEG_Y,
        }
    }

    fn angles(self) -> (f32, f32) {
        match self {
            Side::Front => (0.0, 0.0),
            Side::Back => (PI, 0.0),
            Side::Left => (-FRAC_PI_2, 0.0),
            Side::Right => (FRAC_PI_2, 0.0),
            Side::Top => (0.0, -FRAC_PI_2),
            Side::Bottom => (0.0, FRAC_PI_2),
        }
    }
}

/// Œil qui tourne autour d'un endroit du modèle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    now: Aim,
    goal: Aim,
    /// Projection sans perspective.
    pub flat: bool,
}

impl Default for View {
    fn default() -> Self {
        let aim = Aim { focus: Vec3::Y * 0.35, yaw: 0.65, pitch: -0.42, distance: 3.2 };
        Self { now: aim, goal: aim, flat: false }
    }
}

impl View {
    pub fn aim(&self) -> Aim {
        self.now
    }

    pub fn camera(&self) -> Camera {
        let Aim { focus, yaw, pitch, distance } = self.now;
        let rotation = Quat::from_rotation_y(yaw) * Quat::from_rotation_x(pitch);
        let position = focus - rotation * Vec3::NEG_Z * distance;
        let projection = if self.flat {
            let height = 2.0 * distance * (FIELD * 0.5).tan();
            Projection::Flat { height, reach: distance * 10.0 + 100.0 }
        } else {
            Projection::Perspective { fov: FIELD, near: (distance * 0.01).min(0.05) }
        };
        Camera { position: position.as_dvec3(), rotation, projection }
    }

    pub fn ray(&self, pixel: Vec2, size: Vec2) -> Ray {
        let (origin, way) = self.camera().ray(pixel, size);
        Ray { origin: origin.as_vec3(), way }
    }

    pub fn project(&self, place: Vec3, size: Vec2) -> Option<Vec2> {
        self.camera().project(place.as_dvec3(), size)
    }

    /// Longueur que couvre un pixel à un endroit donné.
    pub fn pixel_at(&self, place: Vec3, size: Vec2) -> f32 {
        let camera = self.camera();
        let depth = (place - camera.position.as_vec3()).dot(camera.forward());
        let depth = if self.flat { 1.0 } else { depth.max(NEAREST) };
        depth / camera.focal(size)
    }

    /// Côté regardé, si la vue est exactement alignée sur un axe.
    pub fn side(&self) -> Option<Side> {
        let way = -self.camera().forward();
        Side::ALL.into_iter().find(|side| side.way().dot(way) > 0.99999)
    }

    pub fn orbit(&mut self, pixels: Vec2) {
        let turn = pixels * -0.006;
        self.now.yaw = (self.now.yaw + turn.x) % TAU;
        self.now.pitch = (self.now.pitch + turn.y).clamp(-FRAC_PI_2, FRAC_PI_2);
        (self.goal.yaw, self.goal.pitch) = (self.now.yaw, self.now.pitch);
    }

    pub fn pan(&mut self, pixels: Vec2, size: Vec2) {
        let camera = self.camera();
        let step = self.pixel_at(self.now.focus, size);
        let shift = (camera.up() * pixels.y - camera.right() * pixels.x) * step;
        self.now.focus += shift;
        self.goal.focus += shift;
    }

    /// Rapproche ou éloigne l'œil. Ce qui se trouve sous le pointeur y reste.
    pub fn zoom(&mut self, factor: f32, pixel: Vec2, size: Vec2) {
        let ray = self.ray(pixel, size);
        let facing = self.camera().forward();
        let goal = &mut self.goal;
        let distance = (goal.distance * factor).clamp(NEAREST * 10.0, FARTHEST);
        if let Some(along) = ray.meets_plane(self.now.focus, facing) {
            let under = ray.at(along) + goal.focus - self.now.focus;
            goal.focus = under + (goal.focus - under) * (distance / goal.distance);
        }
        goal.distance = distance;
    }

    pub fn face(&mut self, side: Side) {
        let (yaw, pitch) = side.angles();
        // Par le chemin le plus court.
        self.goal.yaw = self.now.yaw + (yaw - self.now.yaw + PI).rem_euclid(TAU) - PI;
        self.goal.pitch = pitch;
    }

    /// Revient à la vue de départ, sans changer de projection.
    pub fn reset(&mut self) {
        self.goal = Self::default().goal;
    }

    /// Cadre une boîte entière.
    pub fn frame(&mut self, low: Vec3, high: Vec3) {
        let radius = (low.distance(high) * 0.5).max(NEAREST * 20.0);
        self.goal.focus = (low + high) * 0.5;
        self.goal.distance = (radius / (FIELD * 0.5).sin() * 1.05).min(FARTHEST);
    }

    /// Rejoint aussitôt la vue demandée.
    pub fn arrive(&mut self) {
        self.now = self.goal;
    }

    /// Avance vers la vue demandée. Rend vrai tant que la vue bouge.
    pub fn advance(&mut self, elapsed: f32) -> bool {
        if self.now == self.goal {
            return false;
        }
        let share = 1.0 - (-elapsed * HASTE).exp();
        let (now, goal) = (&mut self.now, self.goal);
        now.focus = now.focus.lerp(goal.focus, share);
        now.yaw += (goal.yaw - now.yaw) * share;
        now.pitch += (goal.pitch - now.pitch) * share;
        now.distance *= (goal.distance / now.distance).powf(share);
        let close = 1.0e-4;
        if now.focus.distance(goal.focus) < close * goal.distance
            && (now.yaw - goal.yaw).abs() < close
            && (now.pitch - goal.pitch).abs() < close
            && (now.distance / goal.distance - 1.0).abs() < close
        {
            *now = goal;
        }
        true
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use glam::{Vec2, Vec3};

    use super::{Side, View};

    const SIZE: Vec2 = Vec2::new(1280.0, 720.0);

    fn settle(view: &mut View) {
        for _ in 0..200 {
            view.advance(1.0 / 60.0);
        }
        assert!(!view.advance(1.0 / 60.0));
    }

    #[test]
    fn chaque_cote_se_regarde_en_face() {
        for flat in [false, true] {
            for side in Side::ALL {
                let mut view = View { flat, ..View::default() };
                view.face(side);
                settle(&mut view);
                assert_eq!(view.side(), Some(side));
                let toward = view.camera().position.as_vec3() - view.aim().focus;
                assert!(toward.normalize().dot(side.way()) > 0.999);
            }
        }
    }

    #[test]
    fn la_molette_garde_ce_qui_est_sous_le_pointeur() {
        for flat in [false, true] {
            let mut view = View { flat, ..View::default() };
            let pixel = Vec2::new(900.0, 200.0);
            let ray = view.ray(pixel, SIZE);
            let along = ray.meets_plane(view.aim().focus, view.camera().forward()).unwrap();
            let place = ray.at(along);
            view.zoom(0.5, pixel, SIZE);
            settle(&mut view);
            assert!((view.aim().distance - 1.6).abs() < 1.0e-3);
            assert!(view.project(place, SIZE).unwrap().distance(pixel) < 0.5);
        }
    }

    #[test]
    fn glisser_la_vue_suit_le_pointeur() {
        let mut view = View::default();
        let focus = view.aim().focus;
        view.pan(Vec2::new(120.0, -40.0), SIZE);
        let moved = view.project(focus, SIZE).unwrap() - SIZE * 0.5;
        assert!(moved.distance(Vec2::new(120.0, -40.0)) < 0.5, "{moved}");
    }

    #[test]
    fn cadrer_montre_la_boite_entiere() {
        let (low, high) = (Vec3::new(3.0, 1.0, -9.0), Vec3::new(8.0, 2.0, 2.0));
        let mut view = View::default();
        view.frame(low, high);
        settle(&mut view);
        for corner in 0..8 {
            let pick = |bit: usize| if corner >> bit & 1 == 0 { low[bit] } else { high[bit] };
            let pixel = view.project(Vec3::new(pick(0), pick(1), pick(2)), SIZE).unwrap();
            assert!(pixel.cmpge(Vec2::ZERO).all() && pixel.cmple(SIZE).all());
        }
    }
}
