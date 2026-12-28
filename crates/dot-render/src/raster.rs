use bytemuck::{Pod, Zeroable};
use wgpu::{BufferUsages, PrimitiveTopology, TextureFormat};

use crate::bind::{self, COMPUTE, DRAW, Paint, Slot};
use crate::gpu::Gpu;
use crate::heap::FrameBuffer;
use crate::library::Library;
use crate::profile::Recorder;
use crate::select::Selection;
use crate::view::ViewUniform;

const SCENE: &str = include_str!("shaders/scene.wgsl");
const DOTS: &str = include_str!("shaders/dots.wgsl");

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
    pub seed: u32,
    pub unused: u32,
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
    quads: wgpu::RenderPipeline,
    cubes: wgpu::RenderPipeline,
    quads_depth: wgpu::RenderPipeline,
    cubes_depth: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    lists: Lists,
    quad_list: wgpu::BindGroup,
    cube_list: wgpu::BindGroup,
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
    capacity: wgpu::Buffer,
    sort: wgpu::Buffer,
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
            capacity: uniform(gpu, 16),
            sort: uniform(gpu, 16),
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

        let quads = raster.lists.capacity;
        let write = |buffer, values: [u32; 4]| {
            gpu.queue.write_buffer(buffer, 0, bytemuck::cast_slice(&values));
        };
        write(&self.cull, [self.draw_count, selection.batches, pyramid.0, pyramid.1]);
        write(&self.capacity, [selection.batches, quads, quads, 0]);
        write(&self.sort, [self.loose_count, quads, 0, 0]);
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
    pub fn new(gpu: &Gpu, capacity: u32) -> Self {
        let device = &gpu.device;
        use PrimitiveTopology::{TriangleList, TriangleStrip};
        use Slot::*;
        let both = COMPUTE | DRAW;
        let world_layout =
            bind::layout(device, "monde", both, &[Read, Read, Read, FilteredArray, Sampler]);
        let view_layout = bind::layout(device, "vue", both, &[Uniform, Read, Read, Read, Read]);
        let cull_layout = bind::layout(
            device,
            "masquage",
            COMPUTE,
            &[Uniform, Read, Read, Read, Write, Write, Uniform, Texel],
        );
        let arguments_layout = bind::layout(device, "arguments", COMPUTE, &[Read, Write, Uniform]);
        let sort_layout = bind::layout(device, "tri", COMPUTE, &[Write, Write, Write, Uniform]);
        let list_layout = bind::layout(device, "liste", DRAW, &[Read]);

        let cull = bind::shader(device, "masquage", &[SCENE, include_str!("shaders/cull.wgsl")]);
        let arguments =
            bind::shader(device, "arguments", &[include_str!("shaders/arguments.wgsl")]);
        let classify =
            bind::shader(device, "tri", &[SCENE, DOTS, include_str!("shaders/classify.wgsl")]);
        let splat =
            bind::shader(device, "points", &[SCENE, DOTS, include_str!("shaders/splat.wgsl")]);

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
        let lists = Lists::new(gpu, capacity);
        let list = |buffer: &wgpu::Buffer| {
            bind::group(device, &list_layout, &[buffer.as_entire_binding()])
        };

        Self {
            cull: bind::compute(device, &[&cull_layout], &cull, "cull_draws"),
            prepare_classify: bind::compute(
                device,
                &[&arguments_layout],
                &arguments,
                "prepare_classify",
            ),
            prepare_draws: bind::compute(device, &[&arguments_layout], &arguments, "prepare_draws"),
            classify: bind::compute(device, &sort_groups, &classify, "classify"),
            classify_loose: bind::compute(device, &sort_groups, &classify, "classify_loose"),
            quads: paint("quad", "paint", TriangleStrip, &targets),
            cubes: paint("cube", "paint_cube", TriangleList, &targets),
            quads_depth: paint("quad_shadow", "paint_shadow", TriangleStrip, &[]),
            cubes_depth: paint("cube_shadow", "paint_shadow", TriangleList, &[]),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("polices"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            quad_list: list(&lists.quads),
            cube_list: list(&lists.cubes),
            lists,
            world: None,
            world_layout,
            view_layout,
            cull_layout,
            arguments_layout,
            sort_layout,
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
            ],
        ));
    }

    /// Écarte les nœuds masqués puis répartit les points visibles par mode de tracé.
    pub fn sort(
        &self,
        recorder: &mut Recorder<'_>,
        label: &'static str,
        library: &Library,
        view: &ViewBuffers,
        pyramid: &wgpu::TextureView,
    ) {
        let device = &recorder.gpu.device;
        let lists = &self.lists;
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
                view.capacity.as_entire_binding(),
            ],
        );
        let sort = bind::group(
            device,
            &self.sort_layout,
            &[
                lists.counters.as_entire_binding(),
                lists.quads.as_entire_binding(),
                lists.cubes.as_entire_binding(),
                view.sort.as_entire_binding(),
            ],
        );

        recorder.encoder.clear_buffer(&lists.counters, 0, None);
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
        pass.set_pipeline(&self.prepare_draws);
        pass.set_bind_group(0, &arguments, &[]);
        pass.dispatch_workgroups(1, 1, 1);
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, view: &ViewBuffers) {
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
        pass.set_bind_group(2, &self.quad_list, &[]);
        pass.draw_indirect(&self.lists.arguments, 16);
        pass.set_pipeline(cubes);
        pass.set_bind_group(2, &self.cube_list, &[]);
        pass.draw_indirect(&self.lists.arguments, 32);
    }
}

impl Lists {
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
            counters: buffer("compteurs", 16, BufferUsages::COPY_DST | BufferUsages::COPY_SRC),
            arguments: buffer("arguments", 48, BufferUsages::INDIRECT | BufferUsages::COPY_SRC),
            capacity,
        }
    }
}
