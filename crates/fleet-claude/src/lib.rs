//! Claude Code adapter: finds config homes in every known layout, reads who is
//! signed in (state file, `claude auth status`), cached and probed limits, live
//! sessions, and per-request activity with the agent's own owner stamps.
//!
//! All file and process access goes through [`fleet_core::Host`]; credential
//! files and `settings.json` are never opened (rule R1).

mod activity;
mod limits;
mod login;
mod plugin;
mod sessions;

use anyhow::{anyhow, bail, Result};
use fleet_core::{
    ActivityBatch, AdapterManifest, AgentAdapter, ContinuePlan, Conversation, Home, Host,
    LaunchSpec, LimitMode, LimitWindow, LoginObservation, Session, SessionDigest,
};
use serde_json::Value;
use std::collections::HashSet;
use std::io::BufRead;
use std::path::{Path, PathBuf};

/// Adapter id.
pub const ID: &str = "claude-code";
/// Where Claude Code keeps a home's sign-in on Linux and Windows (watched, never read).
const CREDENTIALS_FILE: &str = ".credentials.json";
/// Vendor used in account keys.
pub const VENDOR: &str = "anthropic";
const STATE_FILE: &str = ".claude.json";

/// The Claude Code adapter.
pub struct ClaudeCode {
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

impl ClaudeCode {
    pub fn new() -> Self {
        Self::with_extra_dirs(vec![])
    }

    /// `extra_dirs`: homes the user added. Also honours `FLEET_CLAUDE_DIRS`
    /// (colon-separated, `~` allowed).
    pub fn with_extra_dirs(extra_dirs: Vec<PathBuf>) -> Self {
        let env = std::env::var("FLEET_CLAUDE_DIRS").unwrap_or_default();
        let env_dirs = env
            .split(':')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        Self::custom(fleet_homes_default(), env_dirs, extra_dirs)
    }

    /// Fully explicit and environment-free (for tests and embedding).
    pub fn custom(fleet_homes: PathBuf, env_dirs: Vec<String>, extra_dirs: Vec<PathBuf>) -> Self {
        // Home directory patterns (a home is the dir itself).
        let mut homes: Vec<String> = [
            "~/.claude",
            "~/.claude-*",
            "~/.config/claude",
            "~/.cloak/profiles/*",
            "~/.claudenv/accounts/*",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let fleet = fleet_homes
            .to_string_lossy()
            .trim_end_matches('/')
            .to_string();
        homes.push(format!("{fleet}/*"));
        for d in &env_dirs {
            homes.push(d.trim_end_matches('/').to_string());
        }
        for d in &extra_dirs {
            let s = d.to_string_lossy().trim_end_matches('/').to_string();
            homes.push(s.clone());
            if let Ok(c) = std::fs::canonicalize(d) {
                let c = c.to_string_lossy().to_string();
                if c != s {
                    homes.push(c);
                }
            }
        }
        let mut reads: Vec<String> = [
            "~/.claude.json",
            "~/.claude",
            "~/.claude/**",
            "~/.claude-*",
            "~/.claude-*/**",
            "~/.config/claude",
            "~/.config/claude/**",
            "~/.cloak/profiles",
            "~/.cloak/profiles/**",
            "~/.claudenv/accounts",
            "~/.claudenv/accounts/**",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        reads.push(fleet.clone());
        reads.push(format!("{fleet}/**"));
        for h in homes.iter().skip(5).filter(|h| **h != format!("{fleet}/*")) {
            reads.push(h.clone());
            reads.push(format!("{h}/**"));
        }
        let writes = homes.iter().map(|h| format!("{h}/projects/**")).collect();
        // Where Claude Code keeps its sign-in on Linux and Windows (on macOS
        // it is in the Keychain, and there is no file to watch).
        let watches = homes
            .iter()
            .map(|h| format!("{h}/{CREDENTIALS_FILE}"))
            .collect();
        Self {
            manifest: AdapterManifest {
                id: ID,
                name: "Claude Code",
                reads,
                writes,
                runs: vec!["claude".into()],
                db_tables: vec![],
                watches,
                vendor_terms: vec![
                    "https://code.claude.com/docs/en/legal-and-compliance",
                    "https://www.anthropic.com/legal/aup",
                    "https://www.anthropic.com/legal/consumer-terms",
                ],
                min_probe_interval_secs: 900,
            },
            fleet_homes,
            env_dirs,
        }
    }
}

impl Default for ClaudeCode {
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

fn is_default_at(home: &Home, user_home: &Path) -> bool {
    home.layout == "default" || canon(&home.path) == canon(&user_home.join(".claude"))
}

/// The state file (`.claude.json`) that belongs to a home.
pub(crate) fn state_file(host: &Host, home: &Home) -> PathBuf {
    if is_default_at(home, host.home()) {
        host.home().join(STATE_FILE)
    } else {
        home.path.join(STATE_FILE)
    }
}

/// `CLAUDE_CONFIG_DIR` setting for a home: removed for the default home.
fn config_env(home: &Home) -> (String, Option<String>) {
    let user = dirs::home_dir().unwrap_or_default();
    let v = (!is_default_at(home, &user)).then(|| home.path.to_string_lossy().to_string());
    ("CLAUDE_CONFIG_DIR".into(), v)
}

/// Env pairs as `Host::run` wants them.
pub(crate) fn run_env(home: &Home, host: &Host) -> (String, Option<String>) {
    let v = (!is_default_at(home, host.home())).then(|| home.path.to_string_lossy().to_string());
    ("CLAUDE_CONFIG_DIR".into(), v)
}

pub(crate) fn read_json(host: &Host, m: &AdapterManifest, path: &Path) -> Result<Option<Value>> {
    if !host.exists(m, path) {
        return Ok(None);
    }
    Ok(Some(serde_json::from_str(&host.read_to_string(m, path)?)?))
}

impl ClaudeCode {
    fn make_home(&self, host: &Host, path: &Path, layout: &str, label: String, auto: bool) -> Home {
        let c = canon(path);
        // Keep the canonical path only when the manifest lets us read it.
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
}

impl AgentAdapter for ClaudeCode {
    fn manifest(&self) -> &AdapterManifest {
        &self.manifest
    }

    fn discover(&self, host: &Host) -> Result<Vec<Home>> {
        let m = &self.manifest;
        let user = host.home();
        // (path, layout, label, auto)
        let mut found: Vec<(PathBuf, &str, String, bool)> = Vec::new();

        let default = user.join(".claude");
        if host.exists(m, &default) || host.exists(m, &user.join(STATE_FILE)) {
            found.push((default, "default", "default".into(), true));
        }
        let xdg = user.join(".config/claude");
        if host.exists(m, &xdg.join("projects")) {
            found.push((xdg, "xdg", "xdg".into(), true));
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
            if host.exists(m, &p) {
                let l = dir_name(&p);
                found.push((p, "env", l, true));
            }
        }
        for p in host.glob(m, "~/.claude-*").unwrap_or_default() {
            let name = dir_name(&p);
            if let Some(suffix) = name.strip_prefix(".claude-") {
                if !suffix.is_empty() && p.is_dir() && host.exists(m, &p.join(STATE_FILE)) {
                    found.push((p.clone(), "claude-dash", suffix.to_string(), false));
                }
            }
        }
        for (pat, layout) in [
            ("~/.cloak/profiles/*", "cloak"),
            ("~/.claudenv/accounts/*", "claudenv"),
        ] {
            for p in host.glob(m, pat).unwrap_or_default() {
                if p.is_dir()
                    && (host.exists(m, &p.join(STATE_FILE)) || host.exists(m, &p.join("projects")))
                {
                    let l = dir_name(&p);
                    found.push((p, layout, l, false));
                }
            }
        }

        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for (path, layout, label, auto) in found {
            let home = self.make_home(host, &path, layout, label, auto);
            if seen.insert(home.id.clone()) {
                out.push(home);
            }
        }
        Ok(out)
    }

    fn home_at(&self, host: &Host, path: &Path, layout: &str) -> Result<Home> {
        Ok(self.make_home(host, path, layout, dir_name(path), true))
    }

    fn login(&self, host: &Host, home: &Home, mode: LimitMode) -> Result<Option<LoginObservation>> {
        login::observe(&self.manifest, host, home, mode)
    }

    fn login_markers(&self, home: &Home) -> Vec<PathBuf> {
        vec![home.path.join(CREDENTIALS_FILE)]
    }

    fn sessions_dir(&self, home: &Home) -> Option<PathBuf> {
        Some(home.path.join("sessions"))
    }

    fn plugins(&self) -> Option<&dyn fleet_core::PluginHost> {
        Some(self)
    }

    /// Anthropic sells Pro and Max to individuals, Team and Enterprise to
    /// organizations with admins.
    fn personal_plan(&self, plan: &str) -> bool {
        matches!(plan, "pro" | "max")
    }

    fn may_move_at_limit(&self) -> bool {
        true
    }

    fn limits(&self, host: &Host, home: &Home, mode: LimitMode) -> Result<Vec<LimitWindow>> {
        // A probe that can't read live limits is an error, never a silent fall
        // back to the cache: the caller keeps the old reading with its age.
        if mode == LimitMode::Probe {
            return limits::probe(&self.manifest, host, home);
        }
        limits::cached(&self.manifest, host, home)
    }

    fn sessions(&self, host: &Host, home: &Home) -> Result<Vec<Session>> {
        sessions::list(&self.manifest, host, home)
    }

    fn activity(&self, host: &Host, home: &Home, cursor: Option<&Value>) -> Result<ActivityBatch> {
        activity::scan(&self.manifest, host, home, cursor)
    }

    fn program(&self) -> Option<fleet_core::adapter::Program> {
        Some(fleet_core::adapter::Program {
            name: "claude",
            install: "curl -fsSL https://claude.ai/install.sh | bash",
        })
    }

    /// The same everywhere: without a browser it takes a pasted code.
    fn session_env(&self) -> Option<&'static str> {
        Some("CLAUDE_CODE_SESSION_ID")
    }

    fn login_args(&self, _browser: bool) -> Vec<String> {
        vec!["auth".into(), "login".into()]
    }

    fn launch_command(&self, home: &Home, args: &[String]) -> LaunchSpec {
        self.launch_command_args(home, args.to_vec())
    }

    fn continue_session(
        &self,
        host: &Host,
        from: &Home,
        to: &Home,
        session_id: &str,
    ) -> Result<ContinuePlan> {
        let m = &self.manifest;
        if session_id.is_empty() || session_id.contains(['/', '\\']) || session_id.contains("..") {
            bail!("invalid session id");
        }
        let file = format!("{session_id}.jsonl");
        let mut src = None;
        for slug in host
            .read_dir(m, &from.path.join("projects"))
            .unwrap_or_default()
        {
            if slug.is_dir() && host.exists(m, &slug.join(&file)) {
                src = Some(slug);
                break;
            }
        }
        let src_dir =
            src.ok_or_else(|| anyhow!("session {session_id} not found in {}", from.label))?;
        let slug = src_dir
            .file_name()
            .ok_or_else(|| anyhow!("bad project dir"))?;
        let dst_dir = to.path.join("projects").join(slug);
        let src_main = src_dir.join(&file);
        let dst_main = dst_dir.join(&file);

        let mut copied = Vec::new();
        if !host.exists(m, &dst_main) {
            host.copy_new(m, &src_main, &dst_main)?;
            copied.push(dst_main);
            for sub in ["subagents", "tool-results"] {
                let sub_from = src_dir.join(session_id).join(sub);
                for f in host.read_dir(m, &sub_from).unwrap_or_default() {
                    if !f.is_file() {
                        continue;
                    }
                    let dst = dst_dir
                        .join(session_id)
                        .join(sub)
                        .join(f.file_name().unwrap_or_default());
                    if !host.exists(m, &dst) {
                        host.copy_new(m, &f, &dst)?;
                        copied.push(dst);
                    }
                }
            }
        }

        let mut args = vec!["--resume".to_string(), session_id.to_string()];
        let mut warnings = Vec::new();
        let (kept, note) = transcript_settings(host, m, &src_main);
        if !kept.is_empty() {
            warnings.push(format!(
                "Keeps the conversation's settings: {}",
                kept.join(" ")
            ));
        }
        warnings.extend(note);
        args.extend(kept);
        let mut launch = self.launch_command_args(to, args);
        launch.cwd = transcript_cwd(host, m, &src_main).filter(|p| p.is_dir());
        if from.id != to.id {
            warnings.extend([
                "The new account can't reuse the old one's prompt cache, so the first reply re-reads the whole conversation and costs more of its limit.".into(),
                "If the old session was waiting to auto-continue at its reset, that wait no longer applies here.".into(),
                format!(
                    "The copy in {} stays as history; new turns are saved in {}.",
                    from.label, to.label
                ),
                "Claude Code may ask its own questions when it opens (this conversation belongs to another account; copy it here?). Answer them yourself: --yes only skips Fleet's.".into(),
            ]);
        }
        Ok(ContinuePlan {
            launch,
            copied,
            warnings,
        })
    }

    fn session_title(&self, host: &Host, home: &Home, session_id: &str) -> Option<String> {
        let path = self.transcript_path(host, home, session_id)?;
        transcript_title(host, &self.manifest, &path)
    }

    fn conversation(&self, host: &Host, home: &Home, session_id: &str) -> Option<Conversation> {
        let m = &self.manifest;
        find_transcript(m, host, home, session_id, None)?;
        // It is in several folders after a move between worktrees: the latest counts.
        let file = format!("{session_id}.jsonl");
        let dir = host
            .read_dir(m, &home.path.join("projects"))
            .unwrap_or_default()
            .into_iter()
            .filter(|d| host.exists(m, &d.join(&file)))
            .max_by_key(|d| d.join(&file).metadata().and_then(|x| x.modified()).ok())?;
        let mut files = vec![(file.clone(), dir.join(&file))];
        for sub in ["subagents", "tool-results"] {
            let from = dir.join(session_id).join(sub);
            for f in host.read_dir(m, &from).unwrap_or_default() {
                let name = f.file_name().and_then(|n| n.to_str()).map(str::to_string);
                if let (true, Some(n)) = (f.is_file(), name) {
                    files.push((format!("{session_id}/{sub}/{n}"), f));
                }
            }
        }
        Some(Conversation {
            files,
            resume: vec!["--resume".into(), session_id.into()],
        })
    }

    fn conversations_for(&self, home: &Home, folder: &Path) -> Option<PathBuf> {
        let name = slug(folder);
        // It shortens longer ones in a way of its own.
        (name.len() <= 200).then(|| home.path.join("projects").join(name))
    }

    fn session_digest(&self, host: &Host, home: &Home, session_id: &str) -> Option<SessionDigest> {
        let m = &self.manifest;
        let path = self.transcript_path(host, home, session_id)?;
        let mut d = digest(host, m, &path)?;
        d.title = transcript_title(host, m, &path);
        d.settings = transcript_settings(host, m, &path).0;
        Some(d)
    }
}

/// The transcript of `session_id` in `home`: first under the project folder
/// Claude Code derives from the working directory (every character that is not
/// a letter or digit becomes '-'), else in any project folder.
/// What Claude Code calls the folder for conversations held in `cwd`.
fn slug(cwd: &Path) -> String {
    let path = cwd.to_string_lossy();
    path.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

pub(crate) fn find_transcript(
    m: &AdapterManifest,
    host: &Host,
    home: &Home,
    session_id: &str,
    cwd: Option<&Path>,
) -> Option<PathBuf> {
    if session_id.is_empty() || session_id.contains(['/', '\\']) || session_id.contains("..") {
        return None;
    }
    let file = format!("{session_id}.jsonl");
    let projects = home.path.join("projects");
    if let Some(cwd) = cwd {
        let p = projects.join(slug(cwd)).join(&file);
        if host.exists(m, &p) {
            return Some(p);
        }
    }
    host.read_dir(m, &projects)
        .unwrap_or_default()
        .into_iter()
        .map(|d| d.join(&file))
        .find(|p| host.exists(m, p))
}

impl ClaudeCode {
    fn transcript_path(&self, host: &Host, home: &Home, session_id: &str) -> Option<PathBuf> {
        find_transcript(&self.manifest, host, home, session_id, None)
    }

    fn launch_command_args(&self, home: &Home, args: Vec<String>) -> LaunchSpec {
        LaunchSpec {
            program: "claude".into(),
            args,
            env: vec![config_env(home)],
            cwd: None,
        }
    }
}

fn clip(s: &str, max: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max).chain("…".chars()).collect()
    }
}

/// Plain text a person typed (not tool results, not wrapped command output).
fn user_text(v: &Value) -> Option<String> {
    if v.get("isMeta").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let c = v.pointer("/message/content")?;
    let text = match c {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter(|p| p.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|p| p.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => return None,
    };
    let t = text.trim();
    (!t.is_empty() && !t.starts_with('<')).then(|| t.to_string())
}

/// One line for a tool call: its name and the input that says what it does.
fn tool_line(block: &Value) -> String {
    let name = block.get("name").and_then(Value::as_str).unwrap_or("tool");
    let input = block.get("input");
    let key = [
        "command",
        "file_path",
        "pattern",
        "url",
        "description",
        "prompt",
    ]
    .iter()
    .find_map(|k| input.and_then(|i| i.get(*k)).and_then(Value::as_str));
    match key {
        Some(k) => format!("{name}: {}", clip(k, 300)),
        None => name.to_string(),
    }
}

/// Read a whole transcript's main thread for `fleet continue --fresh`.
fn digest(host: &Host, m: &AdapterManifest, path: &Path) -> Option<SessionDigest> {
    let rd = host.open_at(m, path, 0).ok()?;
    let mut d = SessionDigest {
        transcript: path.to_path_buf(),
        ..Default::default()
    };
    let mut replies: std::collections::VecDeque<String> = Default::default();
    let mut pending: Vec<(String, String)> = Vec::new();
    for line in rd.lines().map_while(|l| l.ok()) {
        let is_user = line.contains("\"type\":\"user\"");
        if line.contains("\"subtype\":\"compact_boundary\"") {
            let v: Value = serde_json::from_str(&line).unwrap_or_default();
            d.summarized += usize::from(v["subtype"] == "compact_boundary");
        }
        if !is_user && !line.contains("\"type\":\"assistant\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if v.get("isSidechain").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        if let Some(c) = s("cwd") {
            d.cwd = Some(c.into());
        }
        if let Some(b) = s("gitBranch").filter(|b| !b.is_empty()) {
            d.git_branch = Some(b);
        }
        let blocks = v
            .pointer("/message/content")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        match v.get("type").and_then(Value::as_str) {
            Some("user") => {
                for b in &blocks {
                    if let Some(id) = b.get("tool_use_id").and_then(Value::as_str) {
                        pending.retain(|(p, _)| p != id);
                    }
                }
                if let Some(t) = user_text(&v) {
                    if d.first_prompt.is_none() {
                        d.first_prompt = Some(clip(&t, 2000));
                    } else {
                        d.last_prompt = Some(clip(&t, 1200));
                    }
                }
            }
            Some("assistant") => {
                if v.get("isApiErrorMessage").and_then(Value::as_bool) == Some(true) {
                    continue;
                }
                for b in &blocks {
                    match b.get("type").and_then(Value::as_str) {
                        Some("text") => {
                            if let Some(t) = b.get("text").and_then(Value::as_str) {
                                if !t.trim().is_empty() {
                                    replies.push_back(clip(t, 900));
                                    if replies.len() > 3 {
                                        replies.pop_front();
                                    }
                                }
                            }
                        }
                        Some("tool_use") => {
                            if let Some(id) = b.get("id").and_then(Value::as_str) {
                                pending.push((id.to_string(), tool_line(b)));
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    d.last_replies = replies.into_iter().collect();
    d.cut_off = pending.pop().map(|(_, l)| l);
    Some(d)
}

/// The title Claude Code shows for a conversation: the last name the user gave
/// it (`custom-title`), else the last generated one (`ai-title`). Reads the
/// end of the transcript first, where the latest title usually is.
fn transcript_title(host: &Host, m: &AdapterManifest, path: &Path) -> Option<String> {
    const TAIL: u64 = 256 * 1024;
    let len = host.metadata(m, path).ok()?.len();
    let scan = |from: u64| {
        let (mut custom, mut ai) = (None, None);
        if let Ok(rd) = host.open_at(m, path, from) {
            for line in rd.lines().map_while(|l| l.ok()) {
                let custom_line = line.contains("\"type\":\"custom-title\"");
                if !custom_line && !line.contains("\"type\":\"ai-title\"") {
                    continue;
                }
                let Ok(v) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                let t = v
                    .get(if custom_line {
                        "customTitle"
                    } else {
                        "aiTitle"
                    })
                    .and_then(Value::as_str)
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty());
                if custom_line {
                    custom = t.or(custom);
                } else {
                    ai = t.or(ai);
                }
            }
        }
        (custom, ai)
    };
    let (custom, ai) = scan(len.saturating_sub(TAIL));
    if custom.is_some() || ai.is_some() || len <= TAIL {
        return custom.or(ai);
    }
    // A name given early on may only be near the start: read the whole file.
    let (custom, ai) = scan(0);
    custom.or(ai)
}

/// The model, effort and permission mode a conversation last ran with, as
/// `claude` arguments, so continuing it elsewhere keeps the same settings.
/// Only the main thread counts (not subagents). A mode that skips permission
/// checks is never carried over silently: it comes back as a note instead.
fn transcript_settings(
    host: &Host,
    m: &AdapterManifest,
    path: &Path,
) -> (Vec<String>, Vec<String>) {
    let (mut model, mut effort, mut mode) = (None::<String>, None::<String>, None::<String>);
    if let Ok(rd) = host.open_at(m, path, 0) {
        for line in rd.lines().map_while(|l| l.ok()) {
            let is_assistant = line.contains("\"type\":\"assistant\"");
            let is_user = line.contains("\"type\":\"user\"");
            if !is_assistant && !is_user {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if v.get("isSidechain").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let s = |x: Option<&Value>| x.and_then(Value::as_str).map(str::to_string);
            if is_assistant {
                if let Some(md) =
                    s(v.pointer("/message/model")).filter(|x| x.starts_with("claude-"))
                {
                    model = Some(md);
                }
                if let Some(e) = s(v.get("effort")) {
                    effort = Some(e);
                }
            } else if let Some(pm) = s(v.get("permissionMode")) {
                mode = Some(pm);
            }
        }
    }
    let ok = |x: &str| {
        x.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._[]".contains(c))
    };
    let mut args = Vec::new();
    let mut notes = Vec::new();
    if let Some(md) = model.filter(|x| ok(x)) {
        args.extend(["--model".into(), md]);
    }
    if let Some(e) =
        effort.filter(|e| ["low", "medium", "high", "xhigh", "max"].contains(&e.as_str()))
    {
        args.extend(["--effort".into(), e]);
    }
    match mode.as_deref() {
        Some(pm @ ("default" | "acceptEdits" | "plan" | "auto")) => {
            args.extend(["--permission-mode".into(), pm.to_string()]);
        }
        Some(pm) if ok(pm) => notes.push(format!(
            "The conversation ran with --permission-mode {pm}; add it yourself after `--` if you want it again."
        )),
        _ => {}
    }
    (args, notes)
}

/// First `cwd` recorded in a transcript.
fn transcript_cwd(host: &Host, m: &AdapterManifest, path: &Path) -> Option<PathBuf> {
    let rd = host.open_at(m, path, 0).ok()?;
    for line in rd.lines().map_while(|l| l.ok()) {
        if !line.contains("\"cwd\"") {
            continue;
        }
        if let Some(c) = serde_json::from_str::<Value>(&line)
            .ok()
            .and_then(|v| v.get("cwd").and_then(Value::as_str).map(PathBuf::from))
        {
            return Some(c);
        }
    }
    None
}
