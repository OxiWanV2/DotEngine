use std::collections::BTreeMap;

use crate::gpu::{Gpu, RenderError, Result};

/// Découpe une plage d'éléments. Les blocs libres voisins sont toujours fusionnés.
#[derive(Debug, Default)]
struct FreeList {
    blocks: BTreeMap<u32, u32>,
    capacity: u32,
}

impl FreeList {
    fn take(&mut self, count: u32) -> Option<u32> {
        let (&first, &size) = self
            .blocks
            .iter()
            .filter(|(_, size)| **size >= count)
            .min_by_key(|(_, size)| **size)?;
        self.blocks.remove(&first);
        if size > count {
            self.blocks.insert(first + count, size - count);
        }
        Some(first)
    }

    fn give(&mut self, first: u32, count: u32) {
        let (mut first, mut count) = (first, count);
        if let Some((&before, &size)) = self.blocks.range(..first).next_back()
            && before + size == first
        {
            self.blocks.remove(&before);
            first = before;
            count += size;
        }
        if let Some(size) = self.blocks.remove(&(first + count)) {
            count += size;
        }
        self.blocks.insert(first, count);
    }

    fn grow(&mut self, capacity: u32) {
        self.give(self.capacity, capacity - self.capacity);
        self.capacity = capacity;
    }
}

/// Plage d'éléments réservée dans un [`GpuHeap`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Span {
    pub first: u32,
    pub count: u32,
}

/// Tampon de stockage partagé, qui grandit en gardant son contenu.
#[derive(Debug)]
pub(crate) struct GpuHeap {
    label: &'static str,
    stride: u32,
    free: FreeList,
    pub buffer: wgpu::Buffer,
}

const UPLOAD_CHUNK: usize = 32 << 20;

impl GpuHeap {
    pub fn new(gpu: &Gpu, label: &'static str, stride: u32, capacity: u32) -> Self {
        let mut free = FreeList::default();
        free.grow(capacity);
        Self { label, stride, free, buffer: allocate(gpu, label, stride, capacity) }
    }

    pub fn reserve(&mut self, gpu: &Gpu, count: u32) -> Result<Span> {
        if count == 0 {
            return Ok(Span::default());
        }
        if let Some(first) = self.free.take(count) {
            return Ok(Span { first, count });
        }
        let limits = gpu.device.limits();
        let largest = limits.max_storage_buffer_binding_size.min(limits.max_buffer_size);
        let most = (largest / u64::from(self.stride)).min(u64::from(u32::MAX / self.stride) * 4);
        let old = u64::from(self.free.capacity);
        let needed = old + u64::from(count);
        if needed > most {
            return Err(RenderError::OutOfMemory(needed));
        }
        let capacity = needed.max(old * 2).min(most) as u32;
        let larger = allocate(gpu, self.label, self.stride, capacity);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&self.buffer, 0, &larger, 0, self.buffer.size());
        gpu.queue.submit([encoder.finish()]);
        self.buffer = larger;
        self.free.grow(capacity);
        self.free
            .take(count)
            .map(|first| Span { first, count })
            .ok_or(RenderError::OutOfMemory(needed))
    }

    pub fn release(&mut self, span: Span) {
        if span.count > 0 {
            self.free.give(span.first, span.count);
        }
    }

    pub fn write<T: bytemuck::Pod>(&self, gpu: &Gpu, first: u32, items: &[T]) {
        let mut offset = u64::from(first) * u64::from(self.stride);
        for chunk in bytemuck::cast_slice::<T, u8>(items).chunks(UPLOAD_CHUNK) {
            gpu.queue.write_buffer(&self.buffer, offset, chunk);
            offset += chunk.len() as u64;
            if chunk.len() == UPLOAD_CHUNK {
                gpu.queue.submit([]);
                gpu.wait();
            }
        }
    }
}

fn allocate(gpu: &Gpu, label: &str, stride: u32, capacity: u32) -> wgpu::Buffer {
    gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: u64::from(stride) * u64::from(capacity),
        usage: wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_DST
            | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    })
}

/// Tampon entièrement réécrit à chaque image.
#[derive(Debug)]
pub(crate) struct FrameBuffer {
    label: &'static str,
    pub buffer: wgpu::Buffer,
}

impl FrameBuffer {
    pub fn new(gpu: &Gpu, label: &'static str) -> Self {
        Self { label, buffer: allocate(gpu, label, 16, 1024) }
    }

    /// Garantit la place demandée. Renvoie `true` si le tampon a été remplacé.
    pub fn fit(&mut self, gpu: &Gpu, bytes: u64) -> bool {
        if bytes <= self.buffer.size() {
            return false;
        }
        let blocks = (bytes.div_ceil(16) * 3 / 2) as u32;
        self.buffer = allocate(gpu, self.label, 16, blocks);
        true
    }

    pub fn write<T: bytemuck::Pod>(&mut self, gpu: &Gpu, items: &[T]) -> bool {
        let bytes: &[u8] = bytemuck::cast_slice(items);
        let replaced = self.fit(gpu, bytes.len() as u64);
        if !bytes.is_empty() {
            gpu.queue.write_buffer(&self.buffer, 0, bytes);
        }
        replaced
    }
}

#[cfg(test)]
mod tests {
    use super::FreeList;

    #[test]
    fn les_blocs_rendus_fusionnent() {
        let mut list = FreeList::default();
        list.grow(100);
        let spans: Vec<u32> = (0..10).filter_map(|_| list.take(10)).collect();
        assert_eq!(spans.len(), 10);
        assert_eq!(list.take(1), None);
        for index in [3, 5, 4, 0, 9, 1, 2, 8, 6, 7] {
            list.give(spans[index], 10);
        }
        assert_eq!(list.blocks.len(), 1);
        assert_eq!(list.take(100), Some(0));
        list.grow(150);
        assert_eq!(list.take(50), Some(100));
        assert_eq!(list.take(1), None);
    }
}
