use glam::{DVec3, UVec3, Vec3, Vec4};
use wgpu::{Extent3d, TextureUsages};

use crate::gpu::{Gpu, RenderError, Result};

/// Part du ciel que voient les cases d'une boîte. Elle éteint sa lumière et ses reflets dans les
/// grottes et les pièces fermées ; hors de la boîte, tout le voit en entier.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Openness {
    /// Coin le plus bas de la boîte.
    pub origin: DVec3,
    /// Côté d'une case.
    pub cell: f32,
    pub size: UVec3,
    /// De 0 dans le noir à 255 à ciel ouvert, X d'abord, puis Z, puis Y.
    pub values: Vec<u8>,
}

impl Openness {
    fn check(&self, most: u32) -> Result<()> {
        let size = self.size;
        let is_fair = size.min_element() > 0 && size.max_element() <= most;
        let count = is_fair.then(|| size.as_u64vec3().element_product() as usize);
        if count != Some(self.values.len()) || !(self.cell.is_finite() && self.cell > 0.0) {
            return Err(RenderError::Openness { size, count: self.values.len() });
        }
        Ok(())
    }
}

/// Copie sur le GPU, une seule case ouverte quand le jeu n'en donne pas.
#[derive(Debug)]
pub(crate) struct OpennessMap {
    pub view: wgpu::TextureView,
    texture: wgpu::Texture,
    origin: DVec3,
    cell: f32,
    size: UVec3,
    is_used: bool,
}

fn texture(gpu: &Gpu, size: UVec3) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("ouverture"),
        size: Extent3d { width: size.x, height: size.z, depth_or_array_layers: size.y },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format: wgpu::TextureFormat::R8Unorm,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

impl OpennessMap {
    pub fn new(gpu: &Gpu) -> Self {
        let texture = texture(gpu, UVec3::ONE);
        Self {
            view: texture.create_view(&Default::default()),
            texture,
            origin: DVec3::ZERO,
            cell: 1.0,
            size: UVec3::ONE,
            is_used: false,
        }
    }

    pub fn set(&mut self, gpu: &Gpu, openness: Option<&Openness>) -> Result<()> {
        let Some(openness) = openness else {
            self.is_used = false;
            return Ok(());
        };
        openness.check(gpu.device.limits().max_texture_dimension_3d)?;
        if openness.size != self.size {
            self.texture = texture(gpu, openness.size);
            self.view = self.texture.create_view(&Default::default());
            self.size = openness.size;
        }
        (self.origin, self.cell, self.is_used) = (openness.origin, openness.cell, true);
        gpu.queue.write_texture(
            self.texture.as_image_copy(),
            &openness.values,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(self.size.x),
                rows_per_image: Some(self.size.z),
            },
            self.texture.size(),
        );
        Ok(())
    }

    /// Coin de la boîte vu de la caméra et cases par unité, zéro sans boîte ; puis sa taille.
    pub fn uniform(&self, eye: DVec3) -> [Vec4; 2] {
        let scale = if self.is_used { self.cell.recip() } else { 0.0 };
        let corner: Vec3 = (self.origin - eye).as_vec3();
        [corner.extend(scale), self.size.as_vec3().extend(0.0)]
    }
}
