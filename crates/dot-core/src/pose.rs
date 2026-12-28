use dot_format::{Channel, Clip, Group, Interpolation, Key, Track};
use glam::{Affine3A, DVec3, Mat3A, Quat, Vec3, Vec3A};

/// Placement d'un objet dans le monde. L'échelle est uniforme : un point reste rond.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub position: DVec3,
    pub rotation: Quat,
    pub scale: f32,
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform {
    pub const IDENTITY: Self = Self { position: DVec3::ZERO, rotation: Quat::IDENTITY, scale: 1.0 };

    pub fn at(position: impl Into<DVec3>) -> Self {
        Self { position: position.into(), ..Self::IDENTITY }
    }

    pub fn rotated(mut self, rotation: Quat) -> Self {
        self.rotation = rotation;
        self
    }

    pub fn scaled(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }

    /// Placement d'un enfant exprimé dans le repère de `self`.
    pub fn then(&self, child: &Self) -> Self {
        Self {
            position: self.apply(child.position),
            rotation: (self.rotation * child.rotation).normalize(),
            scale: self.scale * child.scale,
        }
    }

    pub fn apply(&self, point: DVec3) -> DVec3 {
        self.position + self.rotation.as_dquat().normalize() * (point * f64::from(self.scale))
    }

    pub fn inverse_apply(&self, point: DVec3) -> DVec3 {
        self.rotation.conjugate().as_dquat().normalize() * (point - self.position)
            / f64::from(self.scale)
    }

    /// Matrice relative à une origine, généralement la caméra, pour garder la précision.
    pub fn relative_to(&self, origin: DVec3) -> Affine3A {
        Affine3A::from_scale_rotation_translation(
            Vec3::splat(self.scale),
            self.rotation,
            (self.position - origin).as_vec3(),
        )
    }

    pub fn lerp(&self, other: &Self, t: f32) -> Self {
        Self {
            position: self.position.lerp(other.position, f64::from(t)),
            rotation: self.rotation.slerp(other.rotation, t),
            scale: self.scale + (other.scale - self.scale) * t,
        }
    }
}

/// Réglage d'un groupe par rapport à son parent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Joint {
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: f32,
}

impl Joint {
    pub fn rest(group: &Group) -> Self {
        Self {
            translation: group.translation.into(),
            rotation: Quat::from_array(group.rotation).normalize(),
            scale: group.scale,
        }
    }

    pub fn blend(&self, other: &Self, t: f32) -> Self {
        Self {
            translation: self.translation.lerp(other.translation, t),
            rotation: self.rotation.slerp(other.rotation, t),
            scale: self.scale + (other.scale - self.scale) * t,
        }
    }
}

pub fn rest_joints(groups: &[Group]) -> Vec<Joint> {
    groups.iter().map(Joint::rest).collect()
}

/// Matrice de chaque groupe, du modèle au repos vers le modèle posé.
pub fn pose_matrices(groups: &[Group], joints: &[Joint]) -> Vec<Affine3A> {
    let mut matrices: Vec<Affine3A> = Vec::with_capacity(groups.len());
    for (group, joint) in groups.iter().zip(joints) {
        let pivot = Vec3A::from(group.pivot);
        let linear = Mat3A::from_quat(joint.rotation) * joint.scale;
        let local = Affine3A {
            matrix3: linear,
            translation: pivot + Vec3A::from(joint.translation) - linear * pivot,
        };
        let parent = group.parent.and_then(|parent| matrices.get(usize::from(parent)));
        matrices.push(parent.map_or(local, |parent| *parent * local));
    }
    matrices
}

/// Applique une animation à l'instant donné. Les groupes sans piste ne sont pas modifiés.
pub fn sample_clip(clip: &Clip, time: f32, joints: &mut [Joint]) {
    let time = if clip.looping { time.rem_euclid(clip.duration) } else { time };
    for track in &clip.tracks {
        let (Some(joint), Some(value)) =
            (joints.get_mut(usize::from(track.group)), sample_track(track, time))
        else {
            continue;
        };
        match track.channel {
            Channel::Translation => joint.translation = Vec3::from_slice(&value),
            Channel::Rotation => joint.rotation = Quat::from_array(value).normalize(),
            Channel::Scale => joint.scale = value[0],
        }
    }
}

pub fn sample_track(track: &Track, time: f32) -> Option<[f32; 4]> {
    let after = track.keys.partition_point(|key| key.time <= time);
    let previous: &Key = track.keys.get(after.saturating_sub(1))?;
    let Some(next) = track.keys.get(after) else {
        return Some(previous.value);
    };
    if time <= previous.time || track.interpolation == Interpolation::Step {
        return Some(previous.value);
    }
    let mut t = (time - previous.time) / (next.time - previous.time);
    if track.interpolation == Interpolation::Smooth {
        t = t * t * (3.0 - 2.0 * t);
    }
    if track.channel == Channel::Rotation {
        let from = Quat::from_array(previous.value).normalize();
        return Some(from.slerp(Quat::from_array(next.value).normalize(), t).to_array());
    }
    Some(std::array::from_fn(|i| previous.value[i] + (next.value[i] - previous.value[i]) * t))
}
