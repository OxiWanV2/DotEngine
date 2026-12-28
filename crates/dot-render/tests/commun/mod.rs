#![allow(dead_code)]

use dot_format::{Dot, Model};
use dot_render::{Canvas, Gpu, Image, Renderer, Scene, Settings, Smoothing};

pub const WIDTH: u32 = 320;
pub const HEIGHT: u32 = 240;

/// Les tests d'image sont ignorés sur une machine sans aucun pilote graphique.
pub fn open() -> Option<Gpu> {
    Gpu::headless().inspect_err(|error| eprintln!("test ignoré : {error}")).ok()
}

pub fn renderer(gpu: &Gpu) -> Renderer {
    let settings =
        Settings { max_visible: 1 << 20, smoothing: Smoothing::Off, ..Settings::default() };
    Renderer::new(gpu, Canvas::FORMAT, settings)
}

pub fn shoot(renderer: &mut Renderer, scene: &Scene, frames: u32) -> Image {
    let gpu = renderer.gpu().clone();
    let canvas = Canvas::new(&gpu, WIDTH, HEIGHT);
    for _ in 0..frames {
        renderer.render(scene, &canvas.view, canvas.size());
    }
    canvas.read(&gpu).unwrap()
}

/// Un modèle sans éclairage : la couleur affichée est exactement celle des points.
pub fn unlit(dots: Vec<Dot>) -> Model {
    let mut model = Model::from_dots(dots);
    model.materials[0].lit = false;
    model
}

pub fn share(image: &Image, mut test: impl FnMut([u8; 4]) -> bool) -> f32 {
    let count = image.pixels.as_chunks::<4>().0.iter().filter(|pixel| test(**pixel)).count();
    count as f32 / (image.width * image.height) as f32
}

pub const GREEN: [u8; 4] = [40, 200, 60, 255];

pub fn is_green(pixel: [u8; 4]) -> bool {
    pixel[1] > 150 && pixel[0] < 90
}

pub fn luminance(pixel: [u8; 4]) -> f32 {
    let linear = |v: u8| (f32::from(v) / 255.0).powf(2.2);
    0.2126 * linear(pixel[0]) + 0.7152 * linear(pixel[1]) + 0.0722 * linear(pixel[2])
}
