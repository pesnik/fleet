//! Claude Code adapter: discovers config homes, reads the signed-in account and
//! cached limits from the state file, runs the official `/usage` probe on
//! request, lists live sessions and tails transcripts for token usage.
//!
//! All file and process access goes through [`fleet_core::Host`]; credential
//! files are never opened (rule R1).

mod activity;
mod limits;
mod sessions;

use anyhow::Result;
use chrono::{DateTime, Utc};
use fleet_core::{
    ActivityBatch, AdapterManifest, AgentAdapter, AuthKind, Host, Identity, LimitMode, LimitWindow,
    Profile, Session,
};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Adapter id.
pub const ID: &str = "claude-code";
const CLAUDE_DIR: &str = ".claude";
const STATE_FILE: &str = ".claude.json";

/// The Claude Code adapter.
pub struct ClaudeCode {
    manifest: AdapterManifest,
    extra_dirs: Vec<String>,
}

impl ClaudeCode {
    /// Adapter with extra profile dirs taken from env `FLEET_CLAUDE_DIRS`
    /// (colon-separated, `~` allowed).
    pub fn new() -> Self {
        let extra = std::env::var("FLEET_CLAUDE_DIRS").unwrap_or_default();
        Self::with_extra_dirs(
            extra
                .split(':')
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.trim().to_string())
                .collect(),
        )
    }

    /// Adapter with an explicit list of extra profile dirs (`~/` allowed).
    pub fn with_extra_dirs(extra_dirs: Vec<String>) -> Self {
        let mut reads: Vec<String> = [
            "~/.claude.json",
            "~/.claude",
            "~/.claude/**",
            "~/.claude-*",
            "~/.claude-*/**",
            "~/.config/claude",
            "~/.config/claude/**",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        for d in &extra_dirs {
            let d = d.trim_end_matches('/');
            reads.push(d.to_string());
            reads.push(format!("{d}/**"));
        }
        Self {
            manifest: AdapterManifest {
                id: ID,
                name: "Claude Code",
                reads,
                runs: vec!["claude".into()],
                vendor_terms: vec![
                    "https://code.claude.com/docs/en/legal-and-compliance",
                    "https://www.anthropic.com/legal/aup",
                    "https://www.anthropic.com/legal/consumer-terms",
                ],
                min_probe_interval_secs: 900,
            },
            extra_dirs,
        }
    }
}

impl Default for ClaudeCode {
    fn default() -> Self {
        Self::new()
    }
}

/// The state file (`.claude.json`) that belongs to a profile.
pub(crate) fn state_file(host: &Host, profile: &Profile) -> PathBuf {
    if is_default(host, profile) {
        host.home().join(STATE_FILE)
    } else {
        profile.home.join(STATE_FILE)
    }
}

pub(crate) fn is_default(host: &Host, profile: &Profile) -> bool {
    profile.home == host.home().join(CLAUDE_DIR)
}

pub(crate) fn read_json(host: &Host, m: &AdapterManifest, path: &Path) -> Result<Option<Value>> {
    if !host.exists(m, path) {
        return Ok(None);
    }
    Ok(Some(serde_json::from_str(&host.read_to_string(m, path)?)?))
}

fn label_for(dir: &Path) -> String {
    let name = dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("profile");
    name.strip_prefix(".claude-")
        .or_else(|| name.strip_prefix(".claude"))
        .filter(|s| !s.is_empty())
        .unwrap_or(name)
        .to_string()
}

impl AgentAdapter for ClaudeCode {
    fn manifest(&self) -> &AdapterManifest {
        &self.manifest
    }

    fn discover(&self, host: &Host) -> Result<Vec<Profile>> {
        let m = &self.manifest;
        let home = host.home();
        let mut found: Vec<(PathBuf, String)> = Vec::new();

        let default = home.join(CLAUDE_DIR);
        if host.exists(m, &default) || host.exists(m, &home.join(STATE_FILE)) {
            found.push((default, "default".into()));
        }
        for p in host.glob(m, "~/.claude-*").unwrap_or_default() {
            let is_named = p
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(".claude-"));
            if is_named && p.is_dir() && host.exists(m, &p.join(STATE_FILE)) {
                let label = label_for(&p);
                found.push((p, label));
            }
        }
        let cfg = home.join(".config/claude");
        if host.exists(m, &cfg.join("projects")) {
            found.push((cfg, "config".into()));
        }
        for d in &self.extra_dirs {
            let p = host.expand(d.trim_end_matches('/'));
            if host.exists(m, &p) {
                let label = label_for(&p);
                found.push((p, label));
            }
        }

        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for (home_dir, label) in found {
            let canon = std::fs::canonicalize(&home_dir).unwrap_or_else(|_| home_dir.clone());
            if !seen.insert(canon) {
                continue;
            }
            out.push(Profile {
                agent: ID.into(),
                id: format!("{ID}:{}", home_dir.display()),
                label,
                home: home_dir,
            });
        }
        Ok(out)
    }

    fn identity(&self, host: &Host, profile: &Profile) -> Result<Option<Identity>> {
        let m = &self.manifest;
        let path = state_file(host, profile);
        let Some(json) = read_json(host, m, &path)? else {
            return Ok(None);
        };
        let observed_at: DateTime<Utc> = host
            .metadata(m, &path)?
            .modified()
            .map(Into::into)
            .unwrap_or_else(|_| Utc::now());
        let acct = json.get("oauthAccount").filter(|v| v.is_object());
        let s = |o: &Value, k: &str| o.get(k).and_then(Value::as_str).map(str::to_string);
        let plan = acct.and_then(|a| {
            s(a, "organizationType")
                .map(|t| t.strip_prefix("claude_").unwrap_or(&t).to_string())
                .or_else(|| s(a, "billingType"))
        });
        Ok(Some(Identity {
            agent: ID.into(),
            profile_id: profile.id.clone(),
            auth: if acct.is_some() {
                AuthKind::Subscription
            } else {
                AuthKind::Unknown
            },
            account_id: acct.and_then(|a| s(a, "accountUuid")),
            org_id: acct.and_then(|a| s(a, "organizationUuid")),
            org_name: acct.and_then(|a| s(a, "organizationName")),
            email: acct.and_then(|a| s(a, "emailAddress")),
            plan,
            login_expires_at: None,
            observed_at,
        }))
    }

    fn limits(&self, host: &Host, profile: &Profile, mode: LimitMode) -> Result<Vec<LimitWindow>> {
        if mode == LimitMode::Probe {
            match limits::probe(&self.manifest, host, profile) {
                Ok(Some(v)) => return Ok(v),
                Ok(None) => eprintln!(
                    "fleet-claude: probe for {} returned no usage report; using cache",
                    profile.label
                ),
                Err(e) => eprintln!(
                    "fleet-claude: probe for {} failed ({e}); using cache",
                    profile.label
                ),
            }
        }
        limits::cached(&self.manifest, host, profile)
    }

    fn sessions(&self, host: &Host, profile: &Profile) -> Result<Vec<Session>> {
        sessions::list(&self.manifest, host, profile)
    }

    fn activity(
        &self,
        host: &Host,
        profile: &Profile,
        cursor: Option<&Value>,
    ) -> Result<ActivityBatch> {
        activity::scan(&self.manifest, host, profile, cursor)
    }
}
