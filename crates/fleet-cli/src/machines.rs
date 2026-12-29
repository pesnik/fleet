//! Other machines: asking them over the person's own ssh, and running Fleet's
//! ordinary commands there (`docs/MACHINES.md`).
//!
//! A report only ever tells. Everything that does something is `fleet` itself,
//! run on that machine: in the person's terminal, or in tmux there so that the
//! work outlives the connection.

use crate::{print_json, AccountCmd, Cmd, HomesCmd};
use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Utc};
use clap::Subcommand;
use fleet_core::adapter::Program;
use fleet_core::machine::{
    clean_text, homes_there, merge_accounts, next_hop, quote, read_recent, read_report,
    sessions_there, trouble_in, About, Machine, Report, Room, Trouble, Way, MARK,
};
use fleet_core::store::{
    default_db_path, AccountView, Conversation, HomeRef, HomeStatus, HomeView, Pane, SessionView,
    Store,
};
use fleet_core::{AgentAdapter, LaunchSpec, LoginModel, SessionStatus};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{IsTerminal, Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The longest a report may take, with agents asked for their limits.
const PATIENCE: Duration = Duration::from_secs(45);
/// The longest somebody who looks at a list waits for the other machines.
const RECENT_PATIENCE: Duration = Duration::from_secs(20);
/// More than any report; whatever sends more isn't one.
const MOST: u64 = 16 * 1024 * 1024;

#[derive(Subcommand)]
pub enum MachinesCmd {
    /// Add a machine you reach with ssh, and ask it once.
    Add {
        /// What to call it. Also what ssh is given, unless --ssh says otherwise.
        name: String,
        /// What `ssh` is given to reach it: a name from your ssh config, or user@host.
        #[arg(long, value_name = "HOST")]
        ssh: Option<String>,
        /// A machine to go through that itself has the key for this one.
        #[arg(long, value_name = "HOST")]
        via: Option<String>,
        /// A line of shell to run there before Fleet, e.g. '. /data/env.sh'.
        #[arg(long, value_name = "LINE", allow_hyphen_values = true)]
        first: Option<String>,
        /// Where Fleet is there, if a plain shell doesn't find it.
        #[arg(long, value_name = "PATH")]
        fleet: Option<String>,
        /// Add it even if it doesn't answer now.
        #[arg(long)]
        anyway: bool,
        /// If Fleet isn't there, put it in ~/.local/bin there. Needs no sudo.
        #[arg(long)]
        install: bool,
        /// If Fleet isn't there, say so as data (for the menu bar app).
        #[arg(long, hide = true)]
        offer: bool,
        #[arg(long)]
        json: bool,
    },
    /// Ask machines now how things are there (all of them, or those named).
    Check {
        #[arg(add = clap_complete::engine::ArgValueCompleter::new(crate::completions::machines))]
        machines: Vec<String>,
        /// Only those whose turn it is (for the menu bar app).
        #[arg(long, hide = true)]
        due: bool,
        /// Also have the agents there read limits again that are older than this many seconds.
        #[arg(long, value_name = "SECONDS")]
        max_age: Option<i64>,
        #[arg(long)]
        json: bool,
    },
    /// Install Fleet there or bring it to this version, or install agents there.
    /// Everything goes in your home folder; nothing needs sudo.
    Install {
        #[arg(add = clap_complete::engine::ArgValueCompleter::new(crate::completions::machines))]
        machine: String,
        /// Install this agent instead, with its maker's own installer. Can be repeated.
        #[arg(long, add = clap_complete::engine::ArgValueCompleter::new(crate::completions::agents))]
        agent: Vec<String>,
        /// Send this Fleet instead of downloading one: a release archive or a program.
        #[arg(long, value_name = "FILE", conflicts_with = "agent")]
        file: Option<std::path::PathBuf>,
        /// Don't ask first.
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        json: bool,
    },
    /// Stop asking a machine, and leave it out of every list, until `resume`.
    Pause {
        #[arg(add = clap_complete::engine::ArgValueCompleter::new(crate::completions::machines))]
        machine: String,
    },
    /// Ask a paused machine again.
    Resume {
        #[arg(add = clap_complete::engine::ArgValueCompleter::new(crate::completions::machines))]
        machine: String,
    },
    /// Forget a machine. Nothing changes on it.
    Remove {
        #[arg(add = clap_complete::engine::ArgValueCompleter::new(crate::completions::machines))]
        machine: String,
    },
    /// Open a shell there, with Fleet and the agents in reach.
    Shell {
        #[arg(add = clap_complete::engine::ArgValueCompleter::new(crate::completions::machines))]
        machine: String,
    },
    /// Names in your ssh config that aren't added yet.
    Found {
        #[arg(long)]
        json: bool,
    },
}

// ----------------------------------------------------------------- one machine

/// How a machine is, for people and programs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MachineView {
    pub name: String,
    /// ok, late, unreachable, needs_login, no_fleet, bad_answer, never or paused.
    pub state: String,
    pub last_seen: Option<DateTime<Utc>>,
    /// What went wrong, in ssh's or Fleet's own words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    pub ssh: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    /// Fleet's version there.
    pub fleet: Option<String>,
    pub system: Option<String>,
    pub cores: Option<u32>,
    pub load: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<Room>,
    /// The disk with the home folder there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk: Option<Room>,
    pub working: usize,
    pub waiting: usize,
    pub stopped: usize,
    pub sessions: usize,
    pub accounts: usize,
    pub not_signed_in: Vec<HomeRef>,
    pub proposed_homes: usize,
    /// Whether tmux is there: without it, work ends with the connection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tmux: Option<bool>,
    /// Agents that aren't installed there, by id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_agents: Vec<String>,
    /// Fleet there is older than this one.
    #[serde(default)]
    pub outdated: bool,
    /// It is this computer, not another one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub here: bool,
}

/// The agents' ids and names, with the program each needs.
fn programs() -> Vec<(&'static str, &'static str, Program)> {
    let reg = crate::bare_registry();
    let known = reg.adapters().iter().filter_map(|a| {
        let m = a.manifest();
        Some((m.id, m.name, a.program()?))
    });
    known.collect()
}

/// Whether a program is there, if that is known.
pub fn has(m: &Machine, program: &str) -> Option<bool> {
    let has = m.report.as_ref()?.machine.has.as_ref()?;
    Some(has.iter().any(|p| p == program))
}

fn older(there: &str) -> bool {
    let n = |v: &str| -> Option<Vec<u32>> {
        let v = v.split(['-', '+']).next()?;
        v.split('.').map(|x| x.parse().ok()).collect()
    };
    matches!((n(there), n(env!("CARGO_PKG_VERSION"))), (Some(a), Some(b)) if a < b)
}

fn view(m: &Machine, now: DateTime<Utc>) -> MachineView {
    let none = Report::default();
    let r = m.report.as_ref().unwrap_or(&none);
    let count = |s: SessionStatus| r.sessions.iter().filter(|v| v.session.status == s).count();
    let text = |s: &str| Some(s.to_string()).filter(|s| !s.is_empty());
    let state = match &m.trouble {
        _ if m.paused => "paused",
        Some((Trouble::Unreachable, _)) => "unreachable",
        Some((Trouble::NeedsLogin, _)) => "needs_login",
        Some((Trouble::NoFleet, _)) => "no_fleet",
        Some((Trouble::BadAnswer, _)) => "bad_answer",
        None if m.last_seen.is_none() => "never",
        None if m.current(now) => "ok",
        None => "late",
    };
    MachineView {
        name: m.name.clone(),
        state: state.into(),
        last_seen: m.last_seen,
        problem: m.trouble.as_ref().map(|t| t.1.clone()),
        ssh: m.way.reach.clone(),
        via: m.way.via.clone(),
        fleet: text(&r.machine.fleet),
        system: text(&r.machine.system),
        cores: r.machine.cores,
        load: r.machine.load,
        memory: r.machine.memory,
        disk: r.machine.disk,
        working: count(SessionStatus::Working),
        waiting: count(SessionStatus::Waiting),
        stopped: count(SessionStatus::Limited),
        sessions: r.sessions.len(),
        accounts: r.accounts.len(),
        not_signed_in: r
            .homes
            .iter()
            .filter(|h| h.home.status == HomeStatus::Followed)
            .filter(|h| matches!(&h.current, Some(c) if c.account.is_none()))
            .map(|h| HomeRef {
                id: h.home.id.clone(),
                label: h.home.label.clone(),
                machine: Some(m.name.clone()),
            })
            .collect(),
        proposed_homes: r
            .homes
            .iter()
            .filter(|h| h.home.status == HomeStatus::Proposed)
            .count(),
        tmux: has(m, "tmux"),
        missing_agents: programs()
            .into_iter()
            .filter(|(_, _, p)| has(m, p.name) == Some(false))
            .map(|(id, _, _)| id.to_string())
            .collect(),
        outdated: older(&r.machine.fleet),
        here: false,
    }
}

/// This computer, told like the others.
fn this_one(store: &Store) -> Result<MachineView> {
    let report = Report {
        machine: about(),
        accounts: crate::accounts(store, Utc::now())?
            .into_iter()
            .filter(|a| !a.homes_now.is_empty())
            .collect(),
        homes: store.homes()?,
        sessions: store.sessions(true, false)?,
        checkouts: None,
    };
    let now = Utc::now();
    let me = Machine {
        name: "this computer".into(),
        way: Way::default(),
        paused: false,
        last_try: None,
        last_seen: Some(now),
        failures: 0,
        trouble: None,
        report: Some(report),
    };
    Ok(MachineView {
        here: true,
        ..view(&me, now)
    })
}

pub fn views(store: &Store) -> Result<Vec<MachineView>> {
    let now = Utc::now();
    Ok(store.machines()?.iter().map(|m| view(m, now)).collect())
}

/// One line about a machine, for lists.
pub fn line(v: &MachineView, now: DateTime<Utc>) -> String {
    let seen = v.last_seen.map_or("never seen".into(), |t| {
        format!("last seen {}", ago(t, now))
    });
    let why = v.problem.as_deref().unwrap_or("no reason given");
    match v.state.as_str() {
        "ok" => {
            let mut s = match v.sessions {
                0 => "no sessions".to_string(),
                1 => "1 session".into(),
                n => format!("{n} sessions"),
            };
            for (n, what) in [(v.waiting, "waiting for you"), (v.stopped, "at a limit")] {
                if n > 0 {
                    s.push_str(&format!(", {n} {what}"));
                }
            }
            if let (Some(l), Some(c)) = (v.load, v.cores) {
                s.push_str(&format!(" · load {l:.1} on {c} cores"));
            }
            for (r, what) in [(v.memory, "memory"), (v.disk, "disk")] {
                if let Some(r) = r {
                    s.push_str(&format!(" · {what} {:.0}% used", r.used()));
                }
            }
            s
        }
        "late" => format!("hasn't been asked lately, {seen}"),
        "never" => "not asked yet".into(),
        "paused" => format!("paused, {seen}"),
        "needs_login" => format!(
            "needs you to log in over ssh once ({why}), {seen}. Try: ssh {}",
            v.via.as_deref().unwrap_or(&v.ssh)
        ),
        "no_fleet" => format!("{why}, {seen}"),
        _ => format!("can't be reached ({why}), {seen}"),
    }
}

fn ago(t: DateTime<Utc>, now: DateTime<Utc>) -> String {
    crate::render::ago(t, now)
}

// --------------------------------------------------------------------- asking

fn last_line(b: &[u8]) -> String {
    let text = String::from_utf8_lossy(b);
    let l = text.lines().rev().find(|l| !l.trim().is_empty());
    clean_text(l.unwrap_or("").trim())
}

/// Run `script` there; what it printed.
fn talk(way: &Way, script: &str, patience: Duration) -> Result<String, (Trouble, String)> {
    talk_with(way, "sh -s", script.as_bytes().to_vec(), patience)
}

/// Run `command` there with `input` on its standard input; what it printed.
pub(crate) fn talk_with(
    way: &Way,
    command: &str,
    input: Vec<u8>,
    patience: Duration,
) -> Result<String, (Trouble, String)> {
    let said = talk_bytes(way, command, input, patience, MOST)?;
    Ok(String::from_utf8_lossy(&said).into_owned())
}

/// The same for an answer that isn't text; no more than `most` bytes of it.
pub(crate) fn talk_bytes(
    way: &Way,
    command: &str,
    input: Vec<u8>,
    patience: Duration,
    most: u64,
) -> Result<Vec<u8>, (Trouble, String)> {
    let odd = |e: std::io::Error| (Trouble::Unreachable, format!("cannot run ssh: {e}"));
    let mut child = Command::new("ssh")
        .args(way.ssh(false, command))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(odd)?;
    let mut stdin = child.stdin.take();
    std::thread::spawn(move || {
        if let Some(mut i) = stdin.take() {
            let _ = i.write_all(&input);
        }
    });
    fn all(
        from: Option<impl Read + Send + 'static>,
        most: u64,
    ) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut b = vec![];
            if let Some(f) = from {
                let _ = f.take(most).read_to_end(&mut b);
            }
            b
        })
    }
    let (out, err) = (
        all(child.stdout.take(), most),
        all(child.stderr.take(), MOST),
    );
    let until = Instant::now() + patience;
    let status = loop {
        match child.try_wait().map_err(odd)? {
            Some(s) => break s,
            None if Instant::now() >= until => {
                let _ = child.kill();
                let _ = child.wait();
                let s = patience.as_secs();
                return Err((Trouble::Unreachable, format!("no answer in {s} seconds")));
            }
            None => std::thread::sleep(Duration::from_millis(30)),
        }
    };
    let (out, err) = (
        out.join().unwrap_or_default(),
        err.join().unwrap_or_default(),
    );
    // 255 is ssh's own failure; anything else is the script's, passed on.
    if !status.success() {
        let why = last_line(&err);
        let kind = match status.code() {
            Some(255) | None => trouble_in(&String::from_utf8_lossy(&err)),
            _ => Trouble::BadAnswer,
        };
        let why = if why.is_empty() {
            "the connection failed".into()
        } else {
            why
        };
        return Err((kind, why));
    }
    Ok(out)
}

fn ask(way: &Way, max_age: Option<i64>) -> Result<Report, (Trouble, String)> {
    let mut names = vec!["tmux"];
    names.extend(programs().iter().map(|(_, _, p)| p.name));
    let said = talk(way, &way.report_script(max_age, &names), PATIENCE)?;
    read_report(&said, Utc::now()).map_err(|e| match e.to_string().as_str() {
        "no fleet there" => (
            Trouble::NoFleet,
            "Fleet isn't installed there, or a plain shell doesn't find it".into(),
        ),
        other => (Trouble::BadAnswer, other.to_string()),
    })
}

fn keep(store: &Store, name: &str, got: &Result<Report, (Trouble, String)>) -> Result<()> {
    match got {
        Ok(r) => store.machine_answered(name, r, Utc::now()),
        Err((kind, why)) => store.machine_failed(name, *kind, why),
    }
}

/// Ask these machines at the same time, unless something else just did.
fn ask_each(store: &Store, which: &[Machine], gap: i64, max_age: Option<i64>) -> Result<()> {
    let mut asked = vec![];
    for m in which {
        if store.claim_machine(&m.name, gap, Utc::now())? {
            asked.push((m.name.clone(), m.way.clone()));
        }
    }
    let (tx, rx) = std::sync::mpsc::channel();
    for (name, way) in asked {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send((name, ask(&way, max_age)));
        });
    }
    drop(tx);
    // Each is kept as it comes: a slow one holds up nobody.
    for (name, got) in rx {
        keep(store, &name, &got)?;
    }
    Ok(())
}

/// Ask every machine whose turn it is.
pub fn ask_due(store: &Store, max_age: Option<i64>) -> Result<()> {
    let now = Utc::now();
    let mut due = store.machines()?;
    due.retain(|m| m.due(now));
    ask_each(store, &due, 20, max_age)
}

/// Ask every machine that isn't paused.
pub fn ask_all(store: &Store, max_age: Option<i64>) -> Result<()> {
    let mut all = store.machines()?;
    all.retain(|m| !m.paused);
    ask_each(store, &all, 5, max_age)
}

/// Keep asking in the background, for commands that keep running.
pub fn keep_asking() {
    std::thread::spawn(|| loop {
        if let Err(e) = Store::open_default().and_then(|s| ask_due(&s, None)) {
            eprintln!("fleet: {e:#}");
        }
        std::thread::sleep(Duration::from_secs(20));
    });
}

/// The machine, asked again if what it said is older than a minute.
pub(crate) fn heard_lately(store: &Store, name: &str, max_age: Option<i64>) -> Result<Machine> {
    let m = store.machine(name)?;
    if m.paused {
        bail!("{0} is paused: fleet machines resume {0}", m.name);
    }
    let old = m
        .last_seen
        .is_none_or(|t| (Utc::now() - t).num_seconds() > 60);
    if old || max_age.is_some() || m.trouble.is_some() {
        ask_each(store, std::slice::from_ref(&m), 0, max_age)?;
    }
    let m = store.machine(name)?;
    if let Some((kind, why)) = &m.trouble {
        let seen = m.last_seen.map_or("never seen".into(), |t| {
            format!("last seen {}", ago(t, Utc::now()))
        });
        // Agents met this and wrote probes of their own: say what failed and
        // what to do, so there is nothing left to find out.
        let next = match kind {
            Trouble::Unreachable => format!(
                "The network didn't get there: this computer may be off that network or its VPN. \
                 Fleet asks again by itself; to ask now: fleet machines check {}",
                m.name
            ),
            Trouble::NeedsLogin => format!(
                "ssh wants a person (a key, a password or a new host key). Try once by hand: ssh {}",
                m.way.reach
            ),
            Trouble::NoFleet => format!("To put Fleet there: fleet machines install {}", m.name),
            Trouble::BadAnswer => format!(
                "It answered, but not as Fleet does: fleet machines check {} says more",
                m.name
            ),
        };
        bail!("can't reach {}: {why} ({seen}).\n{next}", m.name);
    }
    Ok(m)
}

// ------------------------------------------------------------- what it tells us

/// A random number that stays with this computer's Fleet.
fn machine_id() -> Result<String> {
    let path = default_db_path().with_file_name("machine-id");
    if let Ok(id) = std::fs::read_to_string(&path) {
        if !id.trim().is_empty() {
            return Ok(id.trim().to_string());
        }
    }
    let mut raw = [0u8; 16];
    getrandom::getrandom(&mut raw).map_err(|e| anyhow!("no randomness: {e}"))?;
    let id: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    std::fs::write(&path, &id).with_context(|| format!("writing {}", path.display()))?;
    Ok(id)
}

pub fn cores() -> Option<u32> {
    let n = std::thread::available_parallelism().ok()?;
    u32::try_from(n.get()).ok()
}

pub fn load() -> Option<f64> {
    let o = Command::new("uptime").output().ok()?;
    let t = String::from_utf8_lossy(&o.stdout).to_string();
    let after = t.rsplit("average").next()?;
    let number = after.trim_start_matches(['s', ':', ' ']);
    let end = number.find([' ', ',']).unwrap_or(number.len());
    number[..end].trim().parse().ok()
}

/// What `/proc/meminfo` says.
fn meminfo(text: &str) -> Option<Room> {
    let kb = |key: &str| -> Option<u64> {
        let l = text.lines().find_map(|l| l.strip_prefix(key))?;
        l.split_whitespace().next()?.parse().ok()
    };
    Room::new(kb("MemTotal:")? * 1024, kb("MemAvailable:")? * 1024)
}

/// What macOS says to `sysctl -n hw.memsize kern.memorystatus_level`: its
/// memory, and the percentage of it that is free, as `memory_pressure` has it.
fn memsize(text: &str) -> Option<Room> {
    let mut n = text.split_whitespace().map(|n| n.parse::<u64>().ok());
    let (total, free) = (n.next()??, n.next()??);
    Room::new(total, total / 100 * free.min(100))
}

/// What `df -Pk <folder>` says: size, used and available before the percentage,
/// in kilobytes. Names around them may have spaces.
fn df(text: &str) -> Option<Room> {
    let words: Vec<&str> = text.lines().last()?.split_whitespace().collect();
    let at = words.iter().position(|w| {
        let n = w.strip_suffix('%');
        n.is_some_and(|n| n.parse::<u32>().is_ok())
    })?;
    let kb = |back: usize| words.get(at.checked_sub(back)?)?.parse::<u64>().ok();
    Room::new(kb(3)? * 1024, kb(1)? * 1024)
}

fn said_by(program: &str, args: &[&str]) -> Option<String> {
    let o = Command::new(program).args(args).output().ok()?;
    Some(String::from_utf8_lossy(&o.stdout).into_owned())
}

fn memory() -> Option<Room> {
    if cfg!(target_os = "macos") {
        // Its folder isn't in every PATH.
        let asked = ["-n", "hw.memsize", "kern.memorystatus_level"];
        return memsize(&said_by("/usr/sbin/sysctl", &asked)?);
    }
    meminfo(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

fn disk() -> Option<Room> {
    if cfg!(windows) {
        return None;
    }
    df(&said_by("df", &["-Pk", dirs::home_dir()?.to_str()?])?)
}

/// This computer as it is now.
fn about() -> About {
    About {
        fleet: env!("CARGO_PKG_VERSION").into(),
        system: std::env::consts::OS.into(),
        cores: cores(),
        load: load(),
        memory: memory(),
        disk: disk(),
        moves: true,
        ..About::default()
    }
}

/// `fleet report`: what this computer tells another one's Fleet, once.
pub fn report(store: &Store) -> Result<()> {
    let mut accounts = crate::accounts(store, Utc::now())?;
    accounts.retain(|a| !a.homes_now.is_empty());
    accounts.iter_mut().for_each(|a| a.email = None);
    let mut homes = store.homes()?;
    for h in &mut homes {
        h.accounts_seen.clear();
        if let Some(c) = &mut h.current {
            c.email = None;
        }
    }
    let doc = json!({
        "clock": Utc::now(),
        "machine": About { id: Some(machine_id()?), ..about() },
        "accounts": accounts,
        "homes": homes,
        "sessions": sized(store, in_panes(store.sessions(true, false)?)),
        "checkouts": store.checkouts(Utc::now() - chrono::Duration::days(14))?,
    });
    let mut out = std::io::stdout().lock();
    writeln!(out, "\n{MARK}1\n{doc}")?;
    Ok(())
}

// ------------------------------------------------------------------- one view

/// Every account on every machine, and which of them this computer knows.
pub struct Everyone {
    pub all: Vec<AccountView>,
    here: std::collections::BTreeSet<String>,
}

pub fn everyone(store: &Store, now: DateTime<Utc>) -> Result<Everyone> {
    let mut all = crate::accounts(store, now)?;
    let here = all.iter().map(|a| a.account.clone()).collect();
    let machines = store.machines()?;
    if !machines.is_empty() {
        all = merge_accounts(all, &machines, &store.labels()?, now);
        // What the person said about an organization holds for its accounts there.
        let answers = store.org_answers()?;
        for a in all.iter_mut().filter(|a| a.yours.is_none()) {
            a.yours = answers.get(fleet_core::store::org_of(&a.account)).copied();
        }
        crate::fill_yours(store, &mut all);
    }
    Ok(Everyone { all, here })
}

/// Every account on every machine.
pub fn accounts(store: &Store, now: DateTime<Utc>) -> Result<Vec<AccountView>> {
    Ok(everyone(store, now)?.all)
}

fn names(accounts: &[AccountView]) -> BTreeMap<String, String> {
    let pair = |a: &AccountView| (a.account.clone(), a.name.clone());
    accounts.iter().map(pair).collect()
}

/// This computer's sessions, each with the pane it runs in.
fn in_panes(mut all: Vec<SessionView>) -> Vec<SessionView> {
    let running = all.iter().filter(|s| s.session.alive);
    let pids: Vec<u32> = running.filter_map(|s| s.session.pid).collect();
    let panes = crate::panes::of(&pids);
    for s in &mut all {
        s.pane = s.session.pid.and_then(|p| panes.get(&p).cloned());
    }
    all
}

/// This computer's sessions, each with how large its conversation is.
fn sized(store: &Store, mut all: Vec<SessionView>) -> Vec<SessionView> {
    for s in &mut all {
        s.context_tokens = store
            .session_context_tokens(&s.session.agent, &s.session.session_id)
            .ok()
            .flatten();
    }
    all
}

/// Recent conversations on every machine, newest first, and why some machines
/// aren't in it. They are asked now, at the same time; one that didn't answer
/// the last time is left out, so that nothing waits for it.
pub fn recent(
    store: &Store,
    since: &str,
    limit: usize,
) -> Result<(Vec<Conversation>, Vec<String>)> {
    let mut all = crate::recent_conversations(store, since, limit)?;
    let mut missing = vec![];
    let (tx, rx) = std::sync::mpsc::channel();
    for m in store.machines()?.into_iter().filter(|m| !m.paused) {
        if let Some((_, why)) = &m.trouble {
            missing.push(format!("{}: {why}", m.name));
            continue;
        }
        let (tx, script) = (tx.clone(), m.way.recent_script(since, limit));
        std::thread::spawn(move || {
            let said = talk(&m.way, &script, RECENT_PATIENCE).map_err(|(_, why)| why);
            let got = said.and_then(|s| read_recent(&s, Utc::now()).map_err(|e| e.to_string()));
            let _ = tx.send((m.name, got));
        });
    }
    drop(tx);
    let mut there = vec![];
    for (name, got) in rx {
        match got {
            Ok(list) => there.extend(list.into_iter().map(|c| Conversation {
                machine: Some(name.clone()),
                ..c
            })),
            Err(why) => missing.push(format!("{name}: {why}")),
        }
    }
    if !there.is_empty() {
        let names = names(&accounts(store, Utc::now())?);
        for c in &mut there {
            if let Some(n) = c.account.as_ref().and_then(|a| names.get(a)) {
                c.account_name = Some(n.clone());
            }
        }
        all.extend(there);
    }
    // Work started without a window never gets a title, but it has a name.
    if all.iter().any(|c| c.alive && c.title.is_none()) {
        let running = sessions(store, true, false)?;
        let named = running.iter().filter_map(|s| {
            let s_id = (s.machine.as_deref(), s.session.session_id.as_str());
            Some((s_id, s.session.name.as_deref()?))
        });
        let named: BTreeMap<_, _> = named.collect();
        for c in all.iter_mut().filter(|c| c.title.is_none()) {
            let name = named.get(&(c.machine.as_deref(), c.session_id.as_str()));
            c.title = name.map(|n| n.to_string());
        }
    }
    let at = |c: &Conversation| c.last_ts.as_ref()?.parse::<DateTime<Utc>>().ok();
    all.sort_by_key(|c| std::cmp::Reverse(at(c)));
    all.truncate(limit);
    missing.sort();
    Ok((all, missing))
}

/// Every session on every machine; this computer's first.
pub fn sessions(store: &Store, alive: bool, waiting: bool) -> Result<Vec<SessionView>> {
    let mut all = sized(store, in_panes(store.sessions(alive, waiting)?));
    let machines = store.machines()?;
    let any = |m: &Machine| m.report.as_ref().is_some_and(|r| !r.sessions.is_empty());
    if machines.iter().any(any) {
        let now = Utc::now();
        let mut there = sessions_there(&machines, &names(&accounts(store, now)?), now);
        there.retain(|s| {
            (!alive || s.session.alive) && (!waiting || s.session.status == SessionStatus::Waiting)
        });
        all.extend(there);
    }
    crate::work::name_projects(&mut all, &machines);
    Ok(all)
}

/// Every folder on every machine; this computer's first.
pub fn homes(store: &Store) -> Result<Vec<HomeView>> {
    let mut all = store.homes()?;
    let machines = store.machines()?;
    // Naming the accounts means working out all of them: only if there are any.
    let any = |m: &Machine| {
        let homes = m.report.as_ref().map_or(&[][..], |r| &r.homes);
        homes
            .iter()
            .any(|h| h.current.as_ref().is_some_and(|c| c.account.is_some()))
    };
    let names = match machines.iter().any(any) {
        true => names(&accounts(store, Utc::now())?),
        false => BTreeMap::new(),
    };
    all.extend(homes_there(&machines, &names));
    Ok(all)
}

/// Where work is to run.
#[derive(Clone, Copy)]
pub enum Place<'a> {
    Here,
    On(&'a str),
    Anywhere,
}

impl Everyone {
    /// The accounts as they stand for work at `place`: signed in means there.
    pub fn at(&self, place: Place) -> Vec<AccountView> {
        let mut all = self.all.clone();
        match place {
            Place::Anywhere => {}
            Place::Here => {
                all.retain(|a| self.here.contains(&a.account));
                for a in &mut all {
                    a.homes_now.retain(|h| h.machine.is_none());
                }
            }
            Place::On(m) => {
                for a in &mut all {
                    a.homes_now.retain(|h| h.machine.as_deref() == Some(m));
                }
                all.retain(|a| !a.homes_now.is_empty());
            }
        }
        all
    }
}

pub fn accounts_at(store: &Store, place: Place, now: DateTime<Utc>) -> Result<Vec<AccountView>> {
    Ok(everyone(store, now)?.at(place))
}

/// The key of the account a person means, on whatever machine it is.
pub fn account_key(store: &Store, said: &str) -> Result<String> {
    let first = store.resolve_account(said);
    if first.is_ok() || store.machines()?.is_empty() {
        return first;
    }
    let all = accounts(store, Utc::now())?;
    let hits: Vec<_> = all
        .iter()
        .filter(|a| a.account == said || a.name.eq_ignore_ascii_case(said.trim()))
        .collect();
    match hits.as_slice() {
        [one] => Ok(one.account.clone()),
        _ => first,
    }
}

// ------------------------------------------------------------ doing things there

/// A terminal type the other machine may never have heard of.
const TERM: &str = "infocmp \"$TERM\" >/dev/null 2>&1 || { TERM=xterm-256color; export TERM; }\n";

pub(crate) fn sh(script: &str) -> String {
    format!("sh -c {}", quote(script))
}

pub(crate) fn ssh_spec(way: &Way, terminal: bool, command: &str) -> LaunchSpec {
    LaunchSpec {
        program: "ssh".into(),
        args: way.ssh(terminal, command),
        env: vec![],
        cwd: None,
    }
}

fn words(args: &[String]) -> String {
    let q: Vec<String> = args.iter().map(|a| quote(a)).collect();
    q.join(" ")
}

/// A folder there: `~/` is that machine's home.
fn folder(p: &str) -> Result<String> {
    if p.is_empty() || p.starts_with('-') || p.chars().any(char::is_control) {
        bail!("that isn't a folder's path");
    }
    Ok(match p.strip_prefix("~/") {
        Some(rest) => format!("\"$HOME\"/{}", quote(rest)),
        None if p == "~" => "\"$HOME\"".into(),
        None => quote(p),
    })
}

pub(crate) fn no_terminal() -> bool {
    !std::io::stdin().is_terminal()
}

/// Work to start there with `fleet <args>`.
pub struct Start<'a> {
    pub args: Vec<String>,
    /// What tells this piece of work apart, in its tmux session's name.
    pub name: &'a str,
    pub folder: Option<&'a str>,
    pub detach: bool,
    pub plan: bool,
}

pub(crate) fn tmux_name(name: &str) -> Result<String> {
    let mut raw = [0u8; 2];
    getrandom::getrandom(&mut raw).map_err(|e| anyhow!("no randomness: {e}"))?;
    let slug: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .take(20)
        .collect();
    let slug = slug.trim_matches('-');
    Ok(format!("fleet-{slug}-{:02x}{:02x}", raw[0], raw[1]))
}

/// The script that starts work there in tmux, so that it stays when the
/// connection goes.
fn start_script(way: &Way, s: &Start, tmux: &str) -> Result<String> {
    let prelude = way.prelude();
    let cd = match s.folder {
        Some(f) => format!("cd {} || exit 42\n", folder(f)?),
        None => "cd || exit 42\n".into(),
    };
    let fleet = format!("\"$F\" {}", words(&s.args));
    // A tmux that already runs has its own surroundings, so it is all set again.
    let inside = sh(&format!(
        "{prelude}{cd}{fleet} || {{ c=$?; printf '\\nThat ended with status %s. Press Enter to close. ' \"$c\"; read -r _; }}"
    ));
    let have = "command -v tmux >/dev/null 2>&1";
    Ok(if s.detach {
        format!(
            "{{\n{prelude}{have} || {{ echo 'tmux is not installed there, and work without a terminal needs it' >&2; exit 41; }}\n\
             {cd}tmux new-session -d -s {tmux} {} && echo started\n}} </dev/null\n",
            quote(&inside)
        )
    } else {
        format!(
            "{prelude}{TERM}{cd}if {have}; then exec tmux new-session -s {tmux} {}; fi\n\
             echo 'There is no tmux there: this stops when the connection does.'\nexec {fleet}",
            quote(&inside)
        )
    })
}

pub(crate) fn start(m: &Machine, s: &Start) -> Result<u8> {
    let tmux = tmux_name(s.name)?;
    let script = start_script(&m.way, s, &tmux)?;
    if s.plan {
        // Always the one for a terminal: whoever asks for a plan opens one.
        let script = start_script(
            &m.way,
            &Start {
                detach: false,
                args: s.args.clone(),
                ..*s
            },
            &tmux,
        )?;
        let spec = ssh_spec(&m.way, true, &sh(&script));
        print_json(&crate::plan_json(
            &spec,
            json!({"machine": m.name, "tmux": tmux}),
        ));
        return Ok(0);
    }
    if s.detach {
        if has(m, "tmux") == Some(false) {
            bail!(
                "tmux isn't installed on {0}, so nothing can keep running there without a terminal. \
                 Someone who can install packages there can add it; until then, leave out --detach.",
                m.name
            );
        }
        let said = talk(&m.way, &script, Duration::from_secs(45))
            .map_err(|(_, why)| anyhow!("{}: {why}", m.name))?;
        if !said.lines().any(|l| l == "started") {
            bail!("{} didn't start it", m.name);
        }
        println!(
            "Started on {0}, in tmux session {tmux}.\n\
             Read its screen:  fleet show {tmux} --on {0} --print\n\
             Open it:          fleet show {tmux} --on {0}",
            m.name
        );
        return Ok(0);
    }
    if no_terminal() {
        bail!("this opens the agent on {}, and no terminal is attached. Add --detach to start it in the background there, or --plan for the command.", m.name);
    }
    match has(m, "tmux") {
        // The script says it, once it is there.
        Some(false) => eprintln!("On {}:", m.name),
        _ => eprintln!("On {} (it stays there if the connection drops):", m.name),
    }
    Ok(crate::exit_code(crate::run_spec(&ssh_spec(
        &m.way,
        true,
        &sh(&script),
    ))?))
}

/// Run `fleet <args>` there with this terminal attached.
fn attached(m: &Machine, args: &[String]) -> Result<u8> {
    attached_to(m, None, args)
}

/// The same for an agent's own `program`.
fn attached_to(m: &Machine, program: Option<&str>, args: &[String]) -> Result<u8> {
    if no_terminal() {
        bail!(
            "this needs a person at a terminal, for {}, and none is attached",
            m.name
        );
    }
    let program = program.map_or("\"$F\"".to_string(), quote);
    let script = format!("{}{TERM}exec {program} {}", m.way.prelude(), words(args));
    Ok(crate::exit_code(crate::run_spec(&ssh_spec(
        &m.way,
        true,
        &sh(&script),
    ))?))
}

/// Printed before the output that is wanted; a login may say things first.
const SAID: &str = "fleet-said";

/// What `script` prints there, without a login's own words.
fn hear(m: &Machine, script: &str) -> Result<String> {
    hear_or_why(m, script).map_err(|why| anyhow!("{}: {why}", m.name))
}

fn hear_or_why(m: &Machine, script: &str) -> Result<String, String> {
    let script = format!(
        "{{\n{}echo {SAID}\n{script}\n}} </dev/null\n",
        m.way.prelude()
    );
    let said = talk(&m.way, &script, PATIENCE)
        .map_err(|(_, why)| why.strip_prefix("fleet: ").unwrap_or(&why).to_string())?;
    let mark = format!("{SAID}\n");
    Ok(said.split_once(&mark).map_or(String::new(), |x| x.1.into()))
}

/// Run `fleet <args>` there and print what it says, cleaned.
fn relayed(m: &Machine, args: &[String]) -> Result<u8> {
    print_clean(&hear(m, &format!("\"$F\" {}", words(args)))?);
    Ok(0)
}

fn print_clean(said: &str) {
    for l in said.lines() {
        println!("{}", clean_text(l));
    }
}

/// A machine that was told an account's name.
#[derive(Serialize)]
pub struct Named {
    pub name: String,
    /// Why it keeps the name it had.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// Call an account what it is called here on every machine where it is signed in.
pub fn name_there(store: &Store, key: &str, label: &str) -> Result<Vec<Named>> {
    let all = accounts(store, Utc::now())?;
    let homes = all.iter().filter(|a| a.account == key);
    let on: BTreeSet<&str> = homes
        .flat_map(|a| &a.homes_now)
        .filter_map(|h| h.machine.as_deref())
        .collect();
    let mut which = store.machines()?;
    which.retain(|m| on.contains(m.name.as_str()));
    Ok(tell_name(&which, key, label))
}

/// All at the same time.
fn tell_name(which: &[Machine], key: &str, label: &str) -> Vec<Named> {
    // Two computers that know each other would go on telling each other, so
    // only this one tells. A Fleet from before `--here` tells nobody anyway.
    let script = format!(
        "here=; \"$F\" accounts label --help 2>/dev/null | grep -q -e --here && here=--here\n\
         \"$F\" accounts label $here -- {}",
        words(&[key.into(), label.into()])
    );
    let told = |m: &Machine| Named {
        name: m.name.clone(),
        problem: hear_or_why(m, &script).err(),
    };
    std::thread::scope(|s| {
        let each: Vec<_> = which.iter().map(|m| s.spawn(|| told(m))).collect();
        each.into_iter().filter_map(|t| t.join().ok()).collect()
    })
}

pub(crate) fn after(store: &Store, m: &Machine) {
    if let Err(e) = ask_each(store, std::slice::from_ref(m), 0, None) {
        eprintln!("fleet: {e:#}");
    }
}

/// What a name means on that machine: an account signed in there (its key,
/// which is the same everywhere), or one of its folders (its path).
pub(crate) fn target(store: &Store, m: &Machine, said: &str) -> Result<(String, String)> {
    let all = accounts_at(store, Place::On(&m.name), Utc::now())?;
    let r = m.report.clone().unwrap_or_default();
    let said = said.trim();
    let by_folder = |h: &&HomeView| {
        h.home.id == said || h.home.label == said || h.home.path.to_string_lossy() == said
    };
    if let Some(h) = r.homes.iter().find(by_folder) {
        return Ok((h.home.path.display().to_string(), h.home.label.clone()));
    }
    let key = account_key(store, said).ok();
    if let Some(a) = all
        .iter()
        .find(|a| Some(&a.account) == key.as_ref() || a.name.eq_ignore_ascii_case(said))
    {
        return Ok((a.account.clone(), a.name.clone()));
    }
    let there: Vec<&str> = all.iter().map(|a| a.name.as_str()).collect();
    bail!(
        "{} isn't signed in on {}{}. Sign it in there: fleet account add {} --agent <agent> --on {}",
        clean_text(said),
        m.name,
        if there.is_empty() {
            " (nobody is)".into()
        } else {
            format!(" (these are: {})", there.join(", "))
        },
        quote(said),
        m.name
    )
}

/// The command line as it was typed, without `--on`.
fn typed() -> Vec<String> {
    without_on(std::env::args().skip(1))
}

fn without_on(args: impl Iterator<Item = String>) -> Vec<String> {
    let mut out = vec![];
    let mut args = args;
    while let Some(a) = args.next() {
        if a == "--" {
            out.push(a);
            out.extend(args.by_ref());
        } else if a == "--on" {
            args.next();
        } else if !a.starts_with("--on=") {
            out.push(a);
        }
    }
    out
}

fn is_home(h: &HomeView, said: &str) -> bool {
    h.home.id == said || h.home.label == said || h.home.path.to_string_lossy() == said
}

/// Whether an agent can be started there, after offering to install it if it
/// is missing. What is known about the machine is up to date afterwards.
pub(crate) fn agent_ready(store: &Store, m: &Machine, a: &dyn AgentAdapter) -> Result<bool> {
    let Some(p) = a.program() else {
        return Ok(true);
    };
    if has(m, p.name) != Some(false) {
        return Ok(true);
    }
    // It may have been installed since that was heard.
    after(store, m);
    if has(&store.machine(&m.name)?, p.name) != Some(false) {
        return Ok(true);
    }
    if !agent_there(m, a)? {
        println!("{} isn't installed on {}.", a.manifest().name, m.name);
        return Ok(false);
    }
    after(store, m);
    Ok(true)
}

pub(crate) fn sign_in(store: &Store, m: &Machine, home: &str) -> Result<u8> {
    let mut r = m.report.clone().unwrap_or_default();
    let agent = r
        .homes
        .iter()
        .find(|h| is_home(h, home))
        .map(|h| h.home.agent.clone());
    let reg = crate::registry(store, None);
    if let Some(a) = agent.and_then(|a| reg.get(&a).cloned()) {
        // Its folder can be there without it, e.g. after it was removed.
        if !agent_ready(store, m, a.as_ref())? {
            return Ok(1);
        }
        r = store.machine(&m.name)?.report.unwrap_or_default();
    }
    let h = r
        .homes
        .iter()
        .find(|h| is_home(h, home))
        .with_context(|| format!("{} has no folder called {}", m.name, clean_text(home)))?;
    let path = h.home.path.display().to_string();
    let args = if r.machine.format == 0 {
        // That Fleet would open a browser. It can still start the agent with
        // the sign-in that needs none.
        let adapter = reg
            .get(&h.home.agent)
            .context("this Fleet doesn't know that agent")?;
        let mut a = vec!["run".to_string(), path, "--".into()];
        a.extend(adapter.login_args(false));
        a
    } else {
        vec!["homes".into(), "login".into(), path]
    };
    eprintln!(
        "Signing in on {}, with the agent's own login. Fleet never sees your password or token.",
        m.name
    );
    let code = attached(m, &args)?;
    after(store, m);
    let m = store.machine(&m.name)?;
    let now_as = m
        .report
        .iter()
        .flat_map(|r| &r.homes)
        .find(|x| x.home.id == h.home.id);
    match now_as.and_then(|h| h.current.as_ref()?.account_name.clone()) {
        Some(n) => println!("Signed in on {} as {n}.", m.name),
        None => println!("Not signed in on {} yet.", m.name),
    }
    Ok(code)
}

/// Sign one account in on a machine, and call it what the person calls it.
fn account_there(
    store: &Store,
    name: &str,
    w: &crate::Wanted,
    home: Option<&std::path::Path>,
) -> Result<u8> {
    let m = store.machine(name)?;
    let a = &w.agent;
    let (id, called) = (a.manifest().id, a.manifest().name);
    if !agent_ready(store, &m, a.as_ref())? {
        return Ok(1);
    }
    let m = store.machine(name)?;
    let r = m.report.clone().unwrap_or_default();
    let of_agent = |h: &&HomeView| h.home.agent == id && h.home.status == HomeStatus::Followed;
    if a.login_model() == LoginModel::PerProvider {
        let h = r.homes.iter().find(of_agent).with_context(|| {
            format!("Fleet doesn't see {called}'s folder on {name} yet: start {called} there once")
        })?;
        return sign_in(store, &m, &h.home.id);
    }
    let was = names(&accounts(store, Utc::now())?);
    // The agent's own folder first, if nobody is in it.
    let is_own = |h: &&HomeView| of_agent(h) && h.home.layout == "default";
    let own = r.homes.iter().find(is_own);
    let empty = own.filter(|h| matches!(&h.current, Some(c) if c.account.is_none()));
    let mut told = false;
    let code = if let (Some(h), None) = (empty, home) {
        sign_in(store, &m, &h.home.id)?
    } else if r.machine.format == 0 && a.login_args(true) != a.login_args(false) {
        // That Fleet would wait for a browser. The agent's own folder needs no
        // Fleet to sign in to, as long as nobody is in it.
        if own.is_some() {
            bail!(
                "the Fleet on {name} is too old to add another {called} account without a browser. \
                 Update it first: fleet machines install {name}"
            );
        }
        let program = a.manifest().runs.first().cloned();
        attached_to(&m, program.as_deref(), &a.login_args(false))?
    } else {
        let mut args: Vec<String> = ["account", "add", &w.label, "--agent", id]
            .map(String::from)
            .into();
        if let Some(h) = home {
            args.push(format!("--home={}", h.display()));
        }
        told = true;
        attached(&m, &args)?
    };
    after(store, &m);
    // Whom that Fleet gave the name, or who is in the agent's own folder now.
    let r = store.machine(name)?.report.unwrap_or_default();
    let label = w.label.trim();
    let named = |a: &&AccountView| a.label.as_deref() == Some(label);
    let own = || {
        r.homes
            .iter()
            .find(is_own)?
            .current
            .as_ref()?
            .account
            .clone()
    };
    let who = match told {
        true => r.accounts.iter().find(named).map(|a| a.account.clone()),
        false => own(),
    };
    let Some(key) = who else { return Ok(code) };
    if !told {
        for n in tell_name(&[m], &key, label) {
            match n.problem {
                None => println!("Called '{label}' on {name}."),
                Some(why) => println!("Not called '{label}' on {name}: {why}"),
            }
        }
    }
    // The name goes to an account that is new here, as it would locally.
    if !was.contains_key(&key) && store.set_label(&key, label).is_ok() {
        println!("Called '{label}' here too.");
    }
    Ok(code)
}

/// Offer an agent's own installer there; whether the agent is there after it.
fn agent_there(m: &Machine, a: &dyn AgentAdapter) -> Result<bool> {
    let called = a.manifest().name;
    let p = a
        .program()
        .with_context(|| format!("Fleet doesn't know how to install {called}"))?;
    println!(
        "{called} isn't installed on {}. Its maker's own installer puts it in your home folder there, \
         without sudo:\n  {}",
        m.name, p.install
    );
    if crate::confirm("Run it there now?")? {
        install_agent(m, a)
    } else {
        Ok(false)
    }
}

/// Run an agent's own installer there, in this terminal.
fn install_agent(m: &Machine, a: &dyn AgentAdapter) -> Result<bool> {
    let p = a
        .program()
        .with_context(|| format!("Fleet doesn't know how to install {}", a.manifest().name))?;
    // The installer's own success isn't enough: a failed download pipes nothing
    // into a shell that then succeeds.
    let script = format!(
        "{}{TERM}{}\nhash -r 2>/dev/null; command -v {} >/dev/null",
        m.way.prelude(),
        p.install,
        quote(p.name)
    );
    Ok(crate::run_spec(&ssh_spec(&m.way, true, &sh(&script)))? == 0)
}

/// `--on <machine>`: the same command, for there.
pub fn on(cmd: Cmd, name: &str) -> Result<u8> {
    let store = Store::open_default()?;
    let not_there = || -> Result<u8> {
        bail!("that is kept on this computer or can't be done elsewhere: run it without --on")
    };
    let name = store.machine(name)?.name;
    let name = name.as_str();
    let now = Utc::now();
    match cmd {
        Cmd::Status {
            probe,
            max_age,
            check,
            json,
            show_email,
        } => {
            let m = heard_lately(&store, name, probe.then_some(max_age))?;
            let v = view(&m, now);
            let data = crate::StatusData {
                accounts: accounts_at(&store, Place::On(name), now)?,
                not_signed_in: v.not_signed_in.clone(),
                login_unknown: vec![],
                per_provider_agents: vec![],
                proposed_homes: v.proposed_homes,
                mixed_homes: vec![],
                machines: vec![v],
            };
            if json {
                print_json(&serde_json::to_value(&data)?);
            } else {
                print!("{}", crate::render::status(&data, show_email, now));
            }
            Ok(if check {
                crate::render::check_code(&data.accounts)
            } else {
                0
            })
        }
        Cmd::Accounts {
            cmd: None,
            json,
            show_email,
        } => {
            heard_lately(&store, name, None)?;
            let list = accounts_at(&store, Place::On(name), now)?;
            if json {
                print_json(&serde_json::to_value(&list)?);
            } else {
                print!("{}", crate::render::accounts(&list, show_email));
            }
            Ok(0)
        }
        Cmd::Pick { agent, json, .. } => {
            heard_lately(&store, name, None)?;
            let list = crate::picks_at(&store, agent.as_deref(), Place::On(name))?;
            if json {
                print_json(&serde_json::to_value(&list)?);
            } else {
                print!("{}", crate::render::picks(&list));
            }
            Ok(0)
        }
        Cmd::Homes {
            cmd: None,
            json,
            show_email,
        } => {
            heard_lately(&store, name, None)?;
            let mut list = homes(&store)?;
            list.retain(|h| h.machine.as_deref() == Some(name));
            if json {
                print_json(&serde_json::to_value(&list)?);
            } else {
                print!(
                    "{}",
                    crate::render::homes(
                        &list,
                        &crate::per_provider_agents(&store),
                        show_email,
                        now
                    )
                );
            }
            Ok(0)
        }
        Cmd::Sessions {
            recent: false,
            all: _,
            waiting,
            limited,
            pane,
            json,
            ..
        } => {
            heard_lately(&store, name, None)?;
            let mut list = sessions(&store, true, waiting)?;
            list.retain(|s| s.machine.as_deref() == Some(name));
            if limited {
                list.retain(|s| s.session.status == SessionStatus::Limited);
            }
            if let Some(want) = pane {
                list.retain(|s| {
                    s.pane
                        .as_ref()
                        .is_some_and(|p| crate::panes::matches(p, &want))
                });
            }
            if json {
                print_json(&serde_json::to_value(&list)?);
            } else {
                print!("{}", crate::render::sessions(&list, now));
            }
            Ok(0)
        }
        Cmd::Stuck {
            follow: false,
            dismiss: None,
            json,
        } => {
            heard_lately(&store, name, None)?;
            let mut o = crate::stuck::overview(&store)?;
            o.suggestions.retain(|s| s.machine.as_deref() == Some(name));
            o.cant_tell.retain(|c| c.machine == name);
            if json {
                print_json(&serde_json::to_value(&o)?);
            } else {
                print!("{}", crate::stuck::text(&o));
            }
            Ok(0)
        }
        Cmd::Usage { .. } | Cmd::Sessions { recent: true, .. } => {
            let m = heard_lately(&store, name, None)?;
            relayed(&m, &typed())
        }
        Cmd::Account {
            cmd:
                AccountCmd::Add {
                    labels,
                    agent,
                    home,
                },
        } => {
            let m = heard_lately(&store, name, None)?;
            let wanted =
                crate::accounts_wanted(&store, &labels, agent.as_deref(), home.as_deref())?;
            crate::one_by_one(&wanted, |w| {
                account_there(&store, &m.name, w, home.as_deref())
            })
        }
        Cmd::Homes { cmd: Some(c), .. } => {
            let m = heard_lately(&store, name, None)?;
            match c {
                HomesCmd::Login { home } => sign_in(&store, &m, &home),
                _ => {
                    let code = relayed(&m, &typed())?;
                    after(&store, &m);
                    Ok(code)
                }
            }
        }
        Cmd::Setup { print: None, .. } => {
            let m = heard_lately(&store, name, None)?;
            attached(&m, &typed())
        }
        Cmd::Run {
            account,
            plan,
            folder,
            detach,
            json: _,
            task_file: _,
            args,
        } => {
            let m = heard_lately(&store, name, None)?;
            let (to, called) = target(&store, &m, &account)?;
            let mut a = vec!["run".to_string(), to];
            if !args.is_empty() {
                a.push("--".into());
                a.extend(args);
            }
            let s = Start {
                args: a,
                name: &called,
                folder: folder.as_deref(),
                detach,
                plan,
            };
            let code = start(&m, &s)?;
            if detach {
                after(&store, &m);
            }
            Ok(code)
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
            detach,
            args,
        } => {
            if detach && !yes && !plan {
                bail!("--detach has nobody to answer Fleet's question: add --yes once the person agreed");
            }
            let Some(account) = account else {
                bail!("on another machine, say which account goes on with it: --as <account>");
            };
            let m = heard_lately(&store, name, None)?;
            let (to, called) = target(&store, &m, &account)?;
            let session = session_there(&m, &session)?.0;
            let mut a = vec!["continue".to_string(), session.clone(), "--as".into(), to];
            for (on, flag) in [
                (fresh, "--fresh"),
                (yes, "--yes"),
                (force, "--force"),
                (print_brief, "--print-brief"),
            ] {
                if on {
                    a.push(flag.into());
                }
            }
            if let Some(p) = prompt {
                a.push(format!("--prompt={p}"));
            }
            if !args.is_empty() {
                a.push("--".into());
                a.extend(args);
            }
            if print_brief {
                return relayed(&m, &a);
            }
            start(
                &m,
                &Start {
                    args: a,
                    name: &called,
                    folder: None,
                    detach,
                    plan,
                },
            )
        }
        Cmd::Move(m) => crate::carry::run(&m, Some(name)),
        Cmd::Show { session, print } => show(&store, &session, Some(name), print),
        _ => not_there(),
    }
}

/// The id a session's start stands for there, and its process.
fn session_there(m: &Machine, said: &str) -> Result<(String, Option<u32>)> {
    let ok = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
    if said.is_empty() || said.starts_with('-') || !said.chars().all(ok) {
        bail!("that isn't a session's id");
    }
    let r = m.report.iter().flat_map(|r| &r.sessions);
    let hits: Vec<_> = r
        .filter(|s| s.session.session_id.starts_with(said))
        .collect();
    match hits.as_slice() {
        // Ended ones aren't in the report; Fleet there knows them.
        [] => Ok((said.to_string(), None)),
        [one] if one.session.session_id.chars().all(ok) => {
            Ok((one.session.session_id.clone(), one.session.pid))
        }
        many => {
            let ids: Vec<_> = many.iter().map(|s| s.session.session_id.as_str()).collect();
            bail!(
                "'{said}' matches several sessions on {}: {}",
                m.name,
                ids.join(", ")
            )
        }
    }
}

/// Finds the tmux pane a process runs in, as `$t`.
fn find_pane(pid: u32) -> String {
    format!(
        "p={pid}; t=\nwhile [ \"$p\" -gt 1 ]; do\n\
         t=$(tmux list-panes -a -F '#{{pane_pid}} #{{pane_id}}' 2>/dev/null | awk -v p=\"$p\" '$1==p{{print $2; exit}}')\n\
         [ -n \"$t\" ] && break\n\
         p=$(ps -o ppid= -p \"$p\" 2>/dev/null | tr -d ' '); [ -n \"$p\" ] || p=0\ndone\n\
         [ -n \"$t\" ] || {{ echo 'it does not run in tmux, so only the terminal it was started in can show it' >&2; exit 44; }}\n"
    )
}

/// `fleet show`: a session's screen, wherever it runs, if tmux has it.
pub fn show(store: &Store, said: &str, on: Option<&str>, print: bool) -> Result<u8> {
    let ok = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
    if said.is_empty() || said.starts_with('-') || !said.chars().all(ok) {
        bail!("that isn't a session's id");
    }
    let machine = match on {
        Some(m) => Some(heard_lately(store, m, None)?),
        None => {
            let all = sessions(store, true, false)?;
            let hits: Vec<_> = all
                .iter()
                .filter(|s| s.session.session_id.starts_with(said))
                .collect();
            match hits.as_slice() {
                [one] => one
                    .machine
                    .as_deref()
                    .map(|m| store.machine(m))
                    .transpose()?,
                [] if said.starts_with("fleet-") => None,
                [] => bail!("no running session starts with '{said}'"),
                many => {
                    let at = |s: &&&SessionView| {
                        let m = s.machine.as_deref().unwrap_or("this computer");
                        format!("{} on {m}", s.session.session_id)
                    };
                    let list: Vec<String> = many.iter().map(|s| at(&s)).collect();
                    bail!(
                        "'{said}' matches several sessions: {}. Add --on <machine>.",
                        list.join(", ")
                    )
                }
            }
        }
    };
    let (pid, pane) = if said.starts_with("fleet-") {
        (None, None)
    } else {
        match &machine {
            Some(m) => {
                let (id, pid) = session_there(m, said)?;
                let r = m.report.iter().flat_map(|r| &r.sessions);
                let s = r.into_iter().find(|s| s.session.session_id == id);
                (pid, s.and_then(|s| s.pane.clone()))
            }
            None => {
                let all = store.sessions(true, false)?;
                let s = all.iter().find(|s| s.session.session_id.starts_with(said));
                let pid = s.and_then(|s| s.session.pid);
                let pane = pid.and_then(|p| crate::panes::of(&[p]).remove(&p));
                (pid, pane)
            }
        }
    };
    let screen = if said.starts_with("fleet-") {
        in_tmux(&format!("t={}\n", quote(said)))
    } else if let Some(s) = pane
        .as_ref()
        .zip(pid)
        .and_then(|(p, pid)| elsewhere(p, pid))
    {
        s
    } else {
        let none = "no running session starts with that, or its process isn't known";
        in_tmux(&find_pane(pid.context(none)?))
    };
    let way = machine.as_ref().map(|m| m.way.clone()).unwrap_or_default();
    if print {
        let said = match &machine {
            Some(m) => hear(m, &screen.print)?,
            None => {
                let o = Command::new("sh").args(["-c", &screen.print]).output()?;
                if !o.status.success() {
                    bail!("{}", last_line(&o.stderr));
                }
                String::from_utf8_lossy(&o.stdout).into_owned()
            }
        };
        print_clean(said.trim_end());
        return Ok(0);
    }
    // In the program that shows it anyway, that one only has to turn to it.
    if let (None, Some(turn)) = (&machine, &screen.turn) {
        let done = Command::new("sh").args(["-c", turn]).output();
        if done.is_ok_and(|o| o.status.success()) {
            return Ok(0);
        }
    }
    if no_terminal() {
        bail!("no terminal is attached: add --print to read its screen");
    }
    let spec = match &machine {
        Some(_) => {
            let script = format!("{}{TERM}{}", way.prelude(), screen.attach);
            ssh_spec(&way, true, &sh(&script))
        }
        None => LaunchSpec {
            program: "sh".into(),
            args: vec!["-c".into(), format!("{TERM}{}", screen.attach)],
            env: vec![],
            cwd: None,
        },
    };
    Ok(crate::exit_code(crate::run_spec(&spec)?))
}

/// The scripts that show a session's screen: in this terminal, printed, or by
/// turning to it where this runs in what shows it.
struct Screen {
    attach: String,
    print: String,
    turn: Option<String>,
}

/// In tmux, where `find` puts the pane in `$t`.
fn in_tmux(find: &str) -> Screen {
    Screen {
        // Inside tmux already, a client can only switch.
        attach: format!(
            "{find}tmux select-window -t \"$t\" 2>/dev/null; tmux select-pane -t \"$t\" 2>/dev/null\n\
             if [ -n \"$TMUX\" ]; then exec tmux switch-client -t \"$t\"; fi\nexec tmux attach-session -t \"$t\""
        ),
        print: format!("{find}tmux capture-pane -p -S -200 -t \"$t\""),
        turn: None,
    }
}

/// In herdr or the Herdr app, by the pane Fleet knows. Either lets one terminal
/// be shown a second time, without its window; the one that is there stays.
fn elsewhere(p: &Pane, pid: u32) -> Option<Screen> {
    let ok = |c: char| c.is_ascii_alphanumeric() || "-_.:".contains(c);
    if p.id.starts_with('-') || !p.id.chars().all(ok) {
        return None; // it may come from another machine's report
    }
    let id = &p.id;
    // Another server of theirs can have a pane of the same name, so the one is
    // asked that the session's own environment names: `$s`.
    let server = |mark: &str| {
        format!(
            "s=$({{ {{ tr '\\0' '\\n' </proc/{pid}/environ; }} 2>/dev/null || ps -wwE -o command= -p {pid} | tr ' ' '\\n'; }} | sed -n 's/^{mark}=//p' | tail -1)\n"
        )
    };
    let of = "[ -n \"$s\" ] && { HERDR_SOCKET_PATH=$s; HC_SOCKET=$s; export HERDR_SOCKET_PATH HC_SOCKET; }\n";
    let (ask, attach, read, turn) = match p.mux.as_str() {
        "herdr" => (
            server("HERDR_SOCKET_PATH"),
            format!(
                "{of}t=$(herdr pane get {id} | sed -n 's/.*\"terminal_id\":\"\\([A-Za-z0-9_-]*\\)\".*/\\1/p')\n\
                 [ -n \"$t\" ] || {{ echo 'herdr has no such pane any more' >&2; exit 44; }}\n\
                 exec herdr terminal attach \"$t\" --takeover"
            ),
            format!("{of}herdr pane read {id} --lines 200"),
            format!("[ \"$HERDR_SOCKET_PATH\" = \"$s\" ] && herdr agent focus {id}"),
        ),
        "hc" => {
            let hc = "hc=$(command -v herdr-core || echo \"$HOME/.local/bin/herdr-core\")\n";
            (
                server("HC_TERMINAL_SOCKET"),
                format!("{of}{hc}exec \"$hc\" attach {id}"),
                format!("{of}{hc}\"$hc\" read {id} --lines 200"),
                format!(
                    "[ \"$HC_TERMINAL_SOCKET\" = \"$s\" ] && herdr-app do agent.focus --terminal {id}"
                ),
            )
        }
        _ => return None,
    };
    Some(Screen {
        attach: format!("{ask}{attach}"),
        print: format!("{ask}{read}"),
        turn: Some(format!("{ask}{turn}")),
    })
}

// ------------------------------------------------------------- fleet machines

/// ssh's own reading of its configuration for a name.
fn ssh_config(name: &str) -> BTreeMap<String, String> {
    let o = Command::new("ssh").args(["-G", "--", name]).output();
    let Ok(o) = o else {
        return BTreeMap::new();
    };
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .filter_map(|l| l.split_once(' '))
        .map(|(k, v)| (k.to_lowercase(), v.trim().to_string()))
        .collect()
}

/// Somebody's alias may be a step to the next machine: `ssh -t next` as its
/// command. Then the next one is meant, and the alias is the way there.
fn as_meant(way: &mut Way) -> Result<Option<String>> {
    if way.via.is_some() {
        return Ok(None);
    }
    let config = ssh_config(&way.reach);
    let Some(command) = config.get("remotecommand").filter(|c| *c != "none") else {
        return Ok(None);
    };
    let Some(next) = next_hop(command) else {
        return Ok(Some(format!(
            "ssh runs '{}' at {}; Fleet's own connections leave that out.",
            clean_text(command),
            way.reach
        )));
    };
    let gate = std::mem::replace(&mut way.reach, next);
    let note = format!(
        "{gate} opens a shell on {}, so Fleet goes there through {gate}.",
        way.reach
    );
    way.via = Some(gate);
    way.check()?;
    Ok(Some(note))
}

struct Adding {
    anyway: bool,
    install: bool,
    offer: bool,
    json: bool,
}

fn add(store: &Store, name: &str, mut way: Way, how: &Adding) -> Result<u8> {
    let json = how.json;
    let taken = store
        .machines()?
        .iter()
        .any(|m| m.name.eq_ignore_ascii_case(name));
    if taken {
        bail!("there already is a machine called {name}");
    }
    way.check()?;
    let note = as_meant(&mut way)?;
    if let (Some(n), false) = (&note, json) {
        println!("{n}");
    }
    let mut got = ask(&way, None);
    if let (Err((Trouble::NoFleet, _)), false) = (&got, how.anyway) {
        if let Some(p) = &way.fleet {
            bail!("{name} wasn't added: there is no Fleet at {p} there.");
        }
        if how.offer && !how.install {
            print_json(&json!({"added": false, "name": name, "needs": "fleet",
                "place": crate::install::PLACE, "note": note}));
            return Ok(0);
        }
        let ask_first = !how.install && !json && !no_terminal();
        let question = format!(
            "Fleet isn't installed on {name}. Put it in {} there? Needs no sudo.",
            crate::install::PLACE
        );
        if how.install || (ask_first && crate::confirm(&question)?) {
            let tell = |s: &str| {
                if json {
                    eprintln!("{s}")
                } else {
                    println!("{s}")
                }
            };
            let (version, path) = crate::install::install(&way, None, &tell)
                .with_context(|| format!("Fleet wasn't installed on {name}"))?;
            tell(&format!("Installed Fleet {version} there, as {path}."));
            got = ask(&way, None);
        }
    }
    match &got {
        Err((kind, why)) if !how.anyway => {
            let gate = way.via.as_deref().unwrap_or(&way.reach);
            let help = match kind {
                Trouble::NeedsLogin => format!(
                    "Fleet uses your own ssh and never asks for a password: run `ssh {gate}` once and make it work with a key"
                ),
                Trouble::NoFleet => format!(
                    "Add --install to put it in {} there, without sudo. If it is there already, say where \
                     with --fleet <path>, or give the line that sets it up with --first '<line>'",
                    crate::install::PLACE
                ),
                Trouble::Unreachable if how.offer => format!("Check that `ssh {gate}` works in a terminal"),
                Trouble::Unreachable => format!("Check that `ssh {gate}` works, or add --anyway to keep it for later"),
                Trouble::BadAnswer => "Run `fleet status` there to see what is wrong".into(),
            };
            bail!("{name} wasn't added: {why}. {help}.");
        }
        Ok(r) => {
            let id = &r.machine.id;
            if id.is_some() && *id == machine_id().ok() {
                bail!("{name} is this computer");
            }
            let same = |m: &&Machine| {
                id.is_some() && m.report.as_ref().is_some_and(|o| o.machine.id == *id)
            };
            if let Some(m) = store.machines()?.iter().find(same) {
                bail!("{name} is the machine you already have as {}", m.name);
            }
        }
        Err(_) => {}
    }
    store.add_machine(name, &way)?;
    store.claim_machine(name, 0, Utc::now())?;
    keep(store, name, &got)?;
    let v = view(&store.machine(name)?, Utc::now());
    if json {
        let mut j = serde_json::to_value(&v)?;
        j["note"] = json!(note);
        print_json(&j);
        return Ok(0);
    }
    println!("Added {name}: {}", line(&v, Utc::now()));
    if v.accounts == 0 && v.state == "ok" {
        println!("Nobody is signed in there yet:");
        match v.not_signed_in.first() {
            Some(h) => println!("  fleet homes login {} --on {name}", quote(&h.label)),
            None => println!("  fleet account add <name> --agent <agent> --on {name}"),
        }
    }
    Ok(0)
}

/// Fleet itself, or agents, on a machine that is in the list.
fn install(
    store: &Store,
    name: &str,
    agents: &[String],
    file: Option<&std::path::Path>,
    yes: bool,
    json: bool,
) -> Result<u8> {
    let m = store.machine(name)?;
    if m.paused {
        bail!("{0} is paused: fleet machines resume {0}", m.name);
    }
    if !agents.is_empty() {
        let reg = crate::registry(store, None);
        let agents: Vec<_> = agents
            .iter()
            .map(|a| crate::agent_named(&reg, a))
            .collect::<Result<_>>()?;
        if no_terminal() {
            bail!("an agent's installer runs in a terminal, and none is attached");
        }
        let mut code = 0;
        for a in agents {
            let there = if yes {
                install_agent(&m, a.as_ref())?
            } else {
                agent_there(&m, a.as_ref())?
            };
            let (called, word) = (a.manifest().name, if there { "is" } else { "isn't" });
            println!("{called} {word} installed on {}.", m.name);
            code |= u8::from(!there);
        }
        after(store, &m);
        return Ok(code);
    }
    let old = m.report.as_ref().map(|r| r.machine.fleet.clone());
    let question = match old.filter(|v| !v.is_empty()) {
        Some(v) => format!(
            "{} has Fleet {v}. Replace it with {}?",
            m.name,
            match file {
                Some(f) => f.display().to_string(),
                None => env!("CARGO_PKG_VERSION").into(),
            }
        ),
        None => format!("Install Fleet on {}, in {}?", m.name, crate::install::PLACE),
    };
    if !yes && !crate::confirm(&question)? {
        return Ok(1);
    }
    let tell = |s: &str| {
        if json {
            eprintln!("{s}")
        } else {
            println!("{s}")
        }
    };
    let (version, path) = crate::install::install(&m.way, file, &tell)
        .with_context(|| format!("Fleet wasn't installed on {}", m.name))?;
    after(store, &m);
    let v = view(&store.machine(&m.name)?, Utc::now());
    if json {
        print_json(&serde_json::to_value(&v)?);
    } else {
        println!("{} has Fleet {version} now, at {path}.", m.name);
    }
    Ok(0)
}

/// The plain names in the person's ssh configuration.
fn configured() -> Vec<String> {
    fn read(file: &std::path::Path, ssh: &std::path::Path, depth: u8, out: &mut Vec<String>) {
        let Ok(text) = std::fs::read_to_string(file) else {
            return;
        };
        for l in text.lines() {
            let mut w = l.split([' ', '\t', '=']).filter(|w| !w.is_empty());
            match w.next().map(str::to_lowercase).as_deref() {
                Some("host") => out.extend(
                    w.map(|n| n.trim_matches('"').to_string())
                        .filter(|n| !n.contains(['*', '?', '!', '%', ','])),
                ),
                Some("include") if depth < 4 => {
                    for p in w {
                        let p = match p.strip_prefix("~/") {
                            Some(r) => ssh.with_file_name(r),
                            None => ssh.join(p),
                        };
                        let found = glob::glob(&p.to_string_lossy()).ok();
                        for f in found.into_iter().flatten().flatten() {
                            read(&f, ssh, depth + 1, out);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = vec![];
    if let Some(ssh) = dirs::home_dir().map(|h| h.join(".ssh")) {
        read(&ssh.join("config"), &ssh, 0, &mut out);
    }
    // Places for code, not for agents.
    let code = [
        "github.com",
        "gitlab.com",
        "bitbucket.org",
        "ssh.github.com",
    ];
    out.retain(|n| {
        let way = Way {
            reach: n.clone(),
            ..Way::default()
        };
        way.check().is_ok() && !code.contains(&n.as_str())
    });
    // Names before bare addresses.
    out.sort_by_key(|n| (!n.chars().any(char::is_alphabetic), n.clone()));
    out.dedup();
    out
}

fn list(store: &Store, here: bool, json: bool) -> Result<u8> {
    let mut all = views(store)?;
    if here {
        crate::run_sync(store, fleet_core::LimitMode::Cached, false)?;
        all.insert(0, this_one(store)?);
    }
    if json {
        print_json(&serde_json::to_value(&all)?);
        return Ok(0);
    }
    if all.is_empty() {
        println!("No other machines yet. Add one you reach with ssh: fleet machines add <name>");
    }
    let wide = all.iter().map(|v| v.name.len()).max().unwrap_or(0);
    for v in &all {
        println!("{:<wide$}  {}", v.name, line(v, Utc::now()));
    }
    Ok(0)
}

pub fn run(cmd: Option<MachinesCmd>, here: bool, json: bool) -> Result<u8> {
    let store = Store::open_default()?;
    let Some(cmd) = cmd else {
        return list(&store, here, json);
    };
    match cmd {
        MachinesCmd::Add {
            name,
            ssh,
            via,
            first,
            fleet,
            anyway,
            install,
            offer,
            json: j,
        } => {
            let some =
                |s: Option<String>| s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            let way = Way {
                reach: some(ssh).unwrap_or_else(|| name.clone()),
                via: some(via),
                first: some(first),
                fleet: some(fleet),
            };
            let how = Adding {
                anyway,
                install,
                offer,
                json: json || j,
            };
            add(&store, &name, way, &how)
        }
        MachinesCmd::Install {
            machine,
            agent,
            file,
            yes,
            json: j,
        } => install(&store, &machine, &agent, file.as_deref(), yes, json || j),
        MachinesCmd::Check {
            machines,
            due,
            max_age,
            json: j,
        } => {
            if due {
                ask_due(&store, max_age)?;
            } else if machines.is_empty() {
                ask_all(&store, max_age)?;
            } else {
                let some: Vec<Machine> = machines
                    .iter()
                    .map(|m| store.machine(m))
                    .collect::<Result<_>>()?;
                ask_each(&store, &some, 0, max_age)?;
            }
            list(&store, false, json || j)
        }
        MachinesCmd::Pause { machine } => {
            let m = store.machine(&machine)?;
            store.pause_machine(&m.name, true)?;
            println!(
                "{} is paused: Fleet doesn't ask it, and leaves it out of every list.",
                m.name
            );
            Ok(0)
        }
        MachinesCmd::Resume { machine } => {
            let m = store.machine(&machine)?;
            store.pause_machine(&m.name, false)?;
            ask_each(&store, std::slice::from_ref(&m), 0, None)?;
            println!(
                "{}: {}",
                m.name,
                line(&view(&store.machine(&m.name)?, Utc::now()), Utc::now())
            );
            Ok(0)
        }
        MachinesCmd::Remove { machine } => {
            let m = store.machine(&machine)?;
            store.remove_machine(&m.name)?;
            println!("Forgot {}. Nothing changed on it.", m.name);
            Ok(0)
        }
        MachinesCmd::Shell { machine } => {
            let m = store.machine(&machine)?;
            if no_terminal() {
                bail!("a shell needs a terminal, and none is attached");
            }
            let script = format!("{}{TERM}cd; exec \"${{SHELL:-sh}}\" -l", m.way.prelude());
            Ok(crate::exit_code(crate::run_spec(&ssh_spec(
                &m.way,
                true,
                &sh(&script),
            ))?))
        }
        MachinesCmd::Found { json: j } => {
            let have: Vec<String> = store
                .machines()?
                .into_iter()
                .flat_map(|m| [Some(m.name), Some(m.way.reach), m.way.via])
                .flatten()
                .collect();
            let mut found = configured();
            found.retain(|n| !have.contains(n));
            if json || j {
                print_json(&Value::from(found));
            } else {
                found.iter().for_each(|n| println!("{n}"));
            }
            Ok(0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_is_taken_out_of_what_was_typed_and_nothing_else_is() {
        let args = |s: &str| without_on(s.split(' ').map(String::from)).join(" ");
        assert_eq!(args("homes login .codex --on build"), "homes login .codex");
        assert_eq!(args("--on=build usage --json"), "usage --json");
        assert_eq!(args("run a --on b -- --on c"), "run a -- --on c");
    }

    #[test]
    fn room_is_read_from_what_each_system_says() {
        let gb = 1024 * 1024 * 1024;
        let linux = "MemTotal:       33554432 kB\nMemFree:  1 kB\nMemAvailable:    8388608 kB\n";
        assert_eq!(meminfo(linux), Room::new(32 * gb, 8 * gb));
        assert_eq!(meminfo("MemTotal: 5 kB"), None);
        assert_eq!(memsize("1000\n31\n"), Room::new(1000, 310));
        assert_eq!(memsize("1000\n"), None);
        let said = "Filesystem 1024-blocks Used Available Capacity Mounted on\n\
                    my server:/a 1000 600 300 67% /home/some one\n";
        assert_eq!(df(said), Room::new(1000 * 1024, 300 * 1024));
        assert_eq!(df("df: no such file"), None);
    }

    #[test]
    fn a_folder_there_is_one_word_and_its_home_is_theirs() {
        assert_eq!(folder("~/my repo").unwrap(), "\"$HOME\"/'my repo'");
        assert_eq!(folder("/w/$(x)").unwrap(), "'/w/$(x)'");
        assert!(folder("-x").is_err() && folder("a\nb").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn work_starts_in_its_folder_with_its_words_kept() {
        // tmux itself is replaced by a shell that runs what it is given.
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let exe = |name: &str, body: &str| {
            let p = dir.path().join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        exe("tmux", "for a; do l=$a; done; exec sh -c \"$l\"");
        exe("fleet", "pwd >&2; for a; do printf '[%s]' \"$a\" >&2; done");
        std::fs::create_dir(dir.path().join("my repo")).unwrap();
        let way = Way {
            reach: "x".into(),
            first: Some(format!("HOME={0}; PATH={0}:$PATH", dir.path().display())),
            ..Way::default()
        };
        let s = Start {
            args: ["run", "v:a:o", "--", "fix it's \"$HOME\" `x`"]
                .map(String::from)
                .to_vec(),
            name: "Work · 1",
            folder: Some("~/my repo"),
            detach: true,
            plan: false,
        };
        let script = start_script(&way, &s, "fleet-x").unwrap();
        let o = Command::new("sh").args(["-c", &script]).output().unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(String::from_utf8_lossy(&o.stdout), "started\n", "{err}");
        let mut l = err.lines();
        assert!(l.next().unwrap().ends_with("/my repo"), "{err}");
        assert_eq!(l.next(), Some("[run][v:a:o][--][fix it's \"$HOME\" `x`]"));
        assert!(tmux_name("Work · 1")
            .unwrap()
            .starts_with("fleet-work---1-"));
    }

    #[test]
    fn a_machine_out_of_reach_says_since_when() {
        let s = Store::open_in_memory().unwrap();
        let way = Way {
            reach: "build".into(),
            ..Way::default()
        };
        s.add_machine("build", &way).unwrap();
        let now = Utc::now();
        let look = || view(&s.machine("build").unwrap(), now);
        assert_eq!(look().state, "never");
        s.machine_answered(
            "build",
            &Report::default(),
            now - chrono::Duration::hours(2),
        )
        .unwrap();
        assert_eq!(look().state, "late");
        s.machine_failed("build", Trouble::Unreachable, "Operation timed out")
            .unwrap();
        let l = line(&look(), now);
        assert_eq!(
            l,
            "can't be reached (Operation timed out), last seen 2h00m ago"
        );
    }
}
