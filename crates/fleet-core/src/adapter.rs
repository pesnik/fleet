//! The harness adapter seam. One implementation per coding agent.

use crate::host::Host;
use crate::model::{Home, LimitWindow, LoginObservation, RequestRecord, Session, SessionDigest};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What an adapter may touch. The host enforces it (see `Host`).
#[derive(Debug, Clone)]
pub struct AdapterManifest {
    /// Adapter id, e.g. "claude-code".
    pub id: &'static str,
    pub name: &'static str,
    /// Glob patterns (may start with `~/`) of paths the adapter may read.
    pub reads: Vec<String>,
    /// Glob patterns of paths the adapter may create files in (never overwrite).
    pub writes: Vec<String>,
    /// Program names the adapter may execute, e.g. "claude".
    pub runs: Vec<String>,
    /// Tables it may read in SQLite files among `reads` (see `Host::query`).
    /// Any other table is refused: some agents keep credentials in the same file.
    pub db_tables: Vec<&'static str>,
    /// Glob patterns of files whose existence, size and change time the adapter
    /// may see, never their contents (see `Host::stamp`). This is where an agent
    /// keeps its sign-in: Fleet can tell that someone signed in or out without
    /// reading a secret.
    pub watches: Vec<String>,
    /// Vendor terms this adapter was checked against.
    pub vendor_terms: Vec<&'static str>,
    /// Minimum seconds between active probes of one account.
    pub min_probe_interval_secs: u64,
}

/// An agent's program, for a machine that may not have it yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Program {
    /// Its name on the PATH.
    pub name: &'static str,
    /// Its maker's own installer for macOS and Linux, as one line of shell. It
    /// must install for one user, without sudo.
    pub install: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitMode {
    /// Only what is already on disk; never runs anything.
    Cached,
    /// May run the agent's official CLI to refresh (respecting the manifest).
    Probe,
}

/// How an agent keeps track of who is signed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginModel {
    /// One account per home, named in a file: `login` with `Cached` returning
    /// `None` means signed out.
    OnDisk,
    /// One account per home that only the agent's CLI can name: `Cached`
    /// returning `None` means "can't tell", and the kernel asks with `Probe`
    /// now and then.
    AskCli,
    /// Several accounts at once, one or more per model provider. There is no
    /// "account of this home"; usage is told apart by provider.
    PerProvider,
}

impl AdapterManifest {
    /// What people type for it: the first word of its id.
    pub fn short(&self) -> &'static str {
        self.id.split('-').next().unwrap_or(self.id)
    }
}

/// Whether an agent has what Fleet ships for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    Missing,
    Current,
    /// Ours, from another version of Fleet.
    Old,
    /// Put there by someone else: leave it.
    Elsewhere,
}

/// An agent with a plugin system of its own, where Fleet can do more than add
/// a skill. All of it happens through the agent's own commands.
pub trait PluginHost {
    /// What the plugin adds, to finish "adds …".
    fn about(&self) -> &'static str;
    /// The folder, in Fleet's data folder, that it is installed from.
    fn folder(&self) -> &'static str;
    /// The files in that folder; `skill` is the text every agent gets.
    fn files(&self, skill: &'static str) -> Vec<(&'static str, &'static str)>;
    fn fit(&self, host: &Host, home: &Home, source: &Path) -> anyhow::Result<Fit>;
    fn add(&self, host: &Host, home: &Home, source: &Path, now: Fit) -> anyhow::Result<()>;
    fn remove(&self, host: &Host, home: &Home) -> anyhow::Result<()>;
}

#[derive(Debug, Clone, Default)]
pub struct ActivityBatch {
    pub requests: Vec<RequestRecord>,
    /// Opaque resume point; pass it back on the next call.
    pub cursor: serde_json::Value,
}

/// A command the CLI runs interactively (inheriting the terminal). Only ever the
/// agent's own official binary (rule M7).
#[derive(Debug, Clone, PartialEq)]
pub struct LaunchSpec {
    pub program: String,
    pub args: Vec<String>,
    /// `(name, Some(value))` sets, `(name, None)` removes.
    pub env: Vec<(String, Option<String>)>,
    pub cwd: Option<PathBuf>,
}

/// What `continue_session` prepared.
#[derive(Debug, Clone)]
pub struct ContinuePlan {
    /// Run this to resume the conversation in the target home.
    pub launch: LaunchSpec,
    /// Files copied into the target home (empty if the session was already there).
    pub copied: Vec<PathBuf>,
    /// Costs and caveats to show before running (e.g. prompt cache lost).
    pub warnings: Vec<String>,
}

/// A whole conversation, as files that only ever grow.
#[derive(Debug, Clone, Default)]
pub struct Conversation {
    /// Each file's place below [`AgentAdapter::conversations_for`], with `/`,
    /// and where it is now. The conversation itself is first.
    pub files: Vec<(String, PathBuf)>,
    /// The agent's arguments to go on with it.
    pub resume: Vec<String>,
}

pub trait AgentAdapter: Send + Sync {
    fn manifest(&self) -> &AdapterManifest;

    /// Candidate homes in every known layout. Those with `auto: false` are only
    /// proposals; the kernel decides which homes are followed (rule M6).
    fn discover(&self, host: &Host) -> anyhow::Result<Vec<Home>>;

    /// Build a `Home` for a path the user named or Fleet created.
    fn home_at(&self, host: &Host, path: &Path, layout: &str) -> anyhow::Result<Home>;

    /// Who the home is signed in as. `Probe` may run the agent's CLI
    /// (e.g. `auth status`); `Cached` reads files only.
    fn login(
        &self,
        host: &Host,
        home: &Home,
        mode: LimitMode,
    ) -> anyhow::Result<Option<LoginObservation>>;

    fn login_model(&self) -> LoginModel {
        LoginModel::OnDisk
    }

    /// Files that change when someone signs in or out of `home`; each must
    /// match the manifest's `watches`. When one changes, the next active sync
    /// asks the agent who is signed in there at once instead of waiting for
    /// its timer. None (the default) leaves the timer alone to notice.
    fn login_markers(&self, _home: &Home) -> Vec<PathBuf> {
        vec![]
    }

    /// Whether a plan is for one person, so that its organization has no other
    /// members or admins. Only where the provider says so.
    fn personal_plan(&self, _plan: &str) -> bool {
        false
    }

    /// Whether Fleet may suggest another of the person's accounts with this
    /// provider when one is at its limit. Only where the provider's terms were
    /// read and don't rule it out (`docs/ARCHITECTURE.md` §5), and where the
    /// adapter can write a brief. It is always the person's click.
    fn may_move_at_limit(&self) -> bool {
        false
    }

    fn limits(&self, host: &Host, home: &Home, mode: LimitMode)
        -> anyhow::Result<Vec<LimitWindow>>;

    fn sessions(&self, host: &Host, home: &Home) -> anyhow::Result<Vec<Session>>;

    /// The folder whose files change whenever `sessions` would, if there is
    /// one. Fleet looks at their dates every couple of seconds instead of
    /// reading everything; without it, changes show at the next full pass.
    fn sessions_dir(&self, _home: &Home) -> Option<PathBuf> {
        None
    }

    /// New requests since `cursor`, with owner stamps applied where the agent
    /// recorded them (`attribution: Stamped`). Others stay `Unknown` for the
    /// kernel to resolve from the login timeline (rule M3).
    fn activity(
        &self,
        host: &Host,
        home: &Home,
        cursor: Option<&serde_json::Value>,
    ) -> anyhow::Result<ActivityBatch>;

    /// The program people start it with, and how its maker installs it.
    fn program(&self) -> Option<Program> {
        None
    }

    /// The variable in which the agent tells what it runs which session it is.
    fn session_env(&self) -> Option<&'static str> {
        None
    }

    /// Arguments of the agent's own sign-in. `browser`: whether one can open
    /// where this runs; without it, the agent's way that needs none.
    fn login_args(&self, browser: bool) -> Vec<String>;

    /// The agent's own sign-in command for this home.
    fn login_command(&self, home: &Home) -> LaunchSpec {
        self.launch_command(home, &self.login_args(browser_here()))
    }

    /// Start the agent in this home, passing `args` through.
    fn launch_command(&self, home: &Home, args: &[String]) -> LaunchSpec;

    /// Prepare resuming `session_id` (found in `from`) inside `to`, copying its
    /// transcript if needed. Never overwrites; never touches credentials.
    fn continue_session(
        &self,
        host: &Host,
        from: &Home,
        to: &Home,
        session_id: &str,
    ) -> anyhow::Result<ContinuePlan>;

    /// A conversation as files that can go to another computer. None: only a
    /// brief of it can.
    fn conversation(&self, _: &Host, _: &Home, _session_id: &str) -> Option<Conversation> {
        None
    }

    /// Where `home` keeps the conversations of work in `folder`; None if they
    /// can't be put there.
    fn conversations_for(&self, _home: &Home, _folder: &Path) -> Option<PathBuf> {
        None
    }

    /// The folder this agent reads a person's Agent Skills (agentskills.io)
    /// from. Several agents may name the same one.
    fn skills_dir(&self, _home: &Home) -> Option<PathBuf> {
        None
    }

    /// Its plugin system, if Fleet ships a plugin for it. Used instead of
    /// `skills_dir`.
    fn plugins(&self) -> Option<&dyn PluginHost> {
        None
    }

    /// The conversation's title as the agent shows it (a name the user gave
    /// it, or one the agent generated), if the agent records one.
    fn session_title(&self, _host: &Host, _home: &Home, _session_id: &str) -> Option<String> {
        None
    }

    /// A digest of the conversation for starting over elsewhere with a brief.
    fn session_digest(
        &self,
        _host: &Host,
        _home: &Home,
        _session_id: &str,
    ) -> Option<SessionDigest> {
        None
    }
}

/// Whether a sign-in could open a browser for the person at this terminal: not
/// over ssh, where it would open on the wrong side or not at all, and not on a
/// Linux without a desktop.
pub fn browser_here() -> bool {
    could_open_browser(
        |k| std::env::var_os(k).is_some_and(|v| !v.is_empty()),
        cfg!(target_os = "linux"),
    )
}

fn could_open_browser(set: impl Fn(&str) -> bool, linux: bool) -> bool {
    let ssh = set("SSH_CONNECTION") || set("SSH_TTY");
    let desktop = !linux || set("DISPLAY") || set("WAYLAND_DISPLAY") || set("WSL_DISTRO_NAME");
    !ssh && desktop
}

/// Where the Agent Skills convention keeps a person's skills, for agents that
/// follow it.
pub fn shared_skills_dir() -> Option<PathBuf> {
    Some(dirs::home_dir()?.join(".agents/skills"))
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

#[cfg(test)]
mod tests {
    use super::could_open_browser;

    #[test]
    fn a_browser_opens_only_where_the_person_sits() {
        let with = |vars: &'static [&'static str]| move |k: &str| vars.contains(&k);
        assert!(could_open_browser(with(&[]), false));
        assert!(!could_open_browser(with(&["SSH_CONNECTION"]), false));
        assert!(!could_open_browser(with(&[]), true));
        assert!(could_open_browser(with(&["DISPLAY"]), true));
        assert!(!could_open_browser(with(&["DISPLAY", "SSH_TTY"]), true));
    }
}
