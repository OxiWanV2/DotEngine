//! Matières décrites par des règles : un langage restreint et borné, évalué à l'identique sur le
//! processeur et sur le GPU.

mod bake;
mod compile;
mod error;
pub mod library;
mod program;
mod range;
mod token;
mod wgsl;

pub use bake::{Baked, Hides, Rule, bake, bake_among, flatten};
pub use compile::{Defaults, MAX_COST, MAX_SOURCE};
pub use error::{MaterialError, Result, RuleError};
pub use program::{Instruction, MAX_INSTRUCTIONS, Painted, Program, REGISTERS, Site};
pub use wgsl::{wgsl_interpreter, wgsl_translation};
