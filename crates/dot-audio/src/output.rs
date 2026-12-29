use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    BufferSize, Device, Error, ErrorKind, FromSample, I24, SampleFormat, SizedSample, Stream,
    StreamConfig, SupportedBufferSize,
};

use crate::mixer::Mixer;

/// Retard visé entre le jeu et l'oreille, en fraction de seconde.
const LATENCY: u32 = 80;

/// Flux vers les haut-parleurs, ouvert tant que cette valeur existe.
pub(crate) struct Output {
    stream: Stream,
    lost: Arc<AtomicBool>,
}

impl Output {
    /// Prépare les haut-parleurs, sans rien jouer avant `start`.
    pub fn open(mixer: &Arc<Mutex<Mixer>>) -> Result<Self, Error> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or_else(|| Error::from(ErrorKind::DeviceNotAvailable))?;
        let supported = device.default_output_config()?;
        let mut config: StreamConfig = supported.into();
        mixer.lock().unwrap_or_else(PoisonError::into_inner).set_rate(config.sample_rate);
        if let SupportedBufferSize::Range { min, max } = supported.buffer_size()
            && min <= max
        {
            let size = (config.sample_rate / LATENCY).next_power_of_two();
            config.buffer_size = BufferSize::Fixed(size.clamp(*min, *max));
        }
        let open = |config| match supported.sample_format() {
            SampleFormat::I8 => connect::<i8>(&device, config, mixer),
            SampleFormat::I16 => connect::<i16>(&device, config, mixer),
            SampleFormat::I24 => connect::<I24>(&device, config, mixer),
            SampleFormat::I32 => connect::<i32>(&device, config, mixer),
            SampleFormat::U8 => connect::<u8>(&device, config, mixer),
            SampleFormat::U16 => connect::<u16>(&device, config, mixer),
            SampleFormat::U32 => connect::<u32>(&device, config, mixer),
            SampleFormat::F32 => connect::<f32>(&device, config, mixer),
            SampleFormat::F64 => connect::<f64>(&device, config, mixer),
            _ => Err(ErrorKind::UnsupportedConfig.into()),
        };
        // Certains pilotes annoncent des tailles qu'ils refusent ensuite.
        open(config).or_else(|_| open(StreamConfig { buffer_size: BufferSize::Default, ..config }))
    }

    pub fn start(self) -> Result<Self, Error> {
        self.stream.play()?;
        Ok(self)
    }

    /// Vrai quand les haut-parleurs ont été débranchés.
    pub fn is_lost(&self) -> bool {
        self.lost.load(Ordering::Relaxed)
    }
}

fn connect<T: SizedSample + FromSample<f32>>(
    device: &Device,
    config: StreamConfig,
    mixer: &Arc<Mutex<Mixer>>,
) -> Result<Output, Error> {
    let lost = Arc::new(AtomicBool::new(false));
    let (mixer, flag) = (mixer.clone(), lost.clone());
    let channels = usize::from(config.channels);
    let mut heard: Vec<f32> = Vec::new();
    let fill = move |output: &mut [T], _: &cpal::OutputCallbackInfo| {
        heard.clear();
        heard.resize(output.len(), 0.0);
        // Le jeu ne tient ce verrou que pendant un changement de sortie.
        if let Ok(mut mixer) = mixer.try_lock() {
            mixer.render(&mut heard, channels);
        }
        for (sample, value) in output.iter_mut().zip(&heard) {
            *sample = T::from_sample(*value);
        }
    };
    let complain = move |error: Error| match error.kind() {
        ErrorKind::DeviceChanged | ErrorKind::Xrun | ErrorKind::RealtimeDenied => {
            log::debug!("son : {error}");
        }
        _ => {
            log::warn!("son interrompu : {error}");
            flag.store(true, Ordering::Relaxed);
        }
    };
    let stream = device.build_output_stream(config, fill, complain, None)?;
    Ok(Output { stream, lost })
}
