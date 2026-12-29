use bytemuck::{Pod, Zeroable};
use glam::{DVec3, Mat4, Vec2, Vec3, Vec4};

use crate::camera::{Camera, Projection};
use crate::environment::Wind;

pub(crate) const VIEW_FLAT: u32 = 1;
pub(crate) const VIEW_STOCHASTIC: u32 = 2;
pub(crate) const VIEW_PAST: u32 = 4;
pub(crate) const VIEW_SHADOW: u32 = 8;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct ViewUniform {
    pub clip: Mat4,
    pub steady: Mat4,
    pub past: Mat4,
    pub right: Vec4,
    pub up: Vec4,
    pub forward: Vec4,
    pub size: Vec2,
    pub focal: f32,
    pub near: f32,
    pub spacing: f32,
    pub time: f32,
    pub past_time: f32,
    pub frame: u32,
    pub eye: Vec3,
    pub flags: u32,
    pub shift: Vec3,
    pub reach: f32,
    pub jitter: Vec2,
    pub past_jitter: Vec2,
    pub detail: f32,
    pub agitation: f32,
    pub wind: Vec2,
    pub anchor: Vec3,
    pub grain: u32,
}

/// Ce qu'il faut savoir de l'image en cours et de la précédente pour décrire une vue.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Moment {
    pub camera: Camera,
    pub size: Vec2,
    pub jitter: Vec2,
    pub time: f64,
}

/// Les shaders calculent en simple précision : l'horloge y reboucle toutes les heures.
const CLOCK_LOOP: f64 = 3600.0;
/// Côté du carré au bout duquel le vent et les vagues se répètent, comme dans `motion.wgsl`.
const PLACE_LOOP: f64 = 1024.0;

impl ViewUniform {
    pub fn clock(time: f64) -> f32 {
        time.rem_euclid(CLOCK_LOOP) as f32
    }

    pub fn new(now: &Moment, past: &Moment, spacing: f32, frame: u32, stochastic: bool) -> Self {
        let camera = &now.camera;
        let steady = camera.clip(now.size);
        let nudge =
            Vec3::new(2.0 * now.jitter.x / now.size.x, -2.0 * now.jitter.y / now.size.y, 0.0);
        let aspect = now.size.x / now.size.y;
        let (near, reach, half, flat) = match camera.projection {
            Projection::Perspective { fov, near } => (near, 0.0, (fov * 0.5).tan(), 0),
            Projection::Flat { height, reach } => (0.0, reach, height * 0.5, VIEW_FLAT),
        };
        let elapsed = (now.time - past.time).clamp(0.0, 0.1) as f32;
        Self {
            clip: Mat4::from_translation(nudge) * steady,
            steady,
            past: past.camera.clip(past.size),
            right: camera.right().extend(half * aspect),
            up: camera.up().extend(half),
            forward: camera.forward().extend(0.0),
            size: now.size,
            focal: camera.focal(now.size),
            near,
            spacing,
            time: Self::clock(now.time),
            past_time: Self::clock(now.time) - elapsed,
            frame,
            eye: camera.position.as_vec3(),
            flags: flat | if stochastic { VIEW_STOCHASTIC } else { 0 },
            shift: (camera.position - past.camera.position).as_vec3(),
            reach,
            jitter: now.jitter,
            past_jitter: past.jitter,
            detail: 0.0,
            agitation: 0.0,
            wind: Vec2::ZERO,
            anchor: Vec3::ZERO,
            grain: 0,
        }
    }

    /// Fait souffler le vent dans cette vue, dont les positions sont relatives à `origin`.
    pub fn blow(mut self, wind: &Wind, origin: DVec3) -> Self {
        let finite = |value: f32| if value.is_finite() { value } else { 0.0 };
        let direction = Vec2::new(wind.direction.x, wind.direction.z).normalize_or_zero();
        self.wind = direction * finite(wind.force).clamp(0.0, 4.0);
        self.agitation = finite(wind.agitation).clamp(0.0, 4.0);
        self.anchor = origin.map(|axis| axis.rem_euclid(PLACE_LOOP)).as_vec3();
        self
    }
}

/// Volume visible, dans le repère du monde relatif à la caméra.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Frustum {
    pub planes: [Vec4; 6],
}

impl Frustum {
    pub fn new(clip: &Mat4) -> Self {
        let row = |i| clip.row(i);
        let normalize = |plane: Vec4| {
            let length = plane.truncate().length();
            // Le plan lointain d'une projection infinie ne rejette rien.
            if length > 1.0e-12 { plane / length } else { Vec4::W }
        };
        Self {
            planes: [
                row(3) + row(0),
                row(3) - row(0),
                row(3) + row(1),
                row(3) - row(1),
                row(3) - row(2),
                row(2),
            ]
            .map(normalize),
        }
    }
}
