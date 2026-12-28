use dot_core::Transform;
use glam::{DVec3, Mat4, Quat, Vec2, Vec3, Vec4};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Projection {
    /// Angle de champ vertical en radians.
    Perspective { fov: f32, near: f32 },
    /// Hauteur visible, et demi-profondeur affichée de part et d'autre de la caméra.
    Flat { height: f32, reach: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub position: DVec3,
    pub rotation: Quat,
    pub projection: Projection,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            position: DVec3::ZERO,
            rotation: Quat::IDENTITY,
            projection: Projection::Perspective { fov: 1.0, near: 0.05 },
        }
    }
}

impl Camera {
    pub fn looking_at(position: impl Into<DVec3>, target: impl Into<DVec3>) -> Self {
        let position = position.into();
        let forward = (target.into() - position).as_vec3();
        Self { position, rotation: look_rotation(forward), ..Self::default() }
    }

    pub fn with_fov(mut self, degrees: f32) -> Self {
        let near = match self.projection {
            Projection::Perspective { near, .. } => near,
            Projection::Flat { .. } => 0.05,
        };
        self.projection = Projection::Perspective { fov: degrees.to_radians(), near };
        self
    }

    /// Caméra pour un jeu en 2D : le plan XY, regardé depuis l'avant.
    pub fn flat(centre: Vec2, height: f32) -> Self {
        Self {
            position: centre.extend(0.0).as_dvec3(),
            rotation: Quat::IDENTITY,
            projection: Projection::Flat { height, reach: 1000.0 },
        }
    }

    pub fn forward(&self) -> Vec3 {
        self.rotation * Vec3::NEG_Z
    }

    pub fn right(&self) -> Vec3 {
        self.rotation * Vec3::X
    }

    pub fn up(&self) -> Vec3 {
        self.rotation * Vec3::Y
    }

    pub fn transform(&self) -> Transform {
        Transform { position: self.position, rotation: self.rotation, scale: 1.0 }
    }

    /// Rayon passant par un pixel : origine dans le monde et direction unitaire.
    pub fn ray(&self, pixel: Vec2, size: Vec2) -> (DVec3, Vec3) {
        let ndc = Vec2::new(pixel.x / size.x * 2.0 - 1.0, 1.0 - pixel.y / size.y * 2.0);
        let aspect = size.x / size.y;
        match self.projection {
            Projection::Perspective { fov, .. } => {
                let reach = (fov * 0.5).tan();
                let local = Vec3::new(ndc.x * reach * aspect, ndc.y * reach, -1.0);
                (self.position, (self.rotation * local).normalize())
            }
            Projection::Flat { height, reach } => {
                let half = height * 0.5;
                let local = Vec3::new(ndc.x * half * aspect, ndc.y * half, reach);
                (self.position + (self.rotation * local).as_dvec3(), self.forward())
            }
        }
    }

    /// Position en pixels d'un point du monde, `None` s'il est derrière la caméra.
    pub fn project(&self, point: DVec3, size: Vec2) -> Option<Vec2> {
        let clip = self.clip(size) * (point - self.position).as_vec3().extend(1.0);
        let ndc = clip.truncate() / clip.w;
        (clip.w > 0.0).then(|| Vec2::new(ndc.x + 1.0, 1.0 - ndc.y) * 0.5 * size)
    }

    /// Du monde relatif à la caméra vers l'écran, profondeur inversée.
    pub fn clip(&self, size: Vec2) -> Mat4 {
        self.lens(size) * Mat4::from_quat(self.rotation.conjugate())
    }

    fn lens(&self, size: Vec2) -> Mat4 {
        let aspect = size.x / size.y;
        match self.projection {
            Projection::Perspective { fov, near } => {
                let scale = (fov * 0.5).tan().recip();
                Mat4::from_cols(
                    Vec4::new(scale / aspect, 0.0, 0.0, 0.0),
                    Vec4::new(0.0, scale, 0.0, 0.0),
                    Vec4::new(0.0, 0.0, 0.0, -1.0),
                    Vec4::new(0.0, 0.0, near, 0.0),
                )
            }
            Projection::Flat { height, reach } => flat_lens(height * aspect, height, reach),
        }
    }

    /// Pixels couverts par une unité placée à une unité de distance, ou à toute distance pour
    /// une projection à plat.
    pub fn focal(&self, size: Vec2) -> f32 {
        match self.projection {
            Projection::Perspective { fov, .. } => size.y * 0.5 / (fov * 0.5).tan(),
            Projection::Flat { height, .. } => size.y / height,
        }
    }
}

pub(crate) fn flat_lens(width: f32, height: f32, reach: f32) -> Mat4 {
    Mat4::from_cols(
        Vec4::new(2.0 / width, 0.0, 0.0, 0.0),
        Vec4::new(0.0, 2.0 / height, 0.0, 0.0),
        Vec4::new(0.0, 0.0, 0.5 / reach, 0.0),
        Vec4::new(0.0, 0.0, 0.5, 1.0),
    )
}

/// Rotation qui amène l'axe -Z sur `forward`, le haut restant aussi proche que possible de Y.
pub fn look_rotation(forward: Vec3) -> Quat {
    let forward = forward.try_normalize().unwrap_or(Vec3::NEG_Z);
    let reference = if forward.y.abs() > 0.9999 { Vec3::NEG_Z * forward.y } else { Vec3::Y };
    let right = forward.cross(reference).normalize();
    let up = right.cross(forward);
    Quat::from_mat3(&glam::Mat3::from_cols(right, up, -forward)).normalize()
}

#[cfg(test)]
mod tests {
    use glam::{DVec3, Vec2, Vec3};

    use super::Camera;

    #[test]
    fn projeter_puis_lancer_un_rayon_retombe_sur_le_point() {
        let size = Vec2::new(1280.0, 720.0);
        let point = DVec3::new(1.0, 2.0, -3.0);
        let views = [
            Camera::looking_at(DVec3::new(4.0, 5.0, 6.0), DVec3::ZERO).with_fov(70.0),
            Camera::flat(Vec2::new(0.5, 1.0), 12.0),
            Camera::looking_at(DVec3::new(1.5, 9.0, -3.0), DVec3::new(1.5, 0.0, -3.0)),
        ];
        for camera in views {
            let pixel = camera.project(point, size).unwrap();
            let (origin, direction) = camera.ray(pixel, size);
            let along = (point - origin).as_vec3().dot(direction);
            let closest = origin + (direction * along).as_dvec3();
            assert!(closest.distance(point) < 1.0e-3, "{camera:?}");
        }
    }

    #[test]
    fn la_profondeur_decroit_avec_la_distance() {
        let camera = Camera::default();
        let depth = |z: f32| {
            let clip = camera.clip(Vec2::ONE) * Vec3::new(0.0, 0.0, -z).extend(1.0);
            clip.z / clip.w
        };
        assert!((depth(0.05) - 1.0).abs() < 1.0e-6);
        assert!(depth(1.0) > depth(2.0) && depth(1.0e6) > 0.0);
    }
}
