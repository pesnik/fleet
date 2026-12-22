//! `fleet watch`: a stream of changes for orchestrators (one JSON object per
//! line with --json), so they can react instead of polling `status`.
//!
//! Events: `session_started`, `session_ended`, `session_state` (from, to; with
//! the limit and its reset when a session stops at one), `login_changed`
//! (a home now signed in as another account), `limit_threshold` (an account's
//! window crossed 80% or 100%). The first pass reports what is already true,
//! marked `"initial": true`.

use anyhow::Result;
use chrono::Utc;
use fleet_core::store::{account_name, Store};
use fleet_core::{LimitMode, SessionStatus};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::Write;

#[derive(Default, Clone, PartialEq)]
pub struct Snapshot {
    /// session id -> (status, home label, account name, extra)
    sessions: BTreeMap<String, (String, String, Option<String>, Value)>,
    /// home label -> account name
    logins: BTreeMap<String, Option<String>>,
    /// (account name, window) -> (threshold reached: 0, 80 or 100, percent, resets_at)
    limits: BTreeMap<(String, String), (u8, f64, Option<String>)>,
}

fn status_name(s: &SessionStatus) -> &'static str {
    match s {
        SessionStatus::Working => "working",
        SessionStatus::Idle => "idle",
        SessionStatus::Waiting => "waiting",
        SessionStatus::Limited => "limited",
        SessionStatus::Shell => "shell",
        SessionStatus::Unknown => "unknown",
    }
}

pub fn snapshot(store: &Store) -> Result<Snapshot> {
    let labels = store.names()?;
    let homes: BTreeMap<String, String> = store
        .home_records(None)?
        .into_iter()
        .map(|h| (h.id, h.label))
        .collect();
    let mut snap = Snapshot::default();
    for s in crate::machines::sessions(store, true, false)? {
        let mut extra = json!({
            "name": s.session.name,
            "cwd": s.session.cwd,
            "limit_kind": s.session.limit_kind,
            "limit_resets_at": s.session.limit_resets_at,
        });
        if let Some(m) = &s.machine {
            extra["machine"] = json!(m);
        }
        let home = match &s.machine {
            Some(m) => {
                let folder = s.session.home_id.rsplit('/').next().unwrap_or("");
                format!("{folder} on {m}")
            }
            None => homes.get(&s.session.home_id).cloned().unwrap_or_default(),
        };
        snap.sessions.insert(
            s.session.session_id.clone(),
            (
                status_name(&s.session.status).into(),
                home,
                s.account_name.clone(),
                extra,
            ),
        );
    }
    for h in store.homes()? {
        if h.home.status != fleet_core::store::HomeStatus::Followed {
            continue;
        }
        let acct = h
            .current
            .as_ref()
            .and_then(|c| c.account.as_ref())
            .map(|a| account_name(a, &labels));
        snap.logins.insert(h.home.label.clone(), acct);
    }
    for a in crate::accounts(store, Utc::now())? {
        for l in a.limits.iter().filter(|l| !l.reset_passed) {
            let Some(p) = l.window.percent else { continue };
            let t = if p >= 100.0 {
                100
            } else if p >= 80.0 {
                80
            } else {
                0
            };
            let window = match &l.window.scope {
                Some(s) => format!("{} ({s})", l.window.native_kind),
                None => l.window.native_kind.clone(),
            };
            snap.limits.insert(
                (a.name.clone(), window),
                (t, p, l.window.resets_at.map(|r| r.to_rfc3339())),
            );
        }
    }
    Ok(snap)
}

/// Events that turn `old` into `new`. With `initial`, report notable current state.
pub fn diff(old: &Snapshot, new: &Snapshot, initial: bool) -> Vec<Value> {
    let at = Utc::now().to_rfc3339();
    let mut ev = Vec::new();
    let mut push = |mut v: Value| {
        v["at"] = json!(at);
        if initial {
            v["initial"] = json!(true);
        }
        ev.push(v);
    };
    for (id, (st, home, acct, extra)) in &new.sessions {
        match old.sessions.get(id) {
            None if !initial => push(json!({"type": "session_started", "session_id": id,
                "state": st, "home": home, "account": acct, "detail": extra})),
            None if st == "limited" || st == "waiting" => push(json!({"type": "session_state",
                "session_id": id, "from": null, "to": st, "home": home, "account": acct, "detail": extra})),
            Some((was, ..)) if was != st => push(json!({"type": "session_state", "session_id": id,
                "from": was, "to": st, "home": home, "account": acct, "detail": extra})),
            _ => {}
        }
    }
    for (id, (st, home, acct, _)) in &old.sessions {
        if !new.sessions.contains_key(id) {
            push(
                json!({"type": "session_ended", "session_id": id, "last_state": st,
                "home": home, "account": acct}),
            );
        }
    }
    if !initial {
        for (home, acct) in &new.logins {
            if let Some(was) = old.logins.get(home) {
                if was != acct {
                    push(json!({"type": "login_changed", "home": home, "from": was, "to": acct}));
                }
            }
        }
    }
    for (key, (t, p, resets)) in &new.limits {
        let was = old.limits.get(key).map_or(0, |x| x.0);
        if *t > was {
            push(
                json!({"type": "limit_threshold", "account": key.0, "window": key.1,
                "threshold": t, "percent": p, "resets_at": resets}),
            );
        }
    }
    ev
}

fn line(v: &Value) -> String {
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    match v["type"].as_str().unwrap_or("") {
        "session_state" if s("to") == "limited" => format!(
            "LIMIT    {} in {} ({}): {} limit, resets {}",
            &s("session_id")[..s("session_id").len().min(8)],
            s("home"),
            s("account"),
            v["detail"]["limit_kind"].as_str().unwrap_or("usage"),
            v["detail"]["limit_resets_at"].as_str().unwrap_or("?")
        ),
        "session_state" => format!(
            "{:<8} {} in {} (was {})",
            s("to").to_uppercase(),
            &s("session_id")[..s("session_id").len().min(8)],
            s("home"),
            v["from"].as_str().unwrap_or("-")
        ),
        "session_started" => format!(
            "STARTED  {} in {}",
            &s("session_id")[..s("session_id").len().min(8)],
            s("home")
        ),
        "session_ended" => format!(
            "ENDED    {} in {}",
            &s("session_id")[..s("session_id").len().min(8)],
            s("home")
        ),
        "login_changed" => format!(
            "LOGIN    {}: {} -> {}",
            s("home"),
            v["from"].as_str().unwrap_or("nobody"),
            v["to"].as_str().unwrap_or("nobody")
        ),
        "limit_threshold" => format!(
            "LIMIT {}% {} {}: {:.0}%",
            v["threshold"],
            s("account"),
            s("window"),
            v["percent"].as_f64().unwrap_or(0.0)
        ),
        _ => v.to_string(),
    }
}

pub fn run(interval_secs: u64, json_out: bool, once: bool) -> Result<u8> {
    let store = Store::open_default()?;
    let mut prev: Option<Snapshot> = None;
    let mut out = std::io::stdout().lock();
    if !once {
        crate::machines::keep_asking();
    }
    loop {
        crate::run_sync(&store, LimitMode::Cached, false)?;
        let snap = snapshot(&store)?;
        let events = diff(
            prev.as_ref().unwrap_or(&Snapshot::default()),
            &snap,
            prev.is_none(),
        );
        for e in &events {
            if json_out {
                writeln!(out, "{e}")?;
            } else {
                writeln!(out, "{}", line(e))?;
            }
        }
        out.flush()?;
        prev = Some(snap);
        if once {
            return Ok(0);
        }
        std::thread::sleep(std::time::Duration::from_secs(interval_secs.max(5)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sess(st: &str) -> (String, String, Option<String>, Value) {
        (st.into(), "ess".into(), Some("acct".into()), json!({}))
    }

    #[test]
    fn reports_changes_and_only_notable_state_at_first() {
        let mut a = Snapshot::default();
        a.sessions.insert("s1".into(), sess("working"));
        a.sessions.insert("s2".into(), sess("limited"));
        a.logins.insert("ess".into(), Some("A".into()));
        a.limits
            .insert(("A".into(), "seven_day".into()), (80, 85.0, None));
        let first = diff(&Snapshot::default(), &a, true);
        let kinds: Vec<_> = first.iter().map(|e| e["type"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["session_state", "limit_threshold"]);
        assert!(first.iter().all(|e| e["initial"] == true));

        let mut b = a.clone();
        b.sessions.insert("s1".into(), sess("waiting"));
        b.sessions.remove("s2");
        b.sessions.insert("s3".into(), sess("working"));
        b.logins.insert("ess".into(), Some("B".into()));
        b.limits
            .insert(("A".into(), "seven_day".into()), (100, 100.0, None));
        let ev = diff(&a, &b, false);
        let kinds: Vec<_> = ev.iter().map(|e| e["type"].as_str().unwrap()).collect();
        assert_eq!(
            kinds,
            [
                "session_state",
                "session_started",
                "session_ended",
                "login_changed",
                "limit_threshold"
            ]
        );
        assert_eq!(
            (ev[0]["from"].as_str(), ev[0]["to"].as_str()),
            (Some("working"), Some("waiting"))
        );
        assert!(diff(&b, &b, false).is_empty());
    }
}
