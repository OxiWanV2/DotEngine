//! Mondes en blocs : un générateur remplit des morceaux de 32 cases de côté, le jeu les modifie, et
//! seules les cases visibles deviennent des points.

mod chunk;
mod error;
mod kind;
mod openness;
mod patch;
mod save;
mod volume;

pub use chunk::{AIR, Chunk, SIDE, key_of};
pub use error::{Result, VoxelError};
pub use kind::{Glow, Kind, Look, MAX_KINDS};
pub use openness::Openness;
pub use patch::Patch;
pub use save::MAX_SAVE;
pub use volume::{Strike, Volume};
