//! `fleet move`: a conversation goes on on another computer, with its project.
//!
//! Each computer's own Fleet does its part there ([`Ask`]), under the same
//! rules for files as anywhere else, so a sign-in can't travel. The code comes
//! from where the project is pushed, never from here: what isn't pushed stays,
//! and both the person and the agent are told.

use crate::completions;
use crate::machines::{self, Place, Start};
use anyhow::{bail, Context, Result};
use chrono::{Duration as Span, Utc};
use clap_complete::engine::ArgValueCompleter;
use fleet_core::adapter::AgentAdapter;
use fleet_core::host::Brought;
use fleet_core::machine::{clean_text, quote, Machine};
use fleet_core::pick::Verdict;
use fleet_core::project::{can_clone, clone_from, look, remote_id, Project};
use fleet_core::store::{HomeStatus, Store};
use fleet_core::{Home, Host, LaunchSpec, LimitMode, LoginModel, SessionStatus};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fmt::Write as _;
use std::io::{IsTerminal, Read, Write as _};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// An answer starts after this line; before it is a login's own output.
const SAID: &str = "fleet-carry 1";
const PATIENCE: Duration = Duration::from_secs(900);
/// More than any conversation, unpacked.
const MOST: u64 = 2 * 1024 * 1024 * 1024;

#[derive(clap::Args)]
pub struct Move {
    /// Start of the session id. It is looked for here and on your machines; `--on`
    /// says where it is.
    #[arg(add = ArgValueCompleter::new(completions::sessions))]
    pub session: String,
    /// A machine (see `fleet machines`), or `here` for this computer.
    #[arg(long, value_name = "MACHINE", add = ArgValueCompleter::new(completions::machines))]
    pub to: String,
    /// Account to go on as; otherwise the same one if it is signed in there, or the
    /// one with the most room.
    #[arg(long = "as")]
    pub account: Option<String>,
    /// The project's folder there, or where to clone it (`~/` is the home there).
    #[arg(long = "in", value_name = "FOLDER")]
    pub folder: Option<String>,
    /// Start a new conversation with a short brief instead of taking all of it along.
    #[arg(long)]
    pub fresh: bool,
    /// What the agent should do there; otherwise it says where things stand and waits.
    #[arg(long)]
    pub prompt: Option<String>,
    /// Print as JSON what would happen, and do nothing.
    #[arg(long)]
    pub plan: bool,
    /// Skip Fleet's question, once the person has agreed.
    #[arg(long)]
    pub yes: bool,
    /// Even while it is working: what comes after the copy stays behind.
    #[arg(long)]
    pub force: bool,
    /// With --yes: in the background there, without a terminal.
    #[arg(long, requires = "yes", conflicts_with = "plan")]
    pub detach: bool,
}

// ------------------------------------------------- what each end can be asked

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Ask {
    /// The conversation, and the state of the project it works on.
    Look { session: String },
    /// Its files, packed.
    Pack {
        agent: String,
        home: String,
        session: String,
    },
    /// Where it could go on here.
    Find(Wish),
    /// Get the project here.
    Clone {
        from: Vec<String>,
        folder: String,
        branch: Option<String>,
    },
    /// Keep what comes on the input, and the message for the agent.
    Put {
        agent: String,
        to: String,
        session: String,
        folder: String,
        message: String,
    },
}

#[derive(Debug, Serialize, Deserialize)]
struct Look {
    agent: String,
    agent_name: String,
    session_id: String,
    home: String,
    account: Option<String>,
    title: Option<String>,
    cwd: Option<String>,
    status: Option<SessionStatus>,
    /// The conversation's size; None if only a brief of it can go.
    bytes: Option<u64>,
    settings: Vec<String>,
    tokens: Option<i64>,
    project: Option<Project>,
    /// The top of the checkout, as a path below that computer's home folder.
    under_home: Option<String>,
    /// Where in the checkout it works.
    below: String,
    branch: Option<String>,
    commit: Option<String>,
    clone_from: Vec<String>,
    behind: Behind,
    brief: String,
}

/// What git has only on the computer the conversation comes from.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Behind {
    /// Some of the files that aren't committed.
    files: Vec<String>,
    files_count: usize,
    /// Commits on no remote, as far as that computer knows.
    commits: usize,
    stashes: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Wish {
    session: String,
    project: Option<Project>,
    under_home: Option<String>,
    below: String,
    branch: Option<String>,
    commit: Option<String>,
    /// The person's choice.
    folder: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct There {
    /// To work in.
    folder: String,
    /// The top of the checkout: where it is, or where a clone would go.
    top: String,
    /// The project is there. Without a project: the folder is.
    found: bool,
    /// The folder is there, but holds something else.
    other: bool,
    branch: Option<String>,
    has_commit: bool,
    /// Files changed there and not committed.
    changes: usize,
    /// Sessions working in it now.
    busy: usize,
    /// This conversation is open there already.
    open: bool,
    git: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct Kept {
    /// The agent's folder there.
    home: String,
    message: String,
    args: Vec<String>,
    newer: bool,
}

/// Run git without what a repository's own settings could start.
pub fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let o = Command::new("git")
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false"])
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.quotePath=false",
        ])
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&o.stdout).trim_end().to_string())
}

fn lines(s: Option<String>) -> Vec<String> {
    let s = s.unwrap_or_default();
    s.lines().map(str::to_string).collect()
}

fn is_id(s: &str) -> bool {
    let ok = |c: char| c.is_ascii_alphanumeric() || "-_".contains(c);
    !s.is_empty() && !s.starts_with('-') && s.len() < 200 && s.chars().all(ok)
}

fn text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn adapter_of(store: &Store, agent: &str) -> Result<std::sync::Arc<dyn AgentAdapter>> {
    let reg = crate::registry(store, None);
    let a = reg.get(agent).cloned();
    a.with_context(|| format!("this Fleet doesn't know the agent {}", clean_text(agent)))
}

fn home_at(store: &Store, path: &str) -> Result<Home> {
    let all = store.home_records(Some(HomeStatus::Followed))?;
    let h = all.iter().find(|h| h.path == Path::new(path));
    Ok(h.context("Fleet doesn't follow that folder")?.to_home())
}

pub fn behind(top: &Path) -> Behind {
    let changed = lines(git(top, &["status", "--porcelain"]));
    let commits = git(top, &["rev-list", "--count", "HEAD", "--not", "--remotes"]);
    Behind {
        files: changed
            .iter()
            .filter_map(|l| l.get(3..))
            .take(5)
            .map(str::to_string)
            .collect(),
        files_count: changed.len(),
        commits: commits.and_then(|n| n.parse().ok()).unwrap_or(0),
        stashes: lines(git(top, &["stash", "list"])).len(),
    }
}

fn look_at(session: &str) -> Result<Look> {
    let store = Store::open_default()?;
    crate::run_sync(&store, LimitMode::Cached, true)?;
    let found = store.find_sessions(session)?;
    let loc = match found.as_slice() {
        [one] => one,
        [] => bail!("no session starts with '{}'", clean_text(session)),
        _ => bail!("'{session}' matches several sessions: give more of the id"),
    };
    let id = &loc.session_id;
    if !is_id(id) {
        bail!("that session's id can't be used on another computer");
    }
    let home = store
        .home_record(&loc.home_id)?
        .context("the session's folder is unknown")?
        .to_home();
    let adapter = adapter_of(&store, &loc.agent)?;
    let host = Host::new();
    let live = store
        .sessions(true, false)?
        .into_iter()
        .find(|s| s.session.session_id == *id && s.session.agent == loc.agent)
        .map(|s| s.session);
    let d = adapter
        .session_digest(&host, &home, id)
        .context("Fleet can't read that conversation")?;
    let cwd = live.as_ref().and_then(|s| s.cwd.clone()).or(d.cwd.clone());
    let whole = adapter.conversation(&host, &home, id);
    let mine = dirs::home_dir();
    let at = cwd.as_deref().and_then(|c| look(c, mine.as_deref()));
    let name = adapter.manifest().name;
    let mut l = Look {
        agent: loc.agent.clone(),
        agent_name: name.into(),
        session_id: id.clone(),
        home: text(&home.path),
        account: loc.account.clone(),
        brief: crate::build_brief(name, &d, None, true),
        title: d.title.or(live.as_ref().and_then(|s| s.name.clone())),
        status: live.map(|s| s.status),
        bytes: whole.map(|c| {
            let sizes = c.files.iter().filter_map(|(_, f)| f.metadata().ok());
            sizes.map(|m| m.len()).sum()
        }),
        settings: d.settings,
        tokens: store.session_context_tokens(&loc.agent, id)?,
        project: None,
        under_home: None,
        below: String::new(),
        branch: None,
        commit: None,
        clone_from: vec![],
        behind: Behind::default(),
        cwd: cwd.as_deref().map(text),
    };
    if let (Some((project, top, branch)), Some(cwd)) = (at, cwd) {
        let config = git(&top, &["rev-parse", "--git-common-dir"])
            .and_then(|c| std::fs::read_to_string(top.join(c).join("config")).ok());
        l.clone_from = clone_from(&config.unwrap_or_default());
        l.behind = behind(&top);
        l.commit = git(&top, &["rev-parse", "--verify", "-q", "HEAD"]);
        l.below = cwd.strip_prefix(&top).map(text).unwrap_or_default();
        let home = mine.as_deref();
        let under = home.and_then(|h| top.strip_prefix(h).ok());
        l.under_home = under.map(text);
        l.branch = branch;
        l.project = Some(project);
    }
    Ok(l)
}

#[derive(Serialize, Deserialize)]
struct Entry {
    name: String,
    len: u64,
}

/// One line that says what is in it, then the files after each other.
fn pack(agent: &str, home: &str, session: &str) -> Result<Vec<u8>> {
    let store = Store::open_default()?;
    let (adapter, host) = (adapter_of(&store, agent)?, Host::new());
    let home = home_at(&store, home)?;
    let c = adapter
        .conversation(&host, &home, session)
        .context("Fleet can't read that conversation")?;
    let (mut list, mut data) = (vec![], vec![]);
    for (name, path) in c.files {
        let mut b = host.read_from(adapter.manifest(), &path, 0)?;
        // The agent may be writing its next line.
        if name.ends_with(".jsonl") {
            let end = b.iter().rposition(|c| *c == b'\n').map_or(0, |i| i + 1);
            b.truncate(end);
        }
        let len = b.len() as u64;
        list.push(Entry { name, len });
        data.extend(b);
    }
    let mut z = flate2::write::GzEncoder::new(vec![], flate2::Compression::default());
    writeln!(z, "{}", serde_json::to_string(&list)?)?;
    z.write_all(&data)?;
    Ok(z.finish()?)
}

fn unpack(packed: &[u8], session: &str) -> Result<Vec<(String, Vec<u8>)>> {
    let mut all = vec![];
    flate2::read::GzDecoder::new(packed)
        .take(MOST)
        .read_to_end(&mut all)
        .context("the conversation arrived damaged; nothing was changed")?;
    let end = all.iter().position(|b| *b == b'\n');
    let (head, mut rest) = all.split_at(end.context("the conversation arrived damaged")? + 1);
    let list: Vec<Entry> = serde_json::from_slice(head)?;
    let main = format!("{session}.jsonl");
    let mut out = vec![];
    for (i, e) in list.into_iter().enumerate() {
        let plain = |p: &str| {
            let mut c = Path::new(p).components();
            c.all(|c| matches!(c, Component::Normal(_))) && !p.contains('\\')
        };
        let below = e.name.strip_prefix(&format!("{session}/"));
        let ok = (i == 0 && e.name == main) || (i > 0 && below.is_some_and(plain));
        let len = usize::try_from(e.len)?;
        if !ok || len > rest.len() {
            bail!("that isn't one conversation; nothing was changed");
        }
        let (now, later) = rest.split_at(len);
        out.push((e.name, now.to_vec()));
        rest = later;
    }
    Ok(out)
}

fn person_folder(said: &str) -> Result<PathBuf> {
    let home = dirs::home_dir().context("no home folder")?;
    let p = match said.trim_end_matches('/') {
        "" if said.starts_with('/') => "/".into(),
        "" | "~" => home,
        s => crate::expand_tilde(Path::new(s)),
    };
    if !p.is_absolute() || p.components().any(|c| c == Component::ParentDir) {
        bail!("give a whole path, starting with / or ~/");
    }
    Ok(p)
}

fn same(a: &Project, b: &Project) -> bool {
    let has = |x: &Project, y: &Project| x.remotes.first().is_some_and(|o| y.remotes.contains(o));
    has(a, b) || has(b, a)
}

fn find(w: &Wish) -> Result<There> {
    let store = Store::open_default()?;
    crate::run_sync(&store, LimitMode::Cached, false)?;
    let home = dirs::home_dir().context("no home folder")?;
    let live = store.sessions(true, false)?;
    let open = live.iter().any(|s| s.session.session_id == w.session);
    let mut t = There {
        folder: String::new(),
        top: String::new(),
        found: false,
        other: false,
        branch: None,
        has_commit: false,
        changes: 0,
        busy: 0,
        open,
        git: git(&home, &["--version"]).is_some(),
    };
    let chosen = w.folder.as_deref().map(person_folder).transpose()?;
    let Some(p) = &w.project else {
        let f = chosen.unwrap_or(home);
        t.found = f.is_dir();
        (t.top, t.folder) = (text(&f), text(&f));
        return Ok(t);
    };
    // Its own name, wherever it came from, for one folder only.
    let name: String = p
        .name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || "-_.".contains(c) {
                c
            } else {
                '-'
            }
        })
        .collect();
    let name = match name.trim_start_matches(['.', '-']) {
        "" => "project",
        n => n,
    };
    let mut maybe: Vec<PathBuf> = vec![];
    if let Some(f) = &chosen {
        maybe.push(f.clone());
    } else {
        let used = store.checkouts(Utc::now() - Span::days(365))?;
        maybe.extend(used.into_iter().map(|c| c.folder.into()));
        maybe.extend(w.under_home.iter().map(|u| home.join(u)));
        maybe.push(home.join(name));
        for d in ["src", "code", "projects", "dev", "work", "repos", "git"] {
            maybe.push(home.join(d).join(name));
        }
    }
    let mut hits = vec![];
    for f in maybe {
        if let Some((q, top, branch)) = look(&f, Some(&home)) {
            if same(p, &q) {
                hits.push((top, branch));
            }
        }
    }
    // The one on the same branch, else the one used last.
    let on = |b: &Option<String>| b.is_some() && *b == w.branch;
    let i = hits.iter().position(|(_, b)| on(b)).unwrap_or(0);
    if let Some((top, branch)) = hits.into_iter().nth(i) {
        let below = top.join(&w.below);
        let within = |s: &&fleet_core::store::SessionView| {
            let at = s.session.cwd.as_deref();
            s.session.status == SessionStatus::Working && at.is_some_and(|d| d.starts_with(&top))
        };
        t.busy = live.iter().filter(within).count();
        t.has_commit = w.commit.as_deref().is_some_and(|c| {
            let hex = c.len() >= 40 && c.chars().all(|c| c.is_ascii_hexdigit());
            hex && git(&top, &["cat-file", "-e", &format!("{c}^{{commit}}")]).is_some()
        });
        t.changes = lines(git(&top, &["status", "--porcelain"])).len();
        t.found = true;
        t.branch = branch;
        t.folder = text(match &chosen {
            Some(f) if f.starts_with(&top) && f != &top => f,
            _ if below.starts_with(&top) && below.is_dir() => &below,
            _ => &top,
        });
        t.top = text(&top);
        return Ok(t);
    }
    let free = |f: &PathBuf| !f.exists();
    let top = chosen.unwrap_or_else(|| {
        let more = (2..100).map(|n| home.join(format!("{name}-{n}")));
        let mut names = std::iter::once(home.join(name)).chain(more);
        names.find(free).unwrap_or_else(|| home.join(name))
    });
    t.other = !free(&top);
    (t.top, t.folder) = (text(&top), text(&top));
    Ok(t)
}

fn clone(from: &[String], folder: &str, branch: Option<&str>) -> Result<()> {
    let to = person_folder(folder)?;
    if to.exists() {
        bail!("{} is there already", to.display());
    }
    if let Some(d) = to.parent() {
        std::fs::create_dir_all(d)?;
    }
    let person = std::io::stdin().is_terminal();
    let from: Vec<&String> = from.iter().filter(|u| can_clone(u)).collect();
    // Every address without a question first: one may simply work. Only then
    // may git ask a person for a password or about a new host.
    let quiet = from.iter().map(|u| (u, false));
    let asking = from.iter().map(|u| (u, true)).filter(|_| person);
    let mut said = vec![];
    for (url, ask) in quiet.chain(asking) {
        eprintln!("Cloning {url}");
        let mut c = Command::new("git");
        c.args(["-c", "core.hooksPath=/dev/null", "clone", "--"]);
        c.arg(url).arg(&to);
        if !ask {
            c.env("GIT_TERMINAL_PROMPT", "0")
                .env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes")
                .stdin(Stdio::null());
        }
        // Its progress is for a person; the reason for a failure is for all.
        let o = if person {
            c.stdout(Stdio::null()).spawn()?.wait_with_output()?
        } else {
            c.output()?
        };
        if o.status.success() {
            // One that was never pushed isn't there: then it stays on the usual
            // one, and that is said.
            let plain = |b: &&str| !b.starts_with('-') && !b.chars().any(char::is_control);
            if let Some(b) = branch.filter(plain) {
                git(&to, &["switch", "-q", b]);
            }
            return Ok(());
        }
        let err = String::from_utf8_lossy(&o.stderr);
        let why = err.lines().rev().find(|l| l.starts_with("fatal:"));
        said.extend(why.map(|w| format!("{url}: {}", clean_text(w))));
    }
    said.dedup();
    let why = said.join("; ");
    bail!(
        "the project couldn't be cloned there{}{why}",
        if why.is_empty() { "" } else { ": " }
    )
}

fn put(
    agent: &str,
    to: &str,
    session: &str,
    folder: &str,
    message: &str,
    packed: &[u8],
) -> Result<Kept> {
    if !is_id(session) {
        bail!("that isn't a session's id");
    }
    let store = Store::open_default()?;
    crate::run_sync(&store, LimitMode::Cached, false)?;
    let rec = crate::target_home(&store, to)?;
    if rec.agent != agent {
        bail!("{} belongs to another agent", rec.label);
    }
    let home = rec.to_home();
    let (adapter, host) = (adapter_of(&store, agent)?, Host::new());
    // The agent knows it by its real path.
    let folder = Path::new(folder)
        .canonicalize()
        .with_context(|| format!("{} isn't there", clean_text(folder)))?;
    let mut kept = Kept {
        home: text(&home.path),
        message: String::new(),
        args: vec![],
        newer: false,
    };
    if !packed.is_empty() {
        let live = store.sessions(true, false)?;
        if live.iter().any(|s| s.session.session_id == session) {
            bail!("that conversation is open there already: go on in that one");
        }
        let dir = adapter
            .conversations_for(&home, &folder)
            .context("a whole conversation can't be put there; use --fresh")?;
        let files = unpack(packed, session)?;
        let m = adapter.manifest();
        let apart = |e: anyhow::Error| {
            e.context(
                "both computers have gone on with this conversation, each in its own way. \
                 Nothing was changed; --fresh starts a new one with a brief",
            )
        };
        // All of them first, so that a refusal changes nothing.
        for (name, data) in &files {
            host.compare(m, data, &dir.join(name)).map_err(apart)?;
        }
        for (i, (name, data)) in files.iter().enumerate() {
            let how = host.bring(m, data, &dir.join(name))?;
            kept.newer |= i == 0 && how == Brought::Newer;
        }
        // Read here, not taken from the other computer's word.
        let c = adapter.conversation(&host, &home, session);
        kept.args = c.context("the conversation didn't arrive")?.resume;
        let d = adapter.session_digest(&host, &home, session);
        kept.args.extend(d.map(|d| d.settings).unwrap_or_default());
    }
    kept.message = text(&keep_task(message)?);
    Ok(kept)
}

/// Keep a message for an agent about to start; [`take_task`] reads it, once.
pub fn keep_task(message: &str) -> Result<PathBuf> {
    let dir = Host::new().cache_dir().join("moved");
    std::fs::create_dir_all(&dir)?;
    let mut f = tempfile::Builder::new().prefix("task-").tempfile_in(dir)?;
    f.write_all(message.as_bytes())?;
    Ok(f.into_temp_path().keep()?)
}

fn answer(ask: Ask, input: &[u8]) -> Result<Vec<u8>> {
    let j = |v: Result<serde_json::Value, serde_json::Error>| Ok(v?.to_string().into_bytes());
    match ask {
        Ask::Look { session } => j(serde_json::to_value(look_at(&session)?)),
        Ask::Pack {
            agent,
            home,
            session,
        } => pack(&agent, &home, &session),
        Ask::Find(w) => j(serde_json::to_value(find(&w)?)),
        Ask::Clone {
            from,
            folder,
            branch,
        } => {
            clone(&from, &folder, branch.as_deref())?;
            Ok(b"true".into())
        }
        Ask::Put {
            agent,
            to,
            session,
            folder,
            message,
        } => j(serde_json::to_value(put(
            &agent, &to, &session, &folder, &message, input,
        )?)),
    }
}

/// `fleet carry`: how another computer's Fleet asks.
pub fn asked(ask: &str) -> Result<()> {
    let ask: Ask = serde_json::from_str(ask).context("a newer Fleet is needed for that")?;
    let mut input = vec![];
    if matches!(ask, Ask::Put { .. }) {
        std::io::stdin().lock().take(MOST).read_to_end(&mut input)?;
    }
    let said = answer(ask, &input)?;
    let mut out = std::io::stdout().lock();
    write!(out, "\n{SAID}\n")?;
    out.write_all(&said)?;
    out.flush()?;
    Ok(())
}

// ------------------------------------------------------------- the two ends

enum End {
    Here,
    There(Box<Machine>),
}

impl End {
    fn of(store: &Store, name: Option<&str>) -> Result<Self> {
        let Some(n) = name else { return Ok(End::Here) };
        let m = machines::heard_lately(store, n, None)?;
        if !m.report.as_ref().is_some_and(|r| r.machine.moves) {
            bail!(
                "the Fleet on {0} is too old to move work. Update it first: fleet machines install {0}",
                m.name
            );
        }
        Ok(End::There(Box::new(m)))
    }

    fn machine(&self) -> Option<&Machine> {
        match self {
            End::Here => None,
            End::There(m) => Some(m),
        }
    }

    fn name(&self) -> &str {
        self.machine().map_or("this computer", |m| &m.name)
    }

    fn script(m: &Machine, ask: &Ask) -> Result<String> {
        let ask = serde_json::to_string(ask)?;
        Ok(format!("{}\"$F\" carry {}", m.way.prelude(), quote(&ask)))
    }

    fn bytes(&self, ask: Ask, input: Vec<u8>) -> Result<Vec<u8>> {
        let m = match self {
            End::Here => return answer(ask, &input),
            End::There(m) => m,
        };
        let script = machines::sh(&Self::script(m, &ask)?);
        let said =
            machines::talk_bytes(&m.way, &script, input, PATIENCE, MOST).map_err(|(_, why)| {
                let why = why.strip_prefix("fleet: ").unwrap_or(&why).to_string();
                anyhow::anyhow!("{}: {why}", m.name)
            })?;
        let mark = format!("\n{SAID}\n").into_bytes();
        let at = said.windows(mark.len()).position(|w| w == mark);
        let at = at.with_context(|| format!("{} didn't answer like Fleet does", m.name))?;
        Ok(said[at + mark.len()..].to_vec())
    }

    fn ask<T: DeserializeOwned>(&self, ask: Ask, input: Vec<u8>) -> Result<T> {
        serde_json::from_slice(&self.bytes(ask, input)?)
            .with_context(|| format!("{} gave an answer this Fleet can't read", self.name()))
    }

    /// With a person there, git may ask for a passphrase and show how far it is.
    fn clone(&self, ask: Ask) -> Result<()> {
        match self {
            End::There(m) if !machines::no_terminal() => {
                let script = machines::sh(&format!("{} >/dev/null", Self::script(m, &ask)?));
                let spec = machines::ssh_spec(&m.way, true, &script);
                if crate::run_spec(&spec)? != 0 {
                    bail!(
                        "the project isn't on {} yet, so nothing was started",
                        m.name
                    );
                }
                Ok(())
            }
            _ => self.bytes(ask, vec![]).map(|_| ()),
        }
    }
}

/// The computer that has the conversation; None is this one.
fn whose(store: &Store, session: &str) -> Result<Option<String>> {
    crate::run_sync(store, LimitMode::Cached, true)?;
    if !store.find_sessions(session)?.is_empty() {
        return Ok(None);
    }
    let all = store.machines()?;
    let has = |m: &&Machine| {
        let mut s = m.report.iter().flat_map(|r| &r.sessions);
        s.any(|s| s.session.session_id.starts_with(session))
    };
    let on: Vec<&Machine> = all.iter().filter(has).collect();
    match on.as_slice() {
        [one] => Ok(Some(one.name.clone())),
        [] => bail!(
            "no session starts with '{}' here or among what runs on your machines (for one that ended there, add --on <machine>)",
            clean_text(session)
        ),
        _ => bail!("several machines have that session: say which with --on <machine>"),
    }
}

// --------------------------------------------------------- what is said about it

fn count(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

impl Behind {
    pub fn said(&self) -> Vec<String> {
        let mut v = vec![];
        if self.files_count > 0 {
            let names: Vec<String> = self.files.iter().map(|f| clean_text(f)).collect();
            let more = self.files_count.saturating_sub(names.len());
            let more = if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            };
            let n = count(self.files_count, "file");
            v.push(format!("{n} not committed: {}{more}", names.join(", ")));
        }
        if self.commits > 0 {
            v.push(format!("{} not pushed", count(self.commits, "commit")));
        }
        if self.stashes > 0 {
            let s = if self.stashes == 1 { "" } else { "es" };
            v.push(format!("{} git stash{s}", self.stashes));
        }
        v
    }
}

/// How the project there differs from what the conversation knows.
fn differs(l: &Look, t: &There) -> Vec<String> {
    let mut v = vec![];
    if l.project.is_none() || !t.found {
        return v;
    }
    if t.branch != l.branch {
        let b = |b: &Option<String>| b.as_deref().map_or("no branch".into(), clean_text);
        v.push(format!(
            "it is on {} there, not on {}",
            b(&t.branch),
            b(&l.branch)
        ));
    }
    if !t.has_commit && l.commit.is_some() {
        v.push("the latest commit from before isn't there yet: fetch it, if it was pushed".into());
    }
    if t.changes > 0 {
        let n = count(t.changes, "file");
        v.push(format!("{n} there changed and not committed"));
    }
    v
}

/// The first thing the agent hears there.
fn first_words(l: &Look, t: &There, prompt: Option<&str>) -> String {
    let mut s = String::from("This conversation has moved to another computer. ");
    match (&l.project, &l.cwd) {
        (Some(_), Some(old)) => {
            let _ = write!(
                s,
                "The project is in {} here; before, the work was in {}. Read older paths that way.",
                t.folder,
                clean_text(old)
            );
        }
        _ => {
            let _ = write!(
                s,
                "You are in {} now, and the files from before are not here.",
                t.folder
            );
        }
    }
    let behind = l.behind.said();
    if !behind.is_empty() {
        let _ = write!(
            s,
            " Left behind on the other computer: {}.",
            behind.join("; ")
        );
    }
    let differs = differs(l, t);
    if !differs.is_empty() {
        let _ = write!(s, " About the project here: {}.", differs.join("; "));
    }
    s.push_str(" Look at its state before you change anything. ");
    s.push_str(match prompt {
        Some(p) => p,
        None => "Then say in a few lines where things stand, and wait for me.",
    });
    s
}

/// What may go with a brief. The other computer said it, so nothing that lets
/// an agent do more than it would by itself.
pub fn tame(settings: &[String]) -> Vec<String> {
    let plain = |v: &str| {
        let ok = |c: char| c.is_ascii_alphanumeric() || "-._[]/:".contains(c);
        !v.is_empty() && !v.starts_with('-') && v.chars().all(ok)
    };
    let pairs = settings.chunks(2).filter(|p| p.len() == 2).filter(|p| {
        let modes = ["default", "acceptEdits", "plan", "auto"];
        match p[0].as_str() {
            "--model" | "--effort" => plain(&p[1]),
            "--permission-mode" => modes.contains(&p[1].as_str()),
            _ => false,
        }
    });
    pairs.flatten().cloned().collect()
}

// ------------------------------------------------------------------ the move

/// Who it goes on as there: `to` for that Fleet, and what they are called.
struct As {
    to: String,
    account: Option<String>,
    name: String,
    notes: Vec<String>,
}

fn choose(store: &Store, l: &Look, dst: &End, said: Option<&str>) -> Result<Option<As>> {
    let adapter = adapter_of(store, &l.agent)?;
    let on = dst.machine().map(|m| m.name.as_str());
    let everyone = machines::everyone(store, Utc::now())?;
    let there = everyone.at(on.map_or(Place::Here, Place::On));
    let mut picks = fleet_core::pick::rank(&there, &store.policies()?, Utc::now());
    picks.retain(|p| p.agent.as_deref() == Some(&l.agent));
    let mut notes = vec![];
    let who = |to: String, p: &fleet_core::pick::Pick, notes: Vec<String>| As {
        to,
        account: Some(p.account.clone()),
        name: p.name.clone(),
        notes,
    };
    if let Some(said) = said {
        let (to, called) = match dst.machine() {
            Some(m) => machines::target(store, m, said)?,
            None => {
                let h = crate::target_home(store, said)?;
                (text(&h.path), h.label)
            }
        };
        let homes = machines::homes(store)?;
        let folder = homes.iter().find(|h| {
            h.machine.as_deref() == on && text(&h.home.path) == to && h.home.agent == l.agent
        });
        let account = match folder {
            Some(h) => h.current.as_ref().and_then(|c| c.account.clone()),
            None => there
                .iter()
                .map(|a| &a.account)
                .find(|a| **a == to)
                .cloned(),
        };
        if let Some(p) = picks.iter().find(|p| Some(&p.account) == account.as_ref()) {
            if p.verdict == Verdict::Blocked {
                notes.push(format!("{}: {}", p.name, p.reason));
            }
            return Ok(Some(who(to, p, notes)));
        }
        if account.is_some() {
            bail!(
                "{called} isn't a {} account, and a conversation can't move between agents",
                l.agent_name
            );
        }
        return Ok(Some(As {
            to,
            account: None,
            name: called,
            notes,
        }));
    }
    let same = |p: &&fleet_core::pick::Pick| Some(&p.account) == l.account.as_ref();
    let open = |p: &&fleet_core::pick::Pick| p.verdict != Verdict::Blocked;
    let best = picks.iter().filter(open).find(same);
    if let Some(p) = best.or_else(|| picks.iter().find(open)).or(picks.first()) {
        if p.verdict == Verdict::Blocked {
            notes.push(format!("{}: {}", p.name, p.reason));
        }
        return Ok(Some(who(p.account.clone(), p, notes)));
    }
    if adapter.login_model() == LoginModel::PerProvider {
        let homes = machines::homes(store)?;
        let mut homes = homes.iter().filter(|h| {
            h.machine.as_deref() == on
                && h.home.agent == l.agent
                && h.home.status == HomeStatus::Followed
        });
        return Ok(homes.next().map(|h| As {
            to: text(&h.home.path),
            account: None,
            name: l.agent_name.clone(),
            notes,
        }));
    }
    Ok(None)
}

/// Make the agent ready there: installed and signed in. Only with a person.
fn ready(store: &Store, l: &Look, dst: &mut End, said: Option<&str>) -> Result<Option<As>> {
    let name = dst.name().to_string();
    let nobody = |on: &str| {
        format!(
            "nobody is signed in to {} on {name}: fleet account add <name> --agent {}{on}",
            l.agent_name,
            l.agent.split('-').next().unwrap_or(&l.agent)
        )
    };
    let End::There(m) = dst else {
        return Ok(Some(
            choose(store, l, dst, said)?.with_context(|| nobody(""))?,
        ));
    };
    let adapter = adapter_of(store, &l.agent)?;
    let person = !machines::no_terminal();
    if let Some(p) = adapter.program() {
        if machines::has(m, p.name) == Some(false) {
            if !person {
                bail!("{} isn't installed on {name}: fleet account add <name> --agent {} --on {name} offers to", l.agent_name, p.name);
            }
            if !machines::agent_ready(store, m, adapter.as_ref())? {
                return Ok(None);
            }
            **m = store.machine(&name)?;
        }
    }
    if let Some(a) = choose(store, l, dst, said)? {
        return Ok(Some(a));
    }
    let End::There(m) = dst else { unreachable!() };
    let own = m
        .report
        .iter()
        .flat_map(|r| &r.homes)
        .find(|h| h.home.agent == l.agent && h.home.status == HomeStatus::Followed);
    let Some(id) = own.map(|h| h.home.id.clone()).filter(|_| person) else {
        bail!("{}", nobody(&format!(" --on {name}")));
    };
    println!("Nobody is signed in to {} on {name}.", l.agent_name);
    if !crate::confirm("Sign in there now?")? {
        return Ok(None);
    }
    machines::sign_in(store, m, &id)?;
    **m = store.machine(&name)?;
    let a = choose(store, l, dst, said)?;
    Ok(Some(a.with_context(|| nobody(&format!(" --on {name}")))?))
}

fn size(b: u64) -> String {
    match b {
        b if b >= 1_000_000 => format!("{:.0} MB", b as f64 / 1e6),
        b => format!("{} KB", b.div_ceil(1000)),
    }
}

fn notes(
    store: &Store,
    l: &Look,
    dst: &End,
    src: &End,
    t: &There,
    a: &As,
    whole: bool,
) -> Result<Vec<String>> {
    let mut v = a.notes.clone();
    if l.status.is_some() {
        v.push(format!(
            "It is still open on {}. Close it there: two copies would go separate ways.",
            src.name()
        ));
    }
    if whole {
        v.push(format!(
            "The conversation holds what the agent has read, which can include secrets. {} will have a copy.",
            dst.name()
        ));
    }
    if let Some(n) = l.tokens.filter(|_| whole) {
        v.push(format!(
            "Its first reply there reads about {} tokens again. --fresh is cheaper: a new conversation with a brief.",
            crate::tokens(n)
        ));
    }
    if let (Some(from), Some(to)) = (&l.account, &a.account) {
        if fleet_core::store::org_of(from) != fleet_core::store::org_of(to) {
            let yours = machines::accounts(store, Utc::now())?;
            let yours = yours
                .iter()
                .find(|x| x.account == *to)
                .and_then(|x| x.yours);
            v.push(crate::org_note(&a.name, yours));
        }
    }
    if t.busy > 0 {
        v.push("Another agent is working in that folder now.".into());
    }
    v.extend(
        differs(l, t)
            .into_iter()
            .map(|d| format!("About the project: {d}.")),
    );
    if let (Some(m), None) = (dst.machine(), t.open.then_some(())) {
        if machines::has(m, "tmux") == Some(false) {
            v.push(format!(
                "{} has no tmux, so the agent stops when the connection does.",
                m.name
            ));
        }
    }
    Ok(v.iter().map(|n| clean_text(n)).collect())
}

pub fn run(o: &Move, on: Option<&str>) -> Result<u8> {
    let store = Store::open_default()?;
    if !is_id(&o.session) {
        bail!("that isn't a session's id");
    }
    let from = match on {
        Some(m) => Some(store.machine(m)?.name),
        None => whose(&store, &o.session)?,
    };
    let to = match o.to.as_str() {
        "here" => None,
        m => Some(store.machine(m)?.name),
    };
    let src = End::of(&store, from.as_deref())?;
    let mut dst = End::of(&store, to.as_deref())?;
    if from == to {
        bail!(
            "that conversation is on {} already. To go on there as another account: fleet continue {} --as <account>",
            dst.name(),
            o.session
        );
    }
    if o.detach && dst.machine().is_none() {
        bail!("--detach is for work on another machine");
    }
    let l: Look = src.ask(
        Ask::Look {
            session: o.session.clone(),
        },
        vec![],
    )?;
    if !is_id(&l.session_id) {
        bail!("that session's id can't be used on another computer");
    }
    use SessionStatus::{Shell, Working};
    if matches!(l.status, Some(Working | Shell)) && !o.force && !o.plan {
        bail!(
            "it is working on {} right now. Let it finish or stop it first, so nothing is missing, or pass --force",
            src.name()
        );
    }
    let wish = |folder: Option<String>| Wish {
        session: l.session_id.clone(),
        project: l.project.clone(),
        under_home: l.under_home.clone(),
        below: l.below.clone(),
        branch: l.branch.clone(),
        commit: l.commit.clone(),
        folder,
    };
    let mut t: There = dst.ask(Ask::Find(wish(o.folder.clone())), vec![])?;
    let whole = l.bytes.is_some() && !o.fresh;
    if t.open && whole {
        bail!(
            "that conversation is open on {} already: go on in that one",
            dst.name()
        );
    }
    let clones = l.project.is_some() && !t.found;
    let from_where: Vec<String> = l
        .clone_from
        .iter()
        .filter(|u| can_clone(u))
        .cloned()
        .collect();
    let p_name = l.project.as_ref().map(|p| clean_text(&p.name));
    if let (Some(p), true) = (&p_name, clones) {
        if t.other {
            bail!(
                "{} on {} is there, but isn't {p}. Choose another with --in <folder>",
                t.top,
                dst.name()
            );
        }
        if !t.git {
            bail!(
                "git isn't installed on {}, so {p} can't be cloned there",
                dst.name()
            );
        }
        // Its address must be the project's own.
        let own = |u: &String| {
            let id = remote_id(u);
            l.project.iter().any(|p| p.remotes.first() == id.as_ref())
        };
        if !from_where.iter().any(own) {
            bail!("{p} isn't on {} and has no address to clone it from. Push it somewhere, or put it there and say where with --in <folder>", dst.name());
        }
    }
    if l.project.is_none() && !t.found {
        bail!("there is no folder {} on {}", t.top, dst.name());
    }
    let who = if o.plan {
        choose(&store, &l, &dst, o.account.as_deref())?
    } else {
        match ready(&store, &l, &mut dst, o.account.as_deref())? {
            Some(a) => Some(a),
            None => {
                println!("Not moving.");
                return Ok(1);
            }
        }
    };
    let title = l.title.as_deref().map_or(l.session_id.clone(), clean_text);
    let name = dst.name().to_string();
    let tamed = tame(&l.settings);
    if o.plan {
        let missing = dst.machine().and_then(|m| {
            let p = adapter_of(&store, &l.agent).ok()?.program()?;
            (machines::has(m, p.name) == Some(false)).then_some("agent")
        });
        let notes = match &who {
            Some(a) => notes(&store, &l, &dst, &src, &t, a, whole)?,
            None => vec![],
        };
        crate::print_json(&json!({
            "session_id": l.session_id,
            "title": title,
            "agent": l.agent,
            "from": from,
            "to": to,
            "working": matches!(l.status, Some(Working | Shell)),
            "whole": whole,
            "can_move_whole": l.bytes.is_some(),
            "bytes": l.bytes,
            "context_tokens": l.tokens,
            "project": p_name,
            "folder": t.folder,
            "clone": clones,
            "clone_from": from_where.first().filter(|_| clones),
            "stays_behind": l.behind.said(),
            // What has to happen there first: the agent installed, or a sign-in.
            "needs": missing.or(who.is_none().then_some("sign-in")),
            "account": who.as_ref().and_then(|a| a.account.clone()),
            "as": who.as_ref().map(|a| a.name.clone()),
            "settings": tamed,
            "background": dst.machine().is_some_and(|m| machines::has(m, "tmux") != Some(false)),
            "notes": notes,
        }));
        return Ok(0);
    }
    let a = who.context("nobody to go on as")?;
    println!("Move '{title}' from {} to {name}:", src.name());
    match (whole, l.bytes) {
        (true, Some(b)) => println!("  Conversation  all of it, {}", size(b)),
        (_, Some(_)) => println!("  Conversation  a new one, with a brief of this one"),
        _ => println!(
            "  Conversation  a new one, with a brief: {} can't take a whole one along",
            l.agent_name
        ),
    }
    match (&p_name, clones) {
        (Some(p), true) => println!(
            "  Project       {p}, cloned from {} to {}",
            from_where[0], t.top
        ),
        (Some(p), false) => println!("  Project       {p}, in {}", t.folder),
        (None, _) => println!("  Folder        {} (it worked in no project)", t.folder),
    }
    println!("  Account       {}", clean_text(&a.name));
    if !tamed.is_empty() {
        println!("  Settings      {}", tamed.join(" "));
    }
    let behind = l.behind.said();
    if !behind.is_empty() {
        println!("  Stays behind on {}:", src.name());
        behind.iter().for_each(|b| println!("    {b}"));
        println!("    (commit and push it first if the agent needs it)");
    }
    for n in notes(&store, &l, &dst, &src, &t, &a, whole)? {
        println!("  - {n}");
    }
    if !o.yes && !crate::confirm("Go ahead?")? {
        println!("Not moving.");
        return Ok(1);
    }

    if clones {
        dst.clone(Ask::Clone {
            from: from_where,
            folder: t.top.clone(),
            branch: l.branch.clone(),
        })?;
        t = dst.ask(Ask::Find(wish(Some(t.top.clone()))), vec![])?;
        // As if it had been found there, down to the folder inside it.
        let deeper = Path::new(&t.top).join(&l.below);
        if !l.below.is_empty() && t.found {
            if let Ok(d) = dst.ask::<There>(Ask::Find(wish(Some(text(&deeper)))), vec![]) {
                if d.found {
                    t = d;
                }
            }
        }
    }
    let words = first_words(&l, &t, o.prompt.as_deref());
    let (packed, message) = if whole {
        eprintln!("Copying the conversation…");
        let ask = Ask::Pack {
            agent: l.agent.clone(),
            home: l.home.clone(),
            session: l.session_id.clone(),
        };
        (src.bytes(ask, vec![])?, words)
    } else {
        let brief = format!("{}\n## Now\n{words}\n", l.brief);
        (vec![], brief)
    };
    let kept: Kept = dst.ask(
        Ask::Put {
            agent: l.agent.clone(),
            to: a.to.clone(),
            session: l.session_id.clone(),
            folder: t.folder.clone(),
            message,
        },
        packed,
    )?;
    if kept.newer {
        eprintln!("{name} already had more of this conversation; it goes on from there.");
    }
    let args = if whole { kept.args } else { tamed };
    if let Some(m) = dst.machine() {
        let mut run = vec![
            "run".to_string(),
            kept.home,
            format!("--task-file={}", kept.message),
        ];
        if !args.is_empty() {
            run.push("--".into());
            run.extend(args);
        }
        let s = Start {
            args: run,
            name: &a.name,
            folder: Some(&t.folder),
            detach: o.detach,
            plan: false,
        };
        let code = machines::start(m, &s)?;
        machines::after(&store, m);
        return Ok(code);
    }
    let mut args = args;
    args.push(take_task(Path::new(&kept.message))?);
    let home = home_at(&store, &kept.home)?;
    let spec: LaunchSpec = adapter_of(&store, &l.agent)?.launch_command(&home, &args);
    let spec = LaunchSpec {
        cwd: Some(t.folder.into()),
        ..spec
    };
    Ok(crate::exit_code(crate::run_spec(&spec)?))
}

/// The message kept for an agent; read once.
pub fn take_task(file: &Path) -> Result<String> {
    let ours = Host::new().cache_dir().join("moved");
    if file.parent() != Some(&ours) {
        bail!("that isn't a message Fleet kept");
    }
    let s = std::fs::read_to_string(file).context("reading the message for the agent")?;
    std::fs::remove_file(file).ok();
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pack_holds_one_conversation_and_nothing_else() {
        let pack = |list: &[(&str, &str)]| {
            let e: Vec<Entry> = list
                .iter()
                .map(|(n, d)| Entry {
                    name: n.to_string(),
                    len: d.len() as u64,
                })
                .collect();
            let mut z = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
            writeln!(z, "{}", serde_json::to_string(&e).unwrap()).unwrap();
            list.iter()
                .for_each(|(_, d)| z.write_all(d.as_bytes()).unwrap());
            z.finish().unwrap()
        };
        let good = pack(&[("s1.jsonl", "a\n"), ("s1/subagents/x.jsonl", "b\n")]);
        let files = unpack(&good, "s1").unwrap();
        assert_eq!(files[1], ("s1/subagents/x.jsonl".into(), b"b\n".to_vec()));
        for bad in ["s2.jsonl", "s1/../../x", "/etc/x", "s1//..", "../s1.jsonl"] {
            assert!(
                unpack(&pack(&[("s1.jsonl", "a"), (bad, "b")]), "s1").is_err(),
                "{bad}"
            );
        }
        assert!(unpack(&good[..good.len() / 2], "s1").is_err());
    }

    #[test]
    fn another_computer_cant_lift_an_agents_limits() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let sent = s(&[
            "--model",
            "m-1",
            "--permission-mode",
            "bypassPermissions",
            "--effort",
            "high",
        ]);
        assert_eq!(tame(&sent), s(&["--model", "m-1", "--effort", "high"]));
        assert!(tame(&s(&["--dangerously-skip-permissions", "--model"])).is_empty());
    }
}
