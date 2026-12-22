//! Grok Build adapter: finds Grok homes (`~/.grok`, `GROK_HOME` folders),
//! running sessions, session titles and per-turn token usage, all from files.
//!
//! What it reads, in a home:
//! - `active_sessions.json`: the sessions open now (id, pid, working folder);
//! - `agent-host/sessions/<id>/meta.json`: title, folder, last update;
//! - `agent-host/sessions/<id>/usage.json`: tokens per turn and model;
//! - `agent-host/sessions/<id>/grok-session-effort`: reasoning effort.
//!
//! The signed-in account and the plan limit are in no file it may read, so it
//! asks Grok's own commands, `grok whoami` and `grok usage --json`. They make
//! no model call, but only when run in a terminal: without one, Grok Build 2.0
//! takes the words as a prompt and starts a turn. So they always run in a
//! pseudo-terminal ([`Host::run_tty`]), never through [`Host::run`].
//!
//! Credential files (`auth.json`, `mcp_credentials.json`) are never opened
//! (rule R1; the host refuses them too).

use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, TimeZone, Utc};
use fleet_core::model::account_key;
use fleet_core::{
    ActivityBatch, AdapterManifest, AgentAdapter, Attribution, AuthKind, ContinuePlan, Home, Host,
    LaunchSpec, LimitKind, LimitMode, LimitWindow, LoginModel, LoginObservation, LoginSource,
    RequestRecord, Session, SessionStatus, Source, Unit,
};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Adapter id.
pub const ID: &str = "grok-build";
/// Where Grok keeps a home's sign-in, with its tokens (watched, never read).
const AUTH_FILE: &str = "auth.json";
/// Vendor used in account keys and as the provider of requests.
pub const VENDOR: &str = "xai";
const PROGRAM: &str = "grok";

const CLI_TIMEOUT: Duration = Duration::from_secs(45);
/// The login and limit reads of one refresh share one `grok usage` answer.
const USAGE_REUSE: Duration = Duration::from_secs(30);

/// A session counts as working if it was active this recently.
const WORKING_SECS: i64 = 30;

/// The Grok Build adapter.
pub struct GrokBuild {
    manifest: AdapterManifest,
    fleet_homes: PathBuf,
    env_dirs: Vec<String>,
    /// The last `grok usage --json` per home.
    usage: Mutex<Vec<(String, Instant, Value)>>,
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
        // `auth.json` changes when someone signs in or out: watched, never opened.
        let watches = roots.iter().map(|r| format!("{r}/{AUTH_FILE}")).collect();
        Self {
            manifest: AdapterManifest {
                id: ID,
                name: "Grok Build",
                reads,
                writes: vec![],
                runs: vec![PROGRAM.into()],
                db_tables: vec![],
                watches,
                vendor_terms: vec![
                    "https://x.ai/legal/terms-of-service",
                    "https://x.ai/legal/acceptable-use-policy",
                ],
                min_probe_interval_secs: 900,
            },
            fleet_homes,
            env_dirs,
            usage: Mutex::new(vec![]),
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

    /// Run a Grok command that prints one JSON object. Always in a terminal.
    fn ask(&self, host: &Host, home: &Home, args: &[&str]) -> Result<Value> {
        let dir = home.path.to_string_lossy().to_string();
        let grok_home = (!is_default(home)).then_some(dir.as_str());
        let cwd = host.cache_dir().join("probe");
        let out = host.run_tty(
            &self.manifest,
            PROGRAM,
            args,
            &[("GROK_HOME", grok_home)],
            Some(&cwd),
            CLI_TIMEOUT,
        )?;
        json_object(&String::from_utf8_lossy(&out.stdout))
            .with_context(|| format!("`grok {}` gave no JSON", args.join(" ")))
    }

    fn plan_usage(&self, host: &Host, home: &Home) -> Result<Value> {
        let recent = |l: &Vec<(String, Instant, Value)>| {
            l.iter()
                .find(|(id, at, _)| *id == home.id && at.elapsed() < USAGE_REUSE)
                .map(|(_, _, v)| v.clone())
        };
        if let Some(v) = self.usage.lock().ok().and_then(|l| recent(&l)) {
            return Ok(v);
        }
        let v = self.ask(host, home, &["usage", "--json"])?;
        if let Ok(mut l) = self.usage.lock() {
            l.retain(|(id, _, _)| *id != home.id);
            l.push((home.id.clone(), Instant::now(), v.clone()));
        }
        Ok(v)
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

/// The first JSON object in a command's output.
fn json_object(text: &str) -> Option<Value> {
    let start = text.find('{')?;
    serde_json::Deserializer::from_str(&text[start..])
        .into_iter::<Value>()
        .next()?
        .ok()
        .filter(Value::is_object)
}

/// Who `grok whoami --format json` says is signed in. Unclear answers are
/// errors, so a hiccup never reads as a sign-out.
fn parse_whoami(
    home: &Home,
    v: &Value,
    plan: Option<String>,
    now: DateTime<Utc>,
) -> Result<LoginObservation> {
    let mut o = LoginObservation {
        agent: ID.into(),
        home_id: home.id.clone(),
        auth: AuthKind::None,
        account: None,
        org_name: None,
        email: None,
        plan: None,
        provider: None,
        login_expires_at: None,
        source: LoginSource::AuthStatus,
        observed_at: now,
    };
    match v["isAuthenticated"].as_bool() {
        Some(false) => return Ok(o),
        Some(true) => {}
        None => bail!("`grok whoami` didn't say whether anyone is signed in"),
    }
    let user = &v["userInfo"];
    let id = user["userId"]
        .as_str()
        .map(str::to_string)
        .or_else(|| user["userId"].as_u64().map(|n| n.to_string()))
        .ok_or_else(|| anyhow!("`grok whoami` gave no user id"))?;
    o.auth = if plan.is_some() {
        AuthKind::Subscription
    } else {
        AuthKind::Unknown
    };
    o.account = Some(account_key(VENDOR, &id, None));
    o.email = user["email"].as_str().map(str::to_string);
    o.plan = plan;
    o.provider = Some(VENDOR.into());
    Ok(o)
}

/// The plan limit from `grok usage --json`: one window, named by its period.
fn parse_usage(home: &Home, v: &Value, now: DateTime<Utc>) -> Result<Vec<LimitWindow>> {
    if v["status"].as_str() != Some("ok") {
        bail!("`grok usage` answered {}", v["status"]);
    }
    let percent = v["usedPercent"]
        .as_f64()
        .ok_or_else(|| anyhow!("`grok usage` gave no percentage"))?;
    let period = v["period"].as_str().unwrap_or("plan").to_string();
    Ok(vec![LimitWindow {
        agent: ID.into(),
        home_id: home.id.clone(),
        account: None,
        kind: match period.as_str() {
            "monthly" => LimitKind::Monthly,
            "weekly" => LimitKind::Weekly,
            "daily" => LimitKind::Daily,
            _ => LimitKind::Other,
        },
        native_kind: period,
        scope: None,
        unit: Unit::Percent,
        percent: Some(percent),
        used: None,
        limit: None,
        resets_at: parse_ts(&v["resetsAt"]),
        severity: None,
        source: Source::UsageProbe,
        observed_at: now,
    }])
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

    /// Only a probe can tell: no file but the credentials names the account.
    fn login(&self, host: &Host, home: &Home, mode: LimitMode) -> Result<Option<LoginObservation>> {
        if mode != LimitMode::Probe {
            return Ok(None);
        }
        let who = self.ask(host, home, &["whoami", "--format", "json"])?;
        // The plan's name comes with the usage; the login stands without it.
        let plan = (who["isAuthenticated"] == true)
            .then(|| self.plan_usage(host, home).ok())
            .flatten()
            .and_then(|u| u["plan"].as_str().map(str::to_string));
        parse_whoami(home, &who, plan, Utc::now()).map(Some)
    }

    fn login_model(&self) -> LoginModel {
        LoginModel::AskCli
    }

    fn login_markers(&self, home: &Home) -> Vec<PathBuf> {
        vec![home.path.join(AUTH_FILE)]
    }

    fn limits(&self, host: &Host, home: &Home, mode: LimitMode) -> Result<Vec<LimitWindow>> {
        if mode != LimitMode::Probe {
            return Ok(vec![]);
        }
        parse_usage(home, &self.plan_usage(host, home)?, Utc::now())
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
            let alive = pid.is_some_and(fleet_core::host::process_alive);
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

    /// Its documentation names `~/.agents/skills` for a person's own skills.
    fn skills_dir(&self, _home: &Home) -> Option<PathBuf> {
        fleet_core::shared_skills_dir()
    }

    fn program(&self) -> Option<fleet_core::adapter::Program> {
        Some(fleet_core::adapter::Program {
            name: "grok",
            install: "curl -fsSL https://x.ai/cli/install.sh | bash",
        })
    }

    /// Its browser login waits for an answer on this computer's own port, which
    /// a browser elsewhere can't give; the device login shows a code instead.
    fn login_args(&self, browser: bool) -> Vec<String> {
        let mut a = vec!["login".to_string()];
        if !browser {
            a.push("--device-auth".into());
        }
        a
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
                 resume it in {}, or start a new one in {}",
                from.label,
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
    fn reads_the_account_and_the_monthly_limit() {
        let now = Utc::now();
        let who = json_object(
            "\n{\"status\":\"authenticated\",\"isAuthenticated\":true,\"userInfo\":{\"email\":\"u@example.invalid\",\"userId\":42}}\n",
        )
        .unwrap();
        let o = parse_whoami(&home(), &who, Some("Pro+".into()), now).unwrap();
        assert_eq!(o.account.as_deref(), Some("xai:42:"));
        assert_eq!(o.plan.as_deref(), Some("Pro+"));
        let out = parse_whoami(&home(), &json!({"isAuthenticated": false}), None, now).unwrap();
        assert!(out.account.is_none());
        assert!(parse_whoami(&home(), &json!({"status": "?"}), None, now).is_err());

        let u = json!({"status":"ok","plan":"Pro+","period":"monthly","usedPercent":82.5,
                       "resetsAt":"2027-01-06T05:26:21Z"});
        let l = parse_usage(&home(), &u, now).unwrap();
        assert_eq!(
            (l[0].native_kind.as_str(), l[0].percent),
            ("monthly", Some(82.5))
        );
        assert_eq!(l[0].kind, LimitKind::Monthly);
        assert!(l[0].resets_at.is_some());
        assert!(parse_usage(&home(), &json!({"status":"error"}), now).is_err());
        // A model's prose around JSON is not an answer to `whoami`.
        let prose = json_object("I'll check that tool. ```json\n{\"id\":\"74\"}\n```").unwrap();
        assert!(parse_whoami(&home(), &prose, None, now).is_err());
    }

    #[test]
    fn it_runs_only_grok_and_writes_nothing() {
        let g = GrokBuild::new();
        assert_eq!(g.manifest().runs, ["grok"]);
        assert!(g.manifest().writes.is_empty());
    }
}
