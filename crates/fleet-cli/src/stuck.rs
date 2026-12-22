//! `fleet stuck`: what needs the person, with the best step for each. With
//! --follow it prints again on every change; the menu bar app and its pet
//! read that.

use anyhow::Result;
use chrono::Utc;
use fleet_core::store::Store;
use fleet_core::stuck::{decide, CantTell, Overview, Situation};
use fleet_core::sync::SessionWatch;
use fleet_core::{Host, LimitMode};
use std::io::Write;
use std::time::{Duration, Instant};

const LOOK: Duration = Duration::from_secs(2);
const FULL: Duration = Duration::from_secs(120);

/// Everything as it stands in the database, without what was dismissed.
pub fn overview(store: &Store) -> Result<Overview> {
    let now = Utc::now();
    let may_move = crate::registry(store, None)
        .adapters()
        .iter()
        .filter(|a| a.may_move_at_limit())
        .map(|a| a.manifest().id.to_string())
        .collect();
    use crate::machines::{self, Place};
    let everyone = machines::everyone(store, now)?;
    let policies = store.policies()?;
    let rank = |at| fleet_core::pick::rank(&everyone.at(at), &policies, now);
    let there = store.machines()?;
    let mut picks = std::collections::BTreeMap::from([(None, rank(Place::Here))]);
    let mut cant_tell = vec![];
    for m in there.iter().filter(|m| !m.paused) {
        if m.current(now) {
            picks.insert(Some(m.name.clone()), rank(Place::On(&m.name)));
        } else {
            cant_tell.push(CantTell {
                machine: m.name.clone(),
                last_seen: m.last_seen,
                why: match &m.trouble {
                    Some((_, why)) => why.clone(),
                    None => "it hasn't been asked lately".into(),
                },
            });
        }
    }
    let mut sessions = machines::sessions(store, true, false)?;
    // How it was is no reason to act now.
    sessions.retain(|s| s.as_of.is_none());
    let mut o = decide(&sessions, &everyone.all, &picks, &may_move, now);
    let gone = store.dismissed()?;
    o.suggestions.retain(|s| !gone.contains(&s.id));
    o.cant_tell = cant_tell;
    Ok(o)
}

/// The person took a step for this session: its suggestions are done with.
pub fn settle(store: &Store, session_id: &str) -> Result<()> {
    for s in overview(store)?.suggestions {
        if s.session_id.as_deref() == Some(session_id) {
            store.dismiss(&s.id, Utc::now())?;
        }
    }
    Ok(())
}

pub fn text(o: &Overview) -> String {
    let mut t = format!(
        "{} working, {} waiting for you, {} stopped at a limit\n",
        o.working, o.waiting, o.stopped
    );
    match (o.suggestions.is_empty(), o.cant_tell.is_empty()) {
        (true, true) => t.push_str("Nothing needs you.\n"),
        (true, false) => t.push_str("Nothing needs you as far as Fleet can tell.\n"),
        _ => {}
    }
    for c in &o.cant_tell {
        let seen = c.last_seen.map_or("never seen".into(), |t| {
            format!("last seen {}", crate::render::ago(t, Utc::now()))
        });
        t.push_str(&format!("Can't tell for {} ({seen}).\n", c.machine));
    }
    for s in &o.suggestions {
        let head = match s.situation {
            Situation::NeedsYou => "NEEDS YOU",
            Situation::Stopped => "STOPPED",
            Situation::RunningLow => "RUNNING LOW",
            Situation::CanGoOn => "CAN GO ON",
        };
        let on = s.machine.as_deref().map(|m| format!("  on {m}"));
        let (title, on) = (&s.title, on.unwrap_or_default());
        t.push_str(&format!("\n{head:<12} {title}{on}\n{:13}{}\n", "", s.why));
        for c in s.choices.iter().filter_map(|c| c.command.as_ref()) {
            let line: Vec<_> = c.iter().map(|a| crate::sh_quote(a)).collect();
            t.push_str(&format!("{:13}$ {}\n", "", line.join(" ")));
        }
    }
    t
}

pub fn run(json: bool, follow: bool) -> Result<u8> {
    let store = Store::open_default()?;
    let host = Host::new();
    let mut registry = crate::registry(&store, None);
    let mut watch = SessionWatch::default();
    let mut last_full: Option<Instant> = None;
    let mut shown: Option<Overview> = None;
    let mut dismissed = 0;
    let mut heard = None;
    if follow {
        crate::machines::keep_asking();
    }
    #[cfg(unix)]
    let parent = std::os::unix::process::parent_id();
    loop {
        let mut look = last_full.is_none_or(|t| t.elapsed() >= FULL);
        if look {
            crate::run_sync(&store, LimitMode::Cached, false)?;
            registry = crate::registry(&store, None);
            last_full = Some(Instant::now());
        }
        if follow {
            match watch.poll(&registry, &host, &store, Utc::now()) {
                Ok(read) => look |= read,
                Err(e) => eprintln!("fleet: {e:#}"),
            }
            // Someone dismissed one elsewhere.
            let n = store.dismissed()?.len();
            look |= n != dismissed;
            dismissed = n;
            // Another machine said something, or stopped answering.
            let machines = store.machines()?.into_iter();
            let now: Vec<_> = machines
                .map(|m| (m.name, m.last_seen, m.failures, m.paused))
                .collect();
            look |= heard.as_ref() != Some(&now);
            heard = Some(now);
        }
        if look {
            let now = overview(&store)?;
            if shown.as_ref() != Some(&now) {
                let mut out = std::io::stdout().lock();
                if json {
                    writeln!(out, "{}", serde_json::to_string(&now)?)?;
                } else {
                    write!(out, "{}", text(&now))?;
                }
                out.flush()?;
                shown = Some(now);
            }
        }
        if !follow {
            return Ok(0);
        }
        // Don't outlive the app that started it.
        #[cfg(unix)]
        if std::os::unix::process::parent_id() != parent {
            return Ok(0);
        }
        std::thread::sleep(LOOK);
    }
}
