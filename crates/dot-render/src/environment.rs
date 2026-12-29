use std::sync::mpsc::{self, Receiver, TryRecvError};

use bytemuck::{Pod, Zeroable};
use glam::{DVec3, Mat4, Vec3, Vec4};

use crate::gpu::Gpu;
use crate::heap::FrameBuffer;
use crate::shadows::CASCADES;
use crate::sky::{self, Glow, Sky, SkyMap};

const PLAIN_SKY: u32 = 1;
const SUN_SHADOWS: u32 = 2;
pub(crate) const MAX_LAMPS: usize = 256;
/// Écart de direction du soleil, en radians, à partir duquel le ciel est recalculé.
const SUN_STEP: f32 = 0.002;
/// Écart au-delà duquel on attend le nouveau ciel au lieu de le calculer en arrière-plan.
const SUN_LEAP: f32 = 0.05;
/// Luminance du disque de chaque astre par rapport à celle d'une surface blanche qu'il éclaire.
/// Celle de la lune est celle d'une surface en plein jour, vue de la nuit.
const DISC: f32 = 40.0;
const FACE: f32 = 5.0;
/// Luminance d'un sol blanc en dessous de laquelle l'œil commence à s'habituer.
const DAYLIGHT: f32 = 0.6;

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

/// Lune : elle éclaire et projette les ombres à la place du soleil quand il se couche.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moon {
    /// Direction vers la lune. Sa phase découle de celle du soleil.
    pub direction: Vec3,
    pub color: Vec3,
    /// Même unité que celle du soleil. Bien plus forte qu'en vrai, pour que la nuit reste lisible.
    pub intensity: f32,
    /// Rayon apparent en degrés.
    pub size: f32,
}

impl Default for Moon {
    fn default() -> Self {
        Self {
            direction: Vec3::new(-0.45, 0.6, -0.35),
            color: Vec3::new(0.5, 0.69, 1.0),
            intensity: 0.09,
            size: 0.9,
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

/// Vent, qui penche les matières en balancement et pousse les vagues.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wind {
    /// Vers où il souffle. Seule compte la direction horizontale.
    pub direction: Vec3,
    /// 0 sans vent, 1 pour un vent soutenu.
    pub force: f32,
    /// Part des frémissements ajoutés aux grandes rafales.
    pub agitation: f32,
}

impl Default for Wind {
    fn default() -> Self {
        Self { direction: Vec3::new(1.0, 0.0, 0.35), force: 0.45, agitation: 0.5 }
    }
}

/// Ciel, soleil, brouillard et lumière ambiante d'une scène.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Environment {
    pub sky: Sky,
    pub sun: Sun,
    pub moon: Option<Moon>,
    /// Éclat des étoiles, visibles seulement là où le ciel est sombre.
    pub stars: f32,
    pub fog: Fog,
    pub wind: Wind,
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
            moon: None,
            stars: 1.0,
            fog: Fog::default(),
            wind: Wind::default(),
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

    /// Lumière directe la plus forte au niveau du sol, seule à projeter des ombres.
    ///
    /// On lui retire la plus faible, pour que le relais entre soleil et lune passe par zéro au lieu
    /// de faire sauter les ombres.
    pub(crate) fn beam(&self) -> Beam {
        let sun = Beam {
            direction: unit(self.sun.direction),
            color: self.sun.color * self.sun.intensity,
            size: self.sun.size,
        }
        .through(&self.sky);
        let Some(moon) = &self.moon else { return sun };
        let moon = Beam {
            direction: unit(moon.direction),
            color: moon.color * moon.intensity,
            size: moon.size,
        }
        .through(&self.sky);
        let (sun_force, moon_force) = (sun.color.max_element(), moon.color.max_element());
        let (strong, weak) =
            if sun_force >= moon_force { (sun, moon_force) } else { (moon, sun_force) };
        let force = strong.color.max_element().max(1.0e-9);
        Beam { color: strong.color * (1.0 - weak / force), ..strong }
    }

    pub(crate) fn casts_shadows(&self) -> bool {
        let beam = self.beam();
        self.sun.shadows && beam.color.max_element() > 1.0e-5 && beam.direction.y > -0.05
    }
}

fn unit(direction: Vec3) -> Vec3 {
    direction.try_normalize().unwrap_or(Vec3::Y)
}

/// Lumière venue d'un astre.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Beam {
    pub direction: Vec3,
    pub color: Vec3,
    pub size: f32,
}

impl Beam {
    fn through(self, sky: &Sky) -> Self {
        Self { color: self.color * sky::sunlight(sky, self.direction), ..self }
    }

    fn cosine(&self) -> f32 {
        self.size.clamp(0.05, 20.0).to_radians().cos()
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
    /// Soleil, même quand c'est la lune qui éclaire, puis cosinus de son rayon apparent.
    day: Vec4,
    day_color: Vec4,
    moon: Vec4,
    /// Éclat du disque de la lune, puis celui des étoiles.
    moon_color: Vec4,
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
    /// Combien de fois le sol reçoit moins de lumière qu'en plein jour, un au minimum.
    pub darkness: f32,
    texture: wgpu::Texture,
    shown: Option<(Look, SkyMap)>,
    next: Option<Receiver<(Look, SkyMap)>>,
}

/// Tout ce qui décide de l'aspect du ciel.
#[derive(Clone, Copy, Debug)]
struct Look {
    sky: Sky,
    glows: [Glow; 2],
}

impl Look {
    fn build(self) -> (Self, SkyMap) {
        (self, SkyMap::new(&self.sky, &self.glows))
    }

    fn gap(&self, other: &Self) -> f32 {
        if self.sky != other.sky {
            return f32::INFINITY;
        }
        if !matches!(self.sky, Sky::Atmosphere { .. }) {
            return 0.0;
        }
        let apart = |(a, b): (&Glow, &Glow)| {
            a.direction.distance(b.direction).max((a.weight - b.weight).abs().max_element())
        };
        self.glows.iter().zip(&other.glows).map(apart).fold(0.0, f32::max)
    }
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
            darkness: 1.0,
            texture,
            shown: None,
            next: None,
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
        let physical = matches!(environment.sky, Sky::Atmosphere { .. });
        let moon = environment.moon.unwrap_or(Moon { intensity: 0.0, ..Moon::default() });
        let strongest = environment.sun.intensity.max(moon.intensity);
        let gain = if physical { strongest } else { 1.0 };
        let share = |intensity: f32| intensity.max(0.0) / strongest.max(1.0e-9);
        let glows = [
            Glow {
                direction: unit(environment.sun.direction),
                weight: Vec3::splat(share(environment.sun.intensity)),
            },
            Glow { direction: unit(moon.direction), weight: moon.color * share(moon.intensity) },
        ];
        self.follow(gpu, Look { sky: environment.sky, glows });
        let Some((_, map)) = &self.shown else { return };

        let beam = environment.beam();
        let mut harmonics = map.harmonics.map(|value| (value * environment.ambient).extend(0.0));
        // Le premier terme vaut 0,282 fois une lumière uniforme.
        harmonics[0] += (environment.night / gain.max(1.0e-4) / 0.282_095).extend(0.0);
        let received = map.light_on_ground() * environment.ambient * gain
            + environment.night
            + beam.color * beam.direction.y.max(0.0);
        let received = received.dot(Vec3::new(0.2126, 0.7152, 0.0722));
        self.darkness = if physical { (DAYLIGHT / received.max(1.0e-4)).max(1.0) } else { 1.0 };
        let shadows = environment.casts_shadows();
        let day = Beam {
            direction: glows[0].direction,
            color: environment.sun.color * environment.sun.intensity * DISC,
            size: environment.sun.size,
        }
        .through(&environment.sky);
        let night = Beam {
            direction: glows[1].direction,
            color: moon.color.lerp(Vec3::ONE, 0.6) * moon.intensity * FACE,
            size: moon.size,
        }
        .through(&environment.sky);
        // Les étoiles attendent la fin du crépuscule, quand le soleil est à dix degrés sous l'horizon.
        let nightfall =
            if physical { ((-0.05 - day.direction.y) / 0.12).clamp(0.0, 1.0) } else { 1.0 };
        let plain = match environment.sky {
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
            sun: beam.direction.extend(beam.cosine()),
            sun_color: beam.color.extend(beam.cosine().acos().tan()),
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
            day: day.direction.extend(day.cosine()),
            day_color: day.color.extend(0.0),
            moon: night.direction.extend(night.cosine()),
            moon_color: night.color.extend(environment.stars.max(0.0) * nightfall),
        };
        gpu.queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
    }

    /// Un soleil qui glisse ne doit pas ralentir l'image : son ciel est préparé à côté.
    fn follow(&mut self, gpu: &Gpu, wanted: Look) {
        match self.next.as_ref().map(Receiver::try_recv) {
            Some(Ok(sky)) => {
                self.next = None;
                self.show(gpu, sky);
            }
            Some(Err(TryRecvError::Disconnected)) => self.next = None,
            _ => {}
        }
        let gap = self.shown.as_ref().map_or(f32::INFINITY, |(look, _)| look.gap(&wanted));
        if gap > SUN_LEAP {
            self.next = None;
            self.show(gpu, wanted.build());
        } else if gap > SUN_STEP && self.next.is_none() {
            let (sender, receiver) = mpsc::channel();
            rayon::spawn(move || {
                // Le ciel n'intéresse plus personne si le soleil a sauté entre-temps.
                let _ = sender.send(wanted.build());
            });
            self.next = Some(receiver);
        }
    }

    fn show(&mut self, gpu: &Gpu, sky: (Look, SkyMap)) {
        self.upload(gpu, &sky.1);
        self.shown = Some(sky);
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
