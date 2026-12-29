use bytemuck::{Pod, Zeroable};
use wgpu::{BufferUsages, PrimitiveTopology, TextureFormat};

use crate::bind::{self, COMPUTE, DRAW, Paint, Slot};
use crate::detail::{self, Detail, DetailRoom};
use crate::gpu::Gpu;
use crate::heap::FrameBuffer;
use crate::library::Library;
use crate::profile::{COUNTERS, Recorder};
use crate::renderer::Settings;
use crate::select::Selection;
use crate::targets::speck_buffer;
use crate::view::ViewUniform;

pub(crate) const SCENE: &str = include_str!("shaders/scene.wgsl");
pub(crate) const DOTS: &str = include_str!("shaders/dots.wgsl");
pub(crate) const HIDDEN: &str = include_str!("shaders/hidden.wgsl");
pub(crate) const MOTION: &str = include_str!("shaders/motion.wgsl");
pub(crate) const CARD: &str = include_str!("shaders/card.wgsl");
pub(crate) const NO_SPLASH: &str = include_str!("shaders/no_splash.wgsl");
const SPLASH: &str = include_str!("shaders/splash.wgsl");
/// Début des arguments de chaque appel indirect.
const DRAW_QUADS: u64 = 16;
const DRAW_CUBES: u64 = 32;
const WISHES: u64 = 48;
const EVALUATE: u64 = 64;
const EXPAND: u64 = 80;

pub(crate) const ALBEDO: TextureFormat = TextureFormat::Rgba8UnormSrgb;
pub(crate) const NORMAL: TextureFormat = TextureFormat::Rgb10a2Unorm;
pub(crate) const SURFACE: TextureFormat = TextureFormat::Rgba8Unorm;
pub(crate) const VELOCITY: TextureFormat = TextureFormat::Rg16Float;
pub(crate) const DISTANCE: TextureFormat = TextureFormat::R32Float;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct GpuLoose {
    pub position: [f32; 3],
    pub radius: f32,
    pub velocity: [f32; 3],
    pub color: [u8; 4],
    pub normal: u32,
    pub surface: u32,
    pub light: u32,
    pub flat_normal: u32,
}

/// Points retenus et triés par le GPU, partagés par toutes les vues d'une image.
#[derive(Debug)]
struct Lists {
    quads: wgpu::Buffer,
    cubes: wgpu::Buffer,
    counters: wgpu::Buffer,
    arguments: wgpu::Buffer,
    capacity: u32,
}

/// Transforme des nœuds choisis en points dessinés, pour n'importe quelle vue.
#[derive(Debug)]
pub(crate) struct Raster {
    world_layout: wgpu::BindGroupLayout,
    view_layout: wgpu::BindGroupLayout,
    cull_layout: wgpu::BindGroupLayout,
    arguments_layout: wgpu::BindGroupLayout,
    sort_layout: wgpu::BindGroupLayout,
    cull: wgpu::ComputePipeline,
    prepare_classify: wgpu::ComputePipeline,
    prepare_draws: wgpu::ComputePipeline,
    classify: wgpu::ComputePipeline,
    classify_loose: wgpu::ComputePipeline,
    prepare_detail: wgpu::ComputePipeline,
    prepare_evaluate: wgpu::ComputePipeline,
    detail: Detail,
    quads: wgpu::RenderPipeline,
    cubes: wgpu::RenderPipeline,
    quads_depth: wgpu::RenderPipeline,
    cubes_depth: wgpu::RenderPipeline,
    /// Étale sur l'image les petits points tracés par calcul.
    reveal: Option<wgpu::RenderPipeline>,
    /// Tient la place des petits points pour une vue qui n'en trace pas.
    no_specks: wgpu::Buffer,
    sampler: wgpu::Sampler,
    lists: Lists,
    /// Vignettes, puis cubes.
    list_groups: [wgpu::BindGroup; 2],
    list_layout: wgpu::BindGroupLayout,
    world: Option<wgpu::BindGroup>,
}

/// Tampons d'une vue : caméra principale ou source d'ombre.
#[derive(Debug)]
pub(crate) struct ViewBuffers {
    pub uniform: wgpu::Buffer,
    instances: FrameBuffer,
    draws: FrameBuffer,
    batches: FrameBuffer,
    loose: FrameBuffer,
    cull: wgpu::Buffer,
    room: wgpu::Buffer,
    sort: wgpu::Buffer,
    detailed: bool,
    draw_count: u32,
    loose_count: u32,
    group: Option<wgpu::BindGroup>,
}

fn uniform(gpu: &Gpu, size: usize) -> wgpu::Buffer {
    gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("réglages"),
        size: size as u64,
        usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl ViewBuffers {
    pub fn new(gpu: &Gpu) -> Self {
        Self {
            uniform: uniform(gpu, size_of::<ViewUniform>()),
            instances: FrameBuffer::new(gpu, "instances"),
            draws: FrameBuffer::new(gpu, "nœuds choisis"),
            batches: FrameBuffer::new(gpu, "lots"),
            loose: FrameBuffer::new(gpu, "points libres"),
            cull: uniform(gpu, 16),
            room: uniform(gpu, 32),
            sort: uniform(gpu, 32),
            detailed: false,
            draw_count: 0,
            loose_count: 0,
            group: None,
        }
    }

    pub fn upload(
        &mut self,
        gpu: &Gpu,
        raster: &Raster,
        view: &ViewUniform,
        selection: &Selection,
        loose: &[GpuLoose],
        pyramid: (u32, u32),
    ) {
        gpu.queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(view));
        self.instances.write(gpu, &selection.instances);
        self.draws.write(gpu, &selection.draws);
        self.loose.write(gpu, loose);
        self.batches.fit(gpu, u64::from(selection.batches) * 8);
        self.draw_count = selection.draws.len() as u32;
        self.loose_count = loose.len() as u32;

        self.detailed = view.detail > 0.0;

        let dots = raster.lists.capacity;
        let DetailRoom { dots: detail, packs, wishes, budget, kept } = raster.detail.store.room;
        let write = |buffer, values: &[u32]| {
            gpu.queue.write_buffer(buffer, 0, bytemuck::cast_slice(values));
        };
        write(&self.cull, &[self.draw_count, selection.batches, pyramid.0, pyramid.1]);
        let comfort = detail / 10 * 9;
        write(&self.room, &[selection.batches, dots, packs, wishes, budget, comfort, kept]);
        let usable = u32::from(pyramid.0 > 0);
        write(&self.sort, &[self.loose_count, dots, detail, packs, wishes, budget, usable]);
        self.group = Some(bind::group(
            &gpu.device,
            &raster.view_layout,
            &[
                self.uniform.as_entire_binding(),
                self.instances.buffer.as_entire_binding(),
                self.draws.buffer.as_entire_binding(),
                self.batches.buffer.as_entire_binding(),
                self.loose.buffer.as_entire_binding(),
            ],
        ));
    }
}

impl Raster {
    pub fn new(gpu: &Gpu, settings: &Settings) -> Self {
        let device = &gpu.device;
        use PrimitiveTopology::TriangleStrip;
        use Slot::*;
        let both = COMPUTE | DRAW;
        let world_layout =
            bind::layout(device, "monde", both, &[Read, Read, Read, FilteredArray, Sampler, Read]);
        let view_layout = bind::layout(device, "vue", both, &[Uniform, Read, Read, Read, Read]);
        let cull_layout = bind::layout(
            device,
            "masquage",
            COMPUTE,
            &[Uniform, Read, Read, Read, Write, Write, Uniform, Texel],
        );
        let arguments_layout =
            bind::layout(device, "arguments", COMPUTE, &[Write, Write, Uniform, Write]);
        let has_specks = settings.compute_raster && gpu.can_splash();
        let mut sort_slots = vec![Write, Write, Write, Uniform, Write, Write, Write, Write, Texel];
        sort_slots.extend(has_specks.then_some(Write));
        let sort_layout = bind::layout(device, "tri", COMPUTE, &sort_slots);
        let list_layout = bind::layout(device, "liste", DRAW, &[Read, Read]);

        let cull =
            bind::shader(device, "masquage", &[SCENE, HIDDEN, include_str!("shaders/cull.wgsl")]);
        let arguments =
            bind::shader(device, "arguments", &[include_str!("shaders/arguments.wgsl")]);
        let no_rule = dot_material::wgsl_translation(std::iter::empty());
        let splash = if has_specks { SPLASH } else { NO_SPLASH };
        let classify = detail::shader(gpu, splash, &no_rule);
        let splat = bind::shader(
            device,
            "points",
            &[SCENE, MOTION, DOTS, CARD, include_str!("shaders/splat.wgsl")],
        );

        let sort_groups = [&world_layout, &view_layout, &sort_layout];
        let targets = [ALBEDO, NORMAL, SURFACE, VELOCITY, DISTANCE].map(bind::opaque);
        let paint = |vertex, fragment, topology, targets: &[_]| {
            Paint {
                module: &splat,
                vertex,
                fragment: Some(fragment),
                targets,
                depth: Some(bind::nearest_wins()),
                topology,
            }
            .build(device, &[&world_layout, &view_layout, &list_layout])
        };
        let prepare = |entry| bind::compute(device, &[&arguments_layout], &arguments, entry);
        let detail = Detail::new(
            gpu,
            bind::pipeline_layout(device, &sort_groups),
            &classify,
            settings.max_detail,
            settings.detail_budget,
        );
        let lists = Lists::new(gpu, settings.max_visible);

        Self {
            cull: bind::compute(device, &[&cull_layout], &cull, "cull_draws"),
            prepare_classify: prepare("prepare_classify"),
            prepare_draws: prepare("prepare_draws"),
            classify: bind::compute(device, &sort_groups, &classify, "classify"),
            classify_loose: bind::compute(device, &sort_groups, &classify, "classify_loose"),
            prepare_detail: prepare("prepare_detail"),
            prepare_evaluate: prepare("prepare_evaluate"),
            quads: paint("quad", "paint", TriangleStrip, &targets),
            cubes: paint("cube", "paint_cube", TriangleStrip, &targets),
            quads_depth: paint("quad_shadow", "paint_shadow", TriangleStrip, &[]),
            cubes_depth: paint("cube_shadow", "paint_shadow", TriangleStrip, &[]),
            reveal: has_specks.then(|| paint("cover", "reveal", TriangleStrip, &targets)),
            no_specks: speck_buffer(gpu, (1, 1)),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("polices"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            list_groups: lists.groups(gpu, &list_layout, &detail),
            list_layout,
            detail,
            lists,
            world: None,
            world_layout,
            view_layout,
            cull_layout,
            arguments_layout,
            sort_layout,
        }
    }

    pub fn has_specks(&self) -> bool {
        self.reveal.is_some()
    }

    /// Attend que les règles de matière soient traduites.
    pub fn finish(&mut self, gpu: &Gpu, library: &Library) {
        self.refresh_detail(gpu, library);
        self.detail.finish();
    }

    /// Prend en compte les règles arrivées ou parties depuis la dernière image.
    pub fn refresh_detail(&mut self, gpu: &Gpu, library: &Library) {
        if self.detail.refresh(gpu, &library.rules) {
            self.list_groups = self.lists.groups(gpu, &self.list_layout, &self.detail);
        }
    }

    /// À appeler à chaque image : les tampons de la bibliothèque ont pu être agrandis.
    pub fn bind_world(&mut self, gpu: &Gpu, library: &Library) {
        self.world = Some(bind::group(
            &gpu.device,
            &self.world_layout,
            &[
                library.points.buffer.as_entire_binding(),
                library.nodes.buffer.as_entire_binding(),
                library.surfaces.buffer.as_entire_binding(),
                bind::view(&library.shapes.view),
                wgpu::BindingResource::Sampler(&self.sampler),
                library.rules.heap.buffer.as_entire_binding(),
            ],
        ));
    }

    /// Écarte les nœuds masqués puis répartit les points visibles par mode de tracé. Les plus petits
    /// sont tracés aussitôt dans `specks`.
    pub fn sort(
        &self,
        recorder: &mut Recorder<'_>,
        label: &'static str,
        library: &Library,
        view: &ViewBuffers,
        pyramid: &wgpu::TextureView,
        specks: Option<&wgpu::Buffer>,
    ) {
        let device = &recorder.gpu.device;
        let (lists, detail) = (&self.lists, &self.detail);
        let cull = bind::group(
            device,
            &self.cull_layout,
            &[
                view.uniform.as_entire_binding(),
                library.nodes.buffer.as_entire_binding(),
                view.instances.buffer.as_entire_binding(),
                view.draws.buffer.as_entire_binding(),
                view.batches.buffer.as_entire_binding(),
                lists.counters.as_entire_binding(),
                view.cull.as_entire_binding(),
                bind::view(pyramid),
            ],
        );
        let arguments = bind::group(
            device,
            &self.arguments_layout,
            &[
                lists.counters.as_entire_binding(),
                lists.arguments.as_entire_binding(),
                view.room.as_entire_binding(),
                detail.store.cache.as_entire_binding(),
            ],
        );
        let mut sorted = vec![
            lists.counters.as_entire_binding(),
            lists.quads.as_entire_binding(),
            lists.cubes.as_entire_binding(),
            view.sort.as_entire_binding(),
            detail.store.work.as_entire_binding(),
            detail.store.generated.as_entire_binding(),
            detail.store.cache.as_entire_binding(),
            detail.store.kept.as_entire_binding(),
            bind::view(pyramid),
        ];
        if self.has_specks() {
            sorted.push(specks.unwrap_or(&self.no_specks).as_entire_binding());
        }
        let sort = bind::group(device, &self.sort_layout, &sorted);

        recorder.encoder.clear_buffer(&lists.counters, 0, None);
        if let Some(specks) = specks {
            recorder.encoder.clear_buffer(specks, 0, None);
        }
        let mut pass = recorder.compute(label);
        pass.set_pipeline(&self.cull);
        pass.set_bind_group(0, &cull, &[]);
        pass.dispatch_workgroups(view.draw_count.div_ceil(64), 1, 1);
        pass.set_pipeline(&self.prepare_classify);
        pass.set_bind_group(0, &arguments, &[]);
        pass.dispatch_workgroups(1, 1, 1);

        pass.set_bind_group(0, &self.world, &[]);
        pass.set_bind_group(1, &view.group, &[]);
        pass.set_bind_group(2, &sort, &[]);
        pass.set_pipeline(&self.classify);
        pass.dispatch_workgroups_indirect(&lists.arguments, 0);
        if view.loose_count > 0 {
            let groups = view.loose_count.div_ceil(128);
            pass.set_pipeline(&self.classify_loose);
            pass.dispatch_workgroups(groups.min(256), groups.div_ceil(256), 1);
        }
        if view.detailed {
            pass.set_pipeline(&self.prepare_detail);
            pass.set_bind_group(0, &arguments, &[]);
            pass.dispatch_workgroups(1, 1, 1);
            pass.set_bind_group(0, &self.world, &[]);
            for step in [&detail.claim, &detail.admit] {
                pass.set_pipeline(step);
                pass.dispatch_workgroups_indirect(&lists.arguments, WISHES);
            }
            pass.set_pipeline(&self.prepare_evaluate);
            pass.set_bind_group(0, &arguments, &[]);
            pass.dispatch_workgroups(1, 1, 1);
            pass.set_bind_group(0, &self.world, &[]);
            for (step, place) in [(&detail.evaluate, EVALUATE), (&detail.expand, EXPAND)] {
                pass.set_pipeline(step);
                pass.dispatch_workgroups_indirect(&lists.arguments, place);
            }
        }
        pass.set_pipeline(&self.prepare_draws);
        pass.set_bind_group(0, &arguments, &[]);
        pass.dispatch_workgroups(1, 1, 1);
    }

    /// Compteurs de la dernière vue triée.
    pub fn counters(&self) -> &wgpu::Buffer {
        &self.lists.counters
    }

    pub fn draw(
        &self,
        gpu: &Gpu,
        pass: &mut wgpu::RenderPass<'_>,
        view: &ViewBuffers,
        specks: Option<&wgpu::Buffer>,
    ) {
        if let (Some(reveal), Some(specks)) = (&self.reveal, specks) {
            let generated = self.detail.store.generated.as_entire_binding();
            let resources = [specks.as_entire_binding(), generated];
            pass.set_bind_group(0, &self.world, &[]);
            pass.set_bind_group(1, &view.group, &[]);
            pass.set_bind_group(2, &bind::group(&gpu.device, &self.list_layout, &resources), &[]);
            pass.set_pipeline(reveal);
            pass.draw(0..3, 0..1);
        }
        self.draw_with(pass, view, &self.quads, &self.cubes);
    }

    /// Ne remplit que la profondeur, pour une carte d'ombre.
    pub fn draw_depth(&self, pass: &mut wgpu::RenderPass<'_>, view: &ViewBuffers) {
        self.draw_with(pass, view, &self.quads_depth, &self.cubes_depth);
    }

    fn draw_with(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        view: &ViewBuffers,
        quads: &wgpu::RenderPipeline,
        cubes: &wgpu::RenderPipeline,
    ) {
        pass.set_bind_group(0, &self.world, &[]);
        pass.set_bind_group(1, &view.group, &[]);
        pass.set_pipeline(quads);
        pass.set_bind_group(2, &self.list_groups[0], &[]);
        pass.draw_indirect(&self.lists.arguments, DRAW_QUADS);
        pass.set_pipeline(cubes);
        pass.set_bind_group(2, &self.list_groups[1], &[]);
        pass.draw_indirect(&self.lists.arguments, DRAW_CUBES);
    }
}

impl Lists {
    fn groups(
        &self,
        gpu: &Gpu,
        layout: &wgpu::BindGroupLayout,
        detail: &Detail,
    ) -> [wgpu::BindGroup; 2] {
        let generated = detail.store.generated.as_entire_binding();
        [&self.quads, &self.cubes].map(|list| {
            bind::group(&gpu.device, layout, &[list.as_entire_binding(), generated.clone()])
        })
    }

    fn new(gpu: &Gpu, capacity: u32) -> Self {
        let buffer = |label, size, usage| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: BufferUsages::STORAGE | usage,
                mapped_at_creation: false,
            })
        };
        let list = u64::from(capacity) * 4;
        Self {
            quads: buffer("vignettes", list, BufferUsages::empty()),
            cubes: buffer("cubes", list, BufferUsages::empty()),
            counters: buffer(
                "compteurs",
                COUNTERS,
                BufferUsages::COPY_DST | BufferUsages::COPY_SRC,
            ),
            arguments: buffer("arguments", 96, BufferUsages::INDIRECT | BufferUsages::COPY_SRC),
            capacity,
        }
    }
}
