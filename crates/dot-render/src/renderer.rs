use dot_core::pack::pack_normal;
use dot_format::{Material, Model, Shape};
use glam::{DVec3, Vec2};

use crate::environment::Ambiance;
use crate::governor::Governor;
use crate::gpu::{Gpu, Result};
use crate::library::{Library, Prepared};
use crate::openness::Openness;
use crate::overlay::Overlay;
use crate::post::Post;
use crate::profile::{Profiler, Recorder, attach};
use crate::raster::{GpuLoose, Raster, ViewBuffers};
use crate::scene::{FreeDot, Look, ModelId, Scene};
use crate::select::{Lens, Selection};
use crate::shadows::Shadows;
use crate::targets::{PyramidBuilder, Targets};
use crate::view::{Moment, VIEW_PAST, ViewUniform};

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
    /// Temps de calcul visé sur le GPU pour chaque image, en millisecondes. Au-delà, les points
    /// s'écartent et grossissent jusqu'à le tenir, puis se resserrent dès qu'il reste de la marge.
    /// Zéro pour ne jamais y toucher et obtenir deux fois la même image.
    pub gpu_budget: f32,
    /// Points dessinés au plus par image et par mode de tracé.
    pub max_visible: u32,
    /// Écarte les nœuds cachés derrière d'autres points.
    pub occlusion: bool,
    /// Trace les points de la taille d'un pixel dans un shader de calcul, si le GPU sait le faire.
    /// L'image est la même, plus vite. Fixé à la création.
    pub compute_raster: bool,
    /// Écart visé entre les points de détail générés de près, en pixels. Zéro les désactive.
    pub detail: f32,
    /// Points de détail affichés au plus par image. Leur mémoire est réservée d'avance.
    pub max_detail: u32,
    /// Points de détail calculés au plus par image : ils sont ensuite gardés, et ceux qui manquent
    /// arrivent aux images suivantes.
    pub detail_budget: u32,
    /// Carrés le long du côté d'une face de cube, au plus : 4, 8, 16 ou 32.
    pub cube_grain: u32,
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
            gpu_budget: 0.0,
            max_visible: 6_000_000,
            occlusion: true,
            compute_raster: true,
            detail: 2.5,
            max_detail: 1 << 20,
            detail_budget: 1 << 17,
            cube_grain: 16,
            smoothing: Smoothing::Temporal,
            shadow_distance: 160.0,
            shadow_size: 2048,
        }
    }
}

/// Mesures d'une image récente. Celles du GPU ont quelques images de retard.
#[derive(Clone, Debug, Default)]
pub struct Stats {
    /// Points présents sur le GPU, toutes instances confondues.
    pub loaded: u64,
    /// Points retenus par le niveau de détail avant masquage.
    pub selected: u64,
    pub nodes: u32,
    /// Points réellement dessinés, détails compris.
    pub drawn: u32,
    /// Parmi eux, ceux que `Settings::compute_raster` a tracés par calcul.
    pub computed: u32,
    /// Points de détail tirés des règles de matière.
    pub detail: u32,
    /// Points dont les détails ne sont pas encore prêts.
    pub missing: u32,
    /// Écart ajouté entre les points pour tenir `Settings::gpu_budget`, un s'il est à l'aise.
    pub ease: f32,
    /// Durée de chaque passe sur le GPU, en millisecondes.
    pub passes: Vec<(&'static str, f32)>,
}

impl Stats {
    pub fn gpu_time(&self) -> f32 {
        self.passes.iter().map(|(_, time)| time).sum()
    }

    fn update(&mut self, profiler: &Profiler) {
        let tally = profiler.tally();
        self.drawn = tally.drawn;
        self.computed = tally.computed;
        self.detail = tally.detail;
        self.missing = tally.missing;
        self.passes.clear();
        self.passes.extend_from_slice(profiler.latest());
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
    overlay: Overlay,
    profiler: Profiler,
    governor: Governor,
    past: Option<Moment>,
    frame: u32,
    stats: Stats,
}

impl Renderer {
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat, settings: Settings) -> Self {
        Self {
            library: Library::new(gpu),
            raster: Raster::new(gpu, &settings),
            pyramids: PyramidBuilder::new(gpu),
            targets: None,
            main: ViewBuffers::new(gpu),
            post: Post::new(gpu, format),
            ambiance: Ambiance::new(gpu),
            shadows: Shadows::new(gpu, settings.shadow_size),
            overlay: Overlay::new(gpu, format),
            profiler: Profiler::new(gpu),
            governor: Governor::default(),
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

    /// Attend la fin de l'image en cours sur le GPU et rend ses mesures exactes.
    pub fn measure(&mut self) -> &Stats {
        self.gpu.wait();
        self.profiler.gather();
        self.stats.update(&self.profiler);
        &self.stats
    }

    /// Calcule tous les détails de cette vue, pour une image de référence, puis oublie ces images
    /// de préparation. Rend faux s'il en manque encore après `limit` images.
    pub fn prepare(
        &mut self,
        scene: &Scene,
        output: &wgpu::TextureView,
        size: (u32, u32),
        limit: u32,
    ) -> bool {
        let is_ready = (0..limit).any(|_| {
            self.render(scene, output, size);
            self.measure().missing == 0
        });
        self.cut();
        is_ready
    }

    /// Envoie un modèle sur le GPU. La hiérarchie est construite au passage si elle manque.
    pub fn add_model(&mut self, model: &Model) -> Result<ModelId> {
        self.add_prepared(&Prepared::new(model)?)
    }

    /// Envoie sur le GPU un modèle préparé d'avance, sur un autre fil par exemple.
    pub fn add_prepared(&mut self, prepared: &Prepared) -> Result<ModelId> {
        self.library.add(&self.gpu, prepared)
    }

    /// Nombre de points d'un modèle, zéro s'il a été retiré.
    pub fn model_dots(&self, model: ModelId) -> u32 {
        self.library.get(model).map_or(0, |entry| entry.dot_count)
    }

    /// Assombrit les endroits d'où l'on voit mal le ciel, ou n'en tient plus compte. La boîte reste
    /// en place jusqu'à la suivante.
    pub fn set_openness(&mut self, openness: Option<&Openness>) -> Result<()> {
        self.ambiance.openness.set(&self.gpu, openness)
    }

    pub fn remove_model(&mut self, model: ModelId) {
        self.library.remove(model);
    }

    /// Prépare un aspect pour des points libres.
    pub fn add_look(&mut self, material: &Material, shape: Shape, opacity: f32) -> Result<Look> {
        let surface =
            self.library.describe(material, shape.id(), opacity, &[], None, Default::default());
        let span = self.library.surfaces.reserve(&self.gpu, 1)?;
        self.library.surfaces.write(&self.gpu, span.first, &[surface]);
        Ok(Look(span.first))
    }

    /// Attend la fin des préparations menées en tâche de fond, pour une image de référence ou une
    /// mesure. Le rendu est correct sans cela, seulement un peu moins rapide.
    pub fn finish_loading(&mut self) {
        self.raster.finish(&self.gpu, &self.library);
    }

    /// Oublie l'image précédente, à appeler quand la caméra change brusquement de place.
    pub fn cut(&mut self) {
        self.past = None;
    }

    /// Écart à ajouter entre les points, d'après ce que les images récentes ont coûté.
    fn govern(&mut self) -> f32 {
        if self.settings.gpu_budget <= 0.0 {
            self.governor = Governor::default();
            return 1.0;
        }
        let (measured, latest) = self.profiler.frames();
        let time = self.stats.gpu_time() / self.settings.gpu_budget;
        // Une liste trop courte laisserait des trous.
        let room = self.profiler.tally().listed as f32 / self.settings.max_visible.max(1) as f32;
        self.governor.learn(measured, latest, time.max(room));
        self.governor.ease()
    }

    pub fn render(&mut self, scene: &Scene, output: &wgpu::TextureView, size: (u32, u32)) {
        let size = (size.0.max(1), size.1.max(1));
        let gpu = self.gpu.clone();
        let ease = self.govern();
        if self.targets.as_ref().is_none_or(|targets| targets.size != size) {
            self.targets = Some(Targets::new(&gpu, size, &self.pyramids, self.raster.has_specks()));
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
        let spacing = self.settings.spacing * ease;
        let mut view = ViewUniform::new(&now, &past, spacing, self.frame, smooth);
        view.detail = self.settings.detail;
        view.grain = self.settings.cube_grain.min(32);
        if smooth && targets.history.depth > 0 {
            view.flags |= VIEW_PAST;
        }
        let view = view.blow(&scene.environment.wind, eye);
        self.raster.refresh_detail(&gpu, &self.library);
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
        self.shadows.plan(&gpu, &self.raster, &self.library, scene, now.size, (distance, ease));
        let cascades = self.shadows.uniforms(eye);
        self.ambiance.update(&gpu, &scene.environment, &scene.lamps, eye, &view, cascades);
        let elapsed = (self.past.is_some()).then_some(view.time - view.past_time);
        self.post.expose(&gpu, &scene.grade, &self.ambiance, elapsed);

        let mut recorder = Recorder::new(&gpu, &mut self.profiler);
        self.shadows.draw(&mut recorder, &self.raster, &self.library, &targets.pyramid.blank);
        let pyramid = &targets.pyramid.whole;
        let specks = targets.specks.as_ref();
        self.raster.sort(&mut recorder, "tri", &self.library, &self.main, pyramid, specks);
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
            self.raster.draw(&gpu, &mut pass, &self.main, specks);
        }
        self.post.fill_holes(&mut recorder, &self.main, targets);
        self.pyramids.build(&mut recorder.compute("pyramide"), &targets.pyramid);
        self.post.shade(&mut recorder, &self.main, targets, &self.ambiance, &self.shadows);
        let smoothing = self.settings.smoothing;
        self.post.finish(&mut recorder, &self.main, targets, smoothing, output);
        self.overlay.draw(&mut recorder, &self.library.shapes, &scene.marks, output, now.size);
        recorder.submit(self.raster.counters());

        self.stats.loaded = self.library.dot_count();
        self.stats.selected = selection.dots + loose.len() as u64;
        self.stats.nodes = selection.draws.len() as u32;
        self.stats.ease = ease;
        self.stats.update(&self.profiler);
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
        light: 0,
        flat_normal: 0,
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
