//! The agent adapter seam. One implementation per coding agent.

use crate::host::Host;
use crate::model::{Identity, LimitWindow, Profile, RequestRecord, Session};
use std::sync::Arc;

/// What an adapter may touch. The host enforces it (see `Host`).
#[derive(Debug, Clone)]
pub struct AdapterManifest {
    /// Adapter id, e.g. "claude-code".
    pub id: &'static str,
    pub name: &'static str,
    /// Glob patterns (may start with `~/`) of paths the adapter may read.
    pub reads: Vec<String>,
    /// Program names the adapter may execute, e.g. "claude".
    pub runs: Vec<String>,
    /// Vendor terms this adapter was checked against.
    pub vendor_terms: Vec<&'static str>,
    /// Minimum seconds between active probes of one quota group.
    pub min_probe_interval_secs: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitMode {
    /// Only what is already on disk; never runs anything.
    Cached,
    /// May run the agent's official CLI to refresh (respecting the manifest).
    Probe,
}

#[derive(Debug, Clone, Default)]
pub struct ActivityBatch {
    pub requests: Vec<RequestRecord>,
    /// Opaque resume point; pass it back on the next call.
    pub cursor: serde_json::Value,
}

pub trait AgentAdapter: Send + Sync {
    fn manifest(&self) -> &AdapterManifest;
    fn discover(&self, host: &Host) -> anyhow::Result<Vec<Profile>>;
    fn identity(&self, host: &Host, profile: &Profile) -> anyhow::Result<Option<Identity>>;
    fn limits(
        &self,
        host: &Host,
        profile: &Profile,
        mode: LimitMode,
    ) -> anyhow::Result<Vec<LimitWindow>>;
    fn sessions(&self, host: &Host, profile: &Profile) -> anyhow::Result<Vec<Session>>;
    fn activity(
        &self,
        host: &Host,
        profile: &Profile,
        cursor: Option<&serde_json::Value>,
    ) -> anyhow::Result<ActivityBatch>;
}

/// Built-in plugin registry. (Sandboxed WASM and external tiers come later.)
#[derive(Default, Clone)]
pub struct Registry {
    adapters: Vec<Arc<dyn AgentAdapter>>,
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn register(&mut self, adapter: Arc<dyn AgentAdapter>) {
        self.adapters
            .retain(|a| a.manifest().id != adapter.manifest().id);
        self.adapters.push(adapter);
    }
    pub fn adapters(&self) -> &[Arc<dyn AgentAdapter>] {
        &self.adapters
    }
    pub fn get(&self, id: &str) -> Option<&Arc<dyn AgentAdapter>> {
        self.adapters.iter().find(|a| a.manifest().id == id)
    }
}
