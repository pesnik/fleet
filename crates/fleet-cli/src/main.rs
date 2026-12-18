//! `fleet`: command-line tool, local API server and MCP server.

mod mcp;
mod render;
mod serve;

use anyhow::{bail, Context, Result};
use chrono::Utc;
use clap::{Parser, Subcommand};
use fleet_core::store::{
    account_name, parse_since, AccountView, GroupBy, HomeRecord, HomeRef, HomeStatus, HomeView,
    Store,
};
use fleet_core::sync::{sync, SyncReport};
use fleet_core::{Host, LaunchSpec, LimitMode, Registry};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

#[derive(Parser)]
#[command(
    name = "fleet",
    version,
    about = "Limits, sessions and usage across your coding-agent accounts"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Accounts with their limits, and where each is signed in.
    Status {
        /// Refresh through the agent's official CLI (rate-limited per account).
        #[arg(long)]
        probe: bool,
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
        account: String,
        /// Arguments passed to the agent.
        #[arg(last = true)]
        args: Vec<String>,
    },
    /// Continue a conversation in a home signed in to another account.
    Continue {
        /// Start of the session id.
        session: String,
        /// Account to continue as, or a home (folder label or path) to continue in.
        #[arg(long = "as")]
        account: String,
        /// Skip the confirmation.
        #[arg(long)]
        yes: bool,
        /// Arguments for the agent, replacing the settings carried over from the conversation.
        #[arg(last = true)]
        args: Vec<String>,
    },
    /// Sessions.
    Sessions {
        /// Include sessions whose process is gone.
        #[arg(long)]
        all: bool,
        /// Only sessions waiting on you.
        #[arg(long)]
        waiting: bool,
        /// Recent conversations, running or ended, newest first (with titles).
        #[arg(long, conflicts_with_all = ["all", "waiting"])]
        recent: bool,
        /// With --recent: how far back.
        #[arg(long, default_value = "7d", requires = "recent")]
        since: String,
        /// With --recent: how many.
        #[arg(long, default_value_t = 30, requires = "recent")]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// Token usage.
    Usage {
        #[arg(long, default_value = "7d")]
        since: String,
        /// account | home | project | model | day | session | provider
        #[arg(long, default_value = "account")]
        by: String,
        #[arg(long)]
        json: bool,
    },
    /// Read everything once and update the local database.
    Sync {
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
    /// Name an account (by label, key prefix, or the label of a home it is in).
    Label { account: String, label: String },
}

#[derive(Subcommand)]
enum AccountCmd {
    /// Create a home, run the agent's own sign-in in it, then label the account.
    Add {
        label: String,
        /// Use this directory instead of Fleet's homes folder.
        #[arg(long)]
        home: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum HomesCmd {
    /// Follow proposed homes.
    Adopt {
        homes: Vec<String>,
        #[arg(long)]
        all: bool,
    },
    /// Stop proposing (and reading) homes.
    Ignore { homes: Vec<String> },
    /// Follow a directory the user names.
    Add { path: PathBuf },
    /// Sign in (or switch account) in a home, through the agent's own login.
    Login { home: String },
    /// Who a home has been signed in as over time.
    History {
        home: String,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        show_email: bool,
    },
}

/// The registry, with the homes the user added made readable (manifest).
pub fn registry(store: &Store, extra: &[PathBuf]) -> Registry {
    let mut dirs: Vec<PathBuf> = store
        .home_records(Some(HomeStatus::Followed))
        .unwrap_or_default()
        .into_iter()
        .filter(|h| h.layout == "user")
        .map(|h| h.path)
        .collect();
    dirs.extend(extra.iter().cloned());
    let mut r = Registry::new();
    r.register(Arc::new(fleet_claude::ClaudeCode::with_extra_dirs(dirs)));
    r
}

/// Run a sync and return its report; problems go to stderr.
/// `activity`: also ingest transcripts (needed for usage; slow on big histories).
pub fn run_sync(store: &Store, mode: LimitMode, activity: bool) -> Result<SyncReport> {
    let r = sync(&registry(store, &[]), &Host::new(), store, mode, activity)?;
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
    /// Homes found but not followed.
    pub proposed_homes: usize,
}

pub fn status_data(store: &Store) -> Result<StatusData> {
    let homes = store.homes()?;
    let signed_out = |h: &&HomeView| !matches!(&h.current, Some(c) if c.account.is_some());
    Ok(StatusData {
        accounts: store.accounts(Utc::now())?,
        not_signed_in: homes
            .iter()
            .filter(|h| h.home.status == HomeStatus::Followed)
            .filter(signed_out)
            .map(|h| HomeRef {
                id: h.home.id.clone(),
                label: h.home.label.clone(),
            })
            .collect(),
        proposed_homes: homes
            .iter()
            .filter(|h| h.home.status == HomeStatus::Proposed)
            .count(),
    })
}

pub fn status_json(store: &Store, errors: &[String]) -> Result<Value> {
    let mut v = serde_json::to_value(status_data(store)?)?;
    v["errors"] = json!(errors);
    Ok(v)
}

pub fn accounts_json(store: &Store) -> Result<Value> {
    Ok(serde_json::to_value(store.accounts(Utc::now())?)?)
}

pub fn homes_json(store: &Store) -> Result<Value> {
    Ok(serde_json::to_value(store.homes()?)?)
}

pub fn usage_json(store: &Store, since: &str, by: &str) -> Result<Value> {
    let since = Utc::now() - parse_since(since)?;
    let by: GroupBy = by.parse()?;
    Ok(serde_json::to_value(store.usage(Some(since), by)?)?)
}

pub fn sessions_json(store: &Store, all: bool, waiting: bool) -> Result<Value> {
    Ok(serde_json::to_value(store.sessions(!all, waiting)?)?)
}

/// Recent conversations with their titles, read through each agent's adapter.
pub fn recent_conversations(
    store: &Store,
    since: &str,
    limit: usize,
) -> Result<Vec<fleet_core::store::Conversation>> {
    let since = Utc::now() - parse_since(since)?;
    let mut list = store.conversations(Some(since), limit)?;
    let reg = registry(store, &[]);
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

fn print_json(v: &Value) {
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
fn run_spec(spec: &LaunchSpec) -> Result<i32> {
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

fn exit_code(code: i32) -> u8 {
    u8::try_from(code).unwrap_or(1)
}

/// The followed home currently signed in to `account` with the most recent activity.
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
        None => bail!(
            "no followed home is signed in to {}.\n\
             Sign in with `fleet account add <label>`, or sign in inside one of your homes \
             (see `fleet homes`) and run `fleet sync`.",
            account_name(account, &store.labels()?)
        ),
    }
}

fn expand_tilde(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix("~/") {
        Some(rest) => dirs::home_dir().unwrap_or_default().join(rest),
        None => p.to_path_buf(),
    }
}

fn fleet_homes_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("fleet/homes/claude-code")
}

fn first_adapter(registry: &Registry) -> Result<Arc<dyn fleet_core::AgentAdapter>> {
    registry
        .adapters()
        .first()
        .cloned()
        .context("no agent adapter is registered")
}

fn account_add(label: &str, home: Option<PathBuf>) -> Result<u8> {
    let store = Store::open_default()?;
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
        None => (fleet_homes_dir().join(label.trim()), "fleet"),
    };
    std::fs::create_dir_all(&path).with_context(|| format!("creating {}", path.display()))?;
    let host = Host::new();
    let reg = registry(&store, std::slice::from_ref(&path));
    let adapter = first_adapter(&reg)?;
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
    let report = sync(&reg, &host, &store, LimitMode::Cached, false)?;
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
                "Not signed in yet. Run `claude auth login` with CLAUDE_CONFIG_DIR={} (or retry \
                 `fleet account add`), then `fleet accounts label <account> {label}`.",
                h.path.display()
            );
            Ok(1)
        }
    }
}

fn continue_as(session: &str, target: &str, yes: bool, extra: &[String]) -> Result<u8> {
    let store = Store::open_default()?;
    run_sync(&store, LimitMode::Cached, true)?;
    let locs = store.find_sessions(session)?;
    let labels = store.labels()?;
    let loc = match locs.as_slice() {
        [one] => one.clone(),
        [] => bail!("no session starts with '{session}'"),
        many => bail!(
            "'{session}' matches several sessions: {}",
            many.iter()
                .map(|l| l.session_id.clone())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    // `--as` names a home (continue there, as whoever is signed in) or an account
    // (continue in the home where it was most recently used).
    let (to, to_account) = match store.resolve_home(target) {
        Ok(h) if h.status == HomeStatus::Followed => {
            let account = store
                .current_login(&h.id)?
                .and_then(|l| l.account)
                .with_context(|| format!("{} is not signed in to an account", h.label))?;
            (h, account)
        }
        _ => {
            let account = store.resolve_account(target)?;
            (home_for_account(&store, &account)?, account)
        }
    };
    if to.id == loc.home_id {
        bail!(
            "that session is already in {} ({}); resume it there",
            to.label,
            account_name(&to_account, &labels)
        );
    }
    let from = store
        .home_record(&loc.home_id)?
        .context("the session's home is unknown")?;
    let reg = registry(&store, &[]);
    let adapter = reg
        .get(&from.agent)
        .cloned()
        .context("no adapter for that session's agent")?;
    let mut plan = adapter.continue_session(
        &Host::new(),
        &from.to_home(),
        &to.to_home(),
        &loc.session_id,
    )?;
    if !extra.is_empty() {
        // The user's own arguments replace the carried-over settings.
        plan.launch.args.truncate(2);
        plan.launch.args.extend(extra.iter().cloned());
        plan.warnings
            .retain(|w| !w.starts_with("Keeps the conversation's settings"));
    }
    println!(
        "Continue {} as {} in {} ({} files copied):",
        &loc.session_id[..loc.session_id.len().min(8)],
        account_name(&to_account, &labels),
        to.label,
        plan.copied.len()
    );
    for w in &plan.warnings {
        println!("  - {w}");
    }
    if !yes {
        print!("Continue? [y/N] ");
        std::io::stdout().flush().ok();
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        if !matches!(line.trim().to_lowercase().as_str(), "y" | "yes") {
            // Leave nothing behind: remove the copies made for this attempt.
            for f in &plan.copied {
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
    Ok(exit_code(run_spec(&plan.launch)?))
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
                println!("ignoring {} ({})", h.label, h.path.display());
            }
        }
        HomesCmd::Add { path } => {
            let path = std::fs::canonicalize(expand_tilde(&path))
                .with_context(|| format!("{} does not exist", path.display()))?;
            let reg = registry(&store, std::slice::from_ref(&path));
            let h = first_adapter(&reg)?.home_at(&Host::new(), &path, "user")?;
            store.upsert_home(&h, Utc::now())?;
            store.set_home_status(&h.id, HomeStatus::Followed)?;
            println!("following {} ({})", h.label, h.path.display());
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
    let labels = store.labels()?;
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
    let reg = registry(store, &[]);
    let adapter = reg
        .get(&h.agent)
        .cloned()
        .context("no adapter for that home's agent")?;
    let code = run_spec(&adapter.login_command(&h.to_home()))?;
    if code != 0 {
        eprintln!("fleet: the login exited with status {code}");
    }
    run_sync(store, LimitMode::Cached, false)?;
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

fn run(cmd: Cmd) -> Result<u8> {
    match cmd {
        Cmd::Status {
            probe,
            check,
            json,
            show_email,
        } => {
            let st = Store::open_default()?;
            let report = run_sync(&st, mode(probe), false)?;
            let data = status_data(&st)?;
            if json {
                print_json(&status_json(&st, &report.errors)?);
            } else {
                print!("{}", render::status(&data, show_email, Utc::now()));
            }
            Ok(if check {
                render::check_code(&data.accounts)
            } else {
                0
            })
        }
        Cmd::Accounts {
            cmd: Some(AccountsCmd::Label { account, label }),
            ..
        } => {
            let st = Store::open_default()?;
            let key = st.resolve_account(&account)?;
            st.set_label(&key, &label)?;
            println!("labelled {key} as '{}'", label.trim());
            Ok(0)
        }
        Cmd::Accounts {
            cmd: None,
            json,
            show_email,
        } => {
            let st = Store::open_default()?;
            run_sync(&st, LimitMode::Cached, false)?;
            let accounts = st.accounts(Utc::now())?;
            if json {
                print_json(&serde_json::to_value(&accounts)?);
            } else {
                print!("{}", render::accounts(&accounts, show_email));
            }
            Ok(0)
        }
        Cmd::Account {
            cmd: AccountCmd::Add { label, home },
        } => account_add(&label, home),
        Cmd::Homes { cmd: Some(cmd), .. } => homes_cmd(cmd),
        Cmd::Homes {
            cmd: None,
            json,
            show_email,
        } => {
            let st = Store::open_default()?;
            run_sync(&st, LimitMode::Cached, false)?;
            let homes = st.homes()?;
            if json {
                print_json(&serde_json::to_value(&homes)?);
            } else {
                print!("{}", render::homes(&homes, show_email, Utc::now()));
            }
            Ok(0)
        }
        Cmd::Run { account, args } => {
            let st = Store::open_default()?;
            run_sync(&st, LimitMode::Cached, false)?;
            // A followed home runs right there; otherwise it names an account.
            let home = match st.resolve_home(&account) {
                Ok(h) if h.status == HomeStatus::Followed => h,
                _ => home_for_account(&st, &st.resolve_account(&account)?)?,
            };
            let reg = registry(&st, &[]);
            let adapter = reg
                .get(&home.agent)
                .cloned()
                .context("no adapter for that home's agent")?;
            Ok(exit_code(run_spec(
                &adapter.launch_command(&home.to_home(), &args),
            )?))
        }
        Cmd::Continue {
            session,
            account,
            yes,
            args,
        } => continue_as(&session, &account, yes, &args),
        Cmd::Sessions {
            recent: true,
            since,
            limit,
            json,
            ..
        } => {
            let st = Store::open_default()?;
            run_sync(&st, LimitMode::Cached, true)?;
            let list = recent_conversations(&st, &since, limit)?;
            if json {
                print_json(&serde_json::to_value(&list)?);
            } else {
                print!("{}", render::conversations(&list, Utc::now()));
            }
            Ok(0)
        }
        Cmd::Sessions {
            all, waiting, json, ..
        } => {
            let st = Store::open_default()?;
            run_sync(&st, LimitMode::Cached, false)?;
            let list = st.sessions(!all, waiting)?;
            if json {
                print_json(&serde_json::to_value(&list)?);
            } else {
                print!("{}", render::sessions(&list, Utc::now()));
            }
            Ok(0)
        }
        Cmd::Usage { since, by, json } => {
            let st = Store::open_default()?;
            run_sync(&st, LimitMode::Cached, true)?;
            let v = usage_json(&st, &since, &by)?;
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
                print!("{}", render::sync_summary(&r, &st.labels()?));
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
    match run(Cli::parse().cmd) {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("fleet: {e:#}");
            ExitCode::from(30)
        }
    }
}
