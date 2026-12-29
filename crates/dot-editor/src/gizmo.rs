//! Poignées qui déplacent, tournent et agrandissent.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use glam::{Quat, Vec2, Vec3};

use crate::pick::Ray;
use crate::tools::Shift;
use crate::view::View;

/// Longueur des flèches et rayon des anneaux, en points d'écran.
const ARM: f32 = 92.0;
const RING: f32 = 74.0;
const REACH: f32 = 7.0;
const RING_STEPS: usize = 64;
const SMALLEST: f32 = 0.01;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Move,
    Turn,
    Scale,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    /// Déplacement le long d'un axe.
    Slide(usize),
    /// Déplacement dans le plan de l'écran.
    Carry,
    Turn(usize),
    Scale,
}

/// Pas des mouvements quand on demande des valeurs rondes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Snap {
    pub length: f32,
    pub angle: f32,
    pub scale: f32,
}

/// Poignées dessinées autour d'un centre, dans une vue donnée.
#[derive(Clone, Copy, Debug)]
pub struct Gizmo<'a> {
    pub view: &'a View,
    pub size: Vec2,
    pub centre: Vec3,
    pub mode: Mode,
}

impl Gizmo<'_> {
    fn length(&self, pixels: f32) -> f32 {
        self.view.pixel_at(self.centre, self.size) * pixels
    }

    pub fn middle(&self) -> Option<Vec2> {
        self.view.project(self.centre, self.size)
    }

    /// Extrémités à l'écran d'une flèche. Rien si elle pointe droit vers l'œil.
    pub fn arm(&self, axis: usize) -> Option<[Vec2; 2]> {
        let reach = self.length(ARM);
        let near = self.centre + Vec3::AXES[axis] * reach * 0.16;
        let far = self.centre + Vec3::AXES[axis] * reach;
        let ends = [near, far].map(|place| self.view.project(place, self.size));
        let ends = [ends[0]?, ends[1]?];
        (ends[0].distance(ends[1]) > 10.0).then_some(ends)
    }

    /// Moitié visible d'un anneau, sous forme de lignes brisées.
    pub fn ring(&self, axis: usize) -> Vec<Vec2> {
        let normal = Vec3::AXES[axis];
        let eye = self.toward_eye();
        let radius = self.length(RING);
        // Vu de face, l'anneau entier est utile. Sinon sa moitié arrière gêne les autres.
        let is_whole = normal.dot(eye).abs() > 0.98;
        let start = normal.cross(eye).normalize_or(normal.any_orthonormal_vector());
        let turn = if is_whole { TAU } else { PI };
        let place = |step: usize| {
            let angle = turn * step as f32 / RING_STEPS as f32;
            // De `start`, l'arc passe devant l'œil avant de rejoindre l'autre bord.
            let side = start.cross(normal);
            let side = if side.dot(eye) < 0.0 { -side } else { side };
            self.centre + (start * angle.cos() + side * angle.sin()) * radius
        };
        (0..=RING_STEPS).filter_map(|step| self.view.project(place(step), self.size)).collect()
    }

    fn toward_eye(&self) -> Vec3 {
        let camera = self.view.camera();
        if self.view.flat {
            return -camera.forward();
        }
        (camera.position.as_vec3() - self.centre).normalize_or(-camera.forward())
    }

    /// Poignée sous le pointeur.
    pub fn handle_at(&self, pixel: Vec2) -> Option<Handle> {
        let middle = self.middle()?;
        let near = |distance: f32| distance < REACH;
        match self.mode {
            Mode::Move => {
                if middle.distance(pixel) < REACH * 1.6 {
                    return Some(Handle::Carry);
                }
                let arms = (0..3).filter_map(|axis| Some((axis, self.arm(axis)?)));
                closest(arms.map(|(axis, ends)| (axis, segment_distance(pixel, ends))))
                    .filter(|(_, distance)| near(*distance))
                    .map(|(axis, _)| Handle::Slide(axis))
            }
            Mode::Turn => {
                let rings = (0..3).map(|axis| {
                    let ring = self.ring(axis);
                    let gaps = ring.windows(2).map(|w| segment_distance(pixel, [w[0], w[1]]));
                    (axis, gaps.fold(f32::INFINITY, f32::min))
                });
                closest(rings)
                    .filter(|(_, distance)| near(*distance))
                    .map(|(axis, _)| Handle::Turn(axis))
            }
            Mode::Scale => {
                let away = middle.distance(pixel);
                let is_met = near((away - RING).abs()) || away < REACH * 1.6;
                is_met.then_some(Handle::Scale)
            }
        }
    }

    /// Mouvement obtenu en tirant une poignée d'un pixel à un autre.
    pub fn drag(&self, handle: Handle, from: Vec2, to: Vec2, snap: Option<Snap>) -> Shift {
        let rays = [from, to].map(|pixel| self.view.ray(pixel, self.size));
        let round = |value: f32, step: Option<f32>| match step.filter(|step| *step > 0.0) {
            Some(step) => (value / step).round() * step,
            None => value,
        };
        match handle {
            Handle::Slide(axis) => {
                let way = Vec3::AXES[axis];
                let [start, end] = rays.map(|ray| self.along(&ray, way));
                let length = round(end - start, snap.map(|snap| snap.length));
                Shift::by(way * length)
            }
            Handle::Carry => {
                let normal = self.view.side().map_or_else(|| self.toward_eye(), |side| side.way());
                let [start, end] = rays.map(|ray| self.on_plane(&ray, normal));
                let offset = end - start;
                let step = snap.map(|snap| snap.length);
                Shift::by(Vec3::from_array(offset.to_array().map(|value| round(value, step))))
            }
            Handle::Turn(axis) => {
                let normal = Vec3::AXES[axis];
                let angle = self.angle(normal, rays, from, to);
                let angle = round(angle, snap.map(|snap| snap.angle));
                Shift::turned(self.centre, Quat::from_axis_angle(normal, angle))
            }
            Handle::Scale => {
                let middle = self.middle().unwrap_or(from);
                // Tirer du centre agrandit comme tirer du cercle.
                let start = from.distance(middle).max(RING * 0.5);
                let is_inner = from.distance(middle) < RING * 0.5;
                let end = if is_inner {
                    start + (to.x - from.x) - (to.y - from.y)
                } else {
                    to.distance(middle)
                };
                let scale = round(end / start, snap.map(|snap| snap.scale));
                Shift::scaled(self.centre, scale.max(SMALLEST))
            }
        }
    }

    /// Position le long d'un axe du point le plus proche d'un rayon.
    fn along(&self, ray: &Ray, way: Vec3) -> f32 {
        let across = way.cross(ray.way);
        // Plan qui contient l'axe et fait le mieux face à l'œil.
        let normal = across.cross(way).normalize_or(self.toward_eye());
        (self.on_plane(ray, normal) - self.centre).dot(way)
    }

    fn on_plane(&self, ray: &Ray, normal: Vec3) -> Vec3 {
        ray.meets_plane(self.centre, normal).map_or(self.centre, |distance| ray.at(distance))
    }

    fn angle(&self, normal: Vec3, rays: [Ray; 2], from: Vec2, to: Vec2) -> f32 {
        let facing = self.toward_eye().dot(normal);
        if facing.abs() < 0.17 {
            // Anneau vu par la tranche : on tourne en le longeant.
            let step = normal.cross(self.toward_eye()).normalize_or(Vec3::X);
            let ends = [self.centre, self.centre + step * self.length(RING)];
            let ends = ends.map(|place| self.view.project(place, self.size).unwrap_or(from));
            let way = (ends[1] - ends[0]).normalize_or(Vec2::X);
            return (to - from).dot(way) / RING;
        }
        let [start, end] = rays.map(|ray| self.on_plane(&ray, normal) - self.centre);
        let turn = start.cross(end).dot(normal).atan2(start.dot(end));
        if turn.is_finite() { turn } else { 0.0 }
    }
}

fn closest(all: impl Iterator<Item = (usize, f32)>) -> Option<(usize, f32)> {
    all.min_by(|a, b| a.1.total_cmp(&b.1))
}

fn segment_distance(point: Vec2, [a, b]: [Vec2; 2]) -> f32 {
    let along = (b - a).length_squared();
    let share = if along > 0.0 { ((point - a).dot(b - a) / along).clamp(0.0, 1.0) } else { 0.0 };
    point.distance(a.lerp(b, share))
}

/// Pas d'angle courant : quinze degrés.
pub const ANGLE_STEP: f32 = FRAC_PI_2 / 6.0;

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use glam::{Vec2, Vec3};

    use super::{ANGLE_STEP, Gizmo, Handle, Mode, RING, Snap};
    use crate::view::{Side, View};

    const SIZE: Vec2 = Vec2::new(1000.0, 800.0);

    fn gizmo(view: &View, mode: Mode) -> Gizmo<'_> {
        Gizmo { view, size: SIZE, centre: Vec3::new(0.2, 0.4, -0.1), mode }
    }

    #[test]
    fn chaque_fleche_se_saisit_et_suit_le_pointeur() {
        let view = View::default();
        let gizmo = gizmo(&view, Mode::Move);
        for axis in 0..3 {
            let [near, far] = gizmo.arm(axis).unwrap();
            let grip = near.lerp(far, 0.8);
            assert_eq!(gizmo.handle_at(grip), Some(Handle::Slide(axis)));
            let wanted = gizmo.centre + Vec3::AXES[axis] * 0.25;
            let start = view.project(gizmo.centre, SIZE).unwrap();
            let end = view.project(wanted, SIZE).unwrap();
            let shift = gizmo.drag(Handle::Slide(axis), start, end, None);
            assert!((shift.offset - Vec3::AXES[axis] * 0.25).length() < 1.0e-3);
        }
    }

    #[test]
    fn chaque_anneau_se_saisit_et_tourne_de_l_angle_montre() {
        let view = View::default();
        let gizmo = gizmo(&view, Mode::Turn);
        for axis in 0..3 {
            let ring = gizmo.ring(axis);
            assert_eq!(gizmo.handle_at(ring[20]), Some(Handle::Turn(axis)));
            let normal = Vec3::AXES[axis];
            let radius = gizmo.length(RING);
            let start = normal.any_orthonormal_vector() * radius;
            let turn = glam::Quat::from_axis_angle(normal, 0.6);
            let pixel = |place: Vec3| view.project(gizmo.centre + place, SIZE).unwrap();
            let shift = gizmo.drag(Handle::Turn(axis), pixel(start), pixel(turn * start), None);
            assert!(shift.turn.angle_between(turn) < 0.01, "axe {axis}");
        }
    }

    #[test]
    fn les_valeurs_rondes_sont_respectees() {
        let view = View::default();
        let snap = Some(Snap { length: 0.1, angle: ANGLE_STEP, scale: 0.1 });
        let slide = gizmo(&view, Mode::Move);
        let [near, far] = slide.arm(1).unwrap();
        let shift = slide.drag(Handle::Slide(1), near, far, snap);
        let steps = shift.offset.y / 0.1;
        assert!(steps > 0.5 && (steps - steps.round()).abs() < 1.0e-4);

        let scale = gizmo(&view, Mode::Scale);
        let middle = scale.middle().unwrap();
        let (start, end) = (middle + Vec2::X * RING, middle + Vec2::X * RING * 1.52);
        assert_eq!(scale.handle_at(start), Some(Handle::Scale));
        let shift = scale.drag(Handle::Scale, start, end, snap);
        assert!((shift.scale - 1.5).abs() < 1.0e-5);
    }

    #[test]
    fn une_fleche_pointee_vers_l_oeil_ne_se_saisit_pas() {
        let mut view = View::default();
        view.flat = true;
        view.face(Side::Front);
        view.arrive();
        let gizmo = gizmo(&view, Mode::Move);
        assert!(gizmo.arm(2).is_none() && gizmo.arm(0).is_some());
    }
}
