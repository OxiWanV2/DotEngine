use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::gpu::Gpu;

const SPANS: u32 = 48;
const TIMES: u64 = SPANS as u64 * 16;
pub(crate) const COUNTERS: u64 = 48;
const FREE: u8 = 0;
const WAITING: u8 = 1;
const READY: u8 = 2;

#[derive(Debug)]
struct Readback {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
    names: Vec<&'static str>,
    frame: u64,
}

/// Points comptés par le GPU sur une image récente.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Tally {
    pub drawn: u32,
    pub computed: u32,
    pub detail: u32,
    pub missing: u32,
    /// Plus longue des deux listes de points à dessiner, même au-delà de leur capacité.
    pub listed: u32,
}

/// Mesure la durée de chaque passe sur le GPU, sans jamais bloquer l'image en cours.
#[derive(Debug)]
pub(crate) struct Profiler {
    queries: Option<wgpu::QuerySet>,
    resolved: wgpu::Buffer,
    period: f32,
    names: Vec<&'static str>,
    ring: Vec<Readback>,
    frame: u64,
    /// Image dont viennent les mesures ci-dessous.
    measured: u64,
    latest: Vec<(&'static str, f32)>,
    tally: Tally,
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
        let buffer = |size, usage| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("chronomètre"),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        Self {
            queries,
            resolved: buffer(
                TIMES,
                wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            ),
            period: gpu.queue.get_timestamp_period(),
            names: Vec::new(),
            ring: (0..4)
                .map(|_| Readback {
                    buffer: buffer(
                        TIMES + COUNTERS,
                        wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    ),
                    state: Arc::new(AtomicU8::new(FREE)),
                    names: Vec::new(),
                    frame: 0,
                })
                .collect(),
            frame: 0,
            measured: 0,
            latest: Vec::new(),
            tally: Tally::default(),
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
    fn resolve(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        counters: &wgpu::Buffer,
    ) -> Option<usize> {
        let names = std::mem::take(&mut self.names);
        self.frame += 1;
        let slot = self.ring.iter().position(|r| r.state.load(Ordering::Acquire) == FREE)?;
        let target = &mut self.ring[slot];
        if let Some(queries) = self.queries.as_ref().filter(|_| !names.is_empty()) {
            encoder.resolve_query_set(queries, 0..names.len() as u32 * 2, &self.resolved, 0);
            encoder.copy_buffer_to_buffer(&self.resolved, 0, &target.buffer, 0, TIMES);
        }
        encoder.copy_buffer_to_buffer(counters, 0, &target.buffer, TIMES, COUNTERS);
        target.names = names;
        target.frame = self.frame;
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
        self.gather();
    }

    /// Lit les mesures que le GPU a fini d'écrire.
    pub fn gather(&mut self) {
        for readback in &mut self.ring {
            if readback.state.load(Ordering::Acquire) != READY {
                continue;
            }
            let is_newer = readback.frame > self.measured;
            if is_newer && let Ok(bytes) = readback.buffer.get_mapped_range(..) {
                self.measured = readback.frame;
                let (times, counters) = bytes.split_at(TIMES as usize);
                let ticks: Vec<u64> = bytemuck::pod_collect_to_vec(times);
                let counters: Vec<u32> = bytemuck::pod_collect_to_vec(counters);
                self.tally = Tally {
                    drawn: counters[1] + counters[2] + counters[9],
                    computed: counters[9],
                    detail: counters[3],
                    missing: counters[5],
                    listed: counters[1].max(counters[2]),
                };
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

    /// Numéros de l'image mesurée et de la dernière envoyée.
    pub fn frames(&self) -> (u64, u64) {
        (self.measured, self.frame)
    }

    pub fn tally(&self) -> Tally {
        self.tally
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

    pub fn submit(mut self, counters: &wgpu::Buffer) {
        let slot = self.profiler.resolve(&mut self.encoder, counters);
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
