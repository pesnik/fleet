//! `fleet`: command-line tool, local API server and MCP server.

mod brain;
mod brain_add;
mod carry;
mod completions;
mod detach;
mod here;
mod hooks;
mod install;
mod machines;
mod mcp;
mod panes;
mod render;
mod serve;
mod setup;
mod stuck;
mod tabs;
mod teach;
mod wait;
mod watch;
mod work;

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use clap::{CommandFactory, Parser, Subcommand, ValueHint};
use clap_complete::engine::ArgValueCompleter;
use fleet_core::store::{
    account_name, org_of, parse_since, AccountView, GroupBy, HomeRecord, HomeRef, HomeStatus,
    HomeView, Store,
};
use fleet_core::sync::{sync, SyncReport};
use fleet_core::{Host, LaunchSpec, LimitMode, LoginModel, Registry};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

#[derive(Parser)]
#[command(
    name = "fleet",
    version,
    about = "Limits, sessions and usage across your coding-agent accounts",
    after_help = "Give work to another agent:\n  \
        fleet pick --json                                      an account with room\n  \
        fleet run <account> --in <folder> --detach --json -- \"<task>\"\n  \
        fleet wait <session>                                   until it is idle, asks, or ends\n  \
        fleet sessions --pane <id> --json                      which session runs in a pane\n\n\
        Add --on <machine> to work on another computer. Propose new work before starting it."
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
    /// Do this on another machine (see `fleet machines`).
    #[arg(long, global = true, value_name = "MACHINE", add = ArgValueCompleter::new(completions::machines))]
    on: Option<String>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Accounts with their limits, and where each is signed in.
    Status {
        /// Ask the agent for fresh numbers (its own `/usage`, no model call), for every
        /// account whose newest reading is older than --max-age, and who is signed in
        /// wherever someone signed in or out since. Accounts run in parallel.
        #[arg(long, visible_alias = "refresh")]
        probe: bool,
        /// With --refresh: seconds a reading may be old before it is refreshed (at least 30).
        #[arg(long, default_value_t = 60, requires = "probe")]
        max_age: i64,
        /// Exit 0 ok, 10 any limit >= 80%, 11 any >= 100%, 20 no data, 30 error.
        #[arg(long)]
        check: bool,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        show_email: bool,
    },
    /// Known accounts; `fleet accounts label <account> <label>` names one.
    Accounts {
        #[command(subcommand)]
        cmd: Option<AccountsCmd>,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        show_email: bool,
    },
    /// Create a home and sign an account in to it.
    Account {
        #[command(subcommand)]
        cmd: AccountCmd,
    },
    /// Config homes: where agents keep their state and are signed in.
    Homes {
        #[command(subcommand)]
        cmd: Option<HomesCmd>,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        show_email: bool,
    },
    /// Start the agent as an account (in a home signed in to it), or in a given home.
    Run {
        /// An account, or a folder: its name or path.
        #[arg(add = ArgValueCompleter::new(completions::targets))]
        account: String,
        /// Print the command as JSON (argv, env, cwd, shell) instead of running it.
        #[arg(long)]
        plan: bool,
        /// Start in this folder (with --on, a folder there; `~/` is its home).
        #[arg(long = "in", value_name = "FOLDER", value_hint = ValueHint::DirPath)]
        folder: Option<String>,
        /// Start it in a pane of its own and come back: here, a new tab in what
        /// you are in (herdr or the Herdr app), or a tmux session; with --on, tmux
        /// there. Give the agent its task after `--`. Here it says which session
        /// it became.
        #[arg(long, conflicts_with = "plan")]
        detach: bool,
        /// With --detach here: say what started as JSON (pane, session_id).
        #[arg(long, requires = "detach")]
        json: bool,
        /// The agent's first message, kept by `fleet move`.
        #[arg(long, hide = true)]
        task_file: Option<PathBuf>,
        /// Arguments passed to the agent.
        #[arg(last = true)]
        args: Vec<String>,
    },
    /// Which account to use next, and why (a recommendation; Fleet never switches by itself).
    Pick {
        /// Only this agent's accounts, e.g. your own. (Agents can't resume each other's work.)
        #[arg(long, add = ArgValueCompleter::new(completions::agents))]
        agent: Option<String>,
        /// Also accounts that are signed in only on another machine (`machines` says where).
        #[arg(long, conflicts_with = "on")]
        anywhere: bool,
        #[arg(long)]
        json: bool,
    },
    /// Where to start work on a project, and why: which computer, folder and
    /// account. A recommendation; nothing is started.
    Where {
        /// The project: its name, or a folder. Without it, the one you are in.
        #[arg(add = ArgValueCompleter::new(completions::projects))]
        project: Option<String>,
        /// Only this agent.
        #[arg(long, add = ArgValueCompleter::new(completions::agents))]
        agent: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Projects your agents worked on lately, on all computers.
    Projects {
        #[arg(long)]
        json: bool,
    },
    /// Go on with a conversation: where it is, or with --as as another account.
    Continue {
        /// Start of the session id.
        #[arg(add = ArgValueCompleter::new(completions::sessions))]
        session: String,
        /// Account to continue as (a name always means the account), or a folder: its
        /// name or path. Without it, the conversation opens again where it is.
        #[arg(long = "as", add = ArgValueCompleter::new(completions::targets))]
        account: Option<String>,
        /// Start a new conversation with a short brief (request, repo state, where it
        /// stopped, the old transcript's path) instead of re-sending the whole history.
        #[arg(long)]
        fresh: bool,
        /// A first message for the agent once it opens.
        #[arg(long)]
        prompt: Option<String>,
        /// With --fresh: print the brief and stop.
        #[arg(long, requires = "fresh")]
        print_brief: bool,
        /// Prepare (copy the conversation if needed) and print the command as JSON
        /// instead of running it, for an orchestrator to start in its own pane.
        #[arg(long)]
        plan: bool,
        /// Skip Fleet's confirmation. The agent may still ask its own questions
        /// (some ask about moving another account's session): answer those yourself.
        #[arg(long)]
        yes: bool,
        /// Continue even if the session is still running (two programs writing one
        /// conversation can corrupt it).
        #[arg(long)]
        force: bool,
        /// With --on and --yes: in the background there, without a terminal.
        #[arg(long, requires = "on")]
        detach: bool,
        /// Arguments for the agent, replacing the settings carried over from the conversation.
        #[arg(last = true)]
        args: Vec<String>,
    },
    /// Go on with a conversation on another computer, with its project.
    ///
    /// Fleet finds the project there or clones it from where it is pushed, says what
    /// stays behind (changes that aren't committed or pushed), copies the conversation
    /// and starts the agent. Where an agent can't take a whole conversation along, it
    /// gets a brief. Works in every direction, also back, and between two machines.
    Move(carry::Move),
    /// Which session you are in, how large it is, and whether to go on in it.
    ///
    /// For an agent to ask about itself, or for you in a session's own shell. The
    /// session is the one this runs in, also when several share a folder.
    Here {
        /// Another running session instead (start of its id).
        #[arg(add = ArgValueCompleter::new(completions::sessions))]
        session: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Hand this session's work to a new one, with notes the agent writes now.
    ///
    /// Without --notes, it says what to write. Fleet adds the state of the
    /// repository and opens the new session in a new tab of what you are in (herdr,
    /// the Herdr app, tmux), or prints the command that starts it.
    Handoff(here::Handoff),
    /// One end of `fleet move`, asked by another computer's Fleet.
    #[command(hide = true)]
    Carry { ask: String },
    /// Sessions.
    Sessions {
        /// Include sessions whose process is gone.
        #[arg(long)]
        all: bool,
        /// Only sessions waiting on you.
        #[arg(long)]
        waiting: bool,
        /// Only sessions stopped by a usage limit.
        #[arg(long, conflicts_with = "waiting")]
        limited: bool,
        /// Only the session in this terminal pane: herdr's pane id, tmux's (`%3`)
        /// or a terminal of the Herdr app (`t7`), bare or as `herdr:<id>`,
        /// `tmux:<id>`, `hc:<id>`.
        #[arg(long, value_name = "ID")]
        pane: Option<String>,
        /// Recent conversations, running or ended, newest first (with titles).
        #[arg(long, conflicts_with_all = ["all", "waiting", "limited"])]
        recent: bool,
        /// With --recent: how far back.
        #[arg(long, default_value = "7d", requires = "recent", add = ArgValueCompleter::new(completions::since))]
        since: String,
        /// With --recent: how many.
        #[arg(long, default_value_t = 30, requires = "recent")]
        limit: usize,
        /// With --recent: on your other machines too, which are asked now.
        #[arg(long, requires = "recent")]
        anywhere: bool,
        #[arg(long)]
        json: bool,
    },
    /// Wait until a session stops working, here or on another machine, and say
    /// why: idle, waiting on you, at a usage limit, or ended. Exits 0 then, or
    /// 2 when --timeout passes first.
    Wait {
        /// Start of the session id.
        #[arg(add = ArgValueCompleter::new(completions::running))]
        session: String,
        /// Give up after this long (e.g. 30m, 2h).
        #[arg(long)]
        timeout: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Open a running session's screen in this terminal, also one on another machine.
    ///
    /// It has to run in herdr, the Herdr app or tmux; it stays open there too. Where
    /// it is already in front of you in one of them, that one turns to it.
    Show {
        /// Start of the session id, or the tmux session `fleet run --detach` named.
        #[arg(add = ArgValueCompleter::new(completions::running))]
        session: String,
        /// Print what is on its screen instead (it changes nothing).
        #[arg(long)]
        print: bool,
    },
    /// Other machines you reach with ssh: their accounts, limits and sessions
    /// next to this computer's, and work started there with --on.
    Machines {
        #[command(subcommand)]
        cmd: Option<machines::MachinesCmd>,
        /// Also this computer, first in the list.
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    /// What this computer tells the Fleet of another one, once.
    #[command(hide = true)]
    Report {
        /// Have the agents read limits again that are older than --max-age.
        #[arg(long, visible_alias = "refresh")]
        probe: bool,
        #[arg(long, default_value_t = 60, requires = "probe")]
        max_age: i64,
    },
    /// Token usage.
    Usage {
        /// How far back: 90m, 12h, 7d, 2w.
        #[arg(long, default_value = "7d", add = ArgValueCompleter::new(completions::since))]
        since: String,
        #[arg(long, default_value = "account", value_parser = [
            "account", "home", "project", "model", "day", "session", "provider", "agent",
        ])]
        by: String,
        /// Only this agent's usage.
        #[arg(long, add = ArgValueCompleter::new(completions::agents))]
        agent: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Introduce Fleet to the agents here (follow homes, teach each agent to use Fleet,
    /// tab completion, menu bar app at login), showing each change first. --undo reverses it.
    Setup {
        /// Accept every step without asking.
        #[arg(long, short)]
        yes: bool,
        /// Print what would change, as JSON, and change nothing.
        #[arg(long)]
        plan: bool,
        /// Only bring up to date what an earlier setup gave the agents; add nothing.
        #[arg(long, conflicts_with_all = ["undo", "tray", "no_agents"])]
        renew: bool,
        /// Remove what fleet setup added.
        #[arg(long)]
        undo: bool,
        /// Also start the menu bar app at login.
        #[arg(long)]
        tray: bool,
        /// Leave the agents as they are: no skill, no plugin.
        #[arg(long)]
        no_agents: bool,
        /// Print a bundled text and stop: skill (SKILL.md), agents-md (a block for
        /// AGENTS.md / CLAUDE.md).
        #[arg(long, value_parser = ["skill", "agents-md"], conflicts_with_all = ["yes", "plan", "renew", "undo", "tray", "no_agents"])]
        print: Option<String>,
    },
    /// Start the menu bar app at login (on), stop that (off), or show which.
    Autostart {
        #[arg(value_parser = ["on", "off"])]
        action: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Turn on tab completion for your shell (asks first), or print its script.
    Completions {
        /// Print the script for this shell and stop.
        #[arg(value_parser = ["bash", "elvish", "fish", "powershell", "zsh"])]
        shell: Option<String>,
        /// Turn it off again.
        #[arg(long, conflicts_with = "shell")]
        remove: bool,
        /// Don't ask.
        #[arg(long, short)]
        yes: bool,
    },
    /// Entry points for agent hooks (used by the plugins Fleet ships): session-start, stop-failure.
    #[command(hide = true)]
    Hook {
        #[arg(value_parser = ["session-start", "stop-failure"])]
        event: String,
    },
    /// Stream changes (sessions stopping at a limit or waiting, logins changing,
    /// limits crossing 80% / 100%) for orchestrators; JSON lines with --json.
    Watch {
        /// Seconds between checks (at least 5).
        #[arg(long, default_value_t = 30)]
        interval: u64,
        /// Check once and exit (reports current notable state).
        #[arg(long)]
        once: bool,
        #[arg(long)]
        json: bool,
    },
    /// Ask Fleet something in your own words. Needs a brain (`fleet brain add`).
    Ask {
        /// The question.
        #[arg(required_unless_present = "stdin", num_args = 1..)]
        question: Vec<String>,
        /// Print everything that would be sent, without sending it.
        #[arg(long)]
        show: bool,
        #[arg(long)]
        json: bool,
        /// For the pet: the conversation so far, as JSON on standard input.
        #[arg(long, hide = true, conflicts_with = "question")]
        stdin: bool,
    },
    /// For the pet: what it wants to do next, from what it senses and who it is,
    /// as JSON on standard input. Needs a brain.
    #[command(hide = true)]
    Think {
        /// Print everything that would be sent, without sending it.
        #[arg(long)]
        show: bool,
    },
    /// The model Fleet talks with: your own server, a service, or a program on
    /// this computer. Off until you add one.
    Brain {
        #[command(subcommand)]
        cmd: Option<brain::BrainCmd>,
        #[arg(long)]
        json: bool,
    },
    /// What needs you: work that waits for an answer, stopped at a limit, or can
    /// go on again, with the best step for each.
    Stuck {
        /// Keep running, and print again whenever something changes.
        #[arg(long)]
        follow: bool,
        /// Don't show this suggestion again unless its facts change.
        #[arg(long, value_name = "ID", conflicts_with = "follow")]
        dismiss: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Read everything once and update the local database.
    Sync {
        /// Also ask the agents themselves, as often as each allows; a home where
        /// someone signed in or out since is asked at once.
        #[arg(long)]
        probe: bool,
        #[arg(long)]
        json: bool,
    },
    /// Local HTTP API on 127.0.0.1 (bearer token required).
    Serve {
        #[arg(long, default_value_t = 7878)]
        port: u16,
    },
    /// MCP server on stdio (read-only tools).
    Mcp,
}

#[derive(Subcommand)]
enum AccountsCmd {
    /// Name an account (by its name, the code in that name, or a home it is in),
    /// also on your other machines where it is signed in.
    Label {
        #[arg(add = ArgValueCompleter::new(completions::accounts))]
        account: String,
        label: String,
        /// Only on this computer.
        #[arg(long)]
        here: bool,
        #[arg(long)]
        json: bool,
    },
    /// Say that you alone run an account's organization, with no other admins.
    /// Fleet and your agents then stop warning about moving work there.
    Mine {
        #[arg(add = ArgValueCompleter::new(completions::accounts))]
        accounts: Vec<String>,
        /// Every account Fleet knows.
        #[arg(long, conflicts_with = "accounts")]
        all: bool,
        /// The opposite: other people run it too, or can look in.
        #[arg(long)]
        no: bool,
        /// Skip the question. Agents: only when the person has said so.
        #[arg(long)]
        yes: bool,
    },
    /// Leave out an account that is signed in nowhere (an old sign-in): no
    /// longer listed or picked, nor a match for a name that fits several. Its
    /// history stays, and it is back when it is signed in somewhere again.
    Forget {
        #[arg(add = ArgValueCompleter::new(completions::accounts))]
        accounts: Vec<String>,
    },
    /// How `fleet pick` may use an account: ok (default), ask (ask before using) or never.
    Policy {
        #[arg(add = ArgValueCompleter::new(completions::accounts))]
        account: String,
        #[arg(value_parser = ["ok", "ask", "never"])]
        policy: String,
    },
}

#[derive(Subcommand)]
enum AccountCmd {
    /// Create a home, run the agent's own sign-in in it, then label the account.
    ///
    /// Several at once are signed in one after another. Say which agent each is
    /// for: `fleet account add claude:work claude:personal codex:work-codex`.
    Add {
        /// What to call it: `work`, or `codex:work` to say which agent.
        #[arg(required = true, value_name = "NAME")]
        labels: Vec<String>,
        /// Which agent, for names that don't say. Can be left out if you use only one.
        #[arg(long, add = ArgValueCompleter::new(completions::agents))]
        agent: Option<String>,
        /// Use this directory instead of Fleet's homes folder.
        #[arg(long, value_hint = ValueHint::DirPath)]
        home: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum HomesCmd {
    /// Follow homes: proposed ones, or ones you stopped following.
    #[command(visible_alias = "follow")]
    Adopt {
        #[arg(add = ArgValueCompleter::new(completions::new_homes))]
        homes: Vec<String>,
        #[arg(long)]
        all: bool,
    },
    /// Stop following homes, or stop proposing them: Fleet no longer reads
    /// them. Nothing in the folder changes; `fleet homes follow` undoes it.
    #[command(visible_alias = "unfollow")]
    Ignore {
        #[arg(add = ArgValueCompleter::new(completions::any_home))]
        homes: Vec<String>,
    },
    /// Follow a directory the user names.
    Add {
        #[arg(value_hint = ValueHint::DirPath)]
        path: PathBuf,
        /// Which agent keeps its state there. Can be left out if you use only one.
        #[arg(long, add = ArgValueCompleter::new(completions::agents))]
        agent: Option<String>,
    },
    /// Sign in (or switch account) in a home, through the agent's own login.
    Login {
        #[arg(add = ArgValueCompleter::new(completions::any_home))]
        home: String,
    },
    /// Who a home has been signed in as over time.
    History {
        #[arg(add = ArgValueCompleter::new(completions::any_home))]
        home: String,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        show_email: bool,
    },
}

/// The registry, with the homes the user added made readable (manifest).
/// The agents Fleet knows, whatever folders were added for them.
pub fn bare_registry() -> Registry {
    registry_with(|_| vec![])
}

pub fn registry(store: &Store, extra: Option<(&str, &Path)>) -> Registry {
    let added = |agent: &str| -> Vec<PathBuf> {
        store
            .home_records(Some(HomeStatus::Followed))
            .unwrap_or_default()
            .into_iter()
            .filter(|h| h.layout == "user" && h.agent == agent)
            .map(|h| h.path)
            .chain(extra.filter(|(a, _)| *a == agent).map(|(_, p)| p.into()))
            .collect()
    };
    registry_with(added)
}

fn registry_with(added: impl Fn(&str) -> Vec<PathBuf>) -> Registry {
    let mut r = Registry::new();
    r.register(Arc::new(fleet_claude::ClaudeCode::with_extra_dirs(added(
        fleet_claude::ID,
    ))));
    r.register(Arc::new(fleet_grok::GrokBuild::with_extra_dirs(added(
        fleet_grok::ID,
    ))));
    r.register(Arc::new(fleet_codex::Codex::with_extra_dirs(added(
        fleet_codex::ID,
    ))));
    r.register(Arc::new(fleet_opencode::OpenCode::with_extra_dirs(added(
        fleet_opencode::ID,
    ))));
    r
}

/// Run a sync and return its report; problems go to stderr.
/// `activity`: also ingest transcripts (needed for usage; slow on big histories).
pub fn run_sync(store: &Store, mode: LimitMode, activity: bool) -> Result<SyncReport> {
    let r = sync(&registry(store, None), &Host::new(), store, mode, activity)?;
    for e in &r.errors {
        eprintln!("fleet: {e}");
    }
    Ok(r)
}

/// A sync that refreshes limits older than `max_age` seconds.
pub fn run_sync_fresh(store: &Store, max_age: i64) -> Result<SyncReport> {
    let r = fleet_core::sync::sync_with(
        &registry(store, None),
        &Host::new(),
        store,
        LimitMode::Probe,
        false,
        Utc::now(),
        Some(max_age),
    )?;
    for e in &r.errors {
        eprintln!("fleet: {e}");
    }
    Ok(r)
}

/// What `status` shows, shared by CLI, API and MCP.
#[derive(Serialize, Deserialize)]
pub struct StatusData {
    pub accounts: Vec<AccountView>,
    pub not_signed_in: Vec<HomeRef>,
    /// Followed homes whose login Fleet can't read (an agent whose adapter
    /// doesn't know the account yet), as opposed to signed out.
    #[serde(default)]
    pub login_unknown: Vec<HomeRef>,
    /// Agents that sign in per model provider: their homes have no one account.
    #[serde(default)]
    pub per_provider_agents: Vec<String>,
    /// Homes found but not followed.
    pub proposed_homes: usize,
    /// Homes where running sessions use a different account than the home's
    /// current login (someone switched login while they ran).
    #[serde(default)]
    pub mixed_homes: Vec<MixedHome>,
    /// The other machines, if there are any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub machines: Vec<machines::MachineView>,
}

#[derive(Serialize, Deserialize)]
pub struct MixedHome {
    pub home: HomeRef,
    pub signed_in_as: Option<String>,
    /// (account name, number of running sessions on it)
    pub sessions_on: Vec<(String, usize)>,
}

fn mixed_homes(store: &Store, homes: &[HomeView]) -> Result<Vec<MixedHome>> {
    let labels = store.names()?;
    let live = store.sessions(true, false)?;
    let mut out = Vec::new();
    for h in homes
        .iter()
        .filter(|h| h.home.status == HomeStatus::Followed)
    {
        let current = h.current.as_ref().and_then(|c| c.account.clone());
        let mut other: std::collections::BTreeMap<String, usize> = Default::default();
        for s in live.iter().filter(|s| s.session.home_id == h.home.id) {
            if s.account_source.as_deref() != Some("stamped") {
                continue;
            }
            if let Some(a) = &s.account {
                if Some(a) != current.as_ref() {
                    *other.entry(account_name(a, &labels)).or_default() += 1;
                }
            }
        }
        if !other.is_empty() {
            out.push(MixedHome {
                home: HomeRef {
                    id: h.home.id.clone(),
                    label: h.home.label.clone(),
                    machine: None,
                },
                signed_in_as: current.map(|a| account_name(&a, &labels)),
                sessions_on: other.into_iter().collect(),
            });
        }
    }
    Ok(out)
}

pub(crate) fn per_provider_agents(store: &Store) -> Vec<String> {
    registry(store, None)
        .adapters()
        .iter()
        .filter(|a| a.login_model() == LoginModel::PerProvider)
        .map(|a| a.manifest().id.to_string())
        .collect()
}

pub fn status_data(store: &Store) -> Result<StatusData> {
    let homes = store.homes()?;
    let signed_out = |h: &&HomeView| matches!(&h.current, Some(c) if c.account.is_none());
    let per_provider = per_provider_agents(store);
    let unknown = |h: &&HomeView| h.current.is_none() && !per_provider.contains(&h.home.agent);
    let followed = |h: &&HomeView| h.home.status == HomeStatus::Followed;
    let r = |h: &HomeView| HomeRef {
        id: h.home.id.clone(),
        label: h.home.label.clone(),
        machine: None,
    };
    Ok(StatusData {
        mixed_homes: mixed_homes(store, &homes)?,
        accounts: machines::accounts(store, Utc::now())?,
        machines: machines::views(store)?,
        not_signed_in: homes
            .iter()
            .filter(followed)
            .filter(signed_out)
            .map(r)
            .collect(),
        login_unknown: homes
            .iter()
            .filter(followed)
            .filter(unknown)
            .map(r)
            .collect(),
        proposed_homes: homes
            .iter()
            .filter(|h| h.home.status == HomeStatus::Proposed)
            .count(),
        per_provider_agents: per_provider,
    })
}

pub fn status_json(store: &Store, errors: &[String]) -> Result<Value> {
    let mut v = serde_json::to_value(status_data(store)?)?;
    v["errors"] = json!(errors);
    v["agents"] = json!(agent_names(store));
    if let Some(accts) = v["accounts"].as_array_mut() {
        for a in accts {
            let key = a["account"].as_str().unwrap_or_default().to_string();
            let still_there = |f: &Value| {
                a["homes_now"]
                    .as_array()
                    .is_some_and(|hs| hs.iter().any(|h| h["label"] == f["home"]))
            };
            if let Some(f) = store.refresh_failure(&key)?.filter(still_there) {
                a["refresh_error"] = json!({
                    "at": chrono::DateTime::from_timestamp(f["at"].as_i64().unwrap_or(0), 0),
                    "home": f["home"],
                    "error": f["error"],
                });
            }
        }
    }
    Ok(v)
}

/// Every account this computer knows, and whether its organization is the
/// person's alone: what they said, else what the plan tells.
/// [`machines::accounts`] adds the other machines.
pub fn accounts(store: &Store, now: DateTime<Utc>) -> Result<Vec<AccountView>> {
    let mut all = store.accounts(now)?;
    fill_yours(store, &mut all);
    Ok(all)
}

pub(crate) fn fill_yours(store: &Store, all: &mut [AccountView]) {
    let reg = registry(store, None);
    for a in all.iter_mut().filter(|a| a.yours.is_none()) {
        let adapter = a.agent.as_deref().and_then(|id| reg.get(id));
        if let (Some(adapter), Some(plan)) = (adapter, &a.plan) {
            a.yours = adapter.personal_plan(plan).then_some(true);
        }
    }
}

/// The ranked accounts for work on this computer, of one agent if named.
pub fn picks(store: &Store, agent: Option<&str>) -> Result<Vec<fleet_core::pick::Pick>> {
    picks_at(store, agent, machines::Place::Here)
}

/// The same, for work at `place`.
pub fn picks_at(
    store: &Store,
    agent: Option<&str>,
    place: machines::Place,
) -> Result<Vec<fleet_core::pick::Pick>> {
    let id = agent
        .map(|a| Ok::<_, anyhow::Error>(agent_named(&registry(store, None), a)?.manifest().id))
        .transpose()?;
    let now = Utc::now();
    let mut ranked = fleet_core::pick::rank(
        &machines::accounts_at(store, place, now)?,
        &store.policies()?,
        now,
    );
    ranked.retain(|p| id.is_none() || p.agent.as_deref() == id);
    Ok(ranked)
}

pub fn pick_json(store: &Store, agent: Option<&str>) -> Result<Value> {
    Ok(serde_json::to_value(picks(store, agent)?)?)
}

/// The id of the agent a person means.
pub fn agent_id(store: &Store, said: &str) -> Result<&'static str> {
    Ok(agent_named(&registry(store, None), said)?.manifest().id)
}

/// Agent id → name, for display.
pub fn agent_names(store: &Store) -> std::collections::BTreeMap<String, String> {
    registry(store, None)
        .adapters()
        .iter()
        .map(|a| (a.manifest().id.to_string(), a.manifest().name.to_string()))
        .collect()
}

pub fn accounts_json(store: &Store) -> Result<Value> {
    Ok(serde_json::to_value(accounts(store, Utc::now())?)?)
}

pub fn homes_json(store: &Store) -> Result<Value> {
    Ok(serde_json::to_value(machines::homes(store)?)?)
}

pub fn usage_json(store: &Store, since: &str, by: &str, agent: Option<&str>) -> Result<Value> {
    let since = Utc::now() - parse_since(since)?;
    let by: GroupBy = by.parse()?;
    let agent = agent
        .map(|a| Ok::<_, anyhow::Error>(agent_named(&registry(store, None), a)?.manifest().id))
        .transpose()?;
    Ok(serde_json::to_value(store.usage_of(
        Some(since),
        by,
        agent,
    )?)?)
}

pub fn sessions_json(store: &Store, all: bool, waiting: bool) -> Result<Value> {
    Ok(serde_json::to_value(machines::sessions(
        store, !all, waiting,
    )?)?)
}

/// Recent conversations with their titles, read through each agent's adapter.
pub fn recent_conversations(
    store: &Store,
    since: &str,
    limit: usize,
) -> Result<Vec<fleet_core::store::Conversation>> {
    let since = Utc::now() - parse_since(since)?;
    let mut list = store.conversations(Some(since), limit)?;
    let reg = registry(store, None);
    let host = Host::new();
    let mut homes = std::collections::BTreeMap::new();
    for h in store.home_records(None)? {
        homes.insert(h.id.clone(), h);
    }
    for c in &mut list {
        if let (Some(a), Some(h)) = (reg.get(&c.agent), homes.get(&c.home_id)) {
            c.title = a.session_title(&host, &h.to_home(), &c.session_id);
        }
    }
    Ok(list)
}

pub fn recent_json(store: &Store, since: &str, limit: usize) -> Result<Value> {
    Ok(serde_json::to_value(recent_conversations(
        store, since, limit,
    )?)?)
}

pub(crate) fn print_json(v: &Value) {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
}

fn mode(probe: bool) -> LimitMode {
    if probe {
        LimitMode::Probe
    } else {
        LimitMode::Cached
    }
}

/// Run the agent's own command with the terminal attached; returns its exit code.
pub(crate) fn run_spec(spec: &LaunchSpec) -> Result<i32> {
    let mut cmd = std::process::Command::new(&spec.program);
    cmd.args(&spec.args);
    for (k, v) in &spec.env {
        match v {
            Some(v) => cmd.env(k, v),
            None => cmd.env_remove(k),
        };
    }
    if let Some(d) = &spec.cwd {
        cmd.current_dir(d);
    }
    let status = cmd
        .status()
        .with_context(|| format!("starting {}", spec.program))?;
    Ok(status.code().unwrap_or(1))
}

pub fn sh_quote(s: &str) -> String {
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:=@%+,".contains(c))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// A launch as data, for orchestrators that start it in their own pane:
/// `argv`, `env` (null = unset), `cwd`, and the same as one POSIX shell line.
pub fn plan_json(spec: &LaunchSpec, extra: Value) -> Value {
    let mut line = String::new();
    if let Some(d) = &spec.cwd {
        line.push_str(&format!("cd {} && ", sh_quote(&d.to_string_lossy())));
    }
    let unset: Vec<&str> = spec
        .env
        .iter()
        .filter(|(_, v)| v.is_none())
        .map(|(k, _)| k.as_str())
        .collect();
    if !unset.is_empty() {
        line.push_str("env");
        for k in &unset {
            line.push_str(&format!(" -u {k}"));
        }
        line.push(' ');
    }
    for (k, v) in &spec.env {
        if let Some(v) = v {
            line.push_str(&format!("{k}={} ", sh_quote(v)));
        }
    }
    line.push_str(&sh_quote(&spec.program));
    for a in &spec.args {
        line.push(' ');
        line.push_str(&sh_quote(a));
    }
    let mut argv = vec![spec.program.clone()];
    argv.extend(spec.args.iter().cloned());
    let env: serde_json::Map<String, Value> = spec
        .env
        .iter()
        .map(|(k, v)| (k.clone(), v.clone().map_or(Value::Null, Value::String)))
        .collect();
    let mut v = json!({
        "argv": argv,
        "env": env,
        "cwd": spec.cwd,
        "shell": line,
    });
    if let (Some(o), Value::Object(e)) = (v.as_object_mut(), extra) {
        o.extend(e);
    }
    v
}

/// Ask a person; with no terminal attached, refuse instead of waiting forever.
/// The question behind `AccountView::yours`.
pub(crate) const YOURS: &str =
    "Do you run this yourself, with no other admins who could look into your conversations?";

pub(crate) fn confirm(question: &str) -> Result<bool> {
    if !std::io::stdin().is_terminal() {
        bail!(
            "this needs a yes from a person, and no terminal is attached. Pass --yes to go ahead, \
             or --plan to see what it would do, as JSON, without doing it."
        );
    }
    print!("{question} [y/N] ");
    std::io::stdout().flush().ok();
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(matches!(line.trim().to_lowercase().as_str(), "y" | "yes"))
}

pub(crate) fn exit_code(code: i32) -> u8 {
    u8::try_from(code).unwrap_or(1)
}

/// The followed home currently signed in to `account` with the most recent activity.
/// The followed home a name stands for: that home, or the one signed in to the
/// account of that name.
fn target_home(store: &Store, name: &str) -> Result<HomeRecord> {
    use fleet_core::store::Target;
    match store.resolve_target(name)? {
        Target::Home(h) if h.status == HomeStatus::Followed => Ok(h),
        Target::Home(h) => bail!(
            "Fleet doesn't follow {} yet: fleet homes adopt {}",
            h.path.display(),
            sh_quote(&h.path.to_string_lossy())
        ),
        Target::Account(a) => home_for_account(store, &a),
    }
}

/// Says so when the account a home is signed in to can't reply now, and which
/// one can.
fn full_note(store: &Store, home: &HomeRecord) -> Result<Option<String>> {
    use fleet_core::pick::Verdict;
    let account = store.current_login(&home.id)?.and_then(|l| l.account);
    let all = picks(store, Some(&home.agent))?;
    let Some(p) = all
        .iter()
        .find(|p| Some(&p.account) == account.as_ref() && p.verdict == Verdict::Blocked)
    else {
        return Ok(None);
    };
    let room = match all.iter().find(|p| p.verdict == Verdict::Use) {
        Some(u) => format!("{} has room ({}).", u.name, u.reason),
        None => "No other account has room either.".into(),
    };
    Ok(Some(format!(
        "{} (in {}) can't reply yet: {}. {room}",
        p.name, home.label, p.reason
    )))
}

fn home_for_account(store: &Store, account: &str) -> Result<HomeRecord> {
    let mut best: Option<(
        Option<chrono::DateTime<Utc>>,
        chrono::DateTime<Utc>,
        HomeRecord,
    )> = None;
    for h in store.homes()? {
        let Some(cur) = &h.current else { continue };
        if h.home.status != HomeStatus::Followed || cur.account.as_deref() != Some(account) {
            continue;
        }
        let key = (store.home_last_activity(&h.home.id)?, cur.last_seen);
        if !matches!(&best, Some(b) if (b.0, b.1) >= key) {
            best = Some((key.0, key.1, h.home));
        }
    }
    match best {
        Some((_, _, h)) => Ok(h),
        None => bail!("{}", not_signed_in_anywhere(store, account)?),
    }
}

/// Why no home can run an account, and the one command that fixes it, from
/// where the account was last signed in.
fn not_signed_in_anywhere(store: &Store, account: &str) -> Result<String> {
    let names = store.names()?;
    let name = account_name(account, &names);
    let homes = store.homes()?;
    let last = store
        .last_signed_in(account)?
        .and_then(|(id, at)| Some((homes.iter().find(|h| h.home.id == id)?, at)));
    let Some((h, at)) = last else {
        return Ok(format!(
            "{name} isn't signed in at any home Fleet follows.\n\
             Sign it in to a new home: fleet account add <label>"
        ));
    };
    let label = &h.home.label;
    let when = render::ago(at, Utc::now());
    if h.home.status != HomeStatus::Followed {
        return Ok(format!(
            "{name} was last signed in at {label} ({when}), which Fleet doesn't follow.\n\
             Follow it again: fleet homes follow {label}"
        ));
    }
    let lead = format!(
        "{name} isn't signed in at any home Fleet follows. It was last signed in at {label} ({when})"
    );
    let refresh = "(Signed in there yourself? `fleet status --refresh` reads it.)";
    Ok(
        match (
            &h.problem,
            h.current.as_ref().and_then(|c| c.account.as_ref()),
        ) {
            // Signing in there would sign the other account out: one home per account.
            (None, Some(other)) => format!(
                "{lead}; {} is signed in there now.\n\
             Sign {name} in to a home of its own: fleet account add <label>",
                account_name(other, &names)
            ),
            (Some(p), _) => format!(
                "{lead}; Fleet can't tell who is signed in there: {}.\n\
             Sign in there again: fleet homes login {label}\n{refresh}",
                p.error
            ),
            (None, None) => format!(
                "{lead}; it is signed out there now.\n\
             Sign in there again: fleet homes login {label}\n{refresh}"
            ),
        },
    )
}

fn expand_tilde(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix("~/") {
        Some(rest) => dirs::home_dir().unwrap_or_default().join(rest),
        None => p.to_path_buf(),
    }
}

fn fleet_homes_dir(agent: &str) -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("fleet/homes")
        .join(agent)
}

/// An agent the user named: its id ("grok-build"), the id's first word
/// ("grok"), or its name ("Grok Build").
pub(crate) fn agent_named(reg: &Registry, name: &str) -> Result<Arc<dyn fleet_core::AgentAdapter>> {
    let n = name.trim().to_lowercase();
    reg.adapters()
        .iter()
        .find(|a| {
            let m = a.manifest();
            m.id == n || m.short() == n || m.name.to_lowercase() == n
        })
        .cloned()
        .with_context(|| {
            let known: Vec<&str> = reg
                .adapters()
                .iter()
                .map(|a| a.manifest().short())
                .collect();
            format!("no agent '{name}' (known: {})", known.join(", "))
        })
}

/// The agent named, or the only one in use here.
fn agent_or_only(
    store: &Store,
    reg: &Registry,
    name: Option<&str>,
) -> Result<Arc<dyn fleet_core::AgentAdapter>> {
    if let Some(n) = name {
        return agent_named(reg, n);
    }
    let homes = store.home_records(Some(HomeStatus::Followed))?;
    let used =
        |a: &&Arc<dyn fleet_core::AgentAdapter>| homes.iter().any(|h| h.agent == a.manifest().id);
    let used: Vec<_> = reg.adapters().iter().filter(used).collect();
    if let [one] = used.as_slice() {
        return Ok(Arc::clone(one));
    }
    let among = if used.is_empty() {
        reg.adapters().iter().collect()
    } else {
        used
    };
    let names: Vec<_> = among.iter().map(|a| a.manifest().short()).collect();
    bail!(
        "which agent? Add one of: --agent {}",
        names.join(", --agent ")
    )
}

/// An account to sign in: for which agent, and what to call it.
pub(crate) struct Wanted {
    pub agent: Arc<dyn fleet_core::AgentAdapter>,
    pub label: String,
}

/// Read `codex:work` and plain names. Anything wrong with one is said before
/// the first sign-in opens.
pub(crate) fn accounts_wanted(
    store: &Store,
    names: &[String],
    agent: Option<&str>,
    home: Option<&Path>,
) -> Result<Vec<Wanted>> {
    if home.is_some() && names.len() > 1 {
        bail!("one folder holds one account: --home goes with one name");
    }
    let reg = registry(store, None);
    let mut out: Vec<Wanted> = vec![];
    for n in names {
        let prefixed = n
            .split_once(':')
            .and_then(|(a, l)| Some((agent_named(&reg, a).ok()?, l)));
        let (agent, label) = match prefixed {
            Some(x) => x,
            None => (agent_or_only(store, &reg, agent)?, n.as_str()),
        };
        let label = label.trim().to_string();
        if label.is_empty() && agent.login_model() != LoginModel::PerProvider {
            bail!("give the account a name, e.g. `fleet account add work`");
        }
        if !label.is_empty() && out.iter().any(|w| w.label.eq_ignore_ascii_case(&label)) {
            bail!("'{label}' is there twice; every account needs its own name");
        }
        out.push(Wanted { agent, label });
    }
    Ok(out)
}

/// Sign them in one after another. One that fails doesn't hold up the rest.
pub(crate) fn one_by_one(wanted: &[Wanted], sign_in: impl Fn(&Wanted) -> Result<u8>) -> Result<u8> {
    let [one] = wanted else {
        let mut left = vec![];
        for (i, w) in wanted.iter().enumerate() {
            let called = w.agent.manifest().name;
            println!("\n[{} of {}] {called}: {}", i + 1, wanted.len(), w.label);
            match sign_in(w) {
                Ok(0) => {}
                Ok(_) => left.push(w),
                Err(e) => {
                    eprintln!("fleet: {e:#}");
                    left.push(w);
                }
            }
        }
        if left.is_empty() {
            println!("\nAll {} are signed in.", wanted.len());
            return Ok(0);
        }
        let list: Vec<String> = left
            .iter()
            .map(|w| format!("{}:{}", w.agent.manifest().short(), w.label))
            .collect();
        println!("\nNot signed in: {}", list.join(", "));
        return Ok(1);
    };
    sign_in(one)
}

fn account_add(label: &str, agent: Option<&str>, home: Option<PathBuf>) -> Result<u8> {
    let store = Store::open_default()?;
    let found = agent_or_only(&store, &registry(&store, None), agent)?;
    let agent = found.manifest().id;
    if found.login_model() == LoginModel::PerProvider {
        bail!(
            "{} keeps every account in one home, one or more per provider, so it needs no new home. \
             Connect one with: fleet homes login {agent}",
            found.manifest().name
        );
    }
    if label.trim().is_empty() {
        bail!("give the account a label, e.g. `fleet account add work`");
    }
    if store
        .labels()?
        .values()
        .any(|l| l.eq_ignore_ascii_case(label.trim()))
    {
        bail!("label '{label}' is already used (see: fleet accounts)");
    }
    let (path, layout) = match home {
        Some(p) => (expand_tilde(&p), "user"),
        None => (fleet_homes_dir(agent).join(label.trim()), "fleet"),
    };
    std::fs::create_dir_all(&path).with_context(|| format!("creating {}", path.display()))?;
    let host = Host::new();
    let reg = registry(&store, Some((agent, &path)));
    let adapter = agent_named(&reg, agent)?;
    let h = adapter.home_at(&host, &path, layout)?;
    store.upsert_home(&h, Utc::now())?;
    store.set_home_status(&h.id, HomeStatus::Followed)?;

    println!(
        "Home: {}\nSign-in happens in the agent's own login: Fleet opens it for you and never sees \
         your password or token.\n",
        h.path.display()
    );
    let code = run_spec(&adapter.login_command(&h))?;
    if code != 0 {
        eprintln!("fleet: the login exited with status {code}");
    }
    let mut report = sync(&reg, &host, &store, LimitMode::Cached, false)?;
    if code == 0 {
        report
            .errors
            .extend(fleet_core::sync::read_login(&reg, &host, &store, &h)?.errors);
    }
    for e in &report.errors {
        eprintln!("fleet: {e}");
    }
    match store.current_login(&h.id)?.and_then(|l| l.account) {
        Some(account) => {
            let labels = store.labels()?;
            match labels.get(&account) {
                Some(existing) => println!(
                    "Signed in. This account is already labelled '{existing}' \
                     (rename with `fleet accounts label`)."
                ),
                None => {
                    store.set_label(&account, label)?;
                    println!("Signed in. Labelled the account '{}'.", label.trim());
                }
            }
            Ok(0)
        }
        None => {
            println!(
                "Not signed in yet. Try again with `fleet homes login '{}'`, then name the \
                 account: `fleet accounts label <account> '{}'`.",
                h.path.display(),
                label.trim()
            );
            Ok(1)
        }
    }
}

pub struct ContinueOpts {
    pub session: String,
    /// None: where the conversation is.
    pub target: Option<String>,
    pub fresh: bool,
    pub prompt: Option<String>,
    pub print_brief: bool,
    pub plan: bool,
    pub yes: bool,
    pub force: bool,
    pub extra: Vec<String>,
}

/// Above this much context, continuing in place costs enough that a fresh start
/// with a brief is suggested.
const BRIEF_THRESHOLD: i64 = 150_000;

fn tokens(n: i64) -> String {
    if n >= 1000 {
        format!("{}k", (n + 500) / 1000)
    } else {
        n.to_string()
    }
}

/// Run `git` in `dir` and return its trimmed output (empty if it fails).
fn git(dir: &Path, args: &[&str]) -> String {
    std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

/// The first message of a fresh session: built from the transcript and the
/// repository, without calling a model.
/// `away`: for another computer, which doesn't have the transcript.
pub fn build_brief(
    agent: &str,
    d: &fleet_core::SessionDigest,
    next: Option<&str>,
    away: bool,
) -> String {
    use std::fmt::Write as _;
    let mut b = String::new();
    if away {
        let _ = writeln!(
            b,
            "This continues an earlier {agent} conversation from another computer. Below is a \
             brief made from its transcript, which stayed there."
        );
    } else {
        let _ = writeln!(
            b,
            "This continues an earlier {agent} conversation that stopped (it ran on another \
         account). Below is a brief made from its transcript. Check the repository state, then \
         carry on with the task. The full earlier transcript is at:\n{}\n(read parts of it only \
         if you need detail; it is large.)",
            d.transcript.display()
        );
    }
    if let Some(t) = &d.title {
        let _ = writeln!(b, "\nConversation: {t}");
    }
    if let Some(c) = &d.cwd {
        let _ = write!(b, "Working directory: {}", c.display());
        if let Some(br) = &d.git_branch {
            let _ = write!(b, " (branch {br})");
        }
        b.push('\n');
    }
    if let Some(p) = &d.first_prompt {
        let _ = writeln!(b, "\n## The original request\n{p}");
    }
    if let Some(p) = &d.last_prompt {
        let _ = writeln!(b, "\n## The latest request\n{p}");
    }
    if let Some(c) = d.cwd.as_deref().filter(|c| c.is_dir()) {
        let log = git(c, &["log", "--oneline", "-8"]);
        if !log.is_empty() {
            let _ = writeln!(b, "\n## Recent commits\n{log}");
        }
        let st = git(c, &["status", "--short"]);
        if !st.is_empty() {
            let lines: Vec<&str> = st.lines().collect();
            let more = lines.len().saturating_sub(40);
            let _ = writeln!(
                b,
                "\n## Uncommitted changes\n{}",
                lines[..lines.len().min(40)].join("\n")
            );
            if more > 0 {
                let _ = writeln!(b, "(and {more} more)");
            }
        }
    }
    if !d.last_replies.is_empty() {
        let _ = writeln!(b, "\n## The agent's last messages");
        for r in &d.last_replies {
            let _ = writeln!(b, "---\n{r}");
        }
    }
    if let Some(c) = &d.cut_off {
        let _ = writeln!(b, "\n## Cut off while running\n{c}");
    }
    if let Some(n) = next {
        let _ = writeln!(b, "\n## Next\n{n}");
    }
    b
}

/// What it means that a conversation goes to an account in another organization.
fn org_note(name: &str, yours: Option<bool>) -> String {
    match yours {
        Some(true) => format!(
            "{name} is in another organization, which the person runs alone: nobody else can \
                 see this conversation there, so that is no reason to ask."
        ),
        Some(false) => format!(
            "{name} is in an organization other people run too: its admins may be able to see \
                 what this conversation contains once it runs there."
        ),
        None => format!(
            "{name} is in another organization. If other people run it, its admins may be able \
                 to see what this conversation contains. If it is yours alone, say so once with \
                 `fleet accounts mine {}` and this won't come up again.",
            sh_quote(name)
        ),
    }
}

fn continue_as(o: &ContinueOpts) -> Result<u8> {
    let store = Store::open_default()?;
    run_sync(&store, LimitMode::Cached, true)?;
    let locs = store.find_sessions(&o.session)?;
    let labels = store.names()?;
    let loc = match locs.as_slice() {
        [one] => one.clone(),
        [] => bail!("no session starts with '{}'", o.session),
        many => bail!(
            "'{}' matches several sessions: {}",
            o.session,
            many.iter()
                .map(|l| l.session_id.clone())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    let to = match &o.target {
        Some(t) => target_home(&store, t)?,
        None => store
            .home_record(&loc.home_id)?
            .context("the session's home is unknown")?,
    };
    // Where it is, it only opens again: nothing is copied or read by anyone new.
    let same = to.id == loc.home_id && !o.fresh;
    let to_account = match store.current_login(&to.id)?.and_then(|l| l.account) {
        Some(a) => a,
        None if to.agent != loc.agent => String::new(), // refused just below
        None if same => String::new(),                  // some agents have no account
        None => bail!("{} is not signed in to an account", to.label),
    };
    if to.agent != loc.agent {
        let names = agent_names(&store);
        let name = |a: &str| names.get(a).cloned().unwrap_or_else(|| a.to_string());
        bail!(
            "that conversation is {}'s, and {} is a {} home: a conversation can't move between \
             agents. (To hand the work over, print a brief with --fresh --print-brief, aimed at \
             one of its own agent's homes.)",
            name(&loc.agent),
            to.label,
            name(&to.agent)
        );
    }
    let running = store
        .sessions(true, false)?
        .into_iter()
        .find(|s| s.session.session_id == loc.session_id && s.session.agent == loc.agent);
    if let (Some(r), false, false) = (&running, o.force, o.fresh) {
        bail!(
            "session {} is still running in {} (pid {}). Quit it first, so two programs don't \
             write one conversation, or pass --force.",
            &loc.session_id[..loc.session_id.len().min(8)],
            r.session.home_id.rsplit('/').next().unwrap_or(""),
            r.session.pid.map_or("?".into(), |p| p.to_string())
        );
    }
    let from = store
        .home_record(&loc.home_id)?
        .context("the session's home is unknown")?;
    let reg = registry(&store, None);
    let adapter = reg
        .get(&from.agent)
        .cloned()
        .context("no adapter for that session's agent")?;
    let host = Host::new();
    let id8 = &loc.session_id[..loc.session_id.len().min(8)];
    let ctx = store.session_context_tokens(&loc.agent, &loc.session_id)?;
    let mut notes: Vec<String> = Vec::new();

    let moved = loc.account.as_ref().is_some_and(|a| *a != to_account);
    if let (true, true, Some(was)) = (same, moved, &loc.account) {
        notes.push(format!(
            "It ran as {}. Now {} is signed in there.",
            account_name(was, &labels),
            account_name(&to_account, &labels)
        ));
    }
    notes.extend(full_note(&store, &to)?);
    let ask = !o.yes && !(same && notes.is_empty());
    // Where the new account stands.
    let target = accounts(&store, Utc::now())?
        .into_iter()
        .find(|a| a.account == to_account);
    let mut yours = target.as_ref().and_then(|a| a.yours);
    if let Some(a) = target {
        let parts: Vec<String> = a
            .limits
            .iter()
            .filter(|l| !l.reset_passed)
            .filter_map(|l| {
                l.window
                    .percent
                    .map(|p| format!("{} {p:.0}%", l.window.name()))
            })
            .collect();
        if !parts.is_empty() && ask {
            notes.push(format!("{} is at {}.", a.name, parts.join(", ")));
        }
    }
    let elsewhere = |from: &String| org_of(from) != org_of(&to_account);
    if loc.account.as_ref().is_some_and(elsewhere) {
        let name = account_name(&to_account, &labels);
        // Asked once for each organization, and only a person can answer.
        if yours.is_none() && !o.yes && !o.plan && std::io::stdin().is_terminal() {
            println!("{name} is in another organization.");
            let own = confirm(YOURS)?;
            store.set_yours(&to_account, own)?;
            yours = Some(own);
        }
        notes.push(org_note(&name, yours));
    }
    if running.is_some() && o.force && !o.fresh {
        notes.push("The session is still running: quit it before you type in the new one.".into());
    }

    let (launch, copied, what) = if o.fresh {
        let d = adapter
            .session_digest(&host, &from.to_home(), &loc.session_id)
            .context("could not read that conversation's transcript")?;
        let brief = build_brief(adapter.manifest().name, &d, o.prompt.as_deref(), false);
        if o.print_brief {
            print!("{brief}");
            return Ok(0);
        }
        let mut args = if o.extra.is_empty() {
            d.settings.clone()
        } else {
            o.extra.clone()
        };
        if !d.settings.is_empty() && o.extra.is_empty() {
            notes.push(format!(
                "Keeps the conversation's settings: {}",
                d.settings.join(" ")
            ));
        }
        args.push(brief.clone());
        let mut launch = adapter.launch_command(&to.to_home(), &args);
        launch.cwd = d.cwd.clone().filter(|c| c.is_dir());
        notes.push(format!(
            "Starts a new conversation with a brief of about {} tokens{}. The old transcript stays \
             where it is; the brief points to it.",
            tokens((brief.len() / 4) as i64),
            ctx.map_or(String::new(), |c| format!(" instead of re-sending {}", tokens(c)))
        ));
        (launch, Vec::new(), "Start fresh from")
    } else {
        let mut plan =
            adapter.continue_session(&host, &from.to_home(), &to.to_home(), &loc.session_id)?;
        if !o.extra.is_empty() {
            // The user's own arguments replace the carried-over settings.
            plan.launch.args.truncate(2);
            plan.launch.args.extend(o.extra.iter().cloned());
            plan.warnings
                .retain(|w| !w.starts_with("Keeps the conversation's settings"));
        }
        if let Some(p) = &o.prompt {
            plan.launch.args.push(p.clone());
        }
        if let Some(c) = ctx.filter(|_| moved || !same) {
            let mut line = format!(
                "This conversation is about {} tokens. The new account has none of it cached, so its \
                 first reply reads all of it uncached, and every later reply carries it.",
                tokens(c)
            );
            if c > BRIEF_THRESHOLD {
                line.push_str(&format!(
                    " Consider --fresh instead: a new conversation with a short brief \
                     (fleet continue {id8} --as {} --fresh).",
                    sh_quote(o.target.as_ref().unwrap_or(&to.label))
                ));
            }
            notes.push(line);
        }
        notes.extend(
            plan.warnings
                .into_iter()
                .filter(|w| !w.contains("prompt cache")),
        );
        (plan.launch, plan.copied, "Continue")
    };
    if o.plan {
        print_json(&plan_json(
            &launch,
            json!({
                "mode": if o.fresh { "fresh" } else { "continue" },
                "session_id": loc.session_id,
                "from_home": from.label,
                "home": to.label,
                "account": Some(&to_account).filter(|a| !a.is_empty()),
                "yours": yours,
                "context_tokens": ctx,
                "copied": copied,
                "notes": notes,
            }),
        ));
        return Ok(0);
    }
    println!(
        "{what} {id8}{} in {}{}{}",
        if to_account.is_empty() {
            String::new()
        } else {
            format!(" as {}", account_name(&to_account, &labels))
        },
        to.label,
        if copied.is_empty() {
            String::new()
        } else {
            format!(" ({} files copied)", copied.len())
        },
        if notes.is_empty() { "." } else { ":" }
    );
    for n in &notes {
        println!("  - {n}");
    }
    if ask {
        let go = match confirm("Go ahead?") {
            Ok(go) => go,
            Err(e) => {
                for f in &copied {
                    std::fs::remove_file(f).ok();
                    for dir in f.ancestors().skip(1).take(3) {
                        if std::fs::remove_dir(dir).is_err() {
                            break;
                        }
                    }
                }
                return Err(e);
            }
        };
        if !go {
            // Leave nothing behind: remove the copies made for this attempt.
            for f in &copied {
                std::fs::remove_file(f).ok();
                // Folders made for the copy go too; remove_dir only removes empty ones.
                for dir in f.ancestors().skip(1).take(3) {
                    if std::fs::remove_dir(dir).is_err() {
                        break;
                    }
                }
            }
            println!("Not continuing.");
            return Ok(1);
        }
    }
    // Its suggestions are done with; a failure here shouldn't stop the work.
    let _ = stuck::settle(&store, &loc.session_id);
    Ok(exit_code(run_spec(&launch)?))
}

fn homes_cmd(cmd: HomesCmd) -> Result<u8> {
    let store = Store::open_default()?;
    // Discover first, so a fresh install has proposals to adopt, ignore or list.
    run_sync(&store, LimitMode::Cached, false)?;
    match cmd {
        HomesCmd::Adopt { homes, all } => {
            let targets: Vec<HomeRecord> = if all {
                store.home_records(Some(HomeStatus::Proposed))?
            } else if homes.is_empty() {
                bail!("name the homes to adopt, or use --all");
            } else {
                homes
                    .iter()
                    .map(|h| store.resolve_home(h))
                    .collect::<Result<_>>()?
            };
            for h in &targets {
                store.set_home_status(&h.id, HomeStatus::Followed)?;
                println!("following {} ({})", h.label, h.path.display());
            }
            if targets.is_empty() {
                println!("nothing to adopt");
            }
            run_sync(&store, LimitMode::Cached, false)?;
        }
        HomesCmd::Ignore { homes } => {
            if homes.is_empty() {
                bail!("name the homes to ignore");
            }
            for r in &homes {
                let h = store.resolve_home(r)?;
                store.set_home_status(&h.id, HomeStatus::Ignored)?;
                println!("not following {} ({})", h.label, h.path.display());
            }
        }
        HomesCmd::Add { path, agent } => {
            let path = std::fs::canonicalize(expand_tilde(&path))
                .with_context(|| format!("{} does not exist", path.display()))?;
            let found = agent_or_only(&store, &registry(&store, None), agent.as_deref())?;
            let agent = found.manifest().id;
            let reg = registry(&store, Some((agent, &path)));
            let adapter = agent_named(&reg, agent)?;
            let h = adapter.home_at(&Host::new(), &path, "user")?;
            store.upsert_home(&h, Utc::now())?;
            store.set_home_status(&h.id, HomeStatus::Followed)?;
            println!(
                "following {} ({}) as a {} home",
                h.label,
                h.path.display(),
                adapter.manifest().name
            );
            let r = sync(&reg, &Host::new(), &store, LimitMode::Cached, false)?;
            r.errors.iter().for_each(|e| eprintln!("fleet: {e}"));
        }
        HomesCmd::Login { home } => return home_login(&store, &home),
        HomesCmd::History {
            home,
            json,
            show_email,
        } => {
            let h = store.resolve_home(&home)?;
            let hist = store.login_history(&h.id)?;
            if json {
                print_json(&serde_json::to_value(&hist)?);
            } else {
                print!("{}", render::history(&h, &hist, show_email, Utc::now()));
            }
        }
    }
    Ok(0)
}

/// Run the agent's own login in a followed home, then report who is signed in.
/// Fleet keeps the old login in the home's history, so nothing is lost by switching.
fn home_login(store: &Store, home: &str) -> Result<u8> {
    let h = store.resolve_home(home)?;
    if h.status != HomeStatus::Followed {
        bail!(
            "{} is not followed; follow it first: fleet homes adopt {}",
            h.label,
            h.label
        );
    }
    let labels = store.names()?;
    let before = store.current_login(&h.id)?.and_then(|l| l.account);
    let running = store
        .sessions(true, false)?
        .iter()
        .filter(|s| s.session.home_id == h.id)
        .count();
    println!(
        "Signing in at {} ({}). The login is the agent's own: Fleet never sees your password or token.",
        h.label,
        h.path.display()
    );
    if let Some(a) = &before {
        println!(
            "Signed in now as {}. Fleet keeps that in this home's history.",
            account_name(a, &labels)
        );
    }
    if running > 0 {
        println!(
            "{running} session(s) are running in this home; they may switch to the new login."
        );
    }
    let reg = registry(store, None);
    let adapter = reg
        .get(&h.agent)
        .cloned()
        .context("no adapter for that home's agent")?;
    let code = run_spec(&adapter.login_command(&h.to_home()))?;
    if code != 0 {
        eprintln!("fleet: the login exited with status {code}");
    }
    if adapter.login_model() == LoginModel::PerProvider {
        println!(
            "{} keeps its accounts per provider; Fleet doesn't read them.",
            adapter.manifest().name
        );
        return Ok(exit_code(code));
    }
    run_sync(store, LimitMode::Cached, false)?;
    let read = fleet_core::sync::read_login(&reg, &Host::new(), store, &h.to_home())?;
    read.errors.iter().for_each(|e| eprintln!("fleet: {e}"));
    match store.current_login(&h.id)?.and_then(|l| l.account) {
        Some(a) if Some(&a) == before.as_ref() => {
            println!("Still signed in as {}.", account_name(&a, &labels))
        }
        Some(a) => println!(
            "Signed in as {}. Name it with: fleet accounts label {} <name>",
            account_name(&a, &labels),
            a
        ),
        None => println!("Not signed in."),
    }
    Ok(exit_code(code))
}

fn run(cmd: Cmd, on: Option<&str>) -> Result<u8> {
    if let Some(machine) = on {
        return machines::on(cmd, machine);
    }
    match cmd {
        Cmd::Status {
            probe,
            max_age,
            check,
            json,
            show_email,
        } => {
            let st = Store::open_default()?;
            let report = if probe {
                // The other machines answer while the agents here do.
                let there = std::thread::spawn(move || {
                    Store::open_default().and_then(|s| machines::ask_all(&s, Some(max_age)))
                });
                let r = run_sync_fresh(&st, max_age)?;
                if let Ok(Err(e)) = there.join() {
                    eprintln!("fleet: {e:#}");
                }
                r
            } else {
                run_sync(&st, LimitMode::Cached, false)?
            };
            if json {
                print_json(&status_json(&st, &report.errors)?);
            } else {
                let data = status_data(&st)?;
                print!("{}", render::status(&data, show_email, Utc::now()));
                if setup::is_old(&st) {
                    println!("\nYour agents' instructions are from an earlier Fleet: `fleet setup --renew` updates them.");
                }
            }
            Ok(if check {
                render::check_code(&accounts(&st, Utc::now())?)
            } else {
                0
            })
        }
        Cmd::Accounts {
            cmd:
                Some(AccountsCmd::Label {
                    account,
                    label,
                    here,
                    json: j,
                }),
            json,
            ..
        } => {
            let json = json || j;
            let st = Store::open_default()?;
            let key = machines::account_key(&st, &account)?;
            let known = machines::accounts(&st, Utc::now())?;
            let was = known
                .into_iter()
                .find(|a| a.account == key)
                .map_or_else(|| account_name(&key, &Default::default()), |a| a.name);
            st.set_label(&key, &label)?;
            let label = label.trim();
            if !json {
                println!("{was} is now called '{label}'");
            }
            let there = if here {
                vec![]
            } else {
                machines::name_there(&st, &key, label)?
            };
            if json {
                print_json(&serde_json::json!({"account": key, "label": label, "machines": there}));
                return Ok(0);
            }
            for m in there {
                match m.problem {
                    None => println!("Called '{label}' on {} too.", m.name),
                    Some(why) => println!("Not on {}: {why}", m.name),
                }
            }
            Ok(0)
        }
        Cmd::Accounts {
            cmd: Some(AccountsCmd::Forget { accounts }),
            ..
        } => {
            if accounts.is_empty() {
                bail!("name the accounts to forget");
            }
            let st = Store::open_default()?;
            let names = st.names()?;
            for a in &accounts {
                let key = st.resolve_account(a)?;
                st.forget_account(&key, Utc::now())?;
                println!(
                    "forgot {} (it comes back if it is signed in somewhere again)",
                    account_name(&key, &names)
                );
            }
            Ok(0)
        }
        Cmd::Accounts {
            cmd:
                Some(AccountsCmd::Mine {
                    accounts: named,
                    all,
                    no,
                    yes,
                }),
            ..
        } => {
            let st = Store::open_default()?;
            let keys = if all {
                st.known_accounts()?.into_iter().collect()
            } else if named.is_empty() {
                bail!("name the accounts, or use --all");
            } else {
                named
                    .iter()
                    .map(|a| machines::account_key(&st, a))
                    .collect::<Result<Vec<_>>>()?
            };
            let names = st.names()?;
            // The answer is about organizations: show everyone it covers.
            let orgs: BTreeSet<&str> = keys.iter().map(|k| org_of(k)).collect();
            let covered: Vec<String> = st
                .known_accounts()?
                .iter()
                .filter(|k| orgs.contains(org_of(k)))
                .map(|k| account_name(k, &names))
                .collect();
            let list = covered.join(", ");
            if !no && !yes && !std::io::stdin().is_terminal() {
                bail!(
                    "only the person can say who runs {list}. Ask them, and add --yes once they \
                     have said it is theirs alone."
                );
            }
            if !no && !yes && !confirm(&format!("{list}\n{YOURS}"))? {
                println!("Nothing changed.");
                return Ok(1);
            }
            for k in &keys {
                st.set_yours(k, !no)?;
            }
            if no {
                println!(
                    "{list}: other people can look in. Fleet says so before work moves there."
                );
            } else {
                println!("{list}: yours alone.");
            }
            Ok(0)
        }
        Cmd::Accounts {
            cmd: Some(AccountsCmd::Policy { account, policy }),
            ..
        } => {
            let st = Store::open_default()?;
            let key = machines::account_key(&st, &account)?;
            st.set_policy(&key, &policy)?;
            println!("{}: {policy}", account_name(&key, &st.names()?));
            Ok(0)
        }
        Cmd::Setup {
            yes,
            plan,
            renew,
            undo,
            tray,
            no_agents,
            print,
        } => match print {
            Some(what) => setup::print(&what),
            None => setup::run(&setup::Opts {
                yes,
                plan,
                renew,
                undo,
                tray,
                no_agents,
            }),
        },
        Cmd::Completions { shell, remove, yes } => completions::run(shell.as_deref(), remove, yes),
        Cmd::Autostart { action, json } => setup::autostart(action.as_deref(), json),
        Cmd::Hook { event } => Ok(hooks::run(&event)),
        Cmd::Watch {
            interval,
            once,
            json,
        } => watch::run(interval, json, once),
        Cmd::Stuck {
            follow,
            dismiss,
            json,
        } => match dismiss {
            Some(id) => {
                Store::open_default()?.dismiss(&id, Utc::now())?;
                Ok(0)
            }
            None => stuck::run(json, follow),
        },
        Cmd::Ask {
            question,
            show,
            json,
            stdin,
        } => brain::ask(&question.join(" "), show, json, stdin),
        Cmd::Think { show } => brain::think(show),
        Cmd::Brain { cmd: None, json } => brain::list(json),
        Cmd::Brain { cmd: Some(c), .. } => brain::run(c),
        Cmd::Machines { cmd, all, json } => machines::run(cmd, all, json),
        Cmd::Projects { json } => {
            let st = Store::open_default()?;
            run_sync(&st, LimitMode::Cached, false)?;
            let list = work::projects(&st)?;
            if json {
                print_json(&serde_json::to_value(&list)?);
            } else {
                print!("{}", work::projects_text(&list, Utc::now()));
            }
            Ok(0)
        }
        Cmd::Where {
            project,
            agent,
            json,
        } => {
            let st = Store::open_default()?;
            run_sync(&st, LimitMode::Cached, false)?;
            let w = work::best(&st, project.as_deref(), agent.as_deref())?;
            if json {
                print_json(&serde_json::to_value(&w)?);
            } else {
                print!("{}", work::where_text(&w));
            }
            Ok(0)
        }
        Cmd::Wait {
            session,
            timeout,
            json,
        } => {
            let timeout = timeout.as_deref().map(parse_since).transpose()?;
            wait::run(&session, timeout, json)
        }
        Cmd::Show { session, print } => {
            let st = Store::open_default()?;
            run_sync(&st, LimitMode::Cached, false)?;
            machines::show(&st, &session, None, print)
        }
        Cmd::Report { probe, max_age } => {
            let st = Store::open_default()?;
            if probe {
                run_sync_fresh(&st, max_age)?;
            }
            // With the conversations, to say how large each one is now.
            run_sync(&st, LimitMode::Cached, true)?;
            machines::report(&st)?;
            Ok(0)
        }
        Cmd::Pick {
            agent,
            anywhere,
            json,
        } => {
            let st = Store::open_default()?;
            run_sync(&st, LimitMode::Cached, false)?;
            let place = if anywhere {
                machines::Place::Anywhere
            } else {
                machines::Place::Here
            };
            let picks = picks_at(&st, agent.as_deref(), place)?;
            if json {
                print_json(&serde_json::to_value(&picks)?);
            } else {
                print!("{}", render::picks(&picks));
            }
            Ok(0)
        }
        Cmd::Accounts {
            cmd: None,
            json,
            show_email,
        } => {
            let st = Store::open_default()?;
            run_sync(&st, LimitMode::Cached, false)?;
            let accounts = machines::accounts(&st, Utc::now())?;
            if json {
                print_json(&serde_json::to_value(&accounts)?);
            } else {
                print!("{}", render::accounts(&accounts, show_email));
            }
            Ok(0)
        }
        Cmd::Account {
            cmd:
                AccountCmd::Add {
                    labels,
                    agent,
                    home,
                },
        } => {
            let st = Store::open_default()?;
            let wanted = accounts_wanted(&st, &labels, agent.as_deref(), home.as_deref())?;
            one_by_one(&wanted, |w| {
                let id = w.agent.manifest().id;
                if w.agent.login_model() == LoginModel::PerProvider && w.label.is_empty() {
                    return homes_cmd(HomesCmd::Login { home: id.into() });
                }
                account_add(&w.label, Some(id), home.clone())
            })
        }
        Cmd::Homes { cmd: Some(cmd), .. } => homes_cmd(cmd),
        Cmd::Homes {
            cmd: None,
            json,
            show_email,
        } => {
            let st = Store::open_default()?;
            run_sync(&st, LimitMode::Cached, false)?;
            let homes = machines::homes(&st)?;
            if json {
                print_json(&serde_json::to_value(&homes)?);
            } else {
                print!(
                    "{}",
                    render::homes(&homes, &per_provider_agents(&st), show_email, Utc::now())
                );
            }
            Ok(0)
        }
        Cmd::Run {
            account,
            plan,
            folder,
            detach,
            json,
            task_file,
            mut args,
        } => {
            let st = Store::open_default()?;
            run_sync(&st, LimitMode::Cached, false)?;
            let home = target_home(&st, &account)?;
            let full = full_note(&st, &home)?;
            let reg = registry(&st, None);
            let adapter = reg
                .get(&home.agent)
                .cloned()
                .context("no adapter for that home's agent")?;
            if let Some(f) = task_file {
                args.push(carry::take_task(&f)?);
            }
            let mut spec = adapter.launch_command(&home.to_home(), &args);
            if let Some(f) = folder {
                let f = expand_tilde(Path::new(&f));
                if !f.is_dir() {
                    bail!("{} is not a folder", f.display());
                }
                spec.cwd = Some(f);
            }
            if plan {
                let account = st.current_login(&home.id)?.and_then(|l| l.account);
                print_json(&plan_json(
                    &spec,
                    json!({"home": home.label, "account": account,
                           "notes": full.into_iter().collect::<Vec<_>>()}),
                ));
                return Ok(0);
            }
            if let Some(n) = full {
                eprintln!("fleet: {n}");
            }
            if detach {
                return detach::start(&spec, &format!("fleet {}", home.label), json);
            }
            Ok(exit_code(run_spec(&spec)?))
        }
        Cmd::Continue {
            session,
            account,
            fresh,
            prompt,
            print_brief,
            plan,
            yes,
            force,
            detach: _,
            args,
        } => continue_as(&ContinueOpts {
            plan,
            session,
            target: account,
            fresh,
            prompt,
            print_brief,
            yes,
            force,
            extra: args,
        }),
        Cmd::Move(m) => carry::run(&m, None),
        Cmd::Here { session, json } => {
            let st = Store::open_default()?;
            run_sync(&st, LimitMode::Cached, true)?;
            let h = here::look(&st, session.as_deref())?;
            if json {
                print_json(&serde_json::to_value(&h)?);
            } else {
                print!("{}", here::text(&h));
            }
            Ok(0)
        }
        Cmd::Handoff(h) => here::handoff(&h),
        Cmd::Carry { ask } => {
            carry::asked(&ask)?;
            Ok(0)
        }
        Cmd::Sessions {
            recent: true,
            since,
            limit,
            anywhere,
            json,
            ..
        } => {
            let st = Store::open_default()?;
            run_sync(&st, LimitMode::Cached, true)?;
            let list = if anywhere {
                let (list, missing) = machines::recent(&st, &since, limit)?;
                missing.iter().for_each(|m| eprintln!("fleet: without {m}"));
                list
            } else {
                recent_conversations(&st, &since, limit)?
            };
            if json {
                print_json(&serde_json::to_value(&list)?);
            } else {
                print!("{}", render::conversations(&list, Utc::now()));
            }
            Ok(0)
        }
        Cmd::Sessions {
            all,
            waiting,
            limited,
            pane,
            json,
            ..
        } => {
            let st = Store::open_default()?;
            run_sync(&st, LimitMode::Cached, false)?;
            let mut list = machines::sessions(&st, !all, waiting)?;
            if limited {
                list.retain(|s| s.session.status == fleet_core::SessionStatus::Limited);
            }
            if let Some(want) = &pane {
                list.retain(|s| s.pane.as_ref().is_some_and(|p| panes::matches(p, want)));
            }
            if json {
                print_json(&serde_json::to_value(&list)?);
            } else {
                print!("{}", render::sessions(&list, Utc::now()));
            }
            Ok(0)
        }
        Cmd::Usage {
            since,
            by,
            agent,
            json,
        } => {
            let st = Store::open_default()?;
            run_sync(&st, LimitMode::Cached, true)?;
            let v = usage_json(&st, &since, &by, agent.as_deref())?;
            if json {
                print_json(&v);
            } else {
                print!(
                    "{}",
                    render::usage(&serde_json::from_value::<Vec<_>>(v)?, &by)
                );
            }
            Ok(0)
        }
        Cmd::Sync { probe, json } => {
            let st = Store::open_default()?;
            let r = run_sync(&st, mode(probe), true)?;
            if json {
                print_json(&serde_json::to_value(&r)?);
            } else {
                print!("{}", render::sync_summary(&r, &st.names()?));
            }
            Ok(0)
        }
        Cmd::Serve { port } => {
            let rt = tokio::runtime::Runtime::new()?;
            rt.block_on(serve::run(port))?;
            Ok(0)
        }
        Cmd::Mcp => {
            mcp::run_stdio()?;
            Ok(0)
        }
    }
}

fn main() -> ExitCode {
    completions::answer_shell(Cli::command);
    let cli = Cli::parse();
    match run(cli.cmd, cli.on.as_deref()) {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("fleet: {e:#}");
            ExitCode::from(30)
        }
    }
}

#[cfg(test)]
mod brief_tests {
    use super::*;

    #[test]
    fn plan_shell_line_quotes_what_it_must() {
        let spec = LaunchSpec {
            program: "claude".into(),
            args: vec!["--resume".into(), "s1".into(), "it's a brief".into()],
            env: vec![
                ("CLAUDE_CONFIG_DIR".into(), None),
                ("X".into(), Some("/a b".into())),
            ],
            cwd: Some("/w/my repo".into()),
        };
        let v = plan_json(&spec, json!({"mode": "fresh"}));
        assert_eq!(
            v["shell"],
            "cd '/w/my repo' && env -u CLAUDE_CONFIG_DIR X='/a b' claude --resume s1 'it'\\''s a brief'"
        );
        assert_eq!(v["argv"][3], "it's a brief");
        assert!(v["env"]["CLAUDE_CONFIG_DIR"].is_null());
        assert_eq!(v["mode"], "fresh");
    }

    #[test]
    fn brief_has_the_request_where_it_stopped_and_the_transcript() {
        let d = fleet_core::SessionDigest {
            transcript: "/h/projects/-w/x.jsonl".into(),
            title: Some("Login bug".into()),
            cwd: Some("/definitely/not/here".into()),
            git_branch: Some("feat".into()),
            first_prompt: Some("Fix the login bug".into()),
            last_prompt: None,
            last_replies: vec!["Running the tests.".into()],
            cut_off: Some("Bash: cargo test".into()),
            settings: vec![],
            summarized: 0,
        };
        let b = build_brief("Some Agent", &d, Some("Then open a PR"), false);
        for part in [
            "/h/projects/-w/x.jsonl",
            "Conversation: Login bug",
            "(branch feat)",
            "## The original request\nFix the login bug",
            "Running the tests.",
            "## Cut off while running\nBash: cargo test",
            "## Next\nThen open a PR",
        ] {
            assert!(b.contains(part), "missing {part:?} in:\n{b}");
        }
        // A missing directory means no git sections, not an error.
        assert!(!b.contains("Recent commits"));
    }
}
