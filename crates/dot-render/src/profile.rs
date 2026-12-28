use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::gpu::Gpu;

const SPANS: u32 = 48;
const BYTES: u64 = SPANS as u64 * 16;
const FREE: u8 = 0;
const WAITING: u8 = 1;
const READY: u8 = 2;

#[derive(Debug)]
struct Readback {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
    names: Vec<&'static str>,
}

/// Mesure la durée de chaque passe sur le GPU, sans jamais bloquer l'image en cours.
#[derive(Debug)]
pub(crate) struct Profiler {
    queries: Option<wgpu::QuerySet>,
    resolved: wgpu::Buffer,
    period: f32,
    names: Vec<&'static str>,
    ring: Vec<Readback>,
    latest: Vec<(&'static str, f32)>,
}

impl Profiler {
    pub fn new(gpu: &Gpu) -> Self {
        let supported = gpu.device.features().contains(wgpu::Features::TIMESTAMP_QUERY);
        let queries = supported.then(|| {
            gpu.device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("chronomètre"),
                ty: wgpu::QueryType::Timestamp,
                count: SPANS * 2,
            })
        });
        let buffer = |usage| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("chronomètre"),
                size: BYTES,
                usage,
                mapped_at_creation: false,
            })
        };
        Self {
            queries,
            resolved: buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            period: gpu.queue.get_timestamp_period(),
            names: Vec::new(),
            ring: (0..4)
                .map(|_| Readback {
                    buffer: buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ),
                    state: Arc::new(AtomicU8::new(FREE)),
                    names: Vec::new(),
                })
                .collect(),
            latest: Vec::new(),
        }
    }

    fn span(&mut self, name: &'static str) -> Option<(&wgpu::QuerySet, u32)> {
        let index = self.names.len() as u32;
        let queries = self.queries.as_ref().filter(|_| index < SPANS)?;
        self.names.push(name);
        Some((queries, index * 2))
    }

    fn compute(&mut self, name: &'static str) -> Option<wgpu::ComputePassTimestampWrites<'_>> {
        self.span(name).map(|(query_set, first)| wgpu::ComputePassTimestampWrites {
            query_set,
            beginning_of_pass_write_index: Some(first),
            end_of_pass_write_index: Some(first + 1),
        })
    }

    fn render(&mut self, name: &'static str) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        self.span(name).map(|(query_set, first)| wgpu::RenderPassTimestampWrites {
            query_set,
            beginning_of_pass_write_index: Some(first),
            end_of_pass_write_index: Some(first + 1),
        })
    }

    /// Clôt les mesures de l'image. La valeur rendue est à passer à `collect` une fois les
    /// commandes envoyées.
    fn resolve(&mut self, encoder: &mut wgpu::CommandEncoder) -> Option<usize> {
        let names = std::mem::take(&mut self.names);
        let queries = self.queries.as_ref()?;
        let slot = self.ring.iter().position(|r| r.state.load(Ordering::Acquire) == FREE)?;
        if names.is_empty() {
            return None;
        }
        encoder.resolve_query_set(queries, 0..names.len() as u32 * 2, &self.resolved, 0);
        encoder.copy_buffer_to_buffer(&self.resolved, 0, &self.ring[slot].buffer, 0, BYTES);
        self.ring[slot].names = names;
        Some(slot)
    }

    fn collect(&mut self, slot: Option<usize>) {
        if let Some(readback) = slot.map(|slot| &self.ring[slot]) {
            readback.state.store(WAITING, Ordering::Release);
            let state = readback.state.clone();
            readback.buffer.map_async(wgpu::MapMode::Read, .., move |result| {
                state.store(if result.is_ok() { READY } else { FREE }, Ordering::Release);
            });
        }
        for readback in &mut self.ring {
            if readback.state.load(Ordering::Acquire) != READY {
                continue;
            }
            if let Ok(bytes) = readback.buffer.get_mapped_range(..) {
                let ticks: Vec<u64> = bytemuck::pod_collect_to_vec(&bytes);
                self.latest.clear();
                for (name, [start, end]) in readback.names.iter().zip(ticks.as_chunks::<2>().0) {
                    let time = end.saturating_sub(*start) as f32 * self.period * 1.0e-6;
                    match self.latest.iter_mut().find(|(known, _)| known == name) {
                        Some((_, total)) => *total += time,
                        None => self.latest.push((name, time)),
                    }
                }
            }
            readback.buffer.unmap();
            readback.state.store(FREE, Ordering::Release);
        }
    }

    /// Durée en millisecondes de chaque passe d'une image récente.
    pub fn latest(&self) -> &[(&'static str, f32)] {
        &self.latest
    }
}

/// Commandes d'une image en cours d'écriture, chronométrées passe par passe.
pub(crate) struct Recorder<'a> {
    pub gpu: &'a Gpu,
    pub encoder: wgpu::CommandEncoder,
    profiler: &'a mut Profiler,
}

impl<'a> Recorder<'a> {
    pub fn new(gpu: &'a Gpu, profiler: &'a mut Profiler) -> Self {
        Self { gpu, encoder: gpu.device.create_command_encoder(&Default::default()), profiler }
    }

    pub fn compute(&mut self, label: &'static str) -> wgpu::ComputePass<'_> {
        self.encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some(label),
            timestamp_writes: self.profiler.compute(label),
        })
    }

    pub fn render(
        &mut self,
        label: &'static str,
        colors: &[Option<wgpu::RenderPassColorAttachment<'_>>],
        depth: Option<wgpu::RenderPassDepthStencilAttachment<'_>>,
    ) -> wgpu::RenderPass<'_> {
        self.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
            color_attachments: colors,
            depth_stencil_attachment: depth,
            timestamp_writes: self.profiler.render(label),
            occlusion_query_set: None,
            multiview_mask: None,
        })
    }

    pub fn submit(mut self) {
        let slot = self.profiler.resolve(&mut self.encoder);
        self.gpu.queue.submit([self.encoder.finish()]);
        self.profiler.collect(slot);
    }
}

pub(crate) fn attach(
    view: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
) -> Option<wgpu::RenderPassColorAttachment<'_>> {
    Some(wgpu::RenderPassColorAttachment {
        view,
        depth_slice: None,
        resolve_target: None,
        ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
    })
}
