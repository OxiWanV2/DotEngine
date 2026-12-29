//! Runtime de DotEngine : boucle de jeu, monde, entrées, animation et interface.

mod animator;
mod app;
mod clock;
mod crew;
mod engine;
mod error;
mod font;
mod headless;
mod hud;
mod input;
mod landscape;
mod models;
#[cfg(feature = "gamepad")]
mod pads;
mod particles;
mod solid;
mod sounds;
mod voxels;
mod world;

pub use animator::Animator;
pub use app::run;
pub use clock::Clock;
pub use engine::{Config, Engine, Game, Window};
pub use error::{EngineError, Failure, Result};
pub use font::{text_dots, text_model, text_size};
pub use headless::Headless;
pub use hud::{Anchor, Hud, Style};
pub use input::{Action, Button, Control, Input, Key, Pad, Side};
pub use landscape::Landscape;
pub use models::ModelInfo;
pub use particles::{Effect, EffectId, Particles};
pub use solid::Solid;
pub use voxels::Voxels;
pub use world::{Impact, Object, ObjectId, World};

pub use {
    dot_audio as audio, dot_core as core, dot_format as format, dot_nature as nature,
    dot_physics as physics, dot_render as render, dot_voxel as voxel,
};

/// Ce dont presque tous les jeux ont besoin.
pub mod prelude {
    pub use dot_audio::{Audio, Bus, Play, Room, Sound, Synth, VoiceId};
    pub use dot_core::{Joint, Primitive, Transform};
    pub use dot_format::{Dot, Material, Model, Shape};
    pub use dot_physics::{Blocks, Body, Filter, Walker};
    pub use dot_render::{
        Camera, Environment, Fog, Grade, Lamp, ModelId, Moon, Projection, Sky, Sun, Wind,
    };
    pub use dot_voxel::{Chunk, Kind, Volume};
    pub use glam::{DVec2, DVec3, IVec3, Quat, Vec2, Vec3};

    pub use crate::{
        Anchor, Button, Config, Effect, EffectId, Engine, Failure, Game, Headless, Key, Landscape,
        Object, ObjectId, Pad, Side, Solid, Style, Voxels, run,
    };
}

#[cfg(doctest)]
#[doc = include_str!("../../../docs/JEU.md")]
struct GameGuide;

#[cfg(doctest)]
#[doc = include_str!("../../../docs/PAYSAGES.md")]
struct LandscapeGuide;

#[cfg(doctest)]
#[doc = include_str!("../../../docs/BLOCS.md")]
struct VoxelGuide;
