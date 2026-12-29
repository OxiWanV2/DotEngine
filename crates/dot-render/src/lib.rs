//! Rendu de points : niveau de détail continu, masquage, tracé et éclairage sur GPU.

mod bind;
mod bloom;
mod camera;
mod capture;
mod detail;
mod environment;
mod gpu;
mod heap;
mod lamps;
mod library;
mod openness;
mod overlay;
mod post;
mod profile;
mod raster;
mod renderer;
mod rules;
mod scene;
mod screen;
mod select;
mod shadows;
mod shapes;
mod sky;
mod targets;
mod view;

pub use camera::{Camera, Projection, look_rotation};
pub use capture::{Canvas, Image};
pub use environment::{Environment, Fog, Lamp, Moon, Sun, Wind};
pub use gpu::{Gpu, RenderError, Result};
pub use library::Prepared;
pub use openness::Openness;
pub use overlay::Mark;
pub use renderer::{Renderer, Settings, Smoothing, Stats};
pub use scene::{FreeDot, Grade, Instance, Look, ModelId, Pose, Scene};
pub use sky::Sky;
pub use wgpu;
