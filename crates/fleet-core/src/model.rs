//! Normalized, agent-agnostic domain model. Every adapter maps its native data
//! onto these types; every client reads only these types.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// A config home of one agent (for Claude Code: one config dir).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Profile {
    /// Adapter id, e.g. "claude-code".
    pub agent: String,
    /// Stable id: "<agent>:<home path>".
    pub id: String,
    /// Short human label, e.g. "default" or "work".
    pub label: String,
    pub home: PathBuf,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AuthKind {
    Subscription,
    ConsoleProfile,
    ApiKey,
    ApiKeyHelper,
    ThirdPartyProvider,
    None,
    Unknown,
}

/// Who a profile is signed in as. Never contains secrets.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Identity {
    pub agent: String,
    pub profile_id: String,
    pub auth: AuthKind,
    pub account_id: Option<String>,
    pub org_id: Option<String>,
    pub org_name: Option<String>,
    /// Shown locally only; clients must not send it anywhere.
    pub email: Option<String>,
    /// Plan as the agent names it, e.g. "pro", "max", "team".
    pub plan: Option<String>,
    pub login_expires_at: Option<DateTime<Utc>>,
    pub observed_at: DateTime<Utc>,
}

impl Identity {
    /// Profiles with the same key share one set of limits.
    pub fn quota_group(&self) -> Option<String> {
        match (&self.account_id, &self.org_id) {
            (Some(a), Some(o)) => Some(format!("{}:{a}:{o}", self.agent)),
            (Some(a), None) => Some(format!("{}:{a}", self.agent)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LimitKind {
    /// Rolling window, e.g. Claude's 5-hour session window.
    Rolling,
    Weekly,
    Daily,
    Monthly,
    /// Extra usage / credits on top of a plan.
    Credits,
    Balance,
    Spend,
    Other,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    Percent,
    Requests,
    Tokens,
    Money,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Statusline,
    UsageProbe,
    Sdk,
    Mod,
    Cache,
    Estimate,
    Other,
}

/// One usage limit as observed at one moment from one source.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LimitWindow {
    pub agent: String,
    pub profile_id: String,
    /// Quota group (see `Identity::quota_group`), filled by the kernel if the adapter can't.
    pub group: Option<String>,
    pub kind: LimitKind,
    /// The agent's own name for this limit, e.g. "five_hour", "weekly_all".
    pub native_kind: String,
    /// Model family or other scope; None = applies to everything.
    pub scope: Option<String>,
    pub unit: Unit,
    pub percent: Option<f64>,
    pub used: Option<f64>,
    pub limit: Option<f64>,
    pub resets_at: Option<DateTime<Utc>>,
    pub severity: Option<String>,
    pub source: Source,
    pub observed_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    Working,
    Idle,
    /// Waiting on the human (permission prompt, question).
    Waiting,
    Shell,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Session {
    pub agent: String,
    pub profile_id: String,
    pub session_id: String,
    pub pid: Option<u32>,
    pub alive: bool,
    pub cwd: Option<PathBuf>,
    pub name: Option<String>,
    pub status: SessionStatus,
    pub version: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
    pub status_updated_at: Option<DateTime<Utc>>,
}

/// One model request with its token usage (deduplicated by `request_id`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RequestRecord {
    pub agent: String,
    pub profile_id: String,
    pub session_id: String,
    pub request_id: String,
    pub ts: Option<DateTime<Utc>>,
    pub model: Option<String>,
    pub project: Option<String>,
    pub git_branch: Option<String>,
    pub is_subagent: bool,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_5m_tokens: u64,
    pub cache_write_1h_tokens: u64,
    pub thinking_tokens: Option<u64>,
    pub speed: Option<String>,
    pub inference_geo: Option<String>,
    pub effort: Option<String>,
}

/// Everything adapters report is appended to the log as one of these.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum Event {
    Profile(Profile),
    Identity(Identity),
    Limit(LimitWindow),
    Session(Session),
    Request(RequestRecord),
}
