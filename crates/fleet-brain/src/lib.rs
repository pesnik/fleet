//! The brain: a model the person chose, that puts what Fleet knows into words
//! (`docs/ARCHITECTURE.md` §12). Off until they add one.
//!
//! Fleet decides and the model only words it. It gets a short list of facts and
//! the steps Fleet itself would offer, and answers with a sentence, one of those
//! steps at most, and a movement for the pet. Nothing it writes is ever run.

pub mod provider;
pub mod talk;
mod wire;

pub use provider::{Brains, Key, Preset, Provider, PRESETS};
pub use talk::{Act, Question, Reply, Step, Turn};
pub use wire::{models, try_out};
