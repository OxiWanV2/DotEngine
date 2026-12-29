use wgpu::{
    BindGroupLayoutEntry, BindingResource, BindingType, BufferBindingType, ShaderStages,
    StorageTextureAccess, TextureFormat, TextureSampleType, TextureViewDimension,
};

/// Nature d'une ressource liée à un shader.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Slot {
    Uniform,
    Read,
    Write,
    /// Texture lue sans filtrage.
    Texel,
    Filtered,
    FilteredArray,
    FilteredVolume,
    Integer,
    DepthArray,
    Canvas(TextureFormat),
    Sampler,
    /// Compare une profondeur au lieu de la lire.
    Comparison,
}

impl Slot {
    fn binding(self) -> BindingType {
        let buffer =
            |ty| BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None };
        let texture = |sample_type, view_dimension| BindingType::Texture {
            sample_type,
            view_dimension,
            multisampled: false,
        };
        let float = |filterable| TextureSampleType::Float { filterable };
        match self {
            Slot::Uniform => buffer(BufferBindingType::Uniform),
            Slot::Read => buffer(BufferBindingType::Storage { read_only: true }),
            Slot::Write => buffer(BufferBindingType::Storage { read_only: false }),
            Slot::Texel => texture(float(false), TextureViewDimension::D2),
            Slot::Filtered => texture(float(true), TextureViewDimension::D2),
            Slot::Integer => texture(TextureSampleType::Uint, TextureViewDimension::D2),
            Slot::FilteredArray => texture(float(true), TextureViewDimension::D2Array),
            Slot::FilteredVolume => texture(float(true), TextureViewDimension::D3),
            Slot::DepthArray => texture(TextureSampleType::Depth, TextureViewDimension::D2Array),
            Slot::Canvas(format) => BindingType::StorageTexture {
                access: StorageTextureAccess::WriteOnly,
                format,
                view_dimension: TextureViewDimension::D2,
            },
            Slot::Comparison => BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
            Slot::Sampler => BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        }
    }
}

pub(crate) const COMPUTE: ShaderStages = ShaderStages::COMPUTE;
pub(crate) const DRAW: ShaderStages = ShaderStages::VERTEX_FRAGMENT;

pub(crate) fn layout(
    device: &wgpu::Device,
    label: &str,
    visibility: ShaderStages,
    slots: &[Slot],
) -> wgpu::BindGroupLayout {
    let entries: Vec<_> = slots
        .iter()
        .enumerate()
        .map(|(binding, slot)| BindGroupLayoutEntry {
            binding: binding as u32,
            visibility,
            ty: slot.binding(),
            count: None,
        })
        .collect();
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries: &entries,
    })
}

pub(crate) fn group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    resources: &[BindingResource<'_>],
) -> wgpu::BindGroup {
    let entries: Vec<_> = resources
        .iter()
        .enumerate()
        .map(|(binding, resource)| wgpu::BindGroupEntry {
            binding: binding as u32,
            resource: resource.clone(),
        })
        .collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout, entries: &entries })
}

pub(crate) fn view(view: &wgpu::TextureView) -> BindingResource<'_> {
    BindingResource::TextureView(view)
}

pub(crate) fn shader(device: &wgpu::Device, label: &str, parts: &[&str]) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(parts.concat().into()),
    })
}

pub(crate) fn pipeline_layout(
    device: &wgpu::Device,
    groups: &[&wgpu::BindGroupLayout],
) -> wgpu::PipelineLayout {
    let groups: Vec<_> = groups.iter().map(|group| Some(*group)).collect();
    device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &groups,
        immediate_size: 0,
    })
}

pub(crate) fn compute(
    device: &wgpu::Device,
    groups: &[&wgpu::BindGroupLayout],
    module: &wgpu::ShaderModule,
    entry: &str,
) -> wgpu::ComputePipeline {
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(entry),
        layout: Some(&pipeline_layout(device, groups)),
        module,
        entry_point: Some(entry),
        compilation_options: Default::default(),
        cache: None,
    })
}

/// Pipeline de dessin sans tampon de sommets : tout est lu dans des tampons de stockage.
pub(crate) struct Paint<'a> {
    pub module: &'a wgpu::ShaderModule,
    pub vertex: &'a str,
    pub fragment: Option<&'a str>,
    pub targets: &'a [Option<wgpu::ColorTargetState>],
    pub depth: Option<wgpu::DepthStencilState>,
    pub topology: wgpu::PrimitiveTopology,
}

impl Paint<'_> {
    pub fn build(
        &self,
        device: &wgpu::Device,
        groups: &[&wgpu::BindGroupLayout],
    ) -> wgpu::RenderPipeline {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(self.vertex),
            layout: Some(&pipeline_layout(device, groups)),
            vertex: wgpu::VertexState {
                module: self.module,
                entry_point: Some(self.vertex),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState { topology: self.topology, ..Default::default() },
            depth_stencil: self.depth.clone(),
            multisample: Default::default(),
            fragment: self.fragment.map(|entry| wgpu::FragmentState {
                module: self.module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                targets: self.targets,
            }),
            multiview_mask: None,
            cache: None,
        })
    }
}

pub(crate) fn opaque(format: TextureFormat) -> Option<wgpu::ColorTargetState> {
    Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })
}

/// Profondeur inversée : le plus proche a la plus grande valeur.
pub(crate) fn nearest_wins() -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        format: TextureFormat::Depth32Float,
        depth_write_enabled: Some(true),
        depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
        stencil: Default::default(),
        bias: Default::default(),
    }
}
