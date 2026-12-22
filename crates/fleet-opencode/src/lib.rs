//! OpenCode adapter.
//!
//! A home is OpenCode's data folder (`~/.local/share/opencode`, or
//! `$XDG_DATA_HOME/opencode`). Its `opencode.db` holds sessions and messages,
//! and, since version 2, saved API keys and OAuth tokens too. So everything
//! here goes through [`Host::query`], which lets SQLite refuse every table but
//! the four listed in the manifest (rule R1). Queries pick out numbers, ids and
//! names; message text never leaves the database.
//!
//! One OpenCode home is signed in to many model providers at once, with one or
//! more saved accounts each, named only in the credential table. So there is no
//! account for a home ([`LoginModel::PerProvider`]) and no plan limit; usage is
//! told apart by provider. Fleet runs nothing here but what the user asks for
//! (`opencode`, `opencode auth login`).

use anyhow::{bail, Result};
use chrono::{DateTime, TimeZone, Utc};
use fleet_core::{
    ActivityBatch, AdapterManifest, AgentAdapter, Attribution, ContinuePlan, Home, Host,
    LaunchSpec, LimitMode, LimitWindow, LoginModel, LoginObservation, RequestRecord, Session,
    SessionStatus,
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub const ID: &str = "opencode";
const PROGRAM: &str = "opencode";
const DB: &str = "opencode.db";

/// OpenCode's sessions live in one background server, not a process each, so
/// "running" means: touched within this long.
const RECENT_MS: i64 = 60 * 60 * 1000;
/// Messages are stored when they start and completed later: look back this far
/// behind the newest one seen. The store drops those it already has.
const LOOK_BACK_MS: i64 = 6 * 60 * 60 * 1000;

pub struct OpenCode {
    manifest: AdapterManifest,
    default_dir: PathBuf,
}

impl Default for OpenCode {
    fn default() -> Self {
        Self::new()
    }
}

impl OpenCode {
    pub fn new() -> Self {
        Self::with_extra_dirs(vec![])
    }

    /// `extra_dirs`: data folders the user added. Honours `XDG_DATA_HOME`, as
    /// OpenCode does on every system.
    pub fn with_extra_dirs(extra_dirs: Vec<PathBuf>) -> Self {
        let data = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| dirs::home_dir().map(|h| h.join(".local/share")))
            .unwrap_or_else(|| PathBuf::from("."));
        Self::custom(data.join("opencode"), extra_dirs)
    }

    /// Fully explicit and environment-free (for tests and embedding).
    pub fn custom(default_dir: PathBuf, extra_dirs: Vec<PathBuf>) -> Self {
        let mut reads = vec![];
        for d in std::iter::once(&default_dir).chain(&extra_dirs) {
            for p in [Some(d.clone()), std::fs::canonicalize(d).ok()] {
                let Some(p) = p else { continue };
                // The folder itself and the database: not the credential files beside it.
                reads.push(p.to_string_lossy().to_string());
                reads.push(p.join(DB).to_string_lossy().to_string());
            }
        }
        reads.dedup();
        Self {
            manifest: AdapterManifest {
                id: ID,
                name: "OpenCode",
                reads,
                writes: vec![],
                runs: vec![],
                db_tables: vec!["session", "message", "session_v2", "session_message"],
                // Its sign-ins are per provider and Fleet doesn't read them.
                watches: vec![],
                vendor_terms: vec!["https://opencode.ai/legal/terms-of-service"],
                min_probe_interval_secs: 900,
            },
            default_dir,
        }
    }

    fn make_home(&self, path: &Path, layout: &str, auto: bool) -> Home {
        let c = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        // The folder is always called "opencode": name others after their parent.
        let label = if layout == "default" {
            "opencode".to_string()
        } else {
            let parent = c.parent().and_then(Path::file_name);
            format!(
                "opencode-{}",
                parent.map_or("other".into(), |p| p.to_string_lossy())
            )
        };
        Home {
            agent: ID.into(),
            id: format!("{ID}:{}", c.display()),
            label,
            path: c,
            layout: layout.into(),
            auto,
        }
    }

    /// Rows, or none when this version of OpenCode has no such table.
    fn rows(&self, host: &Host, home: &Home, sql: &str, p: &[i64]) -> Result<Vec<Vec<Value>>> {
        let db = home.path.join(DB);
        if !host.exists(&self.manifest, &db) {
            return Ok(vec![]);
        }
        Ok(host.query(&self.manifest, &db, sql, p)?.unwrap_or_default())
    }

    /// `(title, folder)` of one session.
    fn find(&self, host: &Host, home: &Home, id: &str) -> Option<(Option<String>, PathBuf)> {
        if !valid_id(id) {
            return None;
        }
        // The id is checked above: letters, digits and underscores only.
        ["session_v2", "session"].iter().find_map(|t| {
            let sql = format!("SELECT title, directory FROM {t} WHERE id = '{id}'");
            let r = self.rows(host, home, &sql, &[]).ok()?.into_iter().next()?;
            Some((text(&r[0]), PathBuf::from(r[1].as_str()?)))
        })
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn text(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty()).map(str::to_string)
}

fn time(v: &Value) -> Option<DateTime<Utc>> {
    Utc.timestamp_millis_opt(v.as_i64()?).single()
}

/// Columns: id, session, created, provider, model, variant, input, output,
/// reasoning, cache read, cache write, folder, parent session.
fn record(home: &Home, r: &[Value]) -> Option<RequestRecord> {
    let n = |i: usize| r[i].as_f64().unwrap_or(0.0).max(0.0) as u64;
    Some(RequestRecord {
        agent: ID.into(),
        home_id: home.id.clone(),
        session_id: text(&r[1])?,
        request_id: format!("{ID}:{}", r[0].as_str()?),
        ts: time(&r[2]),
        account: None,
        attribution: Attribution::Unknown,
        provider: text(&r[3]),
        credential: None,
        model: text(&r[4]),
        project: text(&r[11]),
        git_branch: None,
        is_subagent: !r[12].is_null(),
        input_tokens: n(6),
        // OpenCode counts reasoning beside output; Fleet counts it inside.
        output_tokens: n(7) + n(8),
        cache_read_tokens: n(9),
        cache_write_5m_tokens: n(10),
        cache_write_1h_tokens: 0,
        thinking_tokens: Some(n(8)),
        speed: None,
        inference_geo: None,
        effort: text(&r[5]).filter(|v| v != "default"),
    })
}

impl AgentAdapter for OpenCode {
    fn manifest(&self) -> &AdapterManifest {
        &self.manifest
    }

    fn discover(&self, host: &Host) -> Result<Vec<Home>> {
        let found = host.exists(&self.manifest, &self.default_dir.join(DB));
        Ok(found
            .then(|| self.make_home(&self.default_dir, "default", true))
            .into_iter()
            .collect())
    }

    fn home_at(&self, _host: &Host, path: &Path, layout: &str) -> Result<Home> {
        if path.file_name().is_none_or(|n| n != "opencode") {
            bail!(
                "an OpenCode home is the folder named 'opencode' inside its XDG_DATA_HOME; {} isn't",
                path.display()
            );
        }
        Ok(self.make_home(path, layout, true))
    }

    /// Accounts are per provider and named only beside their secrets.
    fn login(&self, _: &Host, _: &Home, _: LimitMode) -> Result<Option<LoginObservation>> {
        Ok(None)
    }

    fn login_model(&self) -> LoginModel {
        LoginModel::PerProvider
    }

    fn limits(&self, _: &Host, _: &Home, _: LimitMode) -> Result<Vec<LimitWindow>> {
        Ok(vec![])
    }

    /// Sessions the background server worked on within the last hour
    /// (subagents' own sessions left out).
    fn sessions(&self, host: &Host, home: &Home) -> Result<Vec<Session>> {
        let since = Utc::now().timestamp_millis() - RECENT_MS;
        let rows = self.rows(
            host,
            home,
            "SELECT s.id, s.directory, s.title, s.version, s.time_created, s.time_updated,
                    s.time_busy > COALESCE(s.time_idle, 0),
                    (SELECT json_extract(m.data, '$.error.type') FROM session_message m
                      WHERE m.session_id = s.id AND m.type = 'assistant'
                      ORDER BY m.seq DESC LIMIT 1)
             FROM session_v2 s
             WHERE s.parent_id IS NULL AND s.time_archived IS NULL AND s.time_updated >= ?1
             ORDER BY s.time_updated DESC",
            &[since],
        )?;
        Ok(rows
            .iter()
            .filter_map(|r| {
                let out_of_quota = matches!(
                    r[7].as_str(),
                    Some("provider.quota" | "provider.free-limit" | "provider.rate-limit")
                );
                let status = match (r[6].as_i64(), out_of_quota) {
                    (Some(1), _) => SessionStatus::Working,
                    (_, true) => SessionStatus::Limited,
                    _ => SessionStatus::Idle,
                };
                Some(Session {
                    agent: ID.into(),
                    home_id: home.id.clone(),
                    session_id: text(&r[0])?,
                    pid: None,
                    alive: true,
                    cwd: text(&r[1]).map(PathBuf::from),
                    name: text(&r[2]),
                    status,
                    version: text(&r[3]),
                    started_at: time(&r[4]),
                    status_updated_at: time(&r[5]),
                    limit_resets_at: None,
                    limit_kind: None,
                })
            })
            .collect())
    }

    /// Finished model replies with their token counts. Version 2 keeps them in
    /// `session_message` and moved the older ones there under the same ids;
    /// `message` still holds a few that never moved. Reading both is safe: the
    /// store keeps one record per id.
    fn activity(&self, host: &Host, home: &Home, cursor: Option<&Value>) -> Result<ActivityBatch> {
        let at = |k: &str| cursor.and_then(|c| c[k].as_i64()).unwrap_or(0);
        let (mut v2, mut v1) = (at("v2"), at("v1"));
        let tokens =
            "json_extract(m.data,'$.tokens.input'), json_extract(m.data,'$.tokens.output'),
             json_extract(m.data,'$.tokens.reasoning'), json_extract(m.data,'$.tokens.cache.read'),
             json_extract(m.data,'$.tokens.cache.write'), s.directory, s.parent_id";
        let newer = self.rows(
            host,
            home,
            &format!(
                "SELECT m.id, m.session_id, m.time_created, json_extract(m.data,'$.model.providerID'),
                   json_extract(m.data,'$.model.id'), json_extract(m.data,'$.model.variant'), {tokens}
                 FROM session_message m JOIN session_v2 s ON s.id = m.session_id
                 WHERE m.time_created >= ?1 AND m.type = 'assistant'
                   AND json_extract(m.data,'$.tokens.input') IS NOT NULL"
            ),
            &[v2 - LOOK_BACK_MS],
        )?;
        // `message` has no index by time: go through the sessions that changed.
        let older = self.rows(
            host,
            home,
            &format!(
                "SELECT m.id, m.session_id, m.time_created, json_extract(m.data,'$.providerID'),
                   json_extract(m.data,'$.modelID'), json_extract(m.data,'$.variant'), {tokens}
                 FROM session s CROSS JOIN message m ON m.session_id = s.id
                 WHERE s.time_updated >= ?1 AND m.time_created >= ?1
                   AND json_extract(m.data,'$.role') = 'assistant'
                   AND json_extract(m.data,'$.time.completed') IS NOT NULL
                   AND json_extract(m.data,'$.tokens.input') IS NOT NULL"
            ),
            &[v1 - LOOK_BACK_MS],
        )?;
        let newest = |rows: &[Vec<Value>], old: i64| {
            rows.iter()
                .filter_map(|r| r[2].as_i64())
                .max()
                .map_or(old, |t| t.max(old))
        };
        v2 = newest(&newer, v2);
        v1 = newest(&older, v1);
        Ok(ActivityBatch {
            requests: newer
                .iter()
                .chain(&older)
                .filter_map(|r| record(home, r))
                .collect(),
            cursor: json!({ "v2": v2, "v1": v1 }),
        })
    }

    /// OpenCode's own picker: choose a provider, then sign in or paste a key.
    /// Its documentation names `~/.agents/skills` for a person's own skills.
    fn skills_dir(&self, _home: &Home) -> Option<PathBuf> {
        fleet_core::shared_skills_dir()
    }

    fn program(&self) -> Option<fleet_core::adapter::Program> {
        Some(fleet_core::adapter::Program {
            name: "opencode",
            install: "curl -fsSL https://opencode.ai/install | bash",
        })
    }

    fn login_args(&self, _browser: bool) -> Vec<String> {
        vec!["auth".into(), "login".into()]
    }

    /// Signing in needs no server, so not the flag that starts one of its own.
    fn login_command(&self, home: &Home) -> LaunchSpec {
        let mut l = self.launch_command(home, &[]);
        l.args = self.login_args(true);
        l
    }

    fn launch_command(&self, home: &Home, args: &[String]) -> LaunchSpec {
        let mut l = LaunchSpec {
            program: PROGRAM.into(),
            args: args.to_vec(),
            env: vec![],
            cwd: None,
        };
        if home.layout != "default" {
            // The shared background server belongs to the default home.
            let data = home.path.parent().unwrap_or(&home.path);
            l.env = vec![(
                "XDG_DATA_HOME".into(),
                Some(data.to_string_lossy().to_string()),
            )];
            l.args.insert(0, "--standalone".into());
        }
        l
    }

    fn continue_session(
        &self,
        host: &Host,
        from: &Home,
        to: &Home,
        session_id: &str,
    ) -> Result<ContinuePlan> {
        let Some((_, dir)) = self.find(host, from, session_id) else {
            bail!("session {session_id} not found in {}", from.label);
        };
        if from.id != to.id {
            bail!("moving an OpenCode conversation to another home isn't supported yet");
        }
        let mut launch = self.launch_command(to, &["--session".into(), session_id.into()]);
        launch.cwd = Some(dir).filter(|d| d.is_dir());
        Ok(ContinuePlan {
            launch,
            copied: vec![],
            warnings: vec![],
        })
    }

    fn session_title(&self, host: &Host, home: &Home, session_id: &str) -> Option<String> {
        self.find(host, home, session_id)?.0
    }
}
