use dot_core::pack::pack_normal;
use dot_format::{Material, Model, Shape};
use glam::{DVec3, Vec2};

use crate::environment::Ambiance;
use crate::gpu::{Gpu, Result};
use crate::library::Library;
use crate::post::Post;
use crate::profile::{Profiler, Recorder, attach};
use crate::raster::{GpuLoose, Raster, ViewBuffers};
use crate::scene::{FreeDot, Look, ModelId, Scene};
use crate::select::{Lens, Selection};
use crate::shadows::Shadows;
use crate::targets::{PyramidBuilder, Targets};
use crate::view::{Moment, ViewUniform};

/// Lissage de l'image dans le temps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Smoothing {
    Off,
    /// Suit les mouvements, pour un jeu.
    #[default]
    Temporal,
    /// Moyenne exacte d'images successives, pour une scène et une caméra immobiles.
    Still,
}

/// Réglages de qualité.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// Écart visé entre deux points voisins, en pixels.
    pub spacing: f32,
    /// Points dessinés au plus par image et par mode de tracé.
    pub max_visible: u32,
    /// Écarte les nœuds cachés derrière d'autres points.
    pub occlusion: bool,
    pub smoothing: Smoothing,
    /// Distance couverte par les ombres du soleil.
    pub shadow_distance: f32,
    /// Côté des cartes d'ombre, en texels.
    pub shadow_size: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            spacing: 1.0,
            max_visible: 6_000_000,
            occlusion: true,
            smoothing: Smoothing::Temporal,
            shadow_distance: 160.0,
            shadow_size: 2048,
        }
    }
}

/// Mesures de la dernière image.
#[derive(Clone, Debug, Default)]
pub struct Stats {
    /// Points présents sur le GPU, toutes instances confondues.
    pub loaded: u64,
    /// Points retenus par le niveau de détail avant masquage.
    pub selected: u64,
    pub nodes: u32,
    /// Durée de chaque passe sur le GPU, en millisecondes.
    pub passes: Vec<(&'static str, f32)>,
}

impl Stats {
    pub fn gpu_time(&self) -> f32 {
        self.passes.iter().map(|(_, time)| time).sum()
    }
}

/// Affiche des scènes faites de points.
#[derive(Debug)]
pub struct Renderer {
    gpu: Gpu,
    pub settings: Settings,
    library: Library,
    raster: Raster,
    pyramids: PyramidBuilder,
    targets: Option<Targets>,
    main: ViewBuffers,
    post: Post,
    ambiance: Ambiance,
    shadows: Shadows,
    profiler: Profiler,
    past: Option<Moment>,
    frame: u32,
    stats: Stats,
}

impl Renderer {
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat, settings: Settings) -> Self {
        Self {
            library: Library::new(gpu),
            raster: Raster::new(gpu, settings.max_visible),
            pyramids: PyramidBuilder::new(gpu),
            targets: None,
            main: ViewBuffers::new(gpu),
            post: Post::new(gpu, format),
            ambiance: Ambiance::new(gpu),
            shadows: Shadows::new(gpu, settings.shadow_size),
            profiler: Profiler::new(gpu),
            past: None,
            frame: 0,
            stats: Stats::default(),
            gpu: gpu.clone(),
            settings,
        }
    }

    pub fn gpu(&self) -> &Gpu {
        &self.gpu
    }

    pub fn stats(&self) -> &Stats {
        &self.stats
    }

    /// Envoie un modèle sur le GPU. La hiérarchie est construite au passage si elle manque.
    pub fn add_model(&mut self, model: &Model) -> Result<ModelId> {
        self.library.add(&self.gpu, model)
    }

    /// Nombre de points d'un modèle, zéro s'il a été retiré.
    pub fn model_dots(&self, model: ModelId) -> u32 {
        self.library.get(model).map_or(0, |entry| entry.dot_count)
    }

    pub fn remove_model(&mut self, model: ModelId) {
        self.library.remove(model);
    }

    /// Prépare un aspect pour des points libres.
    pub fn add_look(&mut self, material: &Material, shape: Shape, opacity: f32) -> Result<Look> {
        let surface = self.library.describe(material, shape.id(), opacity, &[], None);
        let span = self.library.surfaces.reserve(&self.gpu, 1)?;
        self.library.surfaces.write(&self.gpu, span.first, &[surface]);
        Ok(Look(span.first))
    }

    /// Oublie l'image précédente, à appeler quand la caméra change brusquement de place.
    pub fn cut(&mut self) {
        self.past = None;
    }

    pub fn render(&mut self, scene: &Scene, output: &wgpu::TextureView, size: (u32, u32)) {
        let size = (size.0.max(1), size.1.max(1));
        let gpu = self.gpu.clone();
        if self.targets.as_ref().is_none_or(|targets| targets.size != size) {
            self.targets = Some(Targets::new(&gpu, size, &self.pyramids));
            self.past = None;
        }
        let Some(targets) = &mut self.targets else {
            return;
        };

        let eye = scene.camera.position;
        let smooth = self.settings.smoothing != Smoothing::Off;
        let now = Moment {
            camera: scene.camera,
            size: Vec2::new(size.0 as f32, size.1 as f32),
            jitter: if smooth { jitter(self.frame) } else { Vec2::ZERO },
            time: scene.time,
        };
        if self.past.is_none() {
            targets.history.depth = 0;
        }
        let past = self.past.unwrap_or(now);
        let view = ViewUniform::new(&now, &past, self.settings.spacing, self.frame, smooth);
        let lens = Lens::new(&view, eye, past.camera.position);
        let selection = Selection::new(&self.library, &scene.instances, &lens);
        let loose: Vec<GpuLoose> = scene.dots.iter().map(|dot| pack_loose(dot, eye)).collect();
        let usable = self.settings.occlusion && self.past.is_some();
        let pyramid = if usable { targets.pyramid.size } else { (0, 0) };
        self.main.upload(&gpu, &self.raster, &view, &selection, &loose, pyramid);
        self.raster.bind_world(&gpu, &self.library);
        if self.shadows.side != self.settings.shadow_size {
            self.shadows = Shadows::new(&gpu, self.settings.shadow_size);
        }
        let distance = self.settings.shadow_distance;
        self.shadows.plan(&gpu, &self.raster, &self.library, scene, now.size, distance);
        let cascades = self.shadows.uniforms(eye);
        self.ambiance.update(&gpu, &scene.environment, &scene.lamps, eye, cascades);

        let mut recorder = Recorder::new(&gpu, &mut self.profiler);
        self.shadows.draw(&mut recorder, &self.raster, &self.library, &targets.pyramid.blank);
        let pyramid = &targets.pyramid.whole;
        self.raster.sort(&mut recorder, "tri", &self.library, &self.main, pyramid);
        {
            let clear = wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT);
            let buffers = [
                &targets.albedo,
                &targets.normal,
                &targets.surface,
                &targets.velocity,
                &targets.exact,
            ];
            let depth = wgpu::RenderPassDepthStencilAttachment {
                view: &targets.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            };
            let colors = buffers.map(|view| attach(view, clear));
            let mut pass = recorder.render("points", &colors, Some(depth));
            self.raster.draw(&mut pass, &self.main);
        }
        self.post.fill_holes(&mut recorder, &self.main, targets);
        self.pyramids.build(&mut recorder.compute("pyramide"), &targets.pyramid);
        self.post.shade(
            &mut recorder,
            &self.main,
            targets,
            &self.ambiance,
            &self.shadows,
            &scene.grade,
        );
        let smoothing = self.settings.smoothing;
        self.post.finish(
            &mut recorder,
            &self.main,
            targets,
            smoothing,
            scene.grade.bloom > 0.0,
            output,
        );
        recorder.submit();

        self.stats = Stats {
            loaded: self.library.dot_count(),
            selected: selection.dots + loose.len() as u64,
            nodes: selection.draws.len() as u32,
            passes: self.profiler.latest().to_vec(),
        };
        self.past = Some(now);
        self.frame = self.frame.wrapping_add(1);
    }
}

pub(crate) fn pack_loose(dot: &FreeDot, origin: DVec3) -> GpuLoose {
    let [r, g, b] = dot.color;
    let position = (dot.position - origin).as_vec3();
    GpuLoose {
        position: position.into(),
        radius: dot.size * 0.5,
        velocity: dot.velocity.into(),
        color: [r, g, b, 255],
        normal: pack_normal(dot.normal.map(Into::into)).into(),
        surface: dot.look.0,
        seed: 0,
        unused: 0,
    }
}

/// Décalage de l'image, en pixels, tiré de la suite de Halton : seize positions bien réparties
/// dans le pixel.
fn jitter(frame: u32) -> Vec2 {
    let halton = |base: u32| {
        let (mut index, mut scale, mut value) = (frame % 16 + 1, 1.0, 0.0);
        while index > 0 {
            scale /= base as f32;
            value += scale * (index % base) as f32;
            index /= base;
        }
        value - 0.5
    };
    Vec2::new(halton(2), halton(3))
}
