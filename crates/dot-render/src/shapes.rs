use std::f32::consts::{PI, TAU};

use dot_format::{SHAPE_RESOLUTION, Shape};
use glam::Vec2;

use crate::gpu::Gpu;

const LAYERS: u32 = 256;
const CONTOUR: u8 = 128;

/// Champs de distance de toutes les polices, intégrées puis propres aux modèles. Les modèles qui
/// ont une police en commun la partagent.
#[derive(Debug)]
pub(crate) struct ShapeAtlas {
    texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    extents: Vec<f32>,
    free: Vec<u32>,
    known: Vec<Known>,
}

#[derive(Debug)]
struct Known {
    layer: u32,
    field: Vec<u8>,
    uses: u32,
}

impl ShapeAtlas {
    pub fn new(gpu: &Gpu) -> Self {
        let side = SHAPE_RESOLUTION as u32;
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("polices"),
            size: wgpu::Extent3d { width: side, height: side, depth_or_array_layers: LAYERS },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let mut atlas = Self {
            texture,
            view,
            extents: vec![1.0; LAYERS as usize],
            free: Vec::new(),
            known: Vec::new(),
        };
        for shape in Shape::ALL {
            atlas.write(gpu, shape.id().into(), &field(|p| distance(shape, p)));
        }
        atlas.free = (Shape::ALL.len() as u32..LAYERS).rev().collect();
        atlas
    }

    pub fn add(&mut self, gpu: &Gpu, field: &[u8]) -> Option<u32> {
        if let Some(known) = self.known.iter_mut().find(|known| known.field == field) {
            known.uses += 1;
            return Some(known.layer);
        }
        let layer = self.free.pop()?;
        self.write(gpu, layer, field);
        self.known.push(Known { layer, field: field.to_vec(), uses: 1 });
        Some(layer)
    }

    pub fn release(&mut self, layer: u32) {
        let Some(place) = self.known.iter().position(|known| known.layer == layer) else {
            return;
        };
        self.known[place].uses -= 1;
        if self.known[place].uses == 0 {
            self.known.swap_remove(place);
            self.free.push(layer);
        }
    }

    /// Rayon du disque de même surface, en rayons du point.
    pub fn extent(&self, layer: u32) -> f32 {
        self.extents[layer as usize]
    }

    fn write(&mut self, gpu: &Gpu, layer: u32, field: &[u8]) {
        let side = SHAPE_RESOLUTION as u32;
        let inside = field.iter().filter(|&&value| value >= CONTOUR).count();
        let share = inside as f32 / field.len() as f32;
        self.extents[layer as usize] = (4.0 * share / PI).sqrt().max(0.05);
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x: 0, y: 0, z: layer },
                aspect: wgpu::TextureAspect::All,
            },
            field,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(side),
                rows_per_image: Some(side),
            },
            wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
        );
    }
}

fn field(distance: impl Fn(Vec2) -> f32) -> Vec<u8> {
    let side = SHAPE_RESOLUTION;
    let coordinate = |index: usize| (index as f32 + 0.5) / side as f32 * 2.0 - 1.0;
    (0..side * side)
        .map(|index| {
            let spot = Vec2::new(coordinate(index % side), -coordinate(index / side));
            (f32::from(CONTOUR) - distance(spot) * 255.0).round().clamp(0.0, 255.0) as u8
        })
        .collect()
}

/// Distance au contour, négative à l'intérieur, dans un carré allant de -1 à 1.
fn distance(shape: Shape, p: Vec2) -> f32 {
    match shape {
        Shape::Round | Shape::Soft => p.length() - 1.0,
        Shape::Square | Shape::Cube => p.abs().max_element() - 1.0,
        Shape::Diamond => (p.x.abs() + p.y.abs() - 1.0) * std::f32::consts::FRAC_1_SQRT_2,
        Shape::Ring => (p.length() - 0.75).abs() - 0.25,
        Shape::Triangle => polygon(p * 0.866 + Vec2::Y * 0.25, 3, 0.5) / 0.866,
        Shape::Plus => {
            let q = p.abs();
            let (long, short) = (q.max_element(), q.min_element());
            (long - 1.0).max(short - 0.34)
        }
        Shape::Star => star(p),
        Shape::Hexagon => polygon(p, 6, 3f32.sqrt() * 0.5),
    }
}

/// Polygone régulier pointe en haut, défini par la distance de ses côtés au centre.
fn polygon(p: Vec2, sides: u32, inner: f32) -> f32 {
    let half = PI / sides as f32;
    let angle = p.x.atan2(p.y);
    let folded = (angle.rem_euclid(TAU) / (2.0 * half)).fract() * 2.0 * half - half;
    p.length() * folded.cos() - inner
}

fn star(p: Vec2) -> f32 {
    let slice = TAU / 5.0;
    let angle = p.x.atan2(p.y).rem_euclid(slice);
    let folded = angle.min(slice - angle);
    let spot = Vec2::from_angle(folded) * p.length();
    let (tip, notch) = (Vec2::X, Vec2::from_angle(slice * 0.5) * 0.45);
    let edge = (notch - tip).normalize();
    (spot - tip).perp_dot(edge)
}
