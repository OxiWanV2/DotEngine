use bytemuck::{Pod, Zeroable};
use dot_format::Shape;
use glam::Vec2;
use wgpu::{PrimitiveTopology, TextureFormat};

use crate::bind::{self, DRAW, Paint, Slot};
use crate::gpu::Gpu;
use crate::heap::FrameBuffer;
use crate::profile::{Recorder, attach};
use crate::shapes::ShapeAtlas;

/// Point dessiné par-dessus l'image finale : interface, texte, viseur.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    /// Centre en pixels, depuis le coin haut gauche.
    pub position: Vec2,
    /// Largeur et hauteur en pixels.
    pub size: Vec2,
    pub color: [u8; 4],
    pub shape: Shape,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct GpuMark {
    centre: Vec2,
    half: Vec2,
    color: [u8; 4],
    shape: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct OverlayUniform {
    size: Vec2,
    encode: u32,
    unused: u32,
}

/// Dernière passe : des points en pixels, dans leur ordre d'arrivée.
#[derive(Debug)]
pub(crate) struct Overlay {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    marks: FrameBuffer,
    sampler: wgpu::Sampler,
    encode: bool,
}

impl Overlay {
    pub fn new(gpu: &Gpu, format: TextureFormat) -> Self {
        let slots = [Slot::Uniform, Slot::Read, Slot::FilteredArray, Slot::Sampler];
        let layout = bind::layout(&gpu.device, "interface", DRAW, &slots);
        let sources = [include_str!("shaders/scene.wgsl"), include_str!("shaders/overlay.wgsl")];
        let module = bind::shader(&gpu.device, "interface", &sources);
        let target = wgpu::ColorTargetState {
            format,
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::COLOR,
        };
        let pipeline = Paint {
            module: &module,
            vertex: "corner",
            fragment: Some("paint"),
            targets: &[Some(target)],
            depth: None,
            topology: PrimitiveTopology::TriangleStrip,
        }
        .build(&gpu.device, &[&layout]);
        Self {
            layout,
            pipeline,
            uniform: gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("interface"),
                size: size_of::<OverlayUniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            marks: FrameBuffer::new(gpu, "interface"),
            sampler: gpu.device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("interface"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            encode: !format.is_srgb(),
        }
    }

    pub fn draw(
        &mut self,
        recorder: &mut Recorder<'_>,
        shapes: &ShapeAtlas,
        marks: &[Mark],
        output: &wgpu::TextureView,
        size: Vec2,
    ) {
        let packed: Vec<GpuMark> = marks
            .iter()
            .filter(|mark| mark.color[3] > 0 && mark.size.min_element() > 0.0)
            .map(|mark| GpuMark {
                centre: mark.position,
                half: mark.size * 0.5,
                color: mark.color,
                shape: mark.shape.id().into(),
            })
            .collect();
        if packed.is_empty() {
            return;
        }
        let gpu = recorder.gpu;
        let uniform = OverlayUniform { size, encode: self.encode.into(), unused: 0 };
        gpu.queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        self.marks.write(gpu, &packed);
        let group = bind::group(
            &gpu.device,
            &self.layout,
            &[
                self.uniform.as_entire_binding(),
                self.marks.buffer.as_entire_binding(),
                bind::view(&shapes.view),
                wgpu::BindingResource::Sampler(&self.sampler),
            ],
        );
        let mut pass = recorder.render("interface", &[attach(output, wgpu::LoadOp::Load)], None);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..4, 0..packed.len() as u32);
    }
}
