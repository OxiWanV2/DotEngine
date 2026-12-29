use dot_render::wgpu::PollType;
use dot_render::{Canvas, Gpu, Image};

use crate::engine::{Config, Engine, Game};
use crate::error::{EngineError, Failure};

/// Images dessinées avant une capture, le temps que le lissage se pose.
const SETTLING: u32 = 24;

/// Un jeu sans fenêtre, pour les tests automatiques et les captures.
///
/// Les entrées se simulent avec [`Input`](crate::Input) : `play.engine.input.press(Key::Space)`.
#[derive(Debug)]
pub struct Headless<G> {
    pub engine: Engine,
    pub game: G,
    canvas: Canvas,
    rate: u32,
}

impl<G: Game> Headless<G> {
    pub fn start(config: Config) -> Result<Self, Failure> {
        Self::start_on(&Gpu::headless().map_err(EngineError::from)?, config)
    }

    /// Comme `start`, sur un GPU déjà ouvert.
    pub fn start_on(gpu: &Gpu, config: Config) -> Result<Self, Failure> {
        let canvas = Canvas::new(gpu, config.size.0.max(1), config.size.1.max(1));
        let mut engine = Engine::new(gpu, Canvas::FORMAT, &config);
        let game = engine.begin::<G>()?;
        Ok(Self { engine, game, canvas, rate: config.rate.max(1) })
    }

    /// Joue la durée demandée, une image par pas, sans rien dessiner.
    pub fn play(&mut self, seconds: f32) {
        for _ in 0..(seconds * self.rate as f32).round() as u32 {
            self.engine.advance(&mut self.game, 1.0 / f64::from(self.rate));
        }
    }

    /// Joue une seule image, d'une durée quelconque.
    pub fn advance(&mut self, elapsed: f64) {
        self.engine.advance(&mut self.game, elapsed);
    }

    /// Dessine une image comme le ferait une fenêtre, et attend qu'elle soit finie.
    pub fn draw(&mut self) -> Result<(), Failure> {
        self.engine.draw(&self.canvas.view, self.canvas.size());
        let done = PollType::wait_indefinitely();
        self.engine.renderer.gpu().device.poll(done)?;
        Ok(())
    }

    /// Dessine l'instant présent, une fois le décor complet et le lissage posé.
    pub fn shoot(&mut self) -> Result<Image, Failure> {
        self.engine.finish_scenery(1.0);
        self.engine.renderer.cut();
        for _ in 0..SETTLING {
            self.engine.advance(&mut self.game, 0.0);
            self.engine.draw(&self.canvas.view, self.canvas.size());
        }
        self.read()
    }

    /// Dernière image dessinée.
    pub fn read(&self) -> Result<Image, Failure> {
        Ok(self.canvas.read(self.engine.renderer.gpu()).map_err(EngineError::from)?)
    }
}
