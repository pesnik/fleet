//! Codex adapter (OpenAI's Codex CLI).
//!
//! A home is a `CODEX_HOME` folder: `~/.codex`, or any other a user made. It is
//! read from its session logs (`sessions/**/*.jsonl`) and thread names only;
//! `auth.json` and `config.toml` (which can hold keys) are not in the manifest.
//!
//! Every session log names the ChatGPT user and account that created it, so
//! requests are stamped with their owner even when a tool swaps the login in
//! place. A session whose model provider isn't OpenAI (a router, a local model)
//! is marked [`Attribution::Elsewhere`]: it used none of that account's plan.
//!
//! The current login and fresh limits come from Codex itself: `codex
//! app-server`, its documented JSON-RPC interface, asked for `account/read` and
//! `account/rateLimits/read`. Neither starts a conversation or calls a model.

use anyhow::{anyhow, bail, Result};
use chrono::{DateTime, Utc};
use fleet_core::model::account_key;
use fleet_core::{
    ActivityBatch, AdapterManifest, AgentAdapter, Attribution, AuthKind, ContinuePlan, Home, Host,
    LaunchSpec, LimitKind, LimitMode, LimitWindow, LoginModel, LoginObservation, LoginSource,
    RequestRecord, Session, SessionDigest, SessionStatus, Source, Unit,
};
use serde_json::{json, Map, Value};
use std::collections::VecDeque;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const ID: &str = "codex";
const VENDOR: &str = "openai";
const PROGRAM: &str = "codex";
const CLI_TIMEOUT: Duration = Duration::from_secs(45);
/// The login and limit reads of one refresh share one answer.
/// Where Codex keeps a home's sign-in (with its tokens: watched, never read).
const AUTH_FILE: &str = "auth.json";
/// How long one answer serves the login and limit reads of a refresh.
const REUSE: Duration = Duration::from_secs(30);
/// Codex doesn't say which conversations are open: a log written to within this
/// long counts as running.
const RECENT_SECS: i64 = 60 * 60;
/// A turn with no word for this long was cut off rather than still working.
const STALLED_SECS: i64 = 15 * 60;
const TAIL: u64 = 512 * 1024;

type Answer = (Value, std::result::Result<Value, String>);

pub struct Codex {
    manifest: AdapterManifest,
    fleet_homes: PathBuf,
    env_dirs: Vec<String>,
    /// Per home: the last `account/read` and `account/rateLimits/read`.
    asked: Mutex<Vec<(String, Instant, Answer)>>,
}

impl Default for Codex {
    fn default() -> Self {
        Self::new()
    }
}

impl Codex {
    pub fn new() -> Self {
        Self::with_extra_dirs(vec![])
    }

    /// `extra_dirs`: homes the user added. Also honours `CODEX_HOME` (Codex's
    /// own setting) and `FLEET_CODEX_DIRS` (colon-separated, `~` allowed).
    pub fn with_extra_dirs(extra_dirs: Vec<PathBuf>) -> Self {
        let env_dirs = ["FLEET_CODEX_DIRS", "CODEX_HOME"]
            .iter()
            .filter_map(|k| std::env::var(k).ok())
            .flat_map(|v| v.split(':').map(str::to_string).collect::<Vec<_>>())
            .map(|d| d.trim().trim_end_matches('/').to_string())
            .filter(|d| !d.is_empty())
            .collect();
        let fleet = dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("fleet/homes")
            .join(ID);
        Self::custom(fleet, env_dirs, extra_dirs)
    }

    /// Fully explicit and environment-free (for tests and embedding).
    pub fn custom(fleet_homes: PathBuf, env_dirs: Vec<String>, extra_dirs: Vec<PathBuf>) -> Self {
        let mut roots = vec![
            "~/.codex".to_string(),
            "~/.codex-*".into(),
            format!("{}/*", fleet_homes.display()),
        ];
        roots.extend(env_dirs.iter().cloned());
        for d in &extra_dirs {
            roots.push(d.display().to_string());
            if let Ok(c) = std::fs::canonicalize(d) {
                roots.push(c.display().to_string());
            }
        }
        let mut reads = vec![fleet_homes.display().to_string()];
        for r in &roots {
            reads.push(r.clone());
            for p in [
                "sessions",
                "sessions/**",
                "archived_sessions",
                "archived_sessions/**",
                "session_index.jsonl",
            ] {
                reads.push(format!("{r}/{p}"));
            }
        }
        // Codex writes `auth.json` when someone signs in and removes it when
        // they sign out: Fleet watches it, never opens it.
        let watches = roots.iter().map(|r| format!("{r}/{AUTH_FILE}")).collect();
        Self {
            manifest: AdapterManifest {
                id: ID,
                name: "Codex",
                reads,
                writes: vec![],
                runs: vec![PROGRAM.into()],
                db_tables: vec![],
                watches,
                vendor_terms: vec!["https://openai.com/policies/terms-of-use/"],
                min_probe_interval_secs: 900,
            },
            fleet_homes,
            env_dirs,
            asked: Mutex::new(vec![]),
        }
    }

    fn make_home(&self, path: &Path, layout: &str, auto: bool) -> Home {
        let c = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| ID.into());
        Home {
            agent: ID.into(),
            id: format!("{ID}:{}", c.display()),
            label: match name.strip_prefix(".codex-") {
                Some(rest) if !rest.is_empty() => rest.to_string(),
                _ => name.trim_start_matches('.').to_string(),
            },
            path: c,
            layout: layout.into(),
            auto,
        }
    }

    /// Ask Codex who is signed in and where its limits stand.
    fn ask(&self, host: &Host, home: &Home) -> Result<Answer> {
        if let Ok(l) = self.asked.lock() {
            let hit = l
                .iter()
                .find(|(id, at, _)| *id == home.id && at.elapsed() < REUSE);
            if let Some((_, _, a)) = hit {
                return Ok(a.clone());
            }
        }
        let dir = home.path.to_string_lossy().to_string();
        let codex_home = (!is_default(home)).then_some(dir.as_str());
        // With another model provider configured, Codex doesn't report its
        // ChatGPT login; the override is for this one process only.
        let answers = host.rpc(
            &self.manifest,
            PROGRAM,
            &["app-server", "-c", "model_provider=\"openai\""],
            &[("CODEX_HOME", codex_home)],
            Some(&host.cache_dir().join("probe")),
            &[
                json!({"id": 0, "method": "initialize", "params": {"clientInfo":
                    {"name": "fleet", "title": "Fleet", "version": env!("CARGO_PKG_VERSION")}}}),
                json!({"method": "initialized"}),
                json!({"id": 1, "method": "account/read", "params": {"refreshToken": false}}),
                json!({"id": 2, "method": "account/rateLimits/read"}),
            ],
            CLI_TIMEOUT,
        )?;
        let result = |i: usize| match &answers[i]["result"] {
            Value::Null => Err(answers[i]["error"]["message"]
                .as_str()
                .unwrap_or("no result")
                .to_string()),
            v => Ok(v.clone()),
        };
        let account = result(1).map_err(|e| anyhow!("codex account/read: {e}"))?;
        let a = (account, result(2));
        if let Ok(mut l) = self.asked.lock() {
            l.retain(|(id, _, _)| *id != home.id);
            l.push((home.id.clone(), Instant::now(), a.clone()));
        }
        Ok(a)
    }

    fn logs(&self, host: &Host, home: &Home) -> Vec<PathBuf> {
        let mut out = vec![];
        for d in ["sessions", "archived_sessions"] {
            let pat = format!("{}/**/*.jsonl", home.path.join(d).display());
            out.extend(host.glob(&self.manifest, &pat).unwrap_or_default());
        }
        out
    }

    /// The log of one conversation: its name ends in the session id.
    fn log_of(&self, host: &Host, home: &Home, session_id: &str) -> Option<PathBuf> {
        if !valid_id(session_id) {
            return None;
        }
        let end = format!("-{session_id}.jsonl");
        self.logs(host, home)
            .into_iter()
            .find(|p| p.to_string_lossy().ends_with(&end))
    }

    fn lines(&self, host: &Host, path: &Path, from: u64) -> impl Iterator<Item = Value> {
        host.open_at(&self.manifest, path, from)
            .ok()
            .into_iter()
            .flat_map(|r| r.lines().map_while(|l| l.ok()))
            .filter_map(|l| serde_json::from_str(&l).ok())
    }

    fn meta(&self, host: &Host, path: &Path) -> Option<Meta> {
        let first = self.lines(host, path, 0).next()?;
        (first["type"] == "session_meta").then(|| Meta::from(&first["payload"]))
    }

    /// Session id → name, the latest one given.
    fn names(&self, host: &Host, home: &Home) -> std::collections::HashMap<String, String> {
        self.lines(host, &home.path.join("session_index.jsonl"), 0)
            .filter_map(|v| Some((text(&v["id"])?, text(&v["thread_name"])?)))
            .collect()
    }

    /// The end of a log, as `(status, its time, last rate limits)`.
    fn tail(&self, host: &Host, path: &Path, len: u64) -> Tail {
        let mut t = Tail::default();
        for v in self.lines(host, path, len.saturating_sub(TAIL)) {
            let p = &v["payload"];
            t.at = when(&v["timestamp"]).or(t.at);
            match p["type"].as_str() {
                Some("task_started" | "turn_started") => t.working = true,
                Some("task_complete" | "turn_complete" | "turn_aborted") => t.working = false,
                Some("token_count") if p["rate_limits"].is_object() => {
                    t.limits = Some((p["rate_limits"].clone(), t.at));
                }
                _ => {}
            }
        }
        t
    }
}

#[derive(Default)]
struct Tail {
    working: bool,
    at: Option<DateTime<Utc>>,
    limits: Option<(Value, Option<DateTime<Utc>>)>,
}

/// A session log's first line.
#[derive(Default, Clone)]
struct Meta {
    id: String,
    /// The log this one was forked from; its lines were copied over.
    root: String,
    owner: Option<String>,
    provider: String,
    cwd: Option<String>,
    branch: Option<String>,
    version: Option<String>,
    started: Option<DateTime<Utc>>,
    subagent: bool,
}

impl Meta {
    fn from(p: &Value) -> Self {
        let id = text(&p["id"]).unwrap_or_default();
        let owner = match (text(&p["creator_user_id"]), text(&p["creator_account_id"])) {
            (Some(u), a @ Some(_)) => Some(account_key(VENDOR, &u, a.as_deref())),
            _ => None,
        };
        Meta {
            root: text(&p["forked_from_id"]).unwrap_or_else(|| id.clone()),
            id,
            owner,
            // Logs from before providers were recorded are OpenAI's.
            provider: text(&p["model_provider"]).unwrap_or_else(|| VENDOR.into()),
            cwd: text(&p["cwd"]),
            branch: text(&p["git"]["branch"]),
            version: text(&p["cli_version"]),
            started: when(&p["timestamp"]),
            subagent: p["source"]["subagent"] != Value::Null,
        }
    }

    fn attribution(&self) -> (Option<String>, Attribution) {
        match (&self.owner, self.provider == VENDOR) {
            (_, false) => (None, Attribution::Elsewhere),
            (Some(o), true) => (Some(o.clone()), Attribution::Stamped),
            (None, true) => (None, Attribution::Unknown),
        }
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn is_default(home: &Home) -> bool {
    home.layout == "default"
}

fn text(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty()).map(str::to_string)
}

fn when(v: &Value) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(v.as_str()?)
        .ok()
        .map(Into::into)
}

/// Who `account/read` says is signed in. Unclear answers are errors, so a
/// hiccup never reads as a sign-out.
fn parse_account(home: &Home, v: &Value, now: DateTime<Utc>) -> Result<LoginObservation> {
    let a = &v["account"];
    let mut o = LoginObservation {
        agent: ID.into(),
        home_id: home.id.clone(),
        auth: AuthKind::None,
        account: None,
        org_name: text(&a["workspaceName"]),
        email: text(&a["email"]),
        plan: text(&a["planType"]).filter(|p| p != "unknown"),
        provider: Some(VENDOR.into()),
        login_expires_at: None,
        source: LoginSource::AuthStatus,
        observed_at: now,
    };
    match a["type"].as_str() {
        None if v["requiresOpenaiAuth"] == true => o.provider = None,
        None => bail!("codex account/read didn't say whether anyone is signed in"),
        Some("chatgpt") => {
            let (Some(user), Some(acct)) = (
                text(&v["userId"]),
                text(&v["workspaceRouting"]["chatgptAccountId"]),
            ) else {
                bail!("codex account/read gave no account id (update Codex)");
            };
            o.auth = AuthKind::Subscription;
            o.account = Some(account_key(VENDOR, &user, Some(&acct)));
        }
        Some("apiKey") => o.auth = AuthKind::ApiKey,
        Some(_) => o.auth = AuthKind::ThirdPartyProvider,
    }
    Ok(o)
}

/// Windows of one rate-limit snapshot. Field names are camelCase over JSON-RPC
/// and snake_case in session logs.
fn windows(
    home: &Home,
    snap: &Value,
    account: Option<&str>,
    source: Source,
    at: DateTime<Utc>,
) -> Vec<LimitWindow> {
    let get = |v: &Value, a: &str, b: &str| {
        let x = &v[a];
        if x.is_null() {
            v[b].clone()
        } else {
            x.clone()
        }
    };
    let bucket = text(&get(snap, "limitId", "limit_id")).filter(|b| b != "codex");
    let scope = text(&get(snap, "limitName", "limit_name"))
        .filter(|_| bucket.is_some())
        .or(bucket);
    ["primary", "secondary"]
        .iter()
        .filter_map(|k| {
            let w = &snap[*k];
            let percent = get(w, "usedPercent", "used_percent").as_f64()?;
            let mins = get(w, "windowDurationMins", "window_minutes").as_i64();
            // The kernel's names for the usual windows, so they compare.
            let (kind, native) = match mins {
                Some(m) if (240..=360).contains(&m) => (LimitKind::Rolling, "five_hour".into()),
                Some(m) if (1380..=1500).contains(&m) => (LimitKind::Daily, "daily".into()),
                Some(m) if (9_000..=11_000).contains(&m) => {
                    (LimitKind::Weekly, "seven_day".to_string())
                }
                Some(m) if (40_000..=45_000).contains(&m) => (LimitKind::Monthly, "monthly".into()),
                Some(m) => (LimitKind::Other, format!("{}-hour", (m + 30) / 60)),
                None => (LimitKind::Other, k.to_string()),
            };
            Some(LimitWindow {
                agent: ID.into(),
                home_id: home.id.clone(),
                account: account.map(str::to_string),
                kind,
                native_kind: native,
                scope: scope.clone(),
                unit: Unit::Percent,
                percent: Some(percent),
                used: None,
                limit: None,
                resets_at: get(w, "resetsAt", "resets_at")
                    .as_i64()
                    .and_then(|t| DateTime::from_timestamp(t, 0)),
                severity: None,
                source: source.clone(),
                observed_at: at,
            })
        })
        .collect()
}

fn parse_limits(home: &Home, v: &Value, now: DateTime<Utc>) -> Vec<LimitWindow> {
    let mut snaps: Vec<&Value> = v["rateLimitsByLimitId"]
        .as_object()
        .map(|m| m.values().collect())
        .unwrap_or_default();
    if snaps.is_empty() {
        snaps.push(&v["rateLimits"]);
    }
    snaps
        .into_iter()
        .flat_map(|s| windows(home, s, None, Source::UsageProbe, now))
        .collect()
}

/// Where reading one log got to.
#[derive(Default, Clone)]
struct State {
    offset: u64,
    meta: Meta,
    model: Option<String>,
    effort: Option<String>,
    /// This log has a usage record per request; older ones only running totals.
    records: bool,
}

impl State {
    fn to_json(&self) -> Value {
        let m = &self.meta;
        json!({"o": self.offset, "i": m.id, "f": m.root, "a": m.owner, "p": m.provider,
               "c": m.cwd, "b": m.branch, "s": m.subagent, "m": self.model, "e": self.effort,
               "r": self.records})
    }
    fn from_json(v: &Value) -> Self {
        State {
            offset: v["o"].as_u64().unwrap_or(0),
            meta: Meta {
                id: text(&v["i"]).unwrap_or_default(),
                root: text(&v["f"]).unwrap_or_default(),
                owner: text(&v["a"]),
                provider: text(&v["p"]).unwrap_or_default(),
                cwd: text(&v["c"]),
                branch: text(&v["b"]),
                subagent: v["s"] == true,
                ..Default::default()
            },
            model: text(&v["m"]),
            effort: text(&v["e"]),
            records: v["r"] == true,
        }
    }

    fn record(&self, home: &Home, id: String, ts: &Value, u: &Value) -> RequestRecord {
        let n = |k: &str| u[k].as_u64().unwrap_or(0);
        let (cached, written) = (n("cached_input_tokens"), n("cache_write_input_tokens"));
        let (account, attribution) = self.meta.attribution();
        RequestRecord {
            agent: ID.into(),
            home_id: home.id.clone(),
            session_id: self.meta.id.clone(),
            request_id: id,
            ts: when(ts),
            account,
            attribution,
            provider: Some(self.meta.provider.clone()),
            credential: None,
            model: self.model.clone(),
            project: self.meta.cwd.clone(),
            git_branch: self.meta.branch.clone(),
            is_subagent: self.meta.subagent,
            // Codex counts cached tokens inside input.
            input_tokens: n("input_tokens").saturating_sub(cached + written),
            output_tokens: n("output_tokens"),
            cache_read_tokens: cached,
            cache_write_5m_tokens: written,
            cache_write_1h_tokens: 0,
            thinking_tokens: Some(n("reasoning_output_tokens")),
            speed: None,
            inference_geo: None,
            effort: self.effort.clone(),
        }
    }
}

impl AgentAdapter for Codex {
    fn manifest(&self) -> &AdapterManifest {
        &self.manifest
    }

    fn discover(&self, host: &Host) -> Result<Vec<Home>> {
        let m = &self.manifest;
        let used = |p: &Path| host.exists(m, &p.join("sessions"));
        let mut out: Vec<Home> = vec![];
        let mut add = |h: Home| {
            if !out.iter().any(|o| o.id == h.id) {
                out.push(h);
            }
        };
        for p in host.glob(m, "~/.codex")? {
            if used(&p) {
                add(self.make_home(&p, "default", true));
            }
        }
        for p in host.read_dir(m, &self.fleet_homes).unwrap_or_default() {
            if p.is_dir() {
                add(self.make_home(&p, "fleet", true));
            }
        }
        for d in &self.env_dirs {
            for p in host.glob(m, d).unwrap_or_default() {
                if used(&p) {
                    add(self.make_home(&p, "env", true));
                }
            }
        }
        for p in host.glob(m, "~/.codex-*")? {
            if used(&p) {
                add(self.make_home(&p, "codex-dash", false));
            }
        }
        Ok(out)
    }

    fn home_at(&self, _host: &Host, path: &Path, layout: &str) -> Result<Home> {
        Ok(self.make_home(path, layout, true))
    }

    fn login(&self, host: &Host, home: &Home, mode: LimitMode) -> Result<Option<LoginObservation>> {
        if mode != LimitMode::Probe {
            return Ok(None);
        }
        parse_account(home, &self.ask(host, home)?.0, Utc::now()).map(Some)
    }

    fn login_model(&self) -> LoginModel {
        LoginModel::AskCli
    }

    fn login_markers(&self, home: &Home) -> Vec<PathBuf> {
        vec![home.path.join(AUTH_FILE)]
    }

    /// `Cached`: what OpenAI sent along with the latest reply, from the newest
    /// log of a session on the ChatGPT plan.
    fn limits(&self, host: &Host, home: &Home, mode: LimitMode) -> Result<Vec<LimitWindow>> {
        let m = &self.manifest;
        if mode == LimitMode::Probe {
            let limits = self
                .ask(host, home)?
                .1
                .map_err(|e| anyhow!("codex account/rateLimits/read: {e}"))?;
            return Ok(parse_limits(home, &limits, Utc::now()));
        }
        let mut logs: Vec<_> = self
            .logs(host, home)
            .into_iter()
            .filter_map(|p| {
                let md = host.metadata(m, &p).ok()?;
                Some((md.modified().ok()?, md.len(), p))
            })
            .collect();
        logs.sort_by_key(|l| std::cmp::Reverse(l.0));
        for (_, len, p) in logs.into_iter().take(5) {
            let Some(meta) = self.meta(host, &p) else {
                continue;
            };
            let (Some(owner), Attribution::Stamped) = meta.attribution() else {
                continue;
            };
            if let Some((snap, Some(at))) = self.tail(host, &p, len).limits {
                let w = windows(home, &snap, Some(&owner), Source::Cache, at);
                if !w.is_empty() {
                    return Ok(w);
                }
            }
        }
        Ok(vec![])
    }

    /// Conversations whose log was written to within the last hour.
    fn sessions(&self, host: &Host, home: &Home) -> Result<Vec<Session>> {
        let now = Utc::now();
        let mut names = None;
        let mut out = vec![];
        for p in self.logs(host, home) {
            let Ok(md) = host.metadata(&self.manifest, &p) else {
                continue;
            };
            let Ok(changed) = md.modified().map(DateTime::<Utc>::from) else {
                continue;
            };
            let quiet = (now - changed).num_seconds();
            if quiet > RECENT_SECS {
                continue;
            }
            let Some(meta) = self.meta(host, &p).filter(|m| !m.subagent) else {
                continue;
            };
            let t = self.tail(host, &p, md.len());
            // The limit a stopped conversation waits for: the fullest window.
            let stop = t
                .limits
                .as_ref()
                .filter(|(l, _)| !t.working && !l["rate_limit_reached_type"].is_null())
                .map(|(l, _)| {
                    windows(home, l, None, Source::Cache, now)
                        .into_iter()
                        .max_by(|a, b| a.percent.partial_cmp(&b.percent).unwrap())
                });
            let names = names.get_or_insert_with(|| self.names(host, home));
            out.push(Session {
                agent: ID.into(),
                home_id: home.id.clone(),
                pid: None,
                alive: true,
                cwd: meta.cwd.map(PathBuf::from),
                name: names.get(&meta.id).cloned(),
                session_id: meta.id,
                status: match (&stop, t.working && quiet <= STALLED_SECS) {
                    (Some(_), _) => SessionStatus::Limited,
                    (None, true) => SessionStatus::Working,
                    (None, false) => SessionStatus::Idle,
                },
                version: meta.version,
                started_at: meta.started,
                status_updated_at: Some(changed),
                limit_resets_at: stop.as_ref().and_then(|w| w.as_ref()?.resets_at),
                limit_kind: stop.flatten().map(|w| w.native_kind),
            });
        }
        Ok(out)
    }

    fn activity(&self, host: &Host, home: &Home, cursor: Option<&Value>) -> Result<ActivityBatch> {
        let m = &self.manifest;
        let mut requests = vec![];
        let mut next = Map::new();
        for p in self.logs(host, home) {
            // Keyed by name: archiving moves the file.
            let key = p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let mut st = cursor
                .map(|c| State::from_json(&c[&key]))
                .unwrap_or_default();
            let len = host.metadata(m, &p).map(|md| md.len()).unwrap_or(0);
            if len < st.offset {
                st = State::default();
            }
            if len > st.offset {
                let Ok(mut rd) = host.open_at(m, &p, st.offset) else {
                    continue;
                };
                let (mut exact, mut totals) = (vec![], vec![]);
                let mut buf = Vec::new();
                loop {
                    buf.clear();
                    let n = rd.read_until(b'\n', &mut buf).unwrap_or(0);
                    if n == 0 || buf.last() != Some(&b'\n') {
                        break; // the end, or a line still being written
                    }
                    st.offset += n as u64;
                    let Ok(line) = std::str::from_utf8(&buf) else {
                        continue;
                    };
                    // Skips parsing most of the long lines (messages, tool output).
                    if ![
                        "session_meta",
                        "turn_context",
                        "token_usage_record",
                        "token_count",
                    ]
                    .iter()
                    .any(|k| line.contains(k))
                    {
                        continue;
                    }
                    let Ok(v) = serde_json::from_str::<Value>(line) else {
                        continue;
                    };
                    let pl = &v["payload"];
                    match (v["type"].as_str(), pl["type"].as_str()) {
                        // A fork's log repeats its parent's first line further down.
                        (Some("session_meta"), _) if st.meta.id.is_empty() => {
                            st.meta = Meta::from(pl);
                        }
                        (Some("turn_context"), _) => {
                            st.model = text(&pl["model"]).or(st.model);
                            st.effort = text(&pl["effort"]).filter(|e| e != "none");
                        }
                        (Some("token_usage_record"), _) => {
                            st.records = true;
                            if let Some(id) = text(&pl["response_id"]) {
                                let id = format!("{ID}:{id}");
                                exact.push(st.record(home, id, &v["timestamp"], &pl["usage"]));
                            }
                        }
                        (_, Some("token_count")) if !st.records => {
                            // Repeated unchanged at times: the running total tells them apart.
                            let total = &pl["info"]["total_token_usage"]["total_tokens"];
                            if let Some(t) = total.as_u64() {
                                let id = format!("{ID}:{}:{t}", st.meta.root);
                                let u = &pl["info"]["last_token_usage"];
                                totals.push(st.record(home, id, &v["timestamp"], u));
                            }
                        }
                        _ => {}
                    }
                }
                requests.extend(if st.records { exact } else { totals });
            }
            next.insert(key, st.to_json());
        }
        Ok(ActivityBatch {
            requests,
            cursor: Value::Object(next),
        })
    }

    /// Its documentation names `~/.agents/skills` for a person's own skills.
    fn skills_dir(&self, _home: &Home) -> Option<PathBuf> {
        fleet_core::shared_skills_dir()
    }

    fn program(&self) -> Option<fleet_core::adapter::Program> {
        Some(fleet_core::adapter::Program {
            name: "codex",
            install: "curl -fsSL https://chatgpt.com/codex/install.sh | CODEX_NON_INTERACTIVE=1 sh",
        })
    }

    /// Its browser login waits for an answer on this computer's own port, which
    /// a browser elsewhere can't give; the device login shows a code instead.
    fn session_env(&self) -> Option<&'static str> {
        Some("CODEX_THREAD_ID")
    }

    fn login_args(&self, browser: bool) -> Vec<String> {
        let mut a = vec!["login".to_string()];
        if !browser {
            a.push("--device-auth".into());
        }
        a
    }

    fn launch_command(&self, home: &Home, args: &[String]) -> LaunchSpec {
        let dir = (!is_default(home)).then(|| home.path.to_string_lossy().to_string());
        LaunchSpec {
            program: PROGRAM.into(),
            args: args.to_vec(),
            env: vec![("CODEX_HOME".into(), dir)],
            cwd: None,
        }
    }

    /// Resuming in the same home works (`codex resume <id>`). Codex also keeps
    /// conversations in a database, so a copied log alone isn't one elsewhere:
    /// another home gets a fresh start with a brief.
    fn continue_session(
        &self,
        host: &Host,
        from: &Home,
        to: &Home,
        session_id: &str,
    ) -> Result<ContinuePlan> {
        let Some(log) = self.log_of(host, from, session_id) else {
            bail!("session {session_id} not found in {}", from.label);
        };
        if from.id != to.id {
            bail!(
                "moving a whole Codex conversation to another home isn't supported; start fresh \
                 there with a brief: fleet continue {session_id} --as {} --fresh",
                to.label
            );
        }
        let mut launch = self.launch_command(to, &["resume".into(), session_id.into()]);
        launch.cwd = self
            .meta(host, &log)
            .and_then(|m| m.cwd.map(PathBuf::from))
            .filter(|d| d.is_dir());
        Ok(ContinuePlan {
            launch,
            copied: vec![],
            warnings: vec![],
        })
    }

    fn session_title(&self, host: &Host, home: &Home, session_id: &str) -> Option<String> {
        self.names(host, home).remove(session_id)
    }

    fn session_digest(&self, host: &Host, home: &Home, session_id: &str) -> Option<SessionDigest> {
        let log = self.log_of(host, home, session_id)?;
        let mut d = SessionDigest {
            title: self.session_title(host, home, session_id),
            ..Default::default()
        };
        let mut meta = Meta::default();
        let mut model = None;
        let mut replies: VecDeque<String> = VecDeque::new();
        let mut open: Vec<(String, String)> = vec![];
        for v in self.lines(host, &log, 0) {
            let p = &v["payload"];
            match (v["type"].as_str(), p["type"].as_str()) {
                (Some("session_meta"), _) if meta.id.is_empty() => meta = Meta::from(p),
                (Some("compacted"), _) => d.summarized += 1,
                (Some("turn_context"), _) => model = text(&p["model"]).or(model),
                (Some("response_item"), Some("message")) => {
                    let said: Vec<&str> = p["content"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|c| c["text"].as_str())
                        .collect();
                    let said = said.join("\n");
                    let said = said.trim();
                    match p["role"].as_str() {
                        // Codex also sends instructions and context as the user.
                        Some("user") if !said.is_empty() && !said.starts_with(['<', '#']) => {
                            if d.first_prompt.is_none() {
                                d.first_prompt = Some(clip(said, 2000));
                            } else {
                                d.last_prompt = Some(clip(said, 1200));
                            }
                        }
                        Some("assistant") if !said.is_empty() => {
                            replies.push_back(clip(said, 900));
                            if replies.len() > 3 {
                                replies.pop_front();
                            }
                        }
                        _ => {}
                    }
                }
                (_, Some("function_call" | "custom_tool_call")) => {
                    let what = text(&p["arguments"]).or(text(&p["input"]));
                    open.push((
                        text(&p["call_id"]).unwrap_or_default(),
                        format!(
                            "{}: {}",
                            p["name"].as_str().unwrap_or("tool"),
                            clip(&what.unwrap_or_default(), 300)
                        ),
                    ));
                }
                (_, Some("function_call_output" | "custom_tool_call_output")) => {
                    open.retain(|(id, _)| Some(id.as_str()) != p["call_id"].as_str());
                }
                _ => {}
            }
        }
        d.last_replies = replies.into();
        d.cut_off = open.pop().map(|(_, what)| what);
        d.cwd = meta.cwd.map(PathBuf::from);
        d.git_branch = meta.branch;
        // Another provider's model names mean nothing in another home.
        if let (Some(m), VENDOR) = (model, meta.provider.as_str()) {
            d.settings = vec!["--model".into(), m];
        }
        d.transcript = log;
        Some(d)
    }
}

fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max).chain("…".chars()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> Home {
        Home {
            agent: ID.into(),
            id: "codex:/h/.codex".into(),
            label: "codex".into(),
            path: "/h/.codex".into(),
            layout: "default".into(),
            auto: true,
        }
    }

    #[test]
    fn reads_the_account_and_every_limit() {
        let now = Utc::now();
        let v = json!({"account": {"type": "chatgpt", "email": "u@example.invalid", "planType": "plus"},
            "userId": "user-1", "requiresOpenaiAuth": true,
            "workspaceRouting": {"chatgptAccountId": "acc-1"}});
        let o = parse_account(&home(), &v, now).unwrap();
        assert_eq!(o.account.as_deref(), Some("openai:user-1:acc-1"));
        assert_eq!(o.plan.as_deref(), Some("plus"));
        let out = json!({"account": null, "requiresOpenaiAuth": true});
        assert!(parse_account(&home(), &out, now).unwrap().account.is_none());
        // Another provider is configured: that says nothing about the login.
        let other = json!({"account": null, "requiresOpenaiAuth": false});
        assert!(parse_account(&home(), &other, now).is_err());

        let bucket = |id: &str, name: Value, p: f64, mins: i64| {
            json!({"limitId": id, "limitName": name, "secondary": null,
                   "primary": {"usedPercent": p, "windowDurationMins": mins, "resetsAt": 1800241823}})
        };
        let l = parse_limits(
            &home(),
            &json!({"rateLimitsByLimitId": {
                "codex": {"limitId": "codex",
                    "primary": {"usedPercent": 12, "windowDurationMins": 300, "resetsAt": 1800241823},
                    "secondary": {"usedPercent": 40, "windowDurationMins": 10080, "resetsAt": null}},
                "mini": bucket("mini", json!("Mini"), 3.0, 43200)}}),
            now,
        );
        let got: Vec<_> = l
            .iter()
            .map(|w| (w.native_kind.as_str(), w.scope.as_deref(), w.percent))
            .collect();
        assert_eq!(
            got,
            [
                ("five_hour", None, Some(12.0)),
                ("seven_day", None, Some(40.0)),
                ("monthly", Some("Mini"), Some(3.0))
            ]
        );
    }
}
