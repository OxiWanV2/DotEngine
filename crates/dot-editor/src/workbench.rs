//! L'éditeur relié au GPU. La fenêtre et le mode sans fenêtre s'en servent de la même façon.

use std::num::NonZeroUsize;
use std::time::Duration;

use dot_render::Gpu;
use dot_render::wgpu::{self, FilterMode, TextureFormat, TextureView};
use egui::{Context, PlatformOutput, RawInput, TextureId, ViewportId};
use egui_wgpu::{RendererOptions, ScreenDescriptor};

use crate::editor::Editor;
use crate::stage::{Shot, Stage};
use crate::{panels, theme};

pub struct Workbench {
    pub editor: Editor,
    pub context: Context,
    gpu: Gpu,
    stage: Stage,
    painter: egui_wgpu::Renderer,
    picture: TextureId,
}

impl std::fmt::Debug for Workbench {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Workbench").field("editor", &self.editor).finish_non_exhaustive()
    }
}

/// Ce que la fenêtre doit faire après une image.
pub struct Report {
    pub platform: PlatformOutput,
    /// Attente avant l'image suivante, si rien ne se passe d'ici là.
    pub delay: Duration,
}

impl Workbench {
    pub fn new(gpu: &Gpu, format: TextureFormat) -> Self {
        let context = Context::default();
        theme::install(&context);
        // Un second passage traiterait deux fois le même clic.
        context.options_mut(|options| options.max_passes = NonZeroUsize::MIN);
        let stage = Stage::new(gpu);
        let options = RendererOptions { dithering: false, ..RendererOptions::default() };
        let mut painter = egui_wgpu::Renderer::new(&gpu.device, format, options);
        let picture =
            painter.register_native_texture(&gpu.device, stage.picture(), FilterMode::Nearest);
        Self { editor: Editor::default(), context, gpu: gpu.clone(), stage, painter, picture }
    }

    /// Traite les entrées, puis dessine l'interface et le modèle.
    pub fn frame(&mut self, input: RawInput, output: &TextureView, size: (u32, u32)) -> Report {
        let (editor, picture) = (&mut self.editor, self.picture);
        let mut full = self.context.run_ui(input, |ui| panels::show(editor, ui, picture));

        let poses = editor.poses();
        let shot = Shot {
            state: editor.document.state(),
            poses: &poses,
            view: &editor.view,
            light: editor.light,
            floor: editor.floor,
            size: editor.canvas,
            time: editor.time,
        };
        let (is_resized, is_unfinished) = self.stage.draw(&shot);
        if let Some(trouble) = self.stage.trouble.take() {
            editor.complain(trouble);
        }
        if is_resized {
            self.painter.update_egui_texture_from_wgpu_texture(
                &self.gpu.device,
                self.stage.picture(),
                FilterMode::Nearest,
                picture,
            );
        }
        self.paint(&mut full, output, size);
        let delay = full.viewport_output.get(&ViewportId::ROOT).map(|root| root.repaint_delay);
        let delay = if is_unfinished { Duration::ZERO } else { delay.unwrap_or(Duration::MAX) };
        Report { platform: std::mem::take(&mut full.platform_output), delay }
    }

    fn paint(&mut self, full: &mut egui::FullOutput, output: &TextureView, size: (u32, u32)) {
        let (device, queue) = (&self.gpu.device, &self.gpu.queue);
        let mut delta = std::mem::take(&mut full.textures_delta);
        for (id, images) in std::mem::take(&mut delta.set) {
            for image in &images {
                self.painter.update_texture(device, queue, id, image);
            }
        }
        let shapes = std::mem::take(&mut full.shapes);
        let jobs = self.context.tessellate(shapes, full.pixels_per_point);
        let screen = ScreenDescriptor {
            size_in_pixels: [size.0, size.1],
            pixels_per_point: full.pixels_per_point,
        };
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut commands = self.painter.update_buffers(device, queue, &mut encoder, &jobs, &screen);
        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("interface"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: output,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            self.painter.render(&mut pass.forget_lifetime(), &jobs, &screen);
        }
        commands.push(encoder.finish());
        queue.submit(commands);
        for id in std::mem::take(&mut delta.free) {
            self.painter.free_texture(&id);
        }
    }
}
