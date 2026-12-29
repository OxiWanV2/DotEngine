use wgpu::{BindingResource, BufferUsages, TextureUsages};

use crate::bind::{self, Slot};
use crate::gpu::Gpu;
use crate::post::HDR;
use crate::profile::Recorder;
use crate::screen::ScreenPass;
use crate::targets::texture;

const COMMON: &str = include_str!("shaders/bloom.wgsl");
const LEVELS: u32 = 6;
/// Part du niveau plus grossier à chaque agrandissement : plus elle est forte, plus le halo
/// s'étale.
const SPREAD: f64 = 0.6;

/// Halo des zones très lumineuses : l'image est réduite par étapes puis réagrandie.
#[derive(Debug)]
pub(crate) struct Bloom {
    down: ScreenPass,
    up: ScreenPass,
}

#[derive(Debug)]
pub(crate) struct BloomChain {
    levels: Vec<wgpu::TextureView>,
    /// Pas de lecture de chaque niveau, l'image d'origine d'abord.
    steps: Vec<wgpu::Buffer>,
}

impl BloomChain {
    pub fn new(gpu: &Gpu, size: (u32, u32)) -> Self {
        let scaled = |level: u32| ((size.0 >> level).max(1), (size.1 >> level).max(1));
        let levels = (1..=LEVELS)
            .map(|level| {
                let usage = TextureUsages::RENDER_ATTACHMENT;
                texture(gpu, "halo", scaled(level), HDR, usage, 1).create_view(&Default::default())
            })
            .collect();
        let steps = (0..=LEVELS)
            .map(|level| {
                let (width, height) = scaled(level);
                let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("halo"),
                    size: 16,
                    usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let texel = [1.0 / width as f32, 1.0 / height as f32].map(f32::to_bits);
                let values = [texel[0], texel[1], u32::from(level == 0), 0];
                gpu.queue.write_buffer(&buffer, 0, bytemuck::cast_slice(&values));
                buffer
            })
            .collect();
        Self { levels, steps }
    }

    pub fn image(&self) -> &wgpu::TextureView {
        &self.levels[0]
    }

    /// L'image réduite à quelques dizaines de pixels.
    pub fn glance(&self) -> &wgpu::TextureView {
        &self.levels[LEVELS as usize - 1]
    }
}

impl Bloom {
    pub fn new(gpu: &Gpu) -> Self {
        let slots = [Slot::Filtered, Slot::Sampler, Slot::Uniform];
        let mix = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Constant,
            dst_factor: wgpu::BlendFactor::OneMinusConstant,
            operation: wgpu::BlendOperation::Add,
        };
        let target = wgpu::ColorTargetState {
            format: HDR,
            blend: Some(wgpu::BlendState { color: mix, alpha: mix }),
            write_mask: wgpu::ColorWrites::ALL,
        };
        Self {
            down: ScreenPass::new(
                gpu,
                "halo",
                &[COMMON, include_str!("shaders/bloom_down.wgsl")],
                &slots,
                &[HDR],
            ),
            up: ScreenPass::with_targets(
                gpu,
                "halo",
                &[COMMON, include_str!("shaders/bloom_up.wgsl")],
                &slots,
                &[Some(target)],
            ),
        }
    }

    pub fn run(
        &self,
        recorder: &mut Recorder<'_>,
        chain: &BloomChain,
        image: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
    ) {
        let smooth = BindingResource::Sampler(sampler);
        for (index, target) in chain.levels.iter().enumerate() {
            let source = if index == 0 { image } else { &chain.levels[index - 1] };
            let step = chain.steps[index].as_entire_binding();
            self.down.run(recorder, &[bind::view(source), smooth.clone(), step], &[target]);
        }
        for index in (1..chain.levels.len()).rev() {
            let (target, source) = (&chain.levels[index - 1], &chain.levels[index]);
            let step = chain.steps[index + 1].as_entire_binding();
            self.up.blend(recorder, &[bind::view(source), smooth.clone(), step], target, SPREAD);
        }
    }
}
