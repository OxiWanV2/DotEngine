use bytemuck::{Pod, Zeroable};
use glam::{DVec3, Mat4, Vec3, Vec4};

use crate::gpu::Gpu;
use crate::heap::FrameBuffer;
use crate::shadows::CASCADES;
use crate::sky::{self, Sky, SkyMap};

const PLAIN_SKY: u32 = 1;
const SUN_SHADOWS: u32 = 2;
pub(crate) const MAX_LAMPS: usize = 256;
/// Écart de direction du soleil, en radians, à partir duquel le ciel est recalculé.
const SUN_STEP: f32 = 0.002;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sun {
    /// Direction vers le soleil.
    pub direction: Vec3,
    pub color: Vec3,
    /// Luminance d'une surface blanche placée face au soleil, hors atmosphère.
    pub intensity: f32,
    /// Rayon apparent en degrés, qui règle la douceur des ombres.
    pub size: f32,
    pub shadows: bool,
}

impl Default for Sun {
    fn default() -> Self {
        Self {
            direction: Vec3::new(0.45, 0.75, 0.35),
            color: Vec3::ONE,
            intensity: 2.0,
            size: 0.5,
            shadows: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fog {
    /// Part de lumière perdue par unité de distance, zéro sans brouillard.
    pub density: f32,
    /// Vitesse à laquelle le brouillard se dissipe avec la hauteur.
    pub falloff: f32,
    /// Hauteur à laquelle la densité est exactement celle demandée.
    pub base: f32,
    /// Éclat du brouillard en direction du soleil.
    pub glow: f32,
}

impl Default for Fog {
    fn default() -> Self {
        Self { density: 0.0, falloff: 0.05, base: 0.0, glow: 1.0 }
    }
}

/// Lampe ponctuelle ou projecteur.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lamp {
    pub position: DVec3,
    pub color: Vec3,
    pub intensity: f32,
    /// Distance au-delà de laquelle la lampe n'éclaire plus.
    pub reach: f32,
    /// Direction et demi-angle en degrés d'un projecteur.
    pub cone: Option<(Vec3, f32)>,
}

impl Default for Lamp {
    fn default() -> Self {
        Self { position: DVec3::ZERO, color: Vec3::ONE, intensity: 1.0, reach: 8.0, cone: None }
    }
}

/// Ciel, soleil, brouillard et lumière ambiante d'une scène.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Environment {
    pub sky: Sky,
    pub sun: Sun,
    pub fog: Fog,
    /// Force de la lumière du ciel sur les surfaces.
    pub ambient: f32,
    /// Lumière minimale, pour qu'une nuit ne soit pas entièrement noire.
    pub night: Vec3,
    /// Rayon de l'occlusion ambiante, dans l'unité du monde.
    pub occlusion: f32,
}

impl Default for Environment {
    fn default() -> Self {
        Self {
            sky: Sky::Atmosphere { haze: 1.0, ground: Vec3::new(0.24, 0.22, 0.18) },
            sun: Sun::default(),
            fog: Fog::default(),
            ambient: 1.0,
            night: Vec3::splat(0.002),
            occlusion: 1.5,
        }
    }
}

impl Environment {
    /// Fond uni sans soleil, pour un jeu en 2D ou une scène entièrement non éclairée.
    pub fn plain(color: Vec3) -> Self {
        Self {
            sky: Sky::Plain { color },
            sun: Sun { intensity: 0.0, shadows: false, ..Sun::default() },
            ..Self::default()
        }
    }

    pub(crate) fn sun_direction(&self) -> Vec3 {
        self.sun.direction.try_normalize().unwrap_or(Vec3::Y)
    }

    pub(crate) fn casts_shadows(&self) -> bool {
        self.sun.shadows && self.sun.intensity > 0.0 && self.sun_direction().y > -0.05
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct CascadeUniform {
    pub clip: Mat4,
    pub texel: f32,
    pub reach: f32,
    pub unused: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct AmbianceUniform {
    sun: Vec4,
    sun_color: Vec4,
    harmonics: [Vec4; 9],
    fog: Vec4,
    background: Vec4,
    cascades: [CascadeUniform; CASCADES],
    lamps: u32,
    flags: u32,
    sky_gain: f32,
    radius: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct GpuLamp {
    position: Vec3,
    reach: f32,
    color: Vec3,
    size: f32,
    direction: Vec3,
    edge: f32,
}

/// Version GPU de l'environnement, recalculée seulement quand il change.
#[derive(Debug)]
pub(crate) struct Ambiance {
    pub uniform: wgpu::Buffer,
    pub lamps: FrameBuffer,
    pub sky: wgpu::TextureView,
    texture: wgpu::Texture,
    map: Option<(Sky, Vec3, SkyMap)>,
}

impl Ambiance {
    pub fn new(gpu: &Gpu) -> Self {
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ciel"),
            size: wgpu::Extent3d {
                width: sky::WIDTH as u32,
                height: sky::HEIGHT as u32,
                depth_or_array_layers: 1,
            },
            mip_level_count: sky::LEVELS as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgb9e5Ufloat,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        Self {
            uniform: gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("ambiance"),
                size: size_of::<AmbianceUniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            lamps: FrameBuffer::new(gpu, "lampes"),
            sky: texture.create_view(&Default::default()),
            texture,
            map: None,
        }
    }

    pub fn update(
        &mut self,
        gpu: &Gpu,
        environment: &Environment,
        lamps: &[Lamp],
        eye: DVec3,
        cascades: [CascadeUniform; CASCADES],
    ) {
        let direction = environment.sun_direction();
        let known = self.map.take().filter(|(sky, sun, _)| {
            let follows_sun = matches!(sky, Sky::Atmosphere { .. });
            *sky == environment.sky && (!follows_sun || sun.distance(direction) < SUN_STEP)
        });
        let (sky, seen, map) = known.unwrap_or_else(|| {
            let map = SkyMap::new(&environment.sky, direction);
            self.upload(gpu, &map);
            (environment.sky, direction, map)
        });

        let physical = matches!(sky, Sky::Atmosphere { .. });
        let sun = environment.sun.color * environment.sun.intensity;
        let gain = if physical { environment.sun.intensity } else { 1.0 };
        let angle = environment.sun.size.clamp(0.05, 20.0).to_radians();
        let mut harmonics = map.harmonics.map(|value| (value * environment.ambient).extend(0.0));
        // Le premier terme vaut 0,282 fois une lumière uniforme.
        harmonics[0] += (environment.night / gain.max(1.0e-4) / 0.282_095).extend(0.0);
        let shadows = environment.casts_shadows();
        let plain = match sky {
            Sky::Plain { color } => Some(color),
            _ => None,
        };

        let mut nearest: Vec<GpuLamp> =
            lamps.iter().filter(|lamp| lamp.reach > 0.0).map(|lamp| describe(lamp, eye)).collect();
        if nearest.len() > MAX_LAMPS {
            let distance = |lamp: &GpuLamp| lamp.position.length() - lamp.reach;
            nearest.sort_unstable_by(|a, b| distance(a).total_cmp(&distance(b)));
            nearest.truncate(MAX_LAMPS);
        }
        self.lamps.write(gpu, &nearest);
        let uniform = AmbianceUniform {
            sun: direction.extend(angle.cos()),
            sun_color: (sun * map.sunlight).extend(angle.tan()),
            harmonics,
            fog: Vec4::new(
                environment.fog.density,
                environment.fog.falloff,
                (eye.y - f64::from(environment.fog.base)) as f32,
                environment.fog.glow,
            ),
            background: plain.unwrap_or_default().extend(0.0),
            cascades,
            lamps: nearest.len() as u32,
            flags: (u32::from(plain.is_some()) * PLAIN_SKY) | (u32::from(shadows) * SUN_SHADOWS),
            sky_gain: gain,
            radius: environment.occlusion,
        };
        gpu.queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        self.map = Some((sky, seen, map));
    }

    fn upload(&self, gpu: &Gpu, map: &SkyMap) {
        for (level, texels) in map.levels.iter().enumerate() {
            let (width, height) = ((sky::WIDTH >> level) as u32, (sky::HEIGHT >> level) as u32);
            let packed: Vec<u32> = texels.iter().map(|color| pack_shared(*color)).collect();
            gpu.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.texture,
                    mip_level: level as u32,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                bytemuck::cast_slice(&packed),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 4),
                    rows_per_image: Some(height),
                },
                wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            );
        }
    }
}

fn describe(lamp: &Lamp, eye: DVec3) -> GpuLamp {
    let (direction, edge) = match lamp.cone {
        Some((direction, angle)) => (
            direction.try_normalize().unwrap_or(Vec3::NEG_Y),
            angle.clamp(1.0, 179.0).to_radians().cos(),
        ),
        None => (Vec3::NEG_Y, -1.0),
    };
    GpuLamp {
        position: (lamp.position - eye).as_vec3(),
        reach: lamp.reach,
        color: lamp.color * lamp.intensity,
        size: lamp.reach * 0.01,
        direction,
        edge,
    }
}

/// Trois composantes de neuf bits et un exposant commun.
fn pack_shared(color: Vec3) -> u32 {
    let color = color.clamp(Vec3::ZERO, Vec3::splat(65_000.0));
    let peak = color.max_element();
    if peak <= 1.0e-9 {
        return 0;
    }
    let mut exponent = (peak.log2().floor() as i32).max(-16) + 16;
    if (peak / 2f32.powi(exponent - 24)).round() >= 512.0 {
        exponent += 1;
    }
    let [r, g, b] = (color / 2f32.powi(exponent - 24)).round().to_array().map(|v| v as u32);
    r | (g << 9) | (b << 18) | ((exponent as u32) << 27)
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::pack_shared;

    #[test]
    fn l_exposant_commun_garde_la_couleur() {
        for color in [Vec3::new(0.2, 0.5, 0.9), Vec3::new(120.0, 3.0, 0.0), Vec3::splat(511.6)] {
            let packed = pack_shared(color);
            let scale = 2f32.powi((packed >> 27) as i32 - 24);
            let part = |shift: u32| (packed >> shift & 511) as f32 * scale;
            let back = Vec3::new(part(0), part(9), part(18));
            assert!(back.distance(color) <= color.max_element() * 0.004, "{color} {back}");
        }
    }
}
