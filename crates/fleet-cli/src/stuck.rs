//! `fleet stuck`: what needs the person, with the best step for each. With
//! --follow it prints again on every change; the menu bar app and its pet
//! read that.

use anyhow::Result;
use chrono::Utc;
use fleet_core::store::Store;
use fleet_core::stuck::{decide, Overview, Situation};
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
    let accounts = crate::accounts(store, now)?;
    let picks = fleet_core::pick::rank(&accounts, &store.policies()?, now);
    let mut o = decide(
        &store.sessions(true, false)?,
        &accounts,
        &picks,
        &may_move,
        now,
    );
    let gone = store.dismissed()?;
    o.suggestions.retain(|s| !gone.contains(&s.id));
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

fn text(o: &Overview) -> String {
    let mut t = format!(
        "{} working, {} waiting for you, {} stopped at a limit\n",
        o.working, o.waiting, o.stopped
    );
    if o.suggestions.is_empty() {
        t.push_str("Nothing needs you.\n");
    }
    for s in &o.suggestions {
        let head = match s.situation {
            Situation::NeedsYou => "NEEDS YOU",
            Situation::Stopped => "STOPPED",
            Situation::RunningLow => "RUNNING LOW",
            Situation::CanGoOn => "CAN GO ON",
        };
        t.push_str(&format!("\n{head:<12} {}\n{:13}{}\n", s.title, "", s.why));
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
