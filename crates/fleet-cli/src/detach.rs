//! `fleet run <account> --detach` on this computer: start the agent in a new
//! terminal pane without taking this one, and say which session it became.
//! Inside herdr the pane is a new herdr tab; elsewhere a tmux session.

use anyhow::{anyhow, bail, Context, Result};
use fleet_core::adapter::LaunchSpec;
use fleet_core::store::{Pane, Store};
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

/// How long to look for the session the new pane runs.
const FIND_FOR: Duration = Duration::from_secs(20);

fn output(cmd: &mut Command, what: &str) -> Result<String> {
    let o = cmd.output().with_context(|| format!("starting {what}"))?;
    if !o.status.success() {
        let err = String::from_utf8_lossy(&o.stderr);
        bail!("{what} failed: {}", err.trim());
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

/// A new herdr tab, not focused, with the agent running in its pane.
fn in_herdr(line: &str, cwd: &Path, label: &str) -> Result<(Pane, Value)> {
    let raw = output(
        Command::new("herdr")
            .args(["tab", "create", "--no-focus", "--label", label, "--cwd"])
            .arg(cwd),
        "herdr tab create",
    )?;
    let v: Value = serde_json::from_str(&raw).context("herdr's answer")?;
    let pane = v["result"]["root_pane"]["pane_id"]
        .as_str()
        .ok_or_else(|| anyhow!("herdr didn't say which pane it made"))?
        .to_string();
    let tab = v["result"]["tab"]["tab_id"].clone();
    output(
        Command::new("herdr").args(["pane", "run", &pane, line]),
        "herdr pane run",
    )?;
    Ok((
        Pane {
            mux: "herdr".into(),
            id: pane,
        },
        json!({"tab": tab}),
    ))
}

/// A new tmux session in the background, running the agent.
fn in_tmux(line: &str, cwd: &Path, label: &str) -> Result<(Pane, Value)> {
    let name = crate::machines::tmux_name(label)?;
    let pane = output(
        Command::new("tmux")
            .args([
                "new-session",
                "-d",
                "-P",
                "-F",
                "#{pane_id}",
                "-s",
                &name,
                "-c",
            ])
            .arg(cwd)
            .arg(line),
        "tmux new-session",
    )?;
    Ok((
        Pane {
            mux: "tmux".into(),
            id: pane.trim().to_string(),
        },
        json!({"tmux": name}),
    ))
}

fn have(program: &str) -> bool {
    Command::new(program)
        .arg("-V")
        .output()
        .or_else(|_| Command::new(program).arg("--version").output())
        .is_ok()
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
    let inside_herdr = std::env::var_os("HERDR_SOCKET_PATH").is_some_and(|v| !v.is_empty());
    let (pane, extra) = if inside_herdr && have("herdr") {
        in_herdr(&line, &cwd, label)?
    } else if have("tmux") {
        in_tmux(&line, &cwd, label)?
    } else {
        bail!(
            "--detach needs herdr or tmux on this computer, to keep the agent in a pane of its own"
        );
    };

    // The agent writes its session down a moment after it starts.
    let store = Store::open_default()?;
    let since = Instant::now();
    let session = loop {
        crate::run_sync(&store, fleet_core::LimitMode::Cached, false)?;
        let found = crate::machines::sessions(&store, true, false)?
            .into_iter()
            .find(|s| s.machine.is_none() && s.pane.as_ref() == Some(&pane));
        if found.is_some() || since.elapsed() >= FIND_FOR {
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
        crate::print_json(&v);
        return Ok(0);
    }
    let read = match pane.mux.as_str() {
        "herdr" => format!("herdr pane read {}", pane.id),
        _ => format!("tmux capture-pane -p -t {}", pane.id),
    };
    match &id {
        Some(id) => println!(
            "Started session {} in {} pane {}.\n\
             Wait for it:     fleet wait {}\n\
             Read its screen: {read}",
            &id[..id.len().min(8)],
            pane.mux,
            pane.id,
            &id[..id.len().min(8)],
        ),
        None => println!(
            "Started in {} pane {}; its session hasn't shown itself yet.\n\
             Find it:         fleet sessions --pane {}\n\
             Read its screen: {read}",
            pane.mux, pane.id, pane.id
        ),
    }
    Ok(0)
}
