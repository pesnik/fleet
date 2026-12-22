//! Normalized, agent-agnostic domain model (docs/RESEARCH.md §8.1).
//!
//! Places (`Home`), identities (accounts, keyed by `AccountKey`) and routes are
//! separate and joined through time: a home has a login timeline, and every
//! request carries the account that served it with an attribution grade.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// "<vendor>:<account id>:<org id>" (org part may be empty). Limits, usage and
/// cost belong to an account key, never to a home (rule M1).
pub type AccountKey = String;

pub fn account_key(vendor: &str, account_id: &str, org_id: Option<&str>) -> AccountKey {
    format!("{vendor}:{account_id}:{}", org_id.unwrap_or(""))
}

/// Where a harness keeps its state: one config home.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Home {
    /// Adapter id, e.g. "claude-code".
    pub agent: String,
    /// Stable id: "<agent>:<canonical path>".
    pub id: String,
    /// Short label derived from the path (users label accounts, not homes).
    pub label: String,
    pub path: PathBuf,
    /// Which layout found it: "default", "claude-dash", "cloak", "claudenv",
    /// "fleet" (created by Fleet), "env" (FLEET_*_DIRS), "user" (added by hand).
    pub layout: String,
    /// True for homes that are followed without asking (the agent's default home,
    /// homes Fleet created, homes the user added). Others are proposals (rule M6).
    pub auto: bool,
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

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LoginSource {
    /// The agent's state file (e.g. `.claude.json` `oauthAccount`).
    StateFile,
    /// The agent's own CLI (e.g. `claude auth status --json`).
    AuthStatus,
}

/// One observation of who a home is signed in as. Never contains secrets.
/// The store turns consecutive observations into a login timeline (rule M2).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LoginObservation {
    pub agent: String,
    pub home_id: String,
    pub auth: AuthKind,
    /// None when signed out or not a vendor-account login (API key, provider).
    pub account: Option<AccountKey>,
    pub org_name: Option<String>,
    /// Shown locally only; never sent to a model (MCP) or printed without opt-in.
    pub email: Option<String>,
    /// Plan as the vendor names it, e.g. "pro", "max", "team".
    pub plan: Option<String>,
    /// Backend the home talks to: "anthropic", "bedrock", "vertex", "foundry",
    /// or a compatible host such as "api.deepseek.com" (rule M4).
    pub provider: Option<String>,
    pub login_expires_at: Option<DateTime<Utc>>,
    pub source: LoginSource,
    pub observed_at: DateTime<Utc>,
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

/// One usage limit as observed at one moment through one home.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LimitWindow {
    pub agent: String,
    /// The home it was read through.
    pub home_id: String,
    /// The account it belongs to: the home's login at `observed_at`. Filled by
    /// the kernel when the adapter leaves it empty.
    pub account: Option<AccountKey>,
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

impl LimitWindow {
    /// What people call this window, with its scope: "5-hour", "weekly",
    /// "weekly (fable)". Machine output keeps `native_kind` and `scope`.
    pub fn name(&self) -> String {
        let name = window_name(&self.native_kind);
        match self.scope.as_deref() {
            Some(s) if !name.contains('(') => format!("{name} ({s})"),
            _ => name,
        }
    }
}

/// What people call a window an agent names like this: the words the agents'
/// own screens use ("5-hour limit", "weekly limit"), the same in every view.
pub fn window_name(native: &str) -> String {
    let (base, rest) = match native {
        "five_hour" => return "5-hour".into(),
        n if n.starts_with("seven_day") => ("weekly", &n["seven_day".len()..]),
        n if n.starts_with("weekly") => ("weekly", &n["weekly".len()..]),
        n if n.starts_with("monthly") => ("monthly", &n["monthly".len()..]),
        n if n.starts_with("daily") => ("daily", &n["daily".len()..]),
        n => return n.replace('_', " "),
    };
    match rest.trim_start_matches('_') {
        "" | "all" => base.into(),
        more => format!("{base} ({})", more.replace('_', " ")),
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    Working,
    Idle,
    /// Waiting on the human (permission prompt, question).
    Waiting,
    /// Stopped by a usage limit; see `Session::limit_resets_at`.
    Limited,
    Shell,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Session {
    pub agent: String,
    pub home_id: String,
    pub session_id: String,
    pub pid: Option<u32>,
    pub alive: bool,
    pub cwd: Option<PathBuf>,
    pub name: Option<String>,
    pub status: SessionStatus,
    pub version: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
    pub status_updated_at: Option<DateTime<Utc>>,
    /// When the limit that stopped it resets. In the past while `status` is
    /// `Idle`: it has reset, and nobody has gone on with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_resets_at: Option<DateTime<Utc>>,
    /// With `limit_resets_at`: the agent's name for that limit (e.g. "seven_day").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_kind: Option<String>,
}

/// How a request's account is known (rule M3).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Attribution {
    /// The agent itself recorded the owner (e.g. a `session-owner` line).
    Stamped,
    /// Derived from the home's login timeline at the request's time.
    Timeline,
    /// Known to have gone to another backend (`provider`: a router, a local
    /// model, another vendor's key), so not to the home's account. Never
    /// resolved from the timeline.
    Elsewhere,
    #[default]
    Unknown,
}

/// One model request with its token usage. Deduplicated on `request_id`
/// across homes, so copies of a conversation count once (rule M5).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RequestRecord {
    pub agent: String,
    /// The home whose files this was read from (first seen wins).
    pub home_id: String,
    pub session_id: String,
    pub request_id: String,
    pub ts: Option<DateTime<Utc>>,
    /// Who served it; None until known.
    pub account: Option<AccountKey>,
    pub attribution: Attribution,
    /// Backend, e.g. "anthropic" (rule M4).
    pub provider: Option<String>,
    /// Credential kind as the agent reports it, e.g. "login", "api_key".
    pub credential: Option<String>,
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
    Home(Home),
    Login(LoginObservation),
    Limit(LimitWindow),
    Session(Session),
    Request(RequestRecord),
}

/// What a fresh session needs to pick up where a conversation stopped, read
/// from its transcript without calling a model (`fleet continue --fresh`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SessionDigest {
    pub transcript: PathBuf,
    pub title: Option<String>,
    pub cwd: Option<PathBuf>,
    pub git_branch: Option<String>,
    /// The user's first request in the conversation.
    pub first_prompt: Option<String>,
    /// The user's latest request, if different from the first.
    pub last_prompt: Option<String>,
    /// The last few things the agent said, oldest first.
    pub last_replies: Vec<String>,
    /// A tool call that was started but got no result (the cut-off step).
    pub cut_off: Option<String>,
    /// How often the agent replaced older parts of it by a summary.
    pub summarized: usize,
    /// Agent arguments that keep the conversation's model, effort and mode.
    pub settings: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::window_name;

    #[test]
    fn windows_are_called_what_the_agents_call_them() {
        for (native, name) in [
            ("five_hour", "5-hour"),
            ("seven_day", "weekly"),
            ("weekly_all", "weekly"),
            ("seven_day_opus", "weekly (opus)"),
            ("monthly", "monthly"),
            ("daily", "daily"),
            ("extra_usage", "extra usage"),
        ] {
            assert_eq!(window_name(native), name);
        }
    }
}
