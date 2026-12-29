use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dot_render::Gpu;
use dot_render::wgpu::{
    self, CurrentSurfaceTexture, PresentMode, SurfaceConfiguration, TextureFormat,
};
use glam::{DVec2, Vec2};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{DeviceEvent, DeviceId, ElementState, KeyEvent, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key as Meaning, PhysicalKey};
use winit::window::{CursorGrabMode, Fullscreen, WindowId};

use crate::engine::{Config, Engine, Game, Window};
use crate::error::{EngineError, Failure, Result};

/// Pixels de défilement d'un pavé tactile comptés pour un cran de molette.
const PIXELS_PER_NOTCH: f64 = 40.0;
/// Repos entre deux images quand la fenêtre n'est pas visible.
const NAP: Duration = Duration::from_millis(30);

/// Ouvre une fenêtre et joue jusqu'à sa fermeture.
pub fn run<G: Game>(config: Config) -> Result<(), Failure> {
    // Sans effet si le jeu a déjà installé son propre journal.
    if log::set_logger(&Journal).is_ok() {
        log::set_max_level(log::LevelFilter::Warn);
    }
    let event_loop = EventLoop::new().map_err(EngineError::from)?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = App::<G> { config, live: None, failure: None };
    event_loop.run_app(&mut app).map_err(EngineError::from)?;
    app.failure.map_or(Ok(()), Err)
}

struct Journal;

impl log::Log for Journal {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= log::Level::Warn
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            eprintln!("[{}] {}", record.target(), record.args());
        }
    }

    fn flush(&self) {}
}

struct App<G> {
    config: Config,
    live: Option<Live<G>>,
    failure: Option<Failure>,
}

struct Live<G> {
    engine: Engine,
    game: G,
    screen: Screen,
    #[cfg(feature = "gamepad")]
    pads: crate::pads::Pads,
    /// Lettre produite par chaque touche enfoncée, qui peut changer avant qu'elle soit relâchée.
    letters: HashMap<PhysicalKey, char>,
    last: Instant,
    applied: Window,
}

impl<G: Game> Live<G> {
    fn open(event_loop: &ActiveEventLoop, config: &Config) -> Result<Self, Failure> {
        let screen = Screen::open(event_loop, config)?;
        let mut engine = Engine::new(&screen.gpu, screen.config.format, config);
        engine.window.size = screen.size();
        engine.renderer.settings.gpu_budget = config.gpu_budget;
        #[cfg(feature = "audio")]
        {
            engine.audio = dot_audio::Audio::open();
        }
        let applied = engine.window.clone();
        let game = engine.begin::<G>()?;
        Ok(Self {
            engine,
            game,
            screen,
            #[cfg(feature = "gamepad")]
            pads: crate::pads::Pads::open(),
            letters: HashMap::new(),
            last: Instant::now(),
            applied,
        })
    }

    fn frame(&mut self) -> Result<()> {
        let Some(frame) = self.screen.acquire()? else {
            self.last = Instant::now();
            std::thread::sleep(NAP);
            return Ok(());
        };
        let elapsed = self.last.elapsed();
        self.last += elapsed;
        self.engine.window.size = self.screen.size();
        #[cfg(feature = "gamepad")]
        self.pads.poll(&mut self.engine.input);
        self.engine.advance(&mut self.game, elapsed.as_secs_f64());
        let view = frame.texture.create_view(&Default::default());
        self.engine.draw(&view, self.screen.size());
        self.screen.window.pre_present_notify();
        self.screen.gpu.queue.present(frame);
        self.apply_requests();
        Ok(())
    }

    fn apply_requests(&mut self) {
        let (wanted, window) = (&self.engine.window, &self.screen.window);
        if wanted.title != self.applied.title {
            window.set_title(&wanted.title);
        }
        if wanted.fullscreen != self.applied.fullscreen {
            window.set_fullscreen(wanted.fullscreen.then_some(Fullscreen::Borderless(None)));
        }
        let grabs = |state: &Window| state.captures_mouse && state.focused;
        if grabs(wanted) != grabs(&self.applied) {
            let is_held = grabs(wanted);
            window.set_cursor_visible(!is_held);
            let outcome = if is_held {
                window
                    .set_cursor_grab(CursorGrabMode::Locked)
                    .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined))
            } else {
                window.set_cursor_grab(CursorGrabMode::None)
            };
            if let Err(error) = outcome {
                log::warn!("pointeur impossible à retenir : {error}");
            }
        }
        self.applied.clone_from(wanted);
    }

    fn type_key(&mut self, event: &KeyEvent) {
        let input = &mut self.engine.input;
        if event.state.is_pressed() {
            if let PhysicalKey::Code(key) = event.physical_key {
                input.press(key);
            }
            if let Meaning::Character(text) = &event.logical_key
                && let Some(letter) = text.chars().next()
                && !event.repeat
            {
                self.letters.insert(event.physical_key, letter);
                input.press(letter);
            }
            if let Some(text) = &event.text {
                input.type_text(text);
            }
        } else {
            if let PhysicalKey::Code(key) = event.physical_key {
                input.release(key);
            }
            if let Some(letter) = self.letters.remove(&event.physical_key) {
                input.release(letter);
            }
        }
    }

    fn handle(&mut self, event: WindowEvent) {
        let input = &mut self.engine.input;
        match event {
            WindowEvent::Resized(size) => self.screen.resize(size),
            WindowEvent::Focused(focused) => {
                self.engine.window.focused = focused;
                if !focused {
                    input.release_all();
                }
            }
            // Les appuis simulés par winit au retour du focus ne viennent pas du joueur.
            WindowEvent::KeyboardInput { event, is_synthetic: false, .. } => {
                self.type_key(&event);
            }
            WindowEvent::CursorMoved { position, .. } => {
                input.point(DVec2::new(position.x, position.y).as_vec2());
            }
            WindowEvent::MouseInput { state, button, .. } => match state {
                ElementState::Pressed => input.press(button),
                ElementState::Released => input.release(button),
            },
            WindowEvent::MouseWheel { delta, .. } => input.scroll(match delta {
                MouseScrollDelta::LineDelta(_, lines) => lines,
                MouseScrollDelta::PixelDelta(pixels) => (pixels.y / PIXELS_PER_NOTCH) as f32,
            }),
            _ => {}
        }
    }
}

impl<G: Game> ApplicationHandler for App<G> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.live.is_some() {
            return;
        }
        match Live::open(event_loop, &self.config) {
            Ok(live) => self.live = Some(live),
            Err(failure) => {
                self.failure = Some(failure);
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(live) = &mut self.live else {
            return;
        };
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::RedrawRequested => {
                if let Err(error) = live.frame() {
                    self.failure = Some(error.into());
                    event_loop.exit();
                } else if live.engine.window.closing {
                    event_loop.exit();
                }
            }
            event => live.handle(event),
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let (Some(live), DeviceEvent::MouseMotion { delta: (x, y) }) = (&mut self.live, event)
            && live.engine.window.focused
        {
            live.engine.input.push_mouse(Vec2::new(x as f32, y as f32));
        }
    }

    fn about_to_wait(&mut self, _: &ActiveEventLoop) {
        if let Some(live) = &self.live {
            live.screen.window.request_redraw();
        }
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        // La surface doit disparaître avant la connexion à l'écran, tenue par la boucle.
        self.live = None;
    }
}

struct Screen {
    surface: wgpu::Surface<'static>,
    config: SurfaceConfiguration,
    gpu: Gpu,
    instance: wgpu::Instance,
    window: Arc<winit::window::Window>,
}

impl Screen {
    fn open(event_loop: &ActiveEventLoop, config: &Config) -> Result<Self> {
        let attributes = winit::window::Window::default_attributes()
            .with_title(&config.title)
            .with_inner_size(PhysicalSize::new(config.size.0.max(1), config.size.1.max(1)))
            .with_fullscreen(config.fullscreen.then_some(Fullscreen::Borderless(None)));
        let window = Arc::new(event_loop.create_window(attributes)?);
        let display = Box::new(event_loop.owned_display_handle());
        let descriptor = wgpu::InstanceDescriptor::new_with_display_handle_from_env(display);
        let instance = wgpu::Instance::new(descriptor);
        let surface = connect(&instance, &window)?;
        let gpu = Gpu::open(&instance, Some(&surface))?;

        let size = window.inner_size();
        let (width, height) = (size.width.max(1), size.height.max(1));
        let formats = surface.get_capabilities(&gpu.adapter).formats;
        let mut settings =
            surface.get_default_config(&gpu.adapter, width, height).ok_or(EngineError::NoFormat)?;
        settings.format = choose(&formats).ok_or(EngineError::NoFormat)?;
        settings.present_mode =
            if config.vsync { PresentMode::AutoVsync } else { PresentMode::AutoNoVsync };
        surface.configure(&gpu.device, &settings);
        Ok(Self { surface, config: settings, gpu, instance, window })
    }

    fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    fn resize(&mut self, size: PhysicalSize<u32>) {
        if size.width > 0 && size.height > 0 && (size.width, size.height) != self.size() {
            (self.config.width, self.config.height) = (size.width, size.height);
            self.surface.configure(&self.gpu.device, &self.config);
        }
    }

    /// Rien si la fenêtre n'est pas visible pour l'instant.
    fn acquire(&mut self) -> Result<Option<wgpu::SurfaceTexture>> {
        if self.window.inner_size().width == 0 {
            return Ok(None);
        }
        for _ in 0..2 {
            match self.surface.get_current_texture() {
                CurrentSurfaceTexture::Success(frame)
                | CurrentSurfaceTexture::Suboptimal(frame) => return Ok(Some(frame)),
                CurrentSurfaceTexture::Outdated => {
                    self.surface.configure(&self.gpu.device, &self.config);
                }
                CurrentSurfaceTexture::Lost => {
                    self.surface = connect(&self.instance, &self.window)?;
                    self.surface.configure(&self.gpu.device, &self.config);
                }
                CurrentSurfaceTexture::Timeout
                | CurrentSurfaceTexture::Occluded
                | CurrentSurfaceTexture::Validation => return Ok(None),
            }
        }
        Ok(None)
    }
}

fn connect(
    instance: &wgpu::Instance,
    window: &Arc<winit::window::Window>,
) -> Result<wgpu::Surface<'static>> {
    let surface = instance.create_surface(window.clone());
    Ok(surface.map_err(dot_render::RenderError::from)?)
}

fn choose(formats: &[TextureFormat]) -> Option<TextureFormat> {
    let known = [
        TextureFormat::Bgra8UnormSrgb,
        TextureFormat::Rgba8UnormSrgb,
        TextureFormat::Bgra8Unorm,
        TextureFormat::Rgba8Unorm,
    ];
    known.into_iter().find(|format| formats.contains(format))
}

#[cfg(test)]
mod tests {
    use dot_render::wgpu::TextureFormat::*;

    #[test]
    fn le_format_choisi_est_toujours_affichable() {
        assert_eq!(super::choose(&[Bgra8Unorm, Bgra8UnormSrgb]), Some(Bgra8UnormSrgb));
        assert_eq!(super::choose(&[Rgba16Float, Rgba8Unorm]), Some(Rgba8Unorm));
        assert_eq!(super::choose(&[Rgba16Float]), None);
    }
}
