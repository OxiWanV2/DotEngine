use bytemuck::{Pod, Zeroable};
use wgpu::{BindingResource, BufferUsages, TextureFormat, TextureUsages};

use crate::bind::{self, Slot};
use crate::bloom::Bloom;
use crate::environment::Ambiance;
use crate::gpu::Gpu;
use crate::profile::Recorder;
use crate::raster::{DISTANCE, MOTION, ViewBuffers};
use crate::renderer::Smoothing;
use crate::scene::Grade;
use crate::screen::ScreenPass;
use crate::shadows::Shadows;
use crate::targets::{Targets, texture};

const SCENE: &str = include_str!("shaders/scene.wgsl");
const SURFACE: &str = include_str!("shaders/surface.wgsl");
const AMBIANCE: &str = include_str!("shaders/ambiance.wgsl");
const TONE: &str = include_str!("shaders/tone.wgsl");

pub(crate) const HDR: TextureFormat = TextureFormat::Rgba16Float;
pub(crate) const OCCLUSION: TextureFormat = TextureFormat::Rg8Unorm;
pub(crate) const SOURCE: TextureFormat = TextureFormat::R8Uint;
pub(crate) const GAZE: TextureFormat = TextureFormat::R16Float;

const GRADE_TONE: u32 = 1;
const GRADE_ENCODE: u32 = 2;
/// Part de l'image courante dans l'accumulation temporelle.
const FRESH: f32 = 0.08;
/// Temps que met l'œil à se faire à une autre lumière, en secondes.
const HABIT: f32 = 0.4;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct GradeUniform {
    exposure: f32,
    contrast: f32,
    saturation: f32,
    flags: u32,
    bloom: f32,
    vignette: f32,
    dimmest: f32,
    haste: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct SettleUniform {
    fresh: f32,
    still: u32,
    unused: [u32; 2],
}

/// Tout ce qui suit le tracé des points : trous, éclairage, accumulation, étalonnage.
#[derive(Debug)]
pub(crate) struct Post {
    holes: ScreenPass,
    occlusion: ScreenPass,
    bloom: Bloom,
    shade: ScreenPass,
    settle: ScreenPass,
    gaze: ScreenPass,
    grade: ScreenPass,
    grade_uniform: wgpu::Buffer,
    settle_uniform: wgpu::Buffer,
    sampler: wgpu::Sampler,
    sky_sampler: wgpu::Sampler,
    encode: bool,
}

/// Images accumulées, lues et écrites à tour de rôle.
#[derive(Debug)]
pub(crate) struct History {
    images: [wgpu::TextureView; 2],
    latest: usize,
    /// Images accumulées depuis la dernière coupure.
    pub depth: u32,
}

impl History {
    pub fn new(gpu: &Gpu, size: (u32, u32)) -> Self {
        let image = || {
            texture(gpu, "accumulation", size, HDR, TextureUsages::RENDER_ATTACHMENT, 1)
                .create_view(&Default::default())
        };
        Self { images: [image(), image()], latest: 0, depth: 0 }
    }
}

impl Post {
    pub fn new(gpu: &Gpu, format: TextureFormat) -> Self {
        use Slot::*;
        let uniform = |label, size: usize| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size as u64,
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        Self {
            holes: ScreenPass::new(
                gpu,
                "trous",
                &[SCENE, include_str!("shaders/holes.wgsl")],
                &[Uniform, Texel, Texel],
                &[DISTANCE, SOURCE],
            ),
            occlusion: ScreenPass::new(
                gpu,
                "occlusion",
                &[SCENE, SURFACE, AMBIANCE, include_str!("shaders/occlusion.wgsl")],
                &[Uniform, Texel, Integer, Texel, Texel, Texel, Uniform],
                &[OCCLUSION],
            ),
            bloom: Bloom::new(gpu),
            shade: ScreenPass::new(
                gpu,
                "éclairage",
                &[
                    SCENE,
                    SURFACE,
                    AMBIANCE,
                    include_str!("shaders/light.wgsl"),
                    MOTION,
                    include_str!("shaders/mirror.wgsl"),
                    TONE,
                    include_str!("shaders/night.wgsl"),
                    include_str!("shaders/shade.wgsl"),
                ],
                &[
                    Uniform,
                    Texel,
                    Integer,
                    Texel,
                    Texel,
                    Texel,
                    Uniform,
                    Read,
                    Filtered,
                    Sampler,
                    DepthArray,
                    Comparison,
                    Texel,
                    Uniform,
                    Filtered,
                    FilteredVolume,
                    Read,
                    Texel,
                ],
                &[HDR],
            ),
            settle: ScreenPass::new(
                gpu,
                "accumulation",
                &[SCENE, include_str!("shaders/settle.wgsl")],
                &[Uniform, Texel, Texel, Texel, Integer, Filtered, Sampler, Uniform],
                &[HDR],
            ),
            gaze: ScreenPass::new(
                gpu,
                "regard",
                &[TONE, include_str!("shaders/gaze.wgsl")],
                &[Filtered, Sampler, Uniform, Texel],
                &[GAZE],
            ),
            grade: ScreenPass::new(
                gpu,
                "étalonnage",
                &[SCENE, TONE, include_str!("shaders/grade.wgsl")],
                &[Texel, Uniform, Filtered, Sampler, Texel],
                &[format],
            ),
            grade_uniform: uniform("étalonnage", size_of::<GradeUniform>()),
            settle_uniform: uniform("accumulation", size_of::<SettleUniform>()),
            sky_sampler: gpu.device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("ciel"),
                address_mode_u: wgpu::AddressMode::Repeat,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                ..Default::default()
            }),
            sampler: gpu.device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("lissage"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            encode: !format.is_srgb(),
        }
    }

    /// Repère les trous et prépare la profondeur utilisée par toutes les passes suivantes.
    pub fn fill_holes(&self, recorder: &mut Recorder<'_>, view: &ViewBuffers, targets: &Targets) {
        let resources = [
            view.uniform.as_entire_binding(),
            bind::view(&targets.exact),
            bind::view(&targets.albedo),
        ];
        let outputs = [&targets.distance, &targets.source];
        self.holes.run(recorder, &resources, &outputs);
    }

    /// Règle l'étalonnage. `elapsed` est le temps écoulé depuis l'image précédente, s'il y en a une.
    pub fn expose(&self, gpu: &Gpu, grade: &Grade, ambiance: &Ambiance, elapsed: Option<f32>) {
        let flag = |condition, bit| if condition { bit } else { 0 };
        let adapted = ambiance.darkness.powf(grade.adaptation.clamp(0.0, 1.0));
        let uniform = GradeUniform {
            exposure: grade.exposure * adapted,
            contrast: grade.contrast,
            saturation: grade.saturation,
            flags: flag(grade.tone, GRADE_TONE) | flag(self.encode, GRADE_ENCODE),
            bloom: grade.bloom,
            vignette: grade.vignette,
            dimmest: -adapted.log2(),
            haste: elapsed.map_or(1.0, |elapsed| 1.0 - (-elapsed / HABIT).exp()),
        };
        gpu.queue.write_buffer(&self.grade_uniform, 0, bytemuck::bytes_of(&uniform));
    }

    pub fn shade(
        &self,
        recorder: &mut Recorder<'_>,
        view: &ViewBuffers,
        targets: &Targets,
        ambiance: &Ambiance,
        shadows: &Shadows,
    ) {
        let resources = [
            view.uniform.as_entire_binding(),
            bind::view(&targets.distance),
            bind::view(&targets.source),
            bind::view(&targets.albedo),
            bind::view(&targets.normal),
            bind::view(&targets.surface),
            ambiance.uniform.as_entire_binding(),
            ambiance.lamps.list.buffer.as_entire_binding(),
            bind::view(&ambiance.sky),
            BindingResource::Sampler(&self.sky_sampler),
            bind::view(&shadows.map),
            BindingResource::Sampler(&shadows.sampler),
            bind::view(&targets.occlusion),
            self.grade_uniform.as_entire_binding(),
            bind::view(&targets.history.images[targets.history.latest]),
            bind::view(&ambiance.openness.view),
            ambiance.lamps.masks.buffer.as_entire_binding(),
            bind::view(&targets.gaze[0]),
        ];
        self.occlusion.run(recorder, &resources[..7], &[&targets.occlusion]);
        self.shade.run(recorder, &resources, &[&targets.light]);
    }

    /// Mêle l'image aux précédentes, puis l'écrit étalonnée dans la destination.
    pub fn finish(
        &self,
        recorder: &mut Recorder<'_>,
        view: &ViewBuffers,
        targets: &mut Targets,
        smoothing: Smoothing,
        output: &wgpu::TextureView,
    ) {
        if smoothing != Smoothing::Off {
            let history = &mut targets.history;
            let progress = 1.0 / (history.depth + 1) as f32;
            let still = smoothing == Smoothing::Still;
            let uniform = SettleUniform {
                fresh: if still { progress } else { progress.max(FRESH) },
                still: still.into(),
                unused: [0; 2],
            };
            let bytes = bytemuck::bytes_of(&uniform);
            recorder.gpu.queue.write_buffer(&self.settle_uniform, 0, bytes);
            let next = 1 - history.latest;
            let resources = [
                view.uniform.as_entire_binding(),
                bind::view(&targets.light),
                bind::view(&targets.distance),
                bind::view(&targets.velocity),
                bind::view(&targets.source),
                bind::view(&history.images[history.latest]),
                BindingResource::Sampler(&self.sampler),
                self.settle_uniform.as_entire_binding(),
            ];
            self.settle.run(recorder, &resources, &[&history.images[next]]);
            history.latest = next;
            history.depth = history.depth.saturating_add(1);
        }
        let image = match smoothing {
            Smoothing::Off => &targets.light,
            _ => &targets.history.images[targets.history.latest],
        };
        self.bloom.run(recorder, &targets.bloom, image, &self.sampler);
        let [past, next] = &targets.gaze;
        let resources = [
            bind::view(targets.bloom.glance()),
            BindingResource::Sampler(&self.sampler),
            self.grade_uniform.as_entire_binding(),
            bind::view(past),
        ];
        self.gaze.run(recorder, &resources, &[next]);
        let resources = [
            bind::view(image),
            self.grade_uniform.as_entire_binding(),
            bind::view(targets.bloom.image()),
            BindingResource::Sampler(&self.sampler),
            bind::view(next),
        ];
        self.grade.run(recorder, &resources, &[output]);
        targets.gaze.swap(0, 1);
    }
}
