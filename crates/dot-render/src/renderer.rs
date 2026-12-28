use dot_core::pack::pack_normal;
use dot_format::{Material, Model, Shape};
use glam::Vec2;
use wgpu::PrimitiveTopology;

use crate::bind::{self, DRAW, Paint, Slot};
use crate::gpu::{Gpu, Result};
use crate::library::Library;
use crate::profile::Profiler;
use crate::raster::{GpuLoose, Raster, ViewBuffers};
use crate::scene::{FreeDot, Look, ModelId, Scene};
use crate::select::{Lens, Selection};
use crate::targets::{PyramidBuilder, Targets};
use crate::view::{Moment, ViewUniform};

/// Réglages de qualité.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// Écart visé entre deux points voisins, en pixels.
    pub spacing: f32,
    /// Points dessinés au plus par image et par mode de tracé.
    pub max_visible: u32,
    /// Écarte les nœuds cachés derrière d'autres points.
    pub occlusion: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { spacing: 1.0, max_visible: 6_000_000, occlusion: true }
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
    shade_layout: wgpu::BindGroupLayout,
    shade: wgpu::RenderPipeline,
    profiler: Profiler,
    past: Option<Moment>,
    frame: u32,
    stats: Stats,
}

impl Renderer {
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat, settings: Settings) -> Self {
        let device = &gpu.device;
        let slots = [Slot::Uniform, Slot::Texel, Slot::Texel, Slot::Texel, Slot::Depth];
        let shade_layout = bind::layout(device, "éclairage", DRAW, &slots);
        let module = bind::shader(
            device,
            "éclairage",
            &[include_str!("shaders/scene.wgsl"), include_str!("shaders/shade.wgsl")],
        );
        let shade = Paint {
            module: &module,
            vertex: "fullscreen",
            fragment: Some("shade"),
            targets: &[bind::opaque(format)],
            depth: None,
            topology: PrimitiveTopology::TriangleList,
        }
        .build(device, &[&shade_layout]);

        Self {
            library: Library::new(gpu),
            raster: Raster::new(gpu, settings.max_visible),
            pyramids: PyramidBuilder::new(gpu),
            targets: None,
            main: ViewBuffers::new(gpu),
            shade_layout,
            shade,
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
        let Some(targets) = &self.targets else {
            return;
        };

        let now = Moment {
            camera: scene.camera,
            size: Vec2::new(size.0 as f32, size.1 as f32),
            jitter: Vec2::ZERO,
            time: scene.time,
        };
        let past = self.past.unwrap_or(now);
        let view = ViewUniform::new(&now, &past, self.settings.spacing, self.frame, false);
        let lens = Lens::new(&view, now.camera.position, past.camera.position);
        let selection = Selection::new(&self.library, &scene.instances, &lens);
        let loose: Vec<GpuLoose> = scene.dots.iter().map(|dot| pack_loose(dot, &now)).collect();
        let usable = self.settings.occlusion && self.past.is_some();
        let pyramid = if usable { targets.pyramid.size } else { (0, 0) };
        self.main.upload(&gpu, &self.raster, &view, &selection, &loose, pyramid);
        self.raster.bind_world(&gpu, &self.library);

        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        self.raster.sort(
            &gpu,
            &mut encoder,
            self.profiler.compute("tri"),
            &self.library,
            &self.main,
            &targets.pyramid.whole,
        );
        {
            let clear = |view| {
                Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("points"),
                color_attachments: &[
                    clear(&targets.albedo),
                    clear(&targets.normal),
                    clear(&targets.surface),
                    clear(&targets.velocity),
                ],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &targets.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: self.profiler.render("points"),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            self.raster.draw(&mut pass, &self.main);
        }
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("pyramide"),
                timestamp_writes: self.profiler.compute("pyramide"),
            });
            self.pyramids.build(&mut pass, &targets.pyramid);
        }
        {
            let group = bind::group(
                &gpu.device,
                &self.shade_layout,
                &[
                    self.main.uniform.as_entire_binding(),
                    bind::view(&targets.albedo),
                    bind::view(&targets.normal),
                    bind::view(&targets.surface),
                    bind::view(&targets.depth),
                ],
            );
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("éclairage"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: output,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                timestamp_writes: self.profiler.render("éclairage"),
                ..Default::default()
            });
            pass.set_pipeline(&self.shade);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }

        let slot = self.profiler.resolve(&mut encoder);
        gpu.queue.submit([encoder.finish()]);
        self.profiler.collect(slot);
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

fn pack_loose(dot: &FreeDot, now: &Moment) -> GpuLoose {
    let [r, g, b] = dot.color;
    let position = (dot.position - now.camera.position).as_vec3();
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
