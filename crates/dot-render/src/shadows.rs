use glam::{DVec3, Mat4, Quat, Vec2, Vec3, Vec4};
use wgpu::{TextureFormat, TextureUsages};

use crate::camera::{Camera, Projection, flat_lens, look_rotation};
use crate::environment::CascadeUniform;
use crate::gpu::Gpu;
use crate::library::Library;
use crate::profile::Recorder;
use crate::raster::{Raster, ViewBuffers};
use crate::renderer::pack_loose;
use crate::scene::Scene;
use crate::select::{Lens, Selection};
use crate::view::{VIEW_FLAT, VIEW_SHADOW, VIEW_STOCHASTIC, ViewUniform};

pub(crate) const CASCADES: usize = 4;
/// Fin de chaque tranche, en part de la distance couverte par les ombres.
const SPLITS: [f32; CASCADES] = [0.06, 0.2, 0.5, 1.0];
/// Les tranches lointaines changent peu : elles ne sont pas redessinées à chaque image.
const PERIODS: [u32; CASCADES] = [1, 1, 2, 4];
const PHASES: [u32; CASCADES] = [0, 0, 0, 1];
/// Écart visé entre deux points, en texels.
const SPACING: f32 = 2.0;

/// Volume d'ombre d'une tranche du champ de vision, fixe dans le monde une fois dessiné.
#[derive(Clone, Copy, Debug)]
struct Cascade {
    origin: DVec3,
    rotation: Quat,
    radius: f32,
    reach: f32,
    clip: Mat4,
}

#[derive(Debug)]
pub(crate) struct Shadows {
    pub map: wgpu::TextureView,
    pub sampler: wgpu::Sampler,
    layers: Vec<wgpu::TextureView>,
    buffers: Vec<ViewBuffers>,
    cascades: [Option<Cascade>; CASCADES],
    /// Tranches à redessiner pour l'image en cours.
    pending: [bool; CASCADES],
    pub side: u32,
    turn: u32,
}

impl Shadows {
    pub fn new(gpu: &Gpu, side: u32) -> Self {
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ombres"),
            size: wgpu::Extent3d {
                width: side,
                height: side,
                depth_or_array_layers: CASCADES as u32,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TextureFormat::Depth32Float,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let layers = (0..CASCADES as u32)
            .map(|layer| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: layer,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        Self {
            map: texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            }),
            sampler: gpu.device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("ombres"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                // Éclairé si rien n'est plus proche du soleil, donc de profondeur plus grande.
                compare: Some(wgpu::CompareFunction::GreaterEqual),
                ..Default::default()
            }),
            layers,
            buffers: (0..CASCADES).map(|_| ViewBuffers::new(gpu)).collect(),
            cascades: [None; CASCADES],
            pending: [false; CASCADES],
            side,
            turn: 0,
        }
    }

    /// Choisit les tranches à redessiner et envoie leurs points.
    pub fn plan(
        &mut self,
        gpu: &Gpu,
        raster: &Raster,
        library: &Library,
        scene: &Scene,
        size: Vec2,
        (distance, ease): (f32, f32),
    ) {
        self.turn = self.turn.wrapping_add(1);
        self.pending = [false; CASCADES];
        if !scene.environment.casts_shadows() {
            self.cascades = [None; CASCADES];
            return;
        }
        let rotation = look_rotation(-scene.environment.beam().direction);
        for index in 0..CASCADES {
            let known = self.cascades[index].is_some_and(|c| c.rotation.dot(rotation) > 0.999_999);
            if known && self.turn % PERIODS[index] != PHASES[index] {
                continue;
            }
            let start = if index == 0 { 0.0 } else { SPLITS[index - 1] * distance * 0.9 };
            let end = SPLITS[index] * distance;
            let cascade = place(&scene.camera, size, rotation, (start, end), self.side);
            let mut uniform = cascade.uniform(self.side, scene.time, self.turn);
            uniform.spacing *= ease;
            let uniform = uniform.blow(&scene.environment.wind, cascade.origin);
            let lens = Lens::new(&uniform, cascade.origin, cascade.origin).casting();
            let selection = Selection::new(library, &scene.instances, &lens);
            let loose: Vec<_> =
                scene.dots.iter().map(|dot| pack_loose(dot, cascade.origin)).collect();
            self.buffers[index].upload(gpu, raster, &uniform, &selection, &loose, (0, 0));
            self.cascades[index] = Some(cascade);
            self.pending[index] = true;
        }
    }

    pub fn draw(
        &self,
        recorder: &mut Recorder<'_>,
        raster: &Raster,
        library: &Library,
        blank: &wgpu::TextureView,
    ) {
        for index in (0..CASCADES).filter(|&index| self.pending[index]) {
            let view = &self.buffers[index];
            raster.sort(recorder, "ombres : tri", library, view, blank, None);
            let depth = wgpu::RenderPassDepthStencilAttachment {
                view: &self.layers[index],
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            };
            raster.draw_depth(&mut recorder.render("ombres", &[], Some(depth)), view);
        }
    }

    /// Matrices relatives à la caméra de l'image courante.
    pub fn uniforms(&self, eye: DVec3) -> [CascadeUniform; CASCADES] {
        self.cascades.map(|cascade| match cascade {
            Some(cascade) => CascadeUniform {
                clip: cascade.clip * Mat4::from_translation((eye - cascade.origin).as_vec3()),
                texel: 2.0 * cascade.radius / self.side as f32,
                reach: 2.0 * cascade.reach,
                unused: [0.0; 2],
            },
            // Une matrice nulle place tout au centre, à une profondeur rejetée par le shader.
            None => CascadeUniform {
                clip: Mat4::from_cols(Vec4::ZERO, Vec4::ZERO, Vec4::ZERO, Vec4::W),
                texel: 1.0,
                reach: 1.0,
                unused: [0.0; 2],
            },
        })
    }
}

/// Sphère englobant une tranche du champ de vision. Sa taille ne dépend pas de l'orientation,
/// et son centre est aligné sur les texels : les ombres ne tremblent pas.
fn place(
    camera: &Camera,
    size: Vec2,
    rotation: Quat,
    (start, end): (f32, f32),
    side: u32,
) -> Cascade {
    let aspect = size.x / size.y;
    let (ahead, radius) = match camera.projection {
        Projection::Perspective { fov, .. } => {
            let spread = (fov * 0.5).tan() * (1.0 + aspect * aspect).sqrt();
            let ahead = ((start + end) * 0.5 * (1.0 + spread * spread)).min(end);
            let far = Vec2::new(end - ahead, end * spread).length();
            (ahead, far.max(Vec2::new(start - ahead, start * spread).length()))
        }
        Projection::Flat { height, .. } => (0.0, height * 0.5 * (1.0 + aspect * aspect).sqrt()),
    };
    let radius = radius * 1.05;
    let texel = f64::from(2.0 * radius / side as f32);
    let centre = camera.position + (camera.forward() * ahead).as_dvec3();
    let turn = rotation.as_dquat().normalize();
    let mut local = turn.conjugate() * centre;
    local.x = (local.x / texel).floor() * texel;
    local.y = (local.y / texel).floor() * texel;
    let reach = (radius * 3.0).max(60.0);
    Cascade {
        origin: turn * local,
        rotation,
        radius,
        reach,
        clip: flat_lens(2.0 * radius, 2.0 * radius, reach) * Mat4::from_quat(rotation.conjugate()),
    }
}

impl Cascade {
    fn uniform(&self, side: u32, time: f64, frame: u32) -> ViewUniform {
        let axis = |axis: Vec3| (self.rotation * axis).extend(0.0);
        let time = ViewUniform::clock(time);
        ViewUniform {
            clip: self.clip,
            steady: self.clip,
            past: self.clip,
            right: axis(Vec3::X),
            up: axis(Vec3::Y),
            forward: axis(Vec3::NEG_Z),
            size: Vec2::splat(side as f32),
            focal: side as f32 / (2.0 * self.radius),
            near: 0.0,
            spacing: SPACING,
            time,
            past_time: time,
            frame,
            eye: self.origin.as_vec3(),
            flags: VIEW_FLAT | VIEW_STOCHASTIC | VIEW_SHADOW,
            shift: Vec3::ZERO,
            reach: self.reach,
            jitter: Vec2::ZERO,
            past_jitter: Vec2::ZERO,
            detail: 0.0,
            agitation: 0.0,
            wind: Vec2::ZERO,
            anchor: Vec3::ZERO,
            grain: 0,
        }
    }
}
