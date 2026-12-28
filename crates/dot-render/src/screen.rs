use wgpu::{BindingResource, PrimitiveTopology, TextureFormat};

use crate::bind::{self, DRAW, Paint, Slot};
use crate::gpu::Gpu;
use crate::profile::{Recorder, attach};

const FULLSCREEN: &str = "
struct Screen {
    @builtin(position) clip: vec4f,
}

@vertex
fn fullscreen(@builtin(vertex_index) index: u32) -> Screen {
    let corner = vec2f(vec2u(index & 1u, index >> 1u)) * 4.0 - 1.0;
    return Screen(vec4f(corner, 0.0, 1.0));
}
";

/// Passe qui calcule chaque pixel d'une ou plusieurs textures à partir d'autres textures.
#[derive(Debug)]
pub(crate) struct ScreenPass {
    label: &'static str,
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
}

impl ScreenPass {
    pub fn new(
        gpu: &Gpu,
        label: &'static str,
        source: &[&str],
        slots: &[Slot],
        formats: &[TextureFormat],
    ) -> Self {
        let targets: Vec<_> = formats.iter().map(|format| bind::opaque(*format)).collect();
        Self::with_targets(gpu, label, source, slots, &targets)
    }

    pub fn with_targets(
        gpu: &Gpu,
        label: &'static str,
        source: &[&str],
        slots: &[Slot],
        targets: &[Option<wgpu::ColorTargetState>],
    ) -> Self {
        let layout = bind::layout(&gpu.device, label, DRAW, slots);
        let parts: Vec<&str> = source.iter().copied().chain([FULLSCREEN]).collect();
        let module = bind::shader(&gpu.device, label, &parts);
        let pipeline = Paint {
            module: &module,
            vertex: "fullscreen",
            fragment: Some("main"),
            targets,
            depth: None,
            topology: PrimitiveTopology::TriangleList,
        }
        .build(&gpu.device, &[&layout]);
        Self { label, layout, pipeline }
    }

    pub fn run(
        &self,
        recorder: &mut Recorder<'_>,
        resources: &[BindingResource<'_>],
        targets: &[&wgpu::TextureView],
    ) {
        self.draw(recorder, resources, targets, 1.0);
    }

    /// Mêle le résultat au contenu de la cible, dans la proportion donnée.
    pub fn blend(
        &self,
        recorder: &mut Recorder<'_>,
        resources: &[BindingResource<'_>],
        target: &wgpu::TextureView,
        share: f64,
    ) {
        self.draw(recorder, resources, &[target], share);
    }

    fn draw(
        &self,
        recorder: &mut Recorder<'_>,
        resources: &[BindingResource<'_>],
        targets: &[&wgpu::TextureView],
        share: f64,
    ) {
        let colors: Vec<_> = targets.iter().map(|view| attach(view, wgpu::LoadOp::Load)).collect();
        let group = bind::group(&recorder.gpu.device, &self.layout, resources);
        let mut pass = recorder.render(self.label, &colors, None);
        pass.set_pipeline(&self.pipeline);
        pass.set_blend_constant(wgpu::Color { r: share, g: share, b: share, a: share });
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}
