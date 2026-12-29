use wgpu::{TextureFormat, TextureUsages};

use crate::bind::{self, COMPUTE, Slot};
use crate::bloom::BloomChain;
use crate::gpu::Gpu;
use crate::post::{GAZE, HDR, History, OCCLUSION, SOURCE};
use crate::raster::{ALBEDO, DISTANCE, NORMAL, SURFACE, VELOCITY};

pub(crate) fn texture(
    gpu: &Gpu,
    label: &str,
    (width, height): (u32, u32),
    format: TextureFormat,
    usage: TextureUsages,
    levels: u32,
) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: usage | TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

pub(crate) fn speck_buffer(gpu: &Gpu, (width, height): (u32, u32)) -> wgpu::Buffer {
    gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("petits points"),
        size: u64::from(width) * u64::from(height) * 8,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// Textures intermédiaires, à la taille de l'image.
#[derive(Debug)]
pub(crate) struct Targets {
    pub size: (u32, u32),
    pub depth: wgpu::TextureView,
    pub albedo: wgpu::TextureView,
    pub normal: wgpu::TextureView,
    pub surface: wgpu::TextureView,
    pub velocity: wgpu::TextureView,
    /// Profondeur réelle des points : celle du test de visibilité est déformée pour départager
    /// deux voisins.
    pub exact: wgpu::TextureView,
    /// Profondeur une fois les trous comblés, et le voisin dont provient chaque pixel.
    pub distance: wgpu::TextureView,
    pub source: wgpu::TextureView,
    pub occlusion: wgpu::TextureView,
    pub light: wgpu::TextureView,
    pub bloom: BloomChain,
    pub pyramid: Pyramid,
    /// Petits points tracés par calcul : profondeur et identifiant du plus proche en chaque pixel.
    pub specks: Option<wgpu::Buffer>,
    pub history: History,
    /// Correction d'exposition de l'œil, lue et écrite à tour de rôle.
    pub gaze: [wgpu::TextureView; 2],
}

impl Targets {
    pub fn new(gpu: &Gpu, size: (u32, u32), builder: &PyramidBuilder, has_specks: bool) -> Self {
        let target = |label, format| {
            texture(gpu, label, size, format, TextureUsages::RENDER_ATTACHMENT, 1)
                .create_view(&Default::default())
        };
        let distance = target("profondeur comblée", DISTANCE);
        Self {
            size,
            albedo: target("couleur", ALBEDO),
            normal: target("normale", NORMAL),
            surface: target("surface", SURFACE),
            velocity: target("vitesse", VELOCITY),
            exact: target("profondeur réelle", DISTANCE),
            source: target("provenance", SOURCE),
            occlusion: target("occlusion", OCCLUSION),
            light: target("lumière", HDR),
            bloom: BloomChain::new(gpu, size),
            depth: target("visibilité", TextureFormat::Depth32Float),
            pyramid: builder.create(gpu, size, &distance),
            distance,
            specks: has_specks.then(|| speck_buffer(gpu, size)),
            history: History::new(gpu, size),
            gaze: [(); 2].map(|()| {
                texture(gpu, "regard", (1, 1), GAZE, TextureUsages::RENDER_ATTACHMENT, 1)
                    .create_view(&Default::default())
            }),
        }
    }
}

/// Pyramide de profondeur : chaque texel garde le plus lointain des quatre qu'il recouvre.
#[derive(Debug)]
pub(crate) struct Pyramid {
    pub whole: wgpu::TextureView,
    /// Texture vide, pour une vue qui n'a pas de pyramide.
    pub blank: wgpu::TextureView,
    pub size: (u32, u32),
    steps: Vec<(wgpu::BindGroup, (u32, u32))>,
}

#[derive(Debug)]
pub(crate) struct PyramidBuilder {
    first_layout: wgpu::BindGroupLayout,
    next_layout: wgpu::BindGroupLayout,
    first: wgpu::ComputePipeline,
    next: wgpu::ComputePipeline,
}

impl PyramidBuilder {
    pub fn new(gpu: &Gpu) -> Self {
        let device = &gpu.device;
        let canvas = Slot::Canvas(TextureFormat::R32Float);
        // Les deux étapes partagent un module : l'entrée inutilisée doit rester décrite.
        let slots = [Slot::Texel, Slot::Texel, canvas];
        let first_layout = bind::layout(device, "pyramide", COMPUTE, &slots);
        let next_layout = bind::layout(device, "pyramide", COMPUTE, &slots);
        let module = bind::shader(device, "pyramide", &[include_str!("shaders/pyramid.wgsl")]);
        Self {
            first: bind::compute(device, &[&first_layout], &module, "first_level"),
            next: bind::compute(device, &[&next_layout], &module, "next_level"),
            first_layout,
            next_layout,
        }
    }

    fn create(&self, gpu: &Gpu, size: (u32, u32), depth: &wgpu::TextureView) -> Pyramid {
        let base = ((size.0 / 2).max(1), (size.1 / 2).max(1));
        let levels = base.0.max(base.1).ilog2() + 1;
        let usage = TextureUsages::STORAGE_BINDING;
        let whole = texture(gpu, "pyramide", base, TextureFormat::R32Float, usage, levels);
        let blank = texture(gpu, "vide", (1, 1), TextureFormat::R32Float, usage, 1)
            .create_view(&Default::default());
        let views: Vec<_> = (0..levels)
            .map(|level| {
                whole.create_view(&wgpu::TextureViewDescriptor {
                    base_mip_level: level,
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let steps = (0..views.len())
            .map(|level| {
                let (layout, finer) = match level {
                    0 => (&self.first_layout, &blank),
                    _ => (&self.next_layout, &views[level - 1]),
                };
                let resources = [bind::view(depth), bind::view(finer), bind::view(&views[level])];
                let group = bind::group(&gpu.device, layout, &resources);
                (group, ((base.0 >> level).max(1), (base.1 >> level).max(1)))
            })
            .collect();
        Pyramid { whole: whole.create_view(&Default::default()), blank, size: base, steps }
    }

    pub fn build(&self, pass: &mut wgpu::ComputePass<'_>, pyramid: &Pyramid) {
        for (level, (group, size)) in pyramid.steps.iter().enumerate() {
            pass.set_pipeline(if level == 0 { &self.first } else { &self.next });
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
        }
    }
}
