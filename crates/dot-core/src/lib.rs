//! Algorithmes sur les points, indépendants du GPU.

pub mod grid;
mod layers;
pub mod noise;
mod normals;
pub mod pack;
pub mod pose;
pub mod rng;
pub mod spacing;
pub mod surface;
mod tree;
pub mod voxel;

pub use normals::estimate_normals;
pub use pose::{Joint, Transform};
pub use surface::{COVER, Primitive, Sampler};
pub use tree::build_tree;
