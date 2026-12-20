//! The brain: a model the person chose, that puts what Fleet knows into words
//! (`docs/ARCHITECTURE.md` §12). Off until they add one.
//!
//! Fleet decides and the model only words it. It gets a short list of facts and
//! the steps Fleet itself would offer, and answers with a sentence, one of those
//! steps at most, and a movement for the pet. Nothing it writes is ever run.

pub mod catalog;
pub mod provider;
mod signin;
pub mod talk;
pub mod will;
mod wire;

pub use catalog::{choose, models, Model, Trial};
pub use provider::{Brains, Key, Preset, Provider, PRESETS};
pub use signin::sign_in;
pub use talk::{Act, Question, Reply, Step, Turn};
pub use will::{Move, Plan, Wish};
pub use wire::try_out;
