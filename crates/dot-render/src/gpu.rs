use wgpu::{Features, Limits};

#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    #[error("aucun GPU compatible : {0}")]
    NoAdapter(#[from] wgpu::RequestAdapterError),
    #[error("le GPU a refusé l'ouverture : {0}")]
    NoDevice(#[from] wgpu::RequestDeviceError),
    #[error("le GPU « {name} » ne prend pas en charge : {missing}")]
    Unsupported { name: String, missing: &'static str },
    #[error("surface d'affichage inutilisable : {0}")]
    Surface(#[from] wgpu::CreateSurfaceError),
    #[error("mémoire du GPU insuffisante pour {0} points")]
    OutOfMemory(u64),
    #[error("carte d'ouverture impossible : {count} valeurs pour {size} cases")]
    Openness { size: glam::UVec3, count: usize },
    #[error(transparent)]
    Material(#[from] dot_material::MaterialError),
    #[error("lecture de l'image rendue impossible : {0}")]
    Capture(String),
    #[error("écriture de l'image impossible : {0}")]
    Png(#[from] png::EncodingError),
    #[error("accès au fichier impossible : {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, RenderError>;

/// Accès au GPU, partagé par le moteur, l'éditeur et les outils sans fenêtre.
#[derive(Clone, Debug)]
pub struct Gpu {
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

/// Tampons lus et écrits par la passe la plus gourmande, le tri des détails.
const STORAGE_BUFFERS: u32 = 15;
const WIDE_ATOMICS: Features = Features::SHADER_INT64.union(Features::SHADER_INT64_ATOMIC_MIN_MAX);
const OPTIONAL: Features = Features::TIMESTAMP_QUERY.union(WIDE_ATOMICS);

impl Gpu {
    pub fn headless() -> Result<Self> {
        let descriptor = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
        Self::open(&wgpu::Instance::new(descriptor), None)
    }

    pub fn open(
        instance: &wgpu::Instance,
        surface: Option<&wgpu::Surface<'static>>,
    ) -> Result<Self> {
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: surface,
            ..Default::default()
        }))?;
        let info = adapter.get_info();
        let unsupported = |missing| RenderError::Unsupported { name: info.name.clone(), missing };
        let flags = adapter.get_downlevel_capabilities().flags;
        if !flags.contains(
            wgpu::DownlevelFlags::COMPUTE_SHADERS | wgpu::DownlevelFlags::INDIRECT_EXECUTION,
        ) {
            return Err(unsupported("calcul sur GPU"));
        }
        if !flags.contains(wgpu::DownlevelFlags::VERTEX_STORAGE) {
            return Err(unsupported("tampons de stockage dans les vertex shaders"));
        }
        if adapter.limits().max_storage_buffers_per_shader_stage < STORAGE_BUFFERS {
            return Err(unsupported("quinze tampons de stockage par étape de calcul"));
        }

        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("DotEngine"),
                required_features: adapter.features() & OPTIONAL,
                required_limits: Limits { ..adapter.limits() },
                memory_hints: wgpu::MemoryHints::Performance,
                ..Default::default()
            }))?;
        log::info!("GPU : {} ({:?})", info.name, info.backend);
        Ok(Self { adapter, device, queue })
    }

    pub fn name(&self) -> String {
        self.adapter.get_info().name
    }

    /// Vrai si un shader de calcul peut départager les points d'un même pixel.
    pub(crate) fn can_splash(&self) -> bool {
        let buffers = self.device.limits().max_storage_buffers_per_shader_stage;
        self.device.features().contains(WIDE_ATOMICS) && buffers > STORAGE_BUFFERS
    }

    pub fn wait(&self) {
        if let Err(error) = self.device.poll(wgpu::PollType::wait_indefinitely()) {
            log::error!("attente du GPU interrompue : {error}");
        }
    }
}
