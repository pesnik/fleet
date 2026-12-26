//! `fleet run <account> --detach` on this computer: start the agent in a new
//! terminal pane without taking this one, and say which session it became.
//! Inside herdr or Herdr's app that is a new tab there; elsewhere a tab of the
//! app if its window is open, else a tmux session.

use crate::tabs::{self, Tabs};
use anyhow::{bail, Context, Result};
use fleet_core::adapter::LaunchSpec;
use fleet_core::store::{Pane, Store};
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

/// How long to look for the session the new pane runs.
const FIND_FOR: Duration = Duration::from_secs(20);

/// A new tmux session in the background, running the agent.
fn in_tmux(line: &str, cwd: &Path, label: &str) -> Result<(Pane, Value)> {
    let name = crate::machines::tmux_name(label)?;
    let to = ["new-session", "-d", "-P", "-F", "#{pane_id}", "-s", &name];
    let o = Command::new("tmux")
        .args(to)
        .arg("-c")
        .arg(cwd)
        .arg(line)
        .output();
    let o = o.context("starting tmux")?;
    if !o.status.success() {
        let err = String::from_utf8_lossy(&o.stderr);
        bail!("tmux new-session failed: {}", err.trim());
    }
    let pane = Pane {
        mux: "tmux".into(),
        id: String::from_utf8_lossy(&o.stdout).trim().to_string(),
    };
    Ok((pane, json!({"tmux": name})))
}

pub fn start(spec: &LaunchSpec, label: &str, json_out: bool) -> Result<u8> {
    let line = crate::plan_json(spec, json!({}))["shell"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let cwd = match &spec.cwd {
        Some(d) => d.clone(),
        None => std::env::current_dir()?,
    };
    let (pane, extra) = match tabs::here() {
        Some(t) if t != Tabs::Tmux => tabs::open(&t, label, &cwd, &line)?,
        _ if Command::new("tmux").arg("-V").output().is_ok() => in_tmux(&line, &cwd, label)?,
        _ => bail!(
            "--detach needs herdr, the Herdr app or tmux on this computer, to keep the agent in \
             a pane of its own"
        ),
    };

    // The agent writes its session down a moment after it starts, unless it asks
    // something first, such as whether to trust the folder. That is the person's
    // to answer, so waiting longer for the session is of no use.
    let store = Store::open_default()?;
    let since = Instant::now();
    let mut asks = None;
    let session = loop {
        crate::run_sync(&store, fleet_core::LimitMode::Cached, false)?;
        let found = crate::machines::sessions(&store, true, false)?
            .into_iter()
            .find(|s| s.machine.is_none() && s.pane.as_ref() == Some(&pane));
        if found.is_none() {
            asks = tabs::asks(&pane);
        }
        if found.is_some() || asks.is_some() || since.elapsed() >= FIND_FOR {
            break found;
        }
        std::thread::sleep(Duration::from_secs(2));
    };

    let id = session.as_ref().map(|s| s.session.session_id.clone());
    if json_out {
        let mut v = json!({"pane": pane, "session_id": id, "cwd": cwd});
        if let (Some(o), Value::Object(e)) = (v.as_object_mut(), extra) {
            o.extend(e);
        }
        if let Some(screen) = &asks {
            v["state"] = json!("waiting");
            v["screen"] = json!(screen);
        }
        crate::print_json(&v);
        return Ok(0);
    }
    let (place, read) = (crate::panes::words(&pane), crate::panes::reads(&pane));
    if let Some(screen) = asks {
        println!(
            "Started in {place}. It asks something before it begins:\n\n  {}\n\n\
             That is yours to answer, there.",
            screen.replace('\n', "\n  ")
        );
        return Ok(0);
    }
    match &id {
        Some(id) => println!(
            "Started session {0} in {place}.\n\
             Wait for it:     fleet wait {0}\n\
             Read its screen: {read}",
            &id[..id.len().min(8)],
        ),
        None => println!(
            "Started in {place}; its session hasn't shown itself yet.\n\
             Find it:         fleet sessions --pane {}\n\
             Read its screen: {read}",
            pane.id
        ),
    }
    Ok(0)
}
