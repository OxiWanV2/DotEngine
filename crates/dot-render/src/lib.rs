//! Rendu de points : niveau de détail continu, masquage, tracé et éclairage sur GPU.

mod bind;
mod camera;
mod capture;
mod gpu;
mod heap;
mod library;
mod post;
mod profile;
mod raster;
mod renderer;
mod scene;
mod screen;
mod select;
mod shapes;
mod targets;
mod view;

pub use camera::{Camera, Projection, look_rotation};
pub use capture::{Canvas, Image};
pub use gpu::{Gpu, RenderError, Result};
pub use renderer::{Renderer, Settings, Smoothing, Stats};
pub use scene::{FreeDot, Grade, Instance, Look, ModelId, Pose, Scene};
pub use wgpu;
