//! `fleet where`: on which computer, in which folder and as which account to
//! start work on a project, and why. A recommendation only: the person or the
//! agent that asked decides (decision R6).

use crate::pick::{Pick, Verdict};
use crate::project::Checkout;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// A computer work could start on, as it is now.
#[derive(Debug, Clone, Default)]
pub struct Computer {
    /// None for this one.
    pub machine: Option<String>,
    pub cores: Option<u32>,
    pub load: Option<f64>,
    pub tmux: Option<bool>,
    /// The accounts signed in there, best first within each agent.
    pub picks: Vec<Pick>,
    /// The project's folders there, last used first.
    pub folders: Vec<Checkout>,
    /// Folders where something is working right now, once for each session.
    pub busy: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Folder {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub last_used: DateTime<Utc>,
    /// Sessions working in it right now.
    pub working: usize,
    /// Its name is all that says it is this project.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub guessed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Spot {
    /// Which other machine; absent for this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    pub account: String,
    pub name: String,
    pub agent: Option<String>,
    /// Of the account, as in `fleet pick`.
    pub verdict: Verdict,
    pub yours: Option<bool>,
    /// The project's folders there, the best first. None are known when empty.
    pub folders: Vec<Folder>,
    /// Whether work can go on there without a terminal.
    pub background: bool,
    /// Why here, the most telling first.
    pub why: Vec<String>,
    /// The command that starts it there; the task goes after `--`.
    pub command: Vec<String>,
}

/// How full a computer is: its load for each core.
fn fullness(c: &Computer) -> Option<f64> {
    Some(c.load? / f64::from(c.cores.filter(|n| *n > 0)?))
}

fn level(full: Option<f64>) -> u8 {
    match full {
        Some(f) if f < 0.6 => 0,
        Some(f) if f >= 1.0 => 2,
        _ => 1,
    }
}

fn busyness(c: &Computer) -> Option<String> {
    let word = match fullness(c)? {
        f if f < 0.25 => "idle",
        f if f < 0.6 => "has room",
        f if f < 1.0 => "busy",
        _ => "overloaded",
    };
    Some(format!("{word}: load {:.1} on {} cores", c.load?, c.cores?))
}

/// Every account on every computer that could take the work, the best first.
/// `known`: work is for a project, so a place without its files comes later.
/// `elsewhere(account, machine)`: how many sessions are using up the same
/// limits on other computers.
pub fn spots(
    computers: &[Computer],
    known: bool,
    elsewhere: impl Fn(&str, Option<&str>) -> usize,
) -> Vec<Spot> {
    let last = computers
        .iter()
        .flat_map(|c| &c.folders)
        .max_by_key(|f| f.last_used)
        .map(|f| f.agent.as_str());
    // Its name, unless that could mean another one or be taken for a flag.
    let called = |p: &Pick| {
        let all = computers.iter().flat_map(|c| &c.picks);
        let mut same = all.filter(|q| q.name.eq_ignore_ascii_case(&p.name));
        let clear = same.all(|q| q.account == p.account) && !p.name.starts_with('-');
        if clear { &p.name } else { &p.account }.clone()
    };
    let mut out = vec![];
    for c in computers {
        let mut folders: Vec<Folder> = c
            .folders
            .iter()
            .map(|f| Folder {
                path: f.folder.clone(),
                branch: f.branch.clone(),
                last_used: f.last_used,
                working: c.busy.iter().filter(|b| **b == f.folder).count(),
                guessed: f.project.guessed,
            })
            .collect();
        folders.sort_by_key(|f| (f.guessed, std::cmp::Reverse(f.last_used)));
        for (nth, p) in c.picks.iter().enumerate() {
            if matches!(p.verdict, Verdict::Never | Verdict::NotSignedIn) {
                continue;
            }
            let mut why = vec![];
            match folders.first() {
                Some(f) if f.guessed => {
                    why.push("probably has the code: a folder has its name".into())
                }
                Some(_) => why.push("has the code".into()),
                None if known => why.push("Fleet knows no folder with the code there".into()),
                None => {}
            }
            why.extend(busyness(c));
            why.push(p.reason.clone());
            let also = elsewhere(&p.account, c.machine.as_deref());
            if also > 0 {
                why.push(format!(
                    "{also} working session{} elsewhere use{} the same limits",
                    if also == 1 { "" } else { "s" },
                    if also == 1 { "s" } else { "" }
                ));
            }
            if let Some(f) = folders.first().filter(|f| f.working > 0) {
                why.push(format!("{} already working in that folder", f.working));
            }
            if c.tmux == Some(false) {
                why.push("no tmux: work stops when the connection does".into());
            }
            let mut command: Vec<String> = ["fleet", "run"].map(String::from).into();
            command.push(called(p));
            if let Some(m) = &c.machine {
                command.extend(["--on".into(), m.clone()]);
            }
            if let Some(f) = folders.first() {
                command.extend(["--in".into(), f.path.clone()]);
            }
            let code = match folders.first() {
                Some(f) if !f.guessed => 0,
                Some(_) => 1,
                None => 2,
            };
            let order = (
                p.verdict == Verdict::Blocked,
                code,
                p.verdict,
                level(fullness(c)),
                // An account is chosen within its agent; the project's own goes first.
                last.is_some() && p.agent.as_deref() != last,
                nth,
            );
            out.push((
                order,
                Spot {
                    machine: c.machine.clone(),
                    account: p.account.clone(),
                    name: p.name.clone(),
                    agent: p.agent.clone(),
                    verdict: p.verdict,
                    yours: p.yours,
                    folders: folders.clone(),
                    background: c.machine.is_some() && c.tmux != Some(false),
                    why,
                    command,
                },
            ));
        }
    }
    out.sort_by_key(|(order, _)| *order);
    out.into_iter().map(|(_, s)| s).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Project;

    fn pick(name: &str, verdict: Verdict) -> Pick {
        serde_json::from_value(serde_json::json!({
            "account": format!("a:{name}"), "name": name, "agent": "a", "verdict": verdict,
            "reason": "weekly 10% used", "homes": [], "five_hour": null, "week": 10.0,
            "week_resets_at": null, "available_at": null, "urgency": 1.0
        }))
        .unwrap()
    }

    fn folder(path: &str, day: u32, guessed: bool) -> Checkout {
        Checkout {
            project: Project {
                guessed,
                ..Project::default()
            },
            folder: path.into(),
            branch: None,
            agent: "a".into(),
            last_used: format!("2026-03-{day:02}T00:00:00Z").parse().unwrap(),
        }
    }

    fn computer(
        machine: Option<&str>,
        load: f64,
        picks: &[Pick],
        folders: &[Checkout],
    ) -> Computer {
        Computer {
            machine: machine.map(str::to_string),
            cores: Some(10),
            load: Some(load),
            tmux: machine.map(|_| true),
            picks: picks.to_vec(),
            folders: folders.to_vec(),
            busy: vec![],
        }
    }

    fn first(all: &[Computer]) -> (Option<String>, String) {
        let s = spots(all, true, |_, _| 0).remove(0);
        (s.machine, s.name)
    }

    #[test]
    fn an_idle_computer_with_the_code_and_room_is_first() {
        let room = [pick("room", Verdict::Use)];
        let code = [folder("/w/shop", 1, false)];
        let here = computer(None, 9.0, &room, &code);
        let idle = computer(Some("m"), 0.2, &room, &code);
        assert_eq!(first(&[here.clone(), idle.clone()]).0.as_deref(), Some("m"));
        // Not without the code, nor when only the name of a folder says it is there.
        for folders in [&[][..], &[folder("/srv/shop", 9, true)]] {
            let m = computer(Some("m"), 0.2, &room, folders);
            assert_eq!(first(&[m, here.clone()]).0, None);
        }
        // Not on an account without room.
        let out = computer(Some("m"), 0.2, &[pick("low", Verdict::NearlyOut)], &code);
        assert_eq!(first(&[out, here.clone()]).0, None);
        // An account at its limit can't start anything, so it is last.
        let full = computer(None, 0.0, &[pick("full", Verdict::Blocked)], &code);
        let empty = computer(Some("m"), 0.2, &room, &[]);
        assert_eq!(first(&[full, empty]).1, "room");
        let never = computer(None, 0.0, &[pick("no", Verdict::Never)], &code);
        assert!(spots(&[never], true, |_, _| 0).is_empty());
    }

    #[test]
    fn it_says_why_and_how() {
        let mut m = computer(
            Some("m"),
            0.2,
            &[pick("room", Verdict::Use)],
            &[folder("/w/old", 1, false), folder("/w/new", 2, false)],
        );
        m.busy = vec!["/w/new".into()];
        m.tmux = Some(false);
        let s = &spots(&[m], true, |_, _| 2)[0];
        assert_eq!(
            s.why,
            [
                "has the code",
                "idle: load 0.2 on 10 cores",
                "weekly 10% used",
                "2 working sessions elsewhere use the same limits",
                "1 already working in that folder",
                "no tmux: work stops when the connection does",
            ]
        );
        assert_eq!(
            s.command,
            ["fleet", "run", "room", "--on", "m", "--in", "/w/new"]
        );
        assert!(!s.background && s.folders[0].path == "/w/new");
    }
}
