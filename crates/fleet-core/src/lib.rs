//! Fleet kernel. Nothing in this crate may mention a specific agent: agent
//! knowledge lives in adapter crates (see `docs/RESEARCH.md` §8.0–8.2).

pub mod adapter;
pub mod host;
pub mod machine;
pub mod model;
pub mod pick;
pub mod project;
pub mod spot;
pub mod store;
pub mod stuck;
pub mod sync;

pub use adapter::{
    browser_here, shared_skills_dir, ActivityBatch, AdapterManifest, AgentAdapter, ContinuePlan,
    Conversation, Fit, LaunchSpec, LimitMode, LoginModel, PluginHost, Registry,
};
pub use host::Host;
pub use model::*;
