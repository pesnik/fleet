//! `fleet wait <session>`: return once a session stops working, saying why, so
//! a manager doesn't read a worker's screen again and again to find out.

use anyhow::{bail, Result};
use chrono::{Duration, Utc};
use fleet_core::store::{SessionView, Store};
use fleet_core::{LimitMode, SessionStatus};
use serde_json::json;

/// A session not seen working this long after the wait began counts as done:
/// it was given nothing, or finished before the first look.
const GRACE_SECS: i64 = 15;

/// What a session is doing, in one word.
fn state(s: &SessionView) -> &'static str {
    if !s.session.alive {
        return "ended";
    }
    match s.session.status {
        SessionStatus::Working => "working",
        SessionStatus::Idle => "idle",
        SessionStatus::Waiting => "waiting",
        SessionStatus::Limited => "limited",
        SessionStatus::Shell => "shell",
        SessionStatus::Unknown => "unknown",
    }
}

fn find(store: &Store, said: &str) -> Result<SessionView> {
    let all = crate::machines::sessions(store, false, false)?;
    let hits: Vec<SessionView> = all
        .into_iter()
        .filter(|s| s.session.session_id.starts_with(said))
        .collect();
    // A running one before the ended ones that share its start.
    let alive: Vec<&SessionView> = hits.iter().filter(|s| s.session.alive).collect();
    match (alive.as_slice(), hits.as_slice()) {
        ([one], _) => Ok((*one).clone()),
        ([], [one]) => Ok(one.clone()),
        ([], []) => bail!("no session starts with '{said}'"),
        _ => bail!("'{said}' matches several sessions: give more of its id"),
    }
}

pub fn run(said: &str, timeout: Option<Duration>, json_out: bool) -> Result<u8> {
    let ok = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
    if said.is_empty() || said.starts_with('-') || !said.chars().all(ok) {
        bail!("that isn't a session's id");
    }
    let store = Store::open_default()?;
    let start = Utc::now();
    let mut seen_working = false;
    loop {
        crate::run_sync(&store, LimitMode::Cached, false)?;
        let s = find(&store, said)?;
        let now = Utc::now();
        let waited = (now - start).num_seconds();
        let st = state(&s);
        let changed_since = s.session.status_updated_at.is_some_and(|t| t >= start);
        let done = match st {
            "working" => {
                seen_working = true;
                false
            }
            "ended" => true,
            _ => seen_working || changed_since || waited >= GRACE_SECS,
        };
        let out_of_time = timeout.is_some_and(|t| now - start >= t);
        if done || out_of_time {
            let st = if done { st } else { "still working" };
            if json_out {
                let mut v = serde_json::to_value(&s)?;
                v["state"] = json!(st);
                v["waited_secs"] = json!(waited);
                crate::print_json(&v);
            } else {
                let at = s
                    .machine
                    .as_deref()
                    .map(|m| format!(" on {m}"))
                    .unwrap_or_default();
                let size = s
                    .context_tokens
                    .map(|t| format!(", {}k tokens", t / 1000))
                    .unwrap_or_default();
                println!(
                    "{}{at}: {st} after {}{size}",
                    &s.session.session_id[..s.session.session_id.len().min(8)],
                    crate::render::fmt_secs(waited)
                );
            }
            return Ok(if done { 0 } else { 2 });
        }
        // Another machine's sessions change only when its report comes in.
        let pause = if s.machine.is_some() { 15 } else { 3 };
        std::thread::sleep(std::time::Duration::from_secs(pause));
    }
}
