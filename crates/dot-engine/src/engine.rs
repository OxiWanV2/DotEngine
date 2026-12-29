use std::path::{Path, PathBuf};

use dot_audio::{Audio, Listener, Play, Sound, VoiceId};
use dot_format::Model;
use dot_render::wgpu::{TextureFormat, TextureView};
use dot_render::{
    Camera, Environment, FreeDot, Gpu, Grade, Lamp, ModelId, Projection, Renderer, Scene, Settings,
};
use glam::Vec2;

use crate::clock::Clock;
use crate::error::{EngineError, Failure, Result};
use crate::hud::Hud;
use crate::input::Input;
use crate::landscape::Landscape;
use crate::models::ModelInfo;
use crate::particles::Particles;
use crate::solid::Solid;
use crate::sounds::Sounds;
use crate::voxels::Voxels;
use crate::world::{ObjectId, World};

/// Part du décor attendue avant la première image d'un jeu.
const FIRST_LOOK: f64 = 0.5;

/// Un jeu : son état, et ce qu'il fait à chaque pas et à chaque image.
pub trait Game: Sized {
    fn start(engine: &mut Engine) -> std::result::Result<Self, Failure>;

    /// Fait avancer le jeu d'un pas de durée fixe : déplacements, règles, collisions.
    fn step(&mut self, engine: &mut Engine);

    /// Prépare une image, une fois les objets placés entre les deux derniers pas : interface,
    /// regard à la souris.
    fn frame(&mut self, _engine: &mut Engine) {}
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub title: String,
    pub size: (u32, u32),
    pub fullscreen: bool,
    /// Attend l'écran avant chaque image : ni déchirure, ni travail inutile.
    pub vsync: bool,
    /// Pas de jeu par seconde.
    pub rate: u32,
    /// Temps visé sur le GPU pour chaque image affichée dans la fenêtre, en millisecondes : les
    /// points s'écartent quand la scène est trop lourde pour la machine. Zéro pour ne jamais y
    /// toucher. Un jeu sans fenêtre l'ignore, ses images ne dépendent pas de la machine.
    pub gpu_budget: f32,
    /// Dossier des ressources. Aucun modèle ne peut être lu ailleurs par son nom.
    pub assets: PathBuf,
    pub settings: Settings,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            title: "DotEngine".into(),
            size: (1280, 720),
            fullscreen: false,
            vsync: true,
            rate: 60,
            gpu_budget: 13.0,
            assets: "assets".into(),
            settings: Settings::default(),
        }
    }
}

/// Fenêtre d'un jeu. Les demandes sont appliquées entre deux images.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Window {
    pub title: String,
    pub fullscreen: bool,
    /// Cache et retient le pointeur, pour un regard à la souris.
    pub captures_mouse: bool,
    pub(crate) size: (u32, u32),
    pub(crate) focused: bool,
    pub(crate) closing: bool,
}

impl Window {
    /// Largeur et hauteur en pixels.
    pub fn size(&self) -> Vec2 {
        Vec2::new(self.size.0 as f32, self.size.1 as f32)
    }

    pub fn is_focused(&self) -> bool {
        self.focused
    }

    /// Ferme le jeu à la fin de l'image.
    pub fn close(&mut self) {
        self.closing = true;
    }
}

/// Tout ce dont dispose un jeu.
#[derive(Debug)]
pub struct Engine {
    pub input: Input,
    pub clock: Clock,
    pub world: World,
    /// Déplacée dans `Game::step`, la caméra glisse d'un pas à l'autre comme les objets. Déplacée
    /// dans `Game::frame`, elle est prise telle quelle.
    pub camera: Camera,
    pub environment: Environment,
    pub grade: Grade,
    pub lamps: Vec<Lamp>,
    /// Points libres du jeu, affichés tant qu'ils restent dans la liste.
    pub dots: Vec<FreeDot>,
    pub particles: Particles,
    pub hud: Hud,
    pub audio: Audio,
    /// Oreilles du joueur, quand elles ne sont pas à la place de la caméra.
    pub ears: Option<Listener>,
    pub window: Window,
    pub renderer: Renderer,
    sounds: Sounds,
    landscape: Option<Landscape>,
    voxels: Option<Voxels>,
    scene: Scene,
    cameras: Option<(Camera, Camera)>,
    is_cut: bool,
}

impl Engine {
    pub(crate) fn new(gpu: &Gpu, format: TextureFormat, config: &Config) -> Self {
        let mut world = World::default();
        world.models = crate::models::Models::new(config.assets.clone());
        Self {
            input: Input::default(),
            clock: Clock::new(config.rate),
            world,
            camera: Camera::default(),
            environment: Environment::default(),
            grade: Grade::default(),
            lamps: Vec::new(),
            dots: Vec::new(),
            particles: Particles::default(),
            hud: Hud::default(),
            audio: Audio::silent(),
            ears: None,
            window: Window {
                title: config.title.clone(),
                fullscreen: config.fullscreen,
                size: config.size,
                focused: true,
                ..Window::default()
            },
            renderer: Renderer::new(gpu, format, config.settings),
            sounds: Sounds::default(),
            landscape: None,
            voxels: None,
            scene: Scene::default(),
            cameras: None,
            is_cut: false,
        }
    }

    /// Charge un modèle du dossier des ressources. Le même fichier n'est lu qu'une fois.
    pub fn load(&mut self, file: impl AsRef<Path>) -> Result<ModelId> {
        let file = file.as_ref();
        if let Some(known) = self.world.models.known(file) {
            return Ok(known);
        }
        let model = self.world.models.read(file)?;
        let id = self.renderer.add_model(&model)?;
        self.world.models.insert(id, &model, Some(file));
        Ok(id)
    }

    /// Comme `load`, avec la forme solide du modèle, tirée de ses points.
    pub fn load_solid(&mut self, file: impl AsRef<Path>) -> Result<(ModelId, Solid)> {
        let file = file.as_ref();
        let known = self.world.models.known(file);
        if let Some(id) = known
            && let Some(solid) = self.world.models.solid(id)
        {
            return Ok((id, solid.clone()));
        }
        let model = self.world.models.read(file)?;
        let id = match known {
            Some(id) => id,
            None => self.renderer.add_model(&model)?,
        };
        let solid = Solid::of(&model);
        self.world.models.insert(id, &model, Some(file));
        self.world.models.keep_solid(id, solid.clone());
        Ok((id, solid))
    }

    /// Ajoute un modèle fabriqué par le jeu.
    pub fn add_model(&mut self, model: &Model) -> Result<ModelId> {
        let id = self.renderer.add_model(model)?;
        self.world.models.insert(id, model, None);
        Ok(id)
    }

    /// Libère un modèle. Les objets qui l'utilisent encore disparaissent de l'image.
    pub fn remove_model(&mut self, id: ModelId) {
        self.renderer.remove_model(id);
        self.world.models.remove(id);
    }

    /// Groupes, animations et dimensions d'un modèle chargé.
    pub fn model(&self, id: ModelId) -> Option<&ModelInfo> {
        self.world.models.get(id).map(|info| &**info)
    }

    /// Charge un son du dossier des ressources, au format WAV. Le même fichier n'est lu qu'une
    /// fois.
    pub fn load_sound(&mut self, file: impl AsRef<Path>) -> Result<Sound> {
        let file = file.as_ref();
        if let Some(known) = self.sounds.known(file) {
            return Ok(known);
        }
        let path = self.world.models.resolve(file)?;
        let sound = Sound::load(&path).map_err(|source| EngineError::Sound { path, source })?;
        self.sounds.keep(file, &sound);
        Ok(sound)
    }

    /// Joue un son qui suit un objet. `play.place` est alors un point du repère de l'objet.
    ///
    /// Quand l'objet disparaît, un son en boucle s'éteint et les autres finissent sur place.
    pub fn play_on(&mut self, object: ObjectId, play: Play) -> VoiceId {
        self.sounds.carry(&mut self.audio, &self.world, object, play)
    }

    /// Entoure la caméra d'un paysage sans bords, à la place du précédent.
    pub fn show_landscape(&mut self, mut landscape: Landscape) -> Result<()> {
        self.hide_landscape();
        landscape.enter(&mut self.world, &mut self.renderer)?;
        self.landscape = Some(landscape);
        Ok(())
    }

    pub fn hide_landscape(&mut self) {
        if let Some(mut landscape) = self.landscape.take() {
            landscape.leave(&mut self.world, &mut self.renderer);
        }
    }

    pub fn landscape(&self) -> Option<&Landscape> {
        self.landscape.as_ref()
    }

    /// Entoure la caméra d'un monde en blocs, à la place du précédent.
    pub fn show_voxels(&mut self, mut voxels: Voxels) {
        self.hide_voxels();
        voxels.enter(&mut self.world);
        self.voxels = Some(voxels);
    }

    pub fn hide_voxels(&mut self) {
        if let Some(mut voxels) = self.voxels.take() {
            voxels.leave(&mut self.world, &mut self.renderer);
        }
    }

    pub fn voxels(&self) -> Option<&Voxels> {
        self.voxels.as_ref()
    }

    pub fn voxels_mut(&mut self) -> Option<&mut Voxels> {
        self.voxels.as_mut()
    }

    /// Attend que le paysage et les blocs soient fabriqués autour de la caméra, par exemple après
    /// un long déplacement d'un seul coup. `share`, de 0 à 1, est la part de leur finesse ou de
    /// leur étendue dont on se contente d'abord : le reste arrive pendant le jeu.
    pub fn finish_scenery(&mut self, share: f64) {
        let eye = self.camera.position;
        if let Some(landscape) = &mut self.landscape {
            landscape.finish(&mut self.world, &mut self.renderer, eye, share);
        }
        if let Some(voxels) = &mut self.voxels {
            voxels.finish(&mut self.world, &mut self.renderer, eye, share);
        }
    }

    /// Caméra de l'image en cours.
    pub fn shown_camera(&self) -> &Camera {
        &self.scene.camera
    }

    /// À appeler quand la caméra change brusquement de place, pour qu'elle n'y glisse pas.
    pub fn cut(&mut self) {
        self.is_cut = true;
        self.renderer.cut();
    }

    pub(crate) fn begin<G: Game>(&mut self) -> std::result::Result<G, Failure> {
        let game = G::start(self)?;
        self.finish_scenery(FIRST_LOOK);
        // Les solides du décor doivent exister dès le premier pas.
        self.world.step(0.0);
        Ok(game)
    }

    pub(crate) fn step<G: Game>(&mut self, game: &mut G) {
        self.input.enter_step();
        self.clock.enter_step();
        game.step(self);
        self.world.step(self.clock.delta());
        self.clock.leave_step();
        self.input.leave_step();
        let last = self.cameras.filter(|_| !std::mem::take(&mut self.is_cut));
        let before = last.map_or(self.camera, |(_, now)| now);
        self.cameras = Some((before, self.camera));
    }

    /// Joue les pas dus depuis l'image précédente, puis prépare la suivante.
    pub(crate) fn advance<G: Game>(&mut self, game: &mut G, elapsed: f64) {
        // Déplacée entre deux images par un test ou une capture, la caméra n'a rien à adoucir.
        self.cameras = self.cameras.filter(|(_, now)| *now == self.camera);
        for _ in 0..self.clock.advance(elapsed) {
            self.step(game);
        }
        self.particles.advance(self.clock.delta() * self.clock.speed.max(0.0));

        self.world.blend = self.clock.blend();
        let placed = self.camera;
        let glided =
            self.cameras.map_or(placed, |(before, now)| glide(&before, &now, self.clock.blend()));
        self.camera = glided;
        self.hud.begin(self.window.size());
        game.frame(self);
        if let Some(landscape) = &mut self.landscape {
            landscape.follow(&mut self.world, &mut self.renderer, self.camera.position);
        }
        if let Some(voxels) = &mut self.voxels {
            voxels.follow(&mut self.world, &mut self.renderer, self.camera.position);
        }
        self.world.refresh(self.clock.lag());
        self.input.leave_frame();
        self.compose();
        self.sound();
        if self.camera == glided {
            self.camera = placed;
        } else {
            self.cameras = Some((self.camera, self.camera));
        }
    }

    fn compose(&mut self) {
        let scene = &mut self.scene;
        scene.camera = self.camera;
        scene.environment = self.environment;
        scene.grade = self.grade;
        scene.time = self.clock.time();
        scene.lamps.clone_from(&self.lamps);
        self.world.gather_lamps(&mut scene.lamps);
        if let Some(voxels) = &self.voxels {
            voxels.gather_lamps(self.camera.position, &mut scene.lamps);
        }
        scene.dots.clone_from(&self.dots);
        self.particles.gather(&mut scene.dots);
        std::mem::swap(&mut scene.marks, &mut self.hud.marks);
    }

    fn sound(&mut self) {
        let Camera { position, rotation, projection } = self.camera;
        let depth = match projection {
            Projection::Flat { height, .. } => Some(height),
            Projection::Perspective { .. } => None,
        };
        self.audio.listener = self.ears.unwrap_or(Listener { position, rotation, depth });
        let elapsed = self.clock.delta();
        self.sounds.follow(&mut self.audio, &self.world, elapsed);
        self.audio.update(elapsed);
    }

    pub(crate) fn draw(&mut self, output: &TextureView, size: (u32, u32)) {
        std::mem::swap(&mut self.scene.instances, &mut self.world.instances);
        self.renderer.render(&self.scene, output, size);
        std::mem::swap(&mut self.scene.instances, &mut self.world.instances);
    }
}

/// Caméra entre deux pas.
fn glide(before: &Camera, now: &Camera, blend: f32) -> Camera {
    use Projection::{Flat, Perspective};
    let mix = |a: f32, b: f32| a + (b - a) * blend;
    let projection = match (before.projection, now.projection) {
        (Perspective { fov: a, .. }, Perspective { fov: b, near }) => {
            Perspective { fov: mix(a, b), near }
        }
        (Flat { height: a, .. }, Flat { height: b, reach }) => Flat { height: mix(a, b), reach },
        _ => return *now,
    };
    let place = before.transform().lerp(&now.transform(), blend);
    Camera { position: place.position, rotation: place.rotation, projection }
}
