use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dot_render::wgpu::{
    self, CurrentSurfaceTexture, PresentMode, SurfaceConfiguration, TextureFormat,
};
use dot_render::{Gpu, RenderError};
use egui::ViewportId;
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

use crate::editor::Action;
use crate::rescue;
use crate::workbench::Workbench;

/// Repos entre deux essais quand la fenêtre n'est pas visible.
const NAP: Duration = Duration::from_millis(100);

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("ouverture de l'affichage impossible : {0}")]
    Loop(#[from] winit::error::EventLoopError),
    #[error("ouverture de la fenêtre impossible : {0}")]
    Window(#[from] winit::error::OsError),
    #[error("la fenêtre n'accepte aucun format d'image connu")]
    NoFormat,
    #[error(transparent)]
    Render(#[from] RenderError),
}

/// Ouvre la fenêtre de l'éditeur jusqu'à sa fermeture.
pub fn run(file: Option<PathBuf>) -> Result<(), AppError> {
    let event_loop = EventLoop::new()?;
    let mut app = App { file, live: None, failure: None };
    event_loop.run_app(&mut app)?;
    app.failure.map_or(Ok(()), Err)
}

struct App {
    file: Option<PathBuf>,
    live: Option<Live>,
    failure: Option<AppError>,
}

struct Live {
    bench: Workbench,
    state: egui_winit::State,
    surface: wgpu::Surface<'static>,
    config: SurfaceConfiguration,
    gpu: Gpu,
    instance: wgpu::Instance,
    window: Arc<Window>,
    title: String,
}

impl Live {
    fn open(event_loop: &ActiveEventLoop) -> Result<Self, AppError> {
        let attributes = Window::default_attributes()
            .with_title("DotEngine")
            .with_inner_size(PhysicalSize::new(1440, 900))
            .with_min_inner_size(PhysicalSize::new(900, 560));
        let window = Arc::new(event_loop.create_window(attributes)?);
        let display = Box::new(event_loop.owned_display_handle());
        let descriptor = wgpu::InstanceDescriptor::new_with_display_handle_from_env(display);
        let instance = wgpu::Instance::new(descriptor);
        let surface = instance.create_surface(window.clone()).map_err(RenderError::from)?;
        let gpu = Gpu::open(&instance, Some(&surface))?;

        let size = window.inner_size();
        let (width, height) = (size.width.max(1), size.height.max(1));
        let formats = surface.get_capabilities(&gpu.adapter).formats;
        let mut config =
            surface.get_default_config(&gpu.adapter, width, height).ok_or(AppError::NoFormat)?;
        config.format = choose(&formats).ok_or(AppError::NoFormat)?;
        config.present_mode = PresentMode::AutoVsync;
        surface.configure(&gpu.device, &config);

        let bench = Workbench::new(&gpu, config.format);
        let state = egui_winit::State::new(
            bench.context.clone(),
            ViewportId::ROOT,
            event_loop,
            Some(window.scale_factor() as f32),
            None,
            Some(gpu.device.limits().max_texture_dimension_2d as usize),
        );
        let title = String::new();
        Ok(Self { bench, state, surface, config, gpu, instance, window, title })
    }

    fn resize(&mut self, size: PhysicalSize<u32>) {
        if size.width > 0 && size.height > 0 {
            (self.config.width, self.config.height) = (size.width, size.height);
            self.surface.configure(&self.gpu.device, &self.config);
        }
    }

    /// Rien si la fenêtre n'est pas visible pour l'instant.
    fn acquire(&mut self) -> Result<Option<wgpu::SurfaceTexture>, AppError> {
        for _ in 0..2 {
            match self.surface.get_current_texture() {
                CurrentSurfaceTexture::Success(frame)
                | CurrentSurfaceTexture::Suboptimal(frame) => return Ok(Some(frame)),
                CurrentSurfaceTexture::Outdated => {}
                CurrentSurfaceTexture::Lost => {
                    let window = self.window.clone();
                    let surface = self.instance.create_surface(window);
                    self.surface = surface.map_err(RenderError::from)?;
                }
                CurrentSurfaceTexture::Timeout
                | CurrentSurfaceTexture::Occluded
                | CurrentSurfaceTexture::Validation => return Ok(None),
            }
            self.surface.configure(&self.gpu.device, &self.config);
        }
        Ok(None)
    }

    /// Dessine une image et rend l'attente avant la suivante.
    fn frame(&mut self) -> Result<Duration, AppError> {
        let Some(frame) = self.acquire()? else { return Ok(NAP) };
        let input = self.state.take_egui_input(&self.window);
        let view = frame.texture.create_view(&Default::default());
        let report = self.bench.frame(input, &view, (self.config.width, self.config.height));
        self.window.pre_present_notify();
        self.gpu.queue.present(frame);
        self.state.handle_platform_output(&self.window, report.platform);
        let title = self.bench.editor.title();
        if title != self.title {
            self.window.set_title(&title);
            self.title = title;
        }
        Ok(report.delay)
    }
}

impl App {
    fn fail(&mut self, event_loop: &ActiveEventLoop, error: AppError) {
        self.failure = Some(error);
        event_loop.exit();
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.live.is_some() {
            return;
        }
        match Live::open(event_loop) {
            Ok(mut live) => {
                if let Some(folder) = rescue::folder() {
                    live.bench.editor.guard(&folder);
                }
                if let Some(file) = self.file.take() {
                    live.bench.editor.receive(file);
                }
                live.window.request_redraw();
                self.live = Some(live);
            }
            Err(error) => self.fail(event_loop, error),
        }
    }

    fn new_events(&mut self, _: &ActiveEventLoop, cause: StartCause) {
        if let (StartCause::ResumeTimeReached { .. }, Some(live)) = (cause, &self.live) {
            live.window.request_redraw();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(live) = &mut self.live else { return };
        match event {
            WindowEvent::RedrawRequested => {
                match live.frame() {
                    Ok(Duration::ZERO) => live.window.request_redraw(),
                    Ok(delay) => event_loop.set_control_flow(
                        Instant::now()
                            .checked_add(delay)
                            .map_or(ControlFlow::Wait, ControlFlow::WaitUntil),
                    ),
                    Err(error) => return self.fail(event_loop, error),
                }
                if live.bench.editor.is_closing {
                    live.bench.editor.close();
                    event_loop.exit();
                }
            }
            WindowEvent::CloseRequested => {
                live.bench.editor.act(Action::Quit);
                live.window.request_redraw();
            }
            WindowEvent::DroppedFile(path) => {
                live.bench.editor.receive(path);
                live.window.request_redraw();
            }
            event => {
                if let WindowEvent::Resized(size) = event {
                    live.resize(size);
                }
                if live.state.on_window_event(&live.window, &event).repaint {
                    live.window.request_redraw();
                }
            }
        }
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        // La surface doit disparaître avant la connexion à l'écran, tenue par la boucle.
        self.live = None;
    }
}

/// L'interface mélange ses couleurs telles qu'elles s'affichent, sans conversion.
fn choose(formats: &[TextureFormat]) -> Option<TextureFormat> {
    let known = [
        TextureFormat::Bgra8Unorm,
        TextureFormat::Rgba8Unorm,
        TextureFormat::Bgra8UnormSrgb,
        TextureFormat::Rgba8UnormSrgb,
    ];
    known.into_iter().find(|format| formats.contains(format))
}
