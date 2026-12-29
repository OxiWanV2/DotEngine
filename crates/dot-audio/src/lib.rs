//! Son de DotEngine : mélange, espace, écho et sons fabriqués.

mod audio;
mod mixer;
#[cfg(feature = "output")]
mod output;
mod room;
mod sound;
mod synth;

pub use audio::{Audio, Listener, MAX_VOICES, Play, VoiceId};
pub use mixer::Bus;
pub use room::Room;
pub use sound::{Sound, SoundError};
pub use synth::{Synth, Wave};
