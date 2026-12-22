//! `fleet projects` and `fleet where`: the work by project over all computers,
//! and the best place to start more of it.

use crate::machines::{self, Place};
use anyhow::{bail, Result};
use chrono::{DateTime, Duration, Utc};
use fleet_core::machine::{clean_text, Machine};
use fleet_core::project::{look, Checkout, Found, Project, Projects};
use fleet_core::spot::{spots, Computer, Spot};
use fleet_core::store::{SessionView, Store};
use fleet_core::SessionStatus;
use serde::Serialize;
use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::Path;

/// A folder nobody worked in for this long is no longer a place for work.
const LATELY: i64 = 30;

/// The project's folders, each with the machine it is on.
type There = (Option<String>, Checkout);

fn found<'a>(machine: Option<&'a str>, c: &'a Checkout) -> Found<'a> {
    Found {
        machine,
        folder: &c.folder,
        project: Some(&c.project),
        told: true,
    }
}

fn of_session<'a>(s: &'a SessionView, folder: &'a str, machines: &[Machine]) -> Found<'a> {
    let machine = s.machine.as_deref();
    let there = machines.iter().find(|m| Some(m.name.as_str()) == machine);
    let old = there.is_some_and(|m| m.report.as_ref().is_some_and(|r| r.checkouts.is_none()));
    Found {
        machine,
        folder,
        project: s.project.as_ref(),
        told: !old,
    }
}

fn folder_of(s: &SessionView) -> Option<String> {
    Some(s.session.cwd.as_ref()?.to_string_lossy().into_owned())
}

fn theirs(machines: &[Machine]) -> impl Iterator<Item = (&str, &Checkout)> {
    let heard = machines.iter().filter(|m| !m.paused);
    heard.flat_map(|m| {
        let all = m.report.iter().flat_map(|r| r.checkouts.iter().flatten());
        all.map(|c| (m.name.as_str(), c))
    })
}

/// A folder in no repository that is somebody's home folder, by that name.
fn home_too(mut p: Project, machine: Option<&str>, folder: &str, machines: &[Machine]) -> Project {
    let folder = Path::new(folder);
    let there = machines.iter().find(|m| Some(m.name.as_str()) == machine);
    let homes = there.iter().flat_map(|m| m.report.iter());
    let home = match machine {
        None => dirs::home_dir().as_deref() == Some(folder),
        // The agents' own folders are in it.
        Some(_) => homes
            .flat_map(|r| &r.homes)
            .any(|h| Path::new(&h.home.path).parent() == Some(folder)),
    };
    if home && p.root.is_empty() && !p.guessed {
        p.name = "Home folder".into();
    }
    p
}

/// Give each session its project, by one name wherever it runs.
pub fn name_projects(sessions: &mut [SessionView], machines: &[Machine]) {
    let folders: Vec<Option<String>> = sessions.iter().map(folder_of).collect();
    let both = || sessions.iter().zip(&folders);
    let runs = both().filter_map(|(s, f)| Some(of_session(s, f.as_deref()?, machines)));
    let all: Vec<Found> = runs.collect();
    let known = Projects::of(
        all.iter()
            .copied()
            .chain(theirs(machines).map(|(m, c)| found(Some(m), c))),
    );
    let named: Vec<Option<Project>> = both()
        .map(|(s, f)| {
            let f = f.as_deref()?;
            let p = known.place(of_session(s, f, machines));
            Some(home_too(p, s.machine.as_deref(), f, machines))
        })
        .collect();
    for (s, p) in sessions.iter_mut().zip(named) {
        s.project = p;
    }
}

#[derive(Debug, Serialize)]
pub struct ProjectView {
    pub key: String,
    pub name: String,
    pub last_used: DateTime<Utc>,
    /// Where its files are: null is this computer.
    pub machines: Vec<Option<String>>,
    pub sessions: usize,
    pub working: usize,
}

struct Everything {
    sessions: Vec<SessionView>,
    machines: Vec<Machine>,
    /// Every folder, its project named; last used first.
    folders: Vec<There>,
    known: Projects,
}

fn everything(store: &Store, now: DateTime<Utc>) -> Result<Everything> {
    let machines = store.machines()?;
    let sessions = machines::sessions(store, true, false)?;
    let mut folders: Vec<There> = vec![];
    let here = store.checkouts(now - Duration::days(LATELY))?;
    folders.extend(here.into_iter().map(|c| (None, c)));
    folders.extend(theirs(&machines).map(|(m, c)| (Some(m.to_string()), c.clone())));
    let known = Projects::of(folders.iter().map(|(m, c)| found(m.as_deref(), c)));
    for (m, c) in &mut folders {
        c.project = known.place(found(m.as_deref(), c));
    }
    // An older Fleet there tells only where its sessions are.
    for s in &sessions {
        let Some(folder) = folder_of(s) else { continue };
        let f = of_session(s, &folder, &machines);
        if f.told {
            continue;
        }
        let project = known.place(Found { project: None, ..f });
        let project = home_too(project, s.machine.as_deref(), &folder, &machines);
        let at = s.session.status_updated_at.or(s.session.started_at);
        if folders
            .iter()
            .all(|(m, c)| *m != s.machine || c.folder != folder)
        {
            let c = Checkout {
                project,
                folder,
                branch: None,
                agent: s.session.agent.clone(),
                last_used: at.unwrap_or(now),
            };
            folders.push((s.machine.clone(), c));
        }
    }
    folders.sort_by_key(|(_, c)| std::cmp::Reverse(c.last_used));
    Ok(Everything {
        sessions,
        machines,
        folders,
        known,
    })
}

fn busy(s: &SessionView) -> bool {
    use SessionStatus::{Shell, Working};
    s.as_of.is_none() && matches!(s.session.status, Working | Shell)
}

/// The folder in the list that a session works in: itself, or above it.
fn within<'a>(folders: &'a [There], s: &SessionView) -> Option<&'a Checkout> {
    let dir = s.session.cwd.as_deref()?;
    let on = folders.iter().filter(|(m, _)| *m == s.machine);
    on.map(|(_, c)| c)
        .filter(|c| dir.starts_with(&c.folder))
        .max_by_key(|c| c.folder.len())
}

/// Projects somebody worked on lately, the latest first.
pub fn projects(store: &Store) -> Result<Vec<ProjectView>> {
    let all = everything(store, Utc::now())?;
    let mut out: Vec<ProjectView> = vec![];
    for (m, c) in &all.folders {
        let at = out.iter().position(|p| p.key == c.project.key);
        let at = at.unwrap_or_else(|| {
            out.push(ProjectView {
                key: c.project.key.clone(),
                name: c.project.name.clone(),
                last_used: c.last_used,
                machines: vec![],
                sessions: 0,
                working: 0,
            });
            out.len() - 1
        });
        if !out[at].machines.contains(m) {
            out[at].machines.push(m.clone());
        }
    }
    for s in &all.sessions {
        let Some(c) = within(&all.folders, s) else {
            continue;
        };
        if let Some(p) = out.iter_mut().find(|p| p.key == c.project.key) {
            p.sessions += 1;
            p.working += usize::from(busy(s));
        }
    }
    Ok(out)
}

#[derive(Debug, Serialize)]
pub struct Where {
    /// None: no project was named, and this folder is in none.
    pub project: Option<Project>,
    /// The best first.
    pub spots: Vec<Spot>,
    /// Machines left out, because Fleet can't tell how they are now.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cant_tell: Vec<String>,
}

/// The project a person or a program means: a name, a key or a folder here.
fn meant(all: &Everything, said: &str) -> Result<Project> {
    let mut hits: Vec<&Project> = vec![];
    for (_, c) in &all.folders {
        let p = &c.project;
        let is = p.key == said
            || p.name.eq_ignore_ascii_case(said)
            || p.remotes.iter().any(|r| r.eq_ignore_ascii_case(said));
        if is && hits.iter().all(|h| h.key != p.key) {
            hits.push(p);
        }
    }
    if let Some(exact) = hits.iter().find(|p| p.key == said) {
        return Ok((*exact).clone());
    }
    match hits.as_slice() {
        [one] => return Ok((*one).clone()),
        [] => {}
        many => {
            let keys: Vec<&str> = many.iter().map(|p| p.key.as_str()).collect();
            bail!("several projects are called '{said}': {}", keys.join(", "));
        }
    }
    let path = crate::expand_tilde(Path::new(said));
    if let Some((p, _, _)) = path
        .canonicalize()
        .ok()
        .and_then(|d| look(&d, dirs::home_dir().as_deref()))
    {
        return Ok(all.known.place(Found {
            machine: None,
            folder: &p.root,
            project: Some(&p),
            told: true,
        }));
    }
    bail!("Fleet knows no project '{said}' (see: fleet projects)")
}

/// `said`: the project; None for whatever is in the current folder, `""` for
/// work that belongs to none.
pub fn best(store: &Store, said: Option<&str>, agent: Option<&str>) -> Result<Where> {
    let now = Utc::now();
    let all = everything(store, now)?;
    let project = match said {
        Some("") => None,
        Some(s) => Some(meant(&all, s)?),
        None => meant(&all, ".").ok(),
    };
    let id = agent.map(|a| crate::agent_id(store, a)).transpose()?;
    let folders_on = |m: Option<&str>| -> Vec<Checkout> {
        let Some(p) = &project else { return vec![] };
        let on = all.folders.iter().filter(|(x, _)| x.as_deref() == m);
        let mut out: Vec<Checkout> = on
            .filter(|(_, c)| c.project.key == p.key)
            .map(|(_, c)| c.clone())
            .collect();
        // The one it was asked for, even if no agent has been there yet.
        let new =
            m.is_none() && out.is_empty() && !p.root.is_empty() && Path::new(&p.root).is_dir();
        if new {
            out.push(Checkout {
                project: p.clone(),
                folder: p.root.clone(),
                branch: None,
                agent: String::new(),
                last_used: now,
            });
        }
        out
    };
    let busy_on = |m: Option<&str>| -> Vec<String> {
        let on = all.sessions.iter().filter(|s| s.machine.as_deref() == m);
        on.filter(|s| busy(s))
            .filter_map(|s| Some(within(&all.folders, s)?.folder.clone()))
            .collect()
    };
    let everyone = machines::everyone(store, now)?;
    let policies = store.policies()?;
    let rank = |place| {
        let mut p = fleet_core::pick::rank(&everyone.at(place), &policies, now);
        p.retain(|p| id.is_none() || p.agent.as_deref() == id);
        p
    };
    let mut computers = vec![Computer {
        machine: None,
        cores: machines::cores(),
        load: machines::load(),
        tmux: None,
        picks: rank(Place::Here),
        folders: folders_on(None),
        busy: busy_on(None),
    }];
    let mut cant_tell = vec![];
    for m in all.machines.iter().filter(|m| !m.paused) {
        let Some(r) = m.report.as_ref().filter(|_| m.current(now)) else {
            cant_tell.push(m.name.clone());
            continue;
        };
        computers.push(Computer {
            machine: Some(m.name.clone()),
            cores: r.machine.cores,
            load: r.machine.load,
            tmux: machines::has(m, "tmux"),
            picks: rank(Place::On(&m.name)),
            folders: folders_on(Some(&m.name)),
            busy: busy_on(Some(&m.name)),
        });
    }
    let elsewhere = |account: &str, m: Option<&str>| {
        let same = |s: &&SessionView| s.account.as_deref() == Some(account);
        let others = all.sessions.iter().filter(|s| s.machine.as_deref() != m);
        others.filter(same).filter(|s| busy(s)).count()
    };
    Ok(Where {
        spots: spots(&computers, project.is_some(), elsewhere),
        project,
        cant_tell,
    })
}

fn at(m: Option<&str>) -> &str {
    m.unwrap_or("this computer")
}

pub fn projects_text(list: &[ProjectView], now: DateTime<Utc>) -> String {
    let mut o = String::new();
    if list.is_empty() {
        return "no projects in the last 30 days\n".into();
    }
    let wide = list.iter().map(|p| p.name.chars().count()).max();
    let wide = wide.unwrap_or(0).min(40);
    for p in list {
        let on: BTreeSet<&str> = p.machines.iter().map(|m| at(m.as_deref())).collect();
        let on: Vec<&str> = on.into_iter().collect();
        let name = clean_text(&p.name);
        let used = crate::render::ago(p.last_used, now);
        let (n, w) = (p.sessions, p.working);
        writeln!(
            o,
            "{name:<wide$}  {n} running, {w} working  last used {used}  on {}",
            on.join(", ")
        )
        .ok();
    }
    o
}

/// The rest is rarely what anybody wants.
const SHOWN: usize = 5;

pub fn where_text(w: &Where) -> String {
    let mut o = String::new();
    let what = w.project.as_ref().map(|p| clean_text(&p.name));
    if let Some(p) = &what {
        writeln!(o, "Where to work on {p}:").ok();
    }
    if w.spots.is_empty() {
        o.push_str("No account is signed in that could take the work.\n");
    }
    for (i, s) in w.spots.iter().enumerate() {
        let agent = s.agent.as_deref().unwrap_or("agent");
        writeln!(
            o,
            "{}. {} as {} [{agent}]\n   {}",
            i + 1,
            at(s.machine.as_deref()),
            clean_text(&s.name),
            clean_text(&s.why.join("; "))
        )
        .ok();
        if i == 0 && s.verdict != fleet_core::pick::Verdict::Blocked {
            let words: Vec<String> = s.command.iter().map(|w| crate::sh_quote(w)).collect();
            writeln!(o, "   {} -- \"what to do\"", clean_text(&words.join(" "))).ok();
        }
    }
    if w.spots.len() > SHOWN {
        writeln!(o, "and {} more (--json shows all)", w.spots.len() - SHOWN).ok();
    }
    if !w.cant_tell.is_empty() {
        writeln!(
            o,
            "Not counted, no answer lately: {}",
            w.cant_tell.join(", ")
        )
        .ok();
    }
    o
}
