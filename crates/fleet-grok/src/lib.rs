//! Grok Build adapter: finds Grok homes (`~/.grok`, `GROK_HOME` folders),
//! running sessions, session titles and per-turn token usage, all from files.
//!
//! What it reads, in a home:
//! - `active_sessions.json`: the sessions open now (id, pid, working folder);
//! - `agent-host/sessions/<id>/meta.json`: title, folder, last update;
//! - `agent-host/sessions/<id>/usage.json`: tokens per turn and model;
//! - `agent-host/sessions/<id>/grok-session-effort`: reasoning effort.
//!
//! It runs nothing. Grok's own `grok whoami` and `grok usage --json` give the
//! account and the plan limit, but run without a terminal (as Fleet runs
//! probes) Grok Build 2.0 took them as a prompt and started a model turn, so
//! the login and limits stay unknown until a call is known to be safe.
//! Credential files (`auth.json`, `mcp_credentials.json`) are never opened
//! (rule R1; the host refuses them too).

use anyhow::{bail, Result};
use chrono::{DateTime, TimeZone, Utc};
use fleet_core::{
    ActivityBatch, AdapterManifest, AgentAdapter, Attribution, ContinuePlan, Home, Host,
    LaunchSpec, LimitMode, LimitWindow, LoginObservation, RequestRecord, Session, SessionStatus,
};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Adapter id.
pub const ID: &str = "grok-build";
/// Vendor used in account keys and as the provider of requests.
pub const VENDOR: &str = "xai";
const PROGRAM: &str = "grok";

/// A session counts as working if it was active this recently.
const WORKING_SECS: i64 = 30;

/// The Grok Build adapter.
pub struct GrokBuild {
    manifest: AdapterManifest,
    fleet_homes: PathBuf,
    env_dirs: Vec<String>,
}

fn fleet_homes_default() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("fleet/homes")
        .join(ID)
}

impl GrokBuild {
    pub fn new() -> Self {
        Self::with_extra_dirs(vec![])
    }

    /// `extra_dirs`: homes the user added. Also honours `GROK_HOME` (Grok's
    /// own setting) and `FLEET_GROK_DIRS` (colon-separated, `~` allowed).
    pub fn with_extra_dirs(extra_dirs: Vec<PathBuf>) -> Self {
        let mut env_dirs: Vec<String> = std::env::var("FLEET_GROK_DIRS")
            .unwrap_or_default()
            .split(':')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        if let Ok(h) = std::env::var("GROK_HOME") {
            if !h.trim().is_empty() {
                env_dirs.push(h.trim().to_string());
            }
        }
        Self::custom(fleet_homes_default(), env_dirs, extra_dirs)
    }

    /// Fully explicit and environment-free (for tests and embedding).
    pub fn custom(fleet_homes: PathBuf, env_dirs: Vec<String>, extra_dirs: Vec<PathBuf>) -> Self {
        let fleet = fleet_homes
            .to_string_lossy()
            .trim_end_matches('/')
            .to_string();
        let mut roots: Vec<String> =
            vec!["~/.grok".into(), "~/.grok-*".into(), format!("{fleet}/*")];
        roots.extend(env_dirs.iter().map(|d| d.trim_end_matches('/').to_string()));
        for d in &extra_dirs {
            let s = d.to_string_lossy().trim_end_matches('/').to_string();
            roots.push(s);
            if let Ok(c) = std::fs::canonicalize(d) {
                roots.push(c.to_string_lossy().to_string());
            }
        }
        let mut reads = vec![fleet.clone()];
        for r in &roots {
            reads.push(r.clone());
            reads.push(format!("{r}/**"));
        }
        Self {
            manifest: AdapterManifest {
                id: ID,
                name: "Grok Build",
                reads,
                writes: vec![],
                runs: vec![],
                vendor_terms: vec![
                    "https://x.ai/legal/terms-of-service",
                    "https://x.ai/legal/acceptable-use-policy",
                ],
                min_probe_interval_secs: 900,
            },
            fleet_homes,
            env_dirs,
        }
    }

    fn make_home(&self, host: &Host, path: &Path, layout: &str, label: String, auto: bool) -> Home {
        let c = canon(path);
        let shown = if host.metadata(&self.manifest, &c).is_ok() {
            c.clone()
        } else {
            path.to_path_buf()
        };
        Home {
            agent: ID.into(),
            id: format!("{ID}:{}", c.display()),
            label,
            path: shown,
            layout: layout.into(),
            auto,
        }
    }

    fn read_json(&self, host: &Host, path: &Path) -> Option<Value> {
        let m = &self.manifest;
        if !host.exists(m, path) {
            return None;
        }
        serde_json::from_str(&host.read_to_string(m, path).ok()?).ok()
    }

    fn read_text(&self, host: &Host, path: &Path) -> Option<String> {
        let m = &self.manifest;
        if !host.exists(m, path) {
            return None;
        }
        let t = host.read_to_string(m, path).ok()?;
        let t = t.trim();
        (!t.is_empty()).then(|| t.to_string())
    }

    fn session_dir(home: &Home, session_id: &str) -> Option<PathBuf> {
        valid_id(session_id).then(|| home.path.join("agent-host/sessions").join(session_id))
    }
}

impl Default for GrokBuild {
    fn default() -> Self {
        Self::new()
    }
}

fn canon(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

fn dir_name(p: &Path) -> String {
    p.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("home")
        .to_string()
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && !id.contains(['/', '\\']) && !id.contains("..")
}

fn is_default(home: &Home) -> bool {
    home.layout == "default"
        || dirs::home_dir().is_some_and(|h| canon(&h.join(".grok")) == canon(&home.path))
}

fn pid_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        match i32::try_from(pid) {
            Ok(p) if p > 0 => unsafe { libc::kill(p, 0) == 0 },
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        true
    }
}

fn parse_ts(v: &Value) -> Option<DateTime<Utc>> {
    if let Some(s) = v.as_str() {
        return DateTime::parse_from_rfc3339(s.trim())
            .ok()
            .map(|t| t.with_timezone(&Utc));
    }
    v.as_i64()
        .and_then(|ms| Utc.timestamp_millis_opt(ms).single())
}

fn n(v: &Value, k: &str) -> u64 {
    v[k].as_u64().unwrap_or(0)
}

/// One record per model per turn from a session's `usage.json`. Grok counts
/// cached input inside `inputTokens`; Fleet keeps fresh input and cache reads
/// apart, as for every agent.
fn turn_records(
    home: &Home,
    session_id: &str,
    usage: &Value,
    project: Option<&str>,
    effort: Option<&str>,
) -> Vec<RequestRecord> {
    let mut out = vec![];
    for t in usage["turns"].as_array().into_iter().flatten() {
        let turn = t["turnId"]
            .as_str()
            .map(str::to_string)
            .or_else(|| t["turnNumber"].as_u64().map(|n| n.to_string()));
        let Some(turn) = turn else { continue };
        let ts = parse_ts(&t["endedAt"]);
        let per_model: Vec<(String, &Value)> = match t["modelUsage"].as_object() {
            Some(m) if !m.is_empty() => m.iter().map(|(k, v)| (k.clone(), v)).collect(),
            _ => vec![(t["primaryModelId"].as_str().unwrap_or("").to_string(), t)],
        };
        for (model, u) in per_model {
            let cached = n(u, "cachedReadTokens");
            out.push(RequestRecord {
                agent: ID.into(),
                home_id: home.id.clone(),
                session_id: session_id.into(),
                request_id: format!("{ID}:{session_id}:{turn}:{model}"),
                ts,
                account: None,
                attribution: Attribution::Unknown,
                provider: Some(VENDOR.into()),
                credential: None,
                model: (!model.is_empty()).then_some(model),
                project: project.map(str::to_string),
                git_branch: None,
                is_subagent: false,
                input_tokens: n(u, "inputTokens").saturating_sub(cached),
                output_tokens: n(u, "outputTokens"),
                cache_read_tokens: cached,
                cache_write_5m_tokens: n(u, "cacheCreationTokens"),
                cache_write_1h_tokens: 0,
                thinking_tokens: u["reasoningTokens"].as_u64(),
                speed: None,
                inference_geo: None,
                effort: effort.map(str::to_string),
            });
        }
    }
    out
}

impl AgentAdapter for GrokBuild {
    fn manifest(&self) -> &AdapterManifest {
        &self.manifest
    }

    fn discover(&self, host: &Host) -> Result<Vec<Home>> {
        let m = &self.manifest;
        let user = host.home();
        // A Grok home has its config or its session store.
        let is_home = |p: &Path| {
            p.is_dir()
                && (host.exists(m, &p.join("config.toml"))
                    || host.exists(m, &p.join("agent-host/sessions"))
                    || host.exists(m, &p.join("active_sessions.json")))
        };
        let mut found: Vec<(PathBuf, &str, String, bool)> = vec![];
        let default = user.join(".grok");
        if is_home(&default) {
            // Not "default": that label already names Claude Code's home.
            found.push((default, "default", "grok".into(), true));
        }
        let fleet_pat = format!(
            "{}/*",
            self.fleet_homes.to_string_lossy().trim_end_matches('/')
        );
        for p in host.glob(m, &fleet_pat).unwrap_or_default() {
            if p.is_dir() {
                let l = dir_name(&p);
                found.push((p, "fleet", l, true));
            }
        }
        for d in &self.env_dirs {
            let p = host.expand(d.trim_end_matches('/'));
            if is_home(&p) {
                let l = dir_name(&p);
                found.push((p, "env", l, true));
            }
        }
        for p in host.glob(m, "~/.grok-*").unwrap_or_default() {
            if is_home(&p) {
                let l = dir_name(&p).trim_start_matches('.').to_string();
                found.push((p, "grok-dash", l, false));
            }
        }
        let mut seen = HashSet::new();
        let mut out = vec![];
        for (path, layout, label, auto) in found {
            let h = self.make_home(host, &path, layout, label, auto);
            if seen.insert(h.id.clone()) {
                out.push(h);
            }
        }
        Ok(out)
    }

    fn home_at(&self, host: &Host, path: &Path, layout: &str) -> Result<Home> {
        Ok(self.make_home(host, path, layout, dir_name(path), true))
    }

    /// Unknown: only Grok's CLI or its credential file can say, and Fleet
    /// uses neither yet (see the module notes).
    fn login(&self, _: &Host, _: &Home, _: LimitMode) -> Result<Option<LoginObservation>> {
        Ok(None)
    }

    /// Not yet: Grok keeps no copy of the plan limit on disk, and its
    /// `grok usage --json` isn't safe to run without a terminal.
    fn limits(&self, _: &Host, _: &Home, mode: LimitMode) -> Result<Vec<LimitWindow>> {
        if mode == LimitMode::Probe {
            bail!("Fleet can't read Grok's plan limit yet: run `grok usage` in a terminal");
        }
        Ok(vec![])
    }

    fn sessions(&self, host: &Host, home: &Home) -> Result<Vec<Session>> {
        let Some(list) = self.read_json(host, &home.path.join("active_sessions.json")) else {
            return Ok(vec![]);
        };
        let now = Utc::now();
        let mut out = vec![];
        for s in list.as_array().into_iter().flatten() {
            let Some(id) = s["session_id"].as_str().filter(|i| valid_id(i)) else {
                continue;
            };
            let pid = s["pid"].as_u64().and_then(|p| u32::try_from(p).ok());
            let alive = pid.is_some_and(pid_alive);
            if !alive {
                continue;
            }
            let dir = Self::session_dir(home, id);
            let meta = dir
                .as_ref()
                .and_then(|d| self.read_json(host, &d.join("meta.json")));
            let active = dir
                .as_ref()
                .and_then(|d| self.read_text(host, &d.join("grok-last-active-at")))
                .and_then(|t| parse_ts(&json!(t)));
            let status = match active {
                Some(t) if (now - t).num_seconds() <= WORKING_SECS => SessionStatus::Working,
                Some(_) => SessionStatus::Idle,
                None => SessionStatus::Unknown,
            };
            out.push(Session {
                agent: ID.into(),
                home_id: home.id.clone(),
                session_id: id.into(),
                pid,
                alive,
                cwd: s["cwd"].as_str().map(PathBuf::from),
                name: meta
                    .as_ref()
                    .and_then(|m| m["title"].as_str())
                    .filter(|t| !t.is_empty())
                    .map(str::to_string),
                status,
                version: None,
                started_at: parse_ts(&s["opened_at"]),
                status_updated_at: active,
                limit_resets_at: None,
                limit_kind: None,
            });
        }
        Ok(out)
    }

    /// Turns from every session's `usage.json`. The cursor keeps each file's
    /// modification time, so only sessions that changed are read again; the
    /// store drops turns it already has (request ids are stable).
    fn activity(&self, host: &Host, home: &Home, cursor: Option<&Value>) -> Result<ActivityBatch> {
        let m = &self.manifest;
        let root = home.path.join("agent-host/sessions");
        let mut seen = cursor
            .and_then(|c| c["mtimes"].as_object().cloned())
            .unwrap_or_default();
        let mut requests = vec![];
        for dir in host.read_dir(m, &root).unwrap_or_default() {
            let id = dir_name(&dir);
            if !valid_id(&id) || !dir.is_dir() {
                continue;
            }
            let usage_path = dir.join("usage.json");
            let Ok(md) = host.metadata(m, &usage_path) else {
                continue;
            };
            let mtime = md
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            if seen.get(&id).and_then(Value::as_u64) == Some(mtime) {
                continue;
            }
            let Some(usage) = self.read_json(host, &usage_path) else {
                continue;
            };
            let meta = self.read_json(host, &dir.join("meta.json"));
            let project = meta
                .as_ref()
                .and_then(|m| m["workspacePaths"][0].as_str().map(str::to_string));
            let effort = self.read_text(host, &dir.join("grok-session-effort"));
            requests.extend(turn_records(
                home,
                &id,
                &usage,
                project.as_deref(),
                effort.as_deref(),
            ));
            seen.insert(id, json!(mtime));
        }
        Ok(ActivityBatch {
            requests,
            cursor: json!({ "mtimes": seen }),
        })
    }

    fn login_command(&self, home: &Home) -> LaunchSpec {
        self.launch_command(home, &["login".into()])
    }

    fn launch_command(&self, home: &Home, args: &[String]) -> LaunchSpec {
        let home_env = (!is_default(home)).then(|| home.path.to_string_lossy().to_string());
        LaunchSpec {
            program: PROGRAM.into(),
            args: args.to_vec(),
            env: vec![("GROK_HOME".into(), home_env)],
            cwd: None,
        }
    }

    /// Resuming within the same home works (`grok --resume <id>`); moving a
    /// conversation to another Grok home isn't supported yet: Grok keeps it
    /// in a session database, not a transcript file Fleet could copy.
    fn continue_session(
        &self,
        host: &Host,
        from: &Home,
        to: &Home,
        session_id: &str,
    ) -> Result<ContinuePlan> {
        let Some(dir) = Self::session_dir(from, session_id) else {
            bail!("invalid session id");
        };
        if !host.exists(&self.manifest, &dir) {
            bail!("session {session_id} not found in {}", from.label);
        }
        if from.id != to.id {
            bail!(
                "moving a Grok conversation to another home isn't supported yet; \
                 start fresh there with `fleet continue {session_id} --as {} --fresh`",
                to.label
            );
        }
        let cwd = self
            .read_json(host, &dir.join("meta.json"))
            .and_then(|m| m["workspacePaths"][0].as_str().map(PathBuf::from))
            .filter(|p| p.is_dir());
        let mut launch = self.launch_command(to, &["--resume".into(), session_id.into()]);
        launch.cwd = cwd;
        Ok(ContinuePlan {
            launch,
            copied: vec![],
            warnings: vec![],
        })
    }

    fn session_title(&self, host: &Host, home: &Home, session_id: &str) -> Option<String> {
        let dir = Self::session_dir(home, session_id)?;
        self.read_json(host, &dir.join("meta.json"))?["title"]
            .as_str()
            .filter(|t| !t.is_empty())
            .map(str::to_string)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> Home {
        Home {
            agent: ID.into(),
            id: format!("{ID}:/h"),
            label: "grok".into(),
            path: "/h".into(),
            layout: "default".into(),
            auto: true,
        }
    }

    #[test]
    fn a_turn_becomes_one_record_per_model_with_cache_reads_apart() {
        let usage = json!({"turns": [{
            "turnNumber": 1, "turnId": "t1", "endedAt": "2026-12-18T10:00:00Z",
            "primaryModelId": "grok-4.7",
            "modelUsage": {
                "grok-4.7": {"inputTokens": 1000, "outputTokens": 50, "cachedReadTokens": 800,
                             "cacheCreationTokens": 0, "reasoningTokens": 20},
                "grok-code-fast": {"inputTokens": 10, "outputTokens": 5, "cachedReadTokens": 0}
            }
        }]});
        let r = turn_records(&home(), "s1", &usage, Some("/p"), Some("medium"));
        assert_eq!(r.len(), 2);
        let main = r
            .iter()
            .find(|r| r.model.as_deref() == Some("grok-4.7"))
            .unwrap();
        assert_eq!(main.request_id, "grok-build:s1:t1:grok-4.7");
        assert_eq!((main.input_tokens, main.cache_read_tokens), (200, 800));
        assert_eq!(main.output_tokens, 50);
        assert_eq!(main.thinking_tokens, Some(20));
        assert_eq!(main.provider.as_deref(), Some("xai"));
        assert_eq!(main.effort.as_deref(), Some("medium"));
        assert_eq!(main.attribution, Attribution::Unknown);
    }

    #[test]
    fn the_default_home_runs_grok_without_grok_home() {
        let g = GrokBuild::custom("/f".into(), vec![], vec![]);
        let spec = g.launch_command(&home(), &["--resume".into(), "s1".into()]);
        assert_eq!(spec.program, "grok");
        assert_eq!(spec.env, vec![("GROK_HOME".to_string(), None)]);
        let other = Home {
            path: "/elsewhere".into(),
            layout: "env".into(),
            ..home()
        };
        assert_eq!(
            g.launch_command(&other, &[]).env,
            vec![("GROK_HOME".to_string(), Some("/elsewhere".to_string()))]
        );
    }

    #[test]
    fn it_runs_nothing_and_writes_nothing() {
        let g = GrokBuild::new();
        assert!(g.manifest().runs.is_empty());
        assert!(g.manifest().writes.is_empty());
    }
}
