//! `fleet here`: which session is asking, how large it has grown, how much room
//! its account has, and whether to go on. `fleet handoff`: go on in a new
//! session, with notes the agent wrote while it still knew.
//!
//! Several sessions often share a folder, so the session is never guessed from
//! the folder: it is the one the asking process runs in.

use crate::{carry, sh_quote, tokens};
use anyhow::{bail, Context, Result};
use chrono::Utc;
use fleet_core::pick::Verdict;
use fleet_core::store::{HomeStatus, SessionView, Store};
use fleet_core::{Host, LimitMode, SessionStatus};
use serde::Serialize;
use std::collections::HashMap;
use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(clap::Args, Clone)]
pub struct Handoff {
    /// The notes: a file, or `-` to read them from standard input. Without this,
    /// Fleet says what to write.
    #[arg(long, value_name = "FILE")]
    pub notes: Option<PathBuf>,
    /// Hand over this session (start of its id) instead of the one you are in.
    #[arg(long, value_name = "SESSION")]
    pub session: Option<String>,
    /// Account to go on as: any agent's. Otherwise the same one while it has room,
    /// then the agent's best other one.
    #[arg(long = "as")]
    pub account: Option<String>,
    /// Print as JSON what would happen, and do nothing.
    #[arg(long)]
    pub plan: bool,
    /// The person agreed to an account of another organization.
    #[arg(long)]
    pub yes: bool,
}

/// What each of the process's ancestors hangs below, from `ps`.
fn parents(ps: &str) -> HashMap<u32, u32> {
    ps.lines()
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            Some((w.next()?.parse().ok()?, w.next()?.parse().ok()?))
        })
        .collect()
}

/// The nearest session above a process. An agent started by another agent is
/// found first, which a variable inherited from the outer one would get wrong.
fn above<'a>(
    up: &HashMap<u32, u32>,
    from: u32,
    sessions: &'a [SessionView],
) -> Option<&'a SessionView> {
    let mut at = from;
    for _ in 0..40 {
        if let Some(s) = sessions.iter().find(|s| s.session.pid == Some(at)) {
            return Some(s);
        }
        at = *up.get(&at).filter(|p| **p > 1)?;
    }
    None
}

fn asking(store: &Store) -> Result<Option<SessionView>> {
    let all = store.sessions(true, false)?;
    let ps = Command::new("ps").args(["-axo", "pid=,ppid="]).output();
    let up = ps.map(|o| parents(&String::from_utf8_lossy(&o.stdout)));
    if let Some(s) = above(&up.unwrap_or_default(), std::process::id(), &all) {
        return Ok(Some(s.clone()));
    }
    let reg = crate::registry(store, None);
    let named = all.iter().find(|s| {
        let var = reg.get(&s.session.agent).and_then(|a| a.session_env());
        var.and_then(|v| std::env::var(v).ok())
            .is_some_and(|id| id == s.session.session_id)
    });
    Ok(named.cloned())
}

fn session(store: &Store, said: Option<&str>) -> Result<SessionView> {
    let Some(said) = said else {
        return asking(store)?.context(
            "this isn't running inside an agent's session that Fleet sees. Name one: \
             fleet sessions lists them",
        );
    };
    let all = store.sessions(true, false)?;
    let mut hits = all
        .into_iter()
        .filter(|s| !said.is_empty() && s.session.session_id.starts_with(said));
    match (hits.next(), hits.next()) {
        (Some(s), None) => Ok(s),
        (None, _) => bail!("no running session starts with '{said}'"),
        _ => bail!("'{said}' matches several sessions: give more of its id"),
    }
}

#[derive(Serialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
enum Do {
    GoOn,
    /// At the next good stopping point.
    HandOverSoon,
    /// Its account is about to stop it.
    HandOverNow,
}

#[derive(Serialize)]
pub struct Here {
    session_id: String,
    agent: String,
    name: Option<String>,
    account: Option<String>,
    folder: Option<PathBuf>,
    /// What the last request sent along; None while Fleet hasn't seen one.
    context_tokens: Option<i64>,
    /// How often the agent replaced older parts by a summary.
    summarized: usize,
    room: Option<String>,
    /// Another account of this agent to go on with.
    next_account: Option<String>,
    /// Other sessions at work in the same folder right now.
    others_working_here: usize,
    advice: Do,
    why: Vec<String>,
}

/// Facts in, advice out. `room`: this account's verdict; `other`: whether
/// another one can take over.
fn advise(context: Option<i64>, room: Option<Verdict>, other: bool) -> Do {
    match room {
        Some(Verdict::NearlyOut | Verdict::Blocked) if other => Do::HandOverNow,
        _ if context.is_some_and(|c| c > crate::BRIEF_THRESHOLD) => Do::HandOverSoon,
        _ => Do::GoOn,
    }
}

pub fn look(store: &Store, said: Option<&str>) -> Result<Here> {
    let s = session(store, said)?;
    let (agent, id) = (&s.session.agent, &s.session.session_id);
    let context = store.session_context_tokens(agent, id)?;
    let picks = crate::picks(store, Some(agent))?;
    let mine = picks
        .iter()
        .find(|p| Some(&p.account) == s.account.as_ref());
    let other = picks
        .iter()
        .find(|p| p.verdict == Verdict::Use && Some(&p.account) != s.account.as_ref());
    let summarized = digest(store, &s).map_or(0, |d| d.summarized);
    let others = store.sessions(true, false)?;
    let others = others
        .iter()
        .filter(|o| o.session.session_id != *id && o.session.status == SessionStatus::Working)
        .filter(|o| o.session.cwd.is_some() && o.session.cwd == s.session.cwd)
        .count();
    let advice = advise(context, mine.map(|p| p.verdict), other.is_some());
    let mut why = vec![];
    if advice == Do::HandOverNow {
        if let (Some(m), Some(o)) = (mine, other) {
            why.push(format!("{}: {}. {} has room.", m.name, m.reason, o.name));
        }
    }
    if let Some(c) = context.filter(|c| *c > crate::BRIEF_THRESHOLD) {
        why.push(format!(
            "Every reply carries about {} tokens along, and agents miss more in long conversations.",
            tokens(c)
        ));
    }
    if summarized > 0 {
        why.push(format!(
            "Older parts were replaced by a summary ({}): check details in the repository, not from memory.",
            if summarized == 1 { "once".into() } else { format!("{summarized} times") }
        ));
    }
    if others > 0 {
        why.push(format!(
            "{} at work in this same folder: leave changes you didn't make alone, or use a worktree.",
            if others == 1 { "Another session is".into() } else { format!("{others} other sessions are") }
        ));
    }
    Ok(Here {
        session_id: id.clone(),
        agent: agent.clone(),
        name: s.session.name.clone(),
        account: s.account_name.clone(),
        folder: s.session.cwd.clone(),
        context_tokens: context,
        summarized,
        room: mine.map(|p| p.reason.clone()),
        next_account: other.map(|p| p.name.clone()),
        others_working_here: others,
        advice,
        why,
    })
}

pub fn text(h: &Here) -> String {
    let mut out = format!(
        "Session {}  {}\n",
        &h.session_id[..h.session_id.len().min(8)],
        h.name.as_deref().unwrap_or("")
    );
    let size = h
        .context_tokens
        .map(|c| format!("about {} tokens", tokens(c)));
    out += &format!("Context  {}\n", size.unwrap_or("not known yet".into()));
    if let Some(a) = &h.account {
        let room = h.room.as_deref().map(|r| format!(" ({r})"));
        out += &format!("Account  {a}{}\n", room.unwrap_or_default());
    }
    out += match h.advice {
        Do::GoOn => "\nGo on here.\n",
        Do::HandOverSoon => "\nHand over at the next good stopping point: fleet handoff\n",
        Do::HandOverNow => "\nHand over now, while it can still write notes: fleet handoff\n",
    };
    for w in &h.why {
        out += &format!("  - {w}\n");
    }
    out + "A new task that doesn't need this conversation is better off in a new session.\n"
}

fn digest(store: &Store, s: &SessionView) -> Option<fleet_core::SessionDigest> {
    let home = store.home_record(&s.session.home_id).ok()??;
    let adapter = crate::registry(store, None).get(&home.agent).cloned()?;
    adapter.session_digest(&Host::new(), &home.to_home(), &s.session.session_id)
}

const GUIDE: &str = "\
Nothing is handed over yet. Write the notes now, from what you know and have
checked, for an agent that has seen none of this. Short and specific: paths,
commands, names. No passwords or keys. Then:

  fleet handoff --notes - <<'NOTES'
  ## Goal
  What the person wants in the end, and what they asked for last, in their words.
  ## Changed
  What is done, with the files. What was tried and dropped, and why.
  ## Checked
  What was run and what it said. What was never tested.
  ## Not sure
  Assumptions, open questions, anything that may have to be undone.
  ## Next
  The next step, and what needs the person's yes first.
  NOTES

Fleet adds the state of the repository, and opens the new session in a new tab.
";

/// The new session's first message.
fn message(agent: &str, s: &SessionView, notes: &str, others: usize) -> String {
    let id = &s.session.session_id;
    let mut b = format!(
        "You take over from an earlier {agent} session in this folder ({}), which handed over on \
         purpose. Its notes are below, then what Fleet found in the repository. Where they \
         disagree, the repository is right. Look at it first, say in a few lines where things \
         stand, then go on with the next step. What needed the person's yes still needs it.\n\n\
         # Notes\n{}\n",
        &id[..id.len().min(8)],
        notes.trim()
    );
    let dir = s.session.cwd.as_deref().filter(|d| d.is_dir());
    if let Some(top) = dir.and_then(|d| carry::git(d, &["rev-parse", "--show-toplevel"])) {
        let top = Path::new(&top);
        let left = carry::behind(top);
        let branch = carry::git(top, &["rev-parse", "--abbrev-ref", "HEAD"]).unwrap_or_default();
        b += &format!("\n# Repository, just now\nBranch: {branch}\n");
        for l in left.said() {
            b += &format!("{l}\n");
        }
        if let Some(log) = carry::git(top, &["log", "--oneline", "-8"]) {
            b += &format!("Last commits:\n{log}\n");
        }
    }
    if others > 0 {
        b += &format!(
            "\nOther sessions at work in this folder: {others}. Leave changes you didn't make alone.\n"
        );
    }
    b
}

/// Where a new tab can be opened, by the terminal this runs in.
enum Tab {
    Herdr(String),
    Tmux,
}

fn tab() -> Option<Tab> {
    let set = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    if set("TMUX").is_some() {
        return Some(Tab::Tmux);
    }
    set("HERDR_WORKSPACE_ID")
        .filter(|w| !w.starts_with('-'))
        .map(Tab::Herdr)
}

fn said(program: &str, args: &[&str]) -> Result<String> {
    let o = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("starting {program}"))?;
    if !o.status.success() {
        bail!("{program}: {}", String::from_utf8_lossy(&o.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

/// Run `line` in a new tab, without taking the person away from this one.
fn open(tab: &Tab, folder: &Path, line: &str) -> Result<()> {
    let folder = folder.to_string_lossy();
    match tab {
        Tab::Tmux => {
            let to = ["new-window", "-d", "-n", "handoff", "-c", &folder, line];
            said("tmux", &to)?;
        }
        Tab::Herdr(space) => {
            let to = ["tab", "create", "--workspace", space, "--cwd", &folder];
            let to = [&to[..], &["--label", "handoff", "--no-focus"]].concat();
            let new: serde_json::Value = serde_json::from_str(&said("herdr", &to)?)?;
            let pane = new["result"]["root_pane"]["pane_id"].as_str();
            let pane = pane.context("herdr didn't say which pane it opened")?;
            said("herdr", &["pane", "run", pane, line])?;
        }
    }
    Ok(())
}

pub fn handoff(o: &Handoff) -> Result<u8> {
    let store = Store::open_default()?;
    crate::run_sync(&store, LimitMode::Cached, true)?;
    let s = session(&store, o.session.as_deref())?;
    let Some(file) = &o.notes else {
        print!("{GUIDE}");
        return Ok(0);
    };
    let mut notes = String::new();
    if file == Path::new("-") {
        if std::io::stdin().is_terminal() {
            eprintln!("Write the notes, then press Ctrl-D:");
        }
        std::io::stdin().read_to_string(&mut notes)?;
    } else {
        notes =
            std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
    }
    if notes.trim().len() < 80 {
        bail!("those notes are too short to go on from. `fleet handoff` says what to write");
    }
    let folder = s.session.cwd.clone().filter(|c| c.is_dir());
    let folder = folder.context("that session's folder is gone")?;

    // The same account while it has room; one the person has to agree to is
    // never chosen for them.
    let h = look(&store, Some(&s.session.session_id))?;
    let home = match (&o.account, h.advice, &h.next_account) {
        (Some(a), ..) => crate::target_home(&store, a)?,
        (None, Do::HandOverNow, Some(a)) => crate::target_home(&store, a)?,
        _ => store
            .home_record(&s.session.home_id)?
            .filter(|h| h.status == HomeStatus::Followed)
            .context("that session's home isn't known any more: name an account with --as")?,
    };
    let account = store.current_login(&home.id)?.and_then(|l| l.account);
    let account = account.with_context(|| format!("{} is not signed in", home.label))?;
    let all = crate::accounts(&store, Utc::now())?;
    let to = all.iter().find(|a| a.account == account);
    let name = to.map_or(home.label.clone(), |a| a.name.clone());
    let org = fleet_core::store::org_of;
    let foreign = s
        .account
        .as_deref()
        .is_some_and(|a| org(a) != org(&account));
    if foreign && to.and_then(|a| a.yours) != Some(true) && !o.yes && !o.plan {
        bail!(
            "{name} is in another organization, whose admins may see this work. Ask the person; \
             after a yes, add --yes"
        );
    }

    let reg = crate::registry(&store, None);
    let agent = reg.get(&s.session.agent).map(|a| a.manifest().name);
    let first = message(agent.unwrap_or("agent"), &s, &notes, h.others_working_here);
    // Model, effort and mode mean something only to the same agent.
    let settings = match digest(&store, &s) {
        Some(d) if home.agent == s.session.agent => carry::tame(&d.settings),
        _ => vec![],
    };
    if o.plan {
        crate::print_json(&serde_json::json!({
            "session_id": s.session.session_id, "as": name, "home": home.label,
            "folder": folder, "settings": settings, "message": first,
            "opens_tab": tab().is_some(),
        }));
        return Ok(0);
    }
    let kept = carry::keep_task(&first)?;
    let fleet = std::env::current_exe()?;
    let mut words = vec![
        fleet.to_string_lossy().into_owned(),
        "run".into(),
        home.path.to_string_lossy().into_owned(),
        "--in".into(),
        folder.to_string_lossy().into_owned(),
        "--task-file".into(),
        kept.to_string_lossy().into_owned(),
    ];
    if !settings.is_empty() {
        words.push("--".into());
        words.extend(settings);
    }
    let line = words
        .iter()
        .map(|w| sh_quote(w))
        .collect::<Vec<_>>()
        .join(" ");
    let opened = tab().map(|t| open(&t, &folder, &line));
    match opened {
        Some(Ok(())) => println!(
            "Handed over to a new session as {name}, in a new tab called \"handoff\".\n\
             This session stays as it is. Stop working here, so that two don't edit one folder."
        ),
        other => {
            if let Some(Err(e)) = other {
                eprintln!("fleet: couldn't open a tab: {e:#}");
            }
            println!("Ready to go on as {name}. Run this in a new terminal, once:\n\n  {line}\n");
        }
    }
    let _ = crate::stuck::settle(&store, &s.session.session_id);
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advice_follows_from_facts() {
        use Verdict::*;
        assert_eq!(advise(Some(40_000), Some(Use), true), Do::GoOn);
        assert_eq!(advise(None, None, false), Do::GoOn);
        assert_eq!(advise(Some(200_000), Some(Use), true), Do::HandOverSoon);
        assert_eq!(advise(Some(40_000), Some(NearlyOut), true), Do::HandOverNow);
        // Nowhere to go: moving wouldn't help.
        assert_eq!(advise(Some(40_000), Some(NearlyOut), false), Do::GoOn);
    }

    #[test]
    fn ancestors_are_read_from_ps() {
        let up = parents("  10     1\n  20    10\n 300    20\nbad line\n");
        assert_eq!((up.len(), up[&300], up[&20]), (3, 20, 10));
        assert!(above(&up, 300, &[]).is_none());
    }
}
