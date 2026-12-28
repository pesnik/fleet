//! Which terminal a process runs in. herdr, tmux and Herdr's desktop app put a
//! terminal's id in the environment of everything they start there, so the
//! agent's own environment says it: `HERDR_PANE_ID`, `TMUX_PANE` or
//! `HC_TERMINAL_ID` (the app's terminals belong to `herdr-core`, or `hc`).

use fleet_core::store::Pane;
use std::collections::BTreeMap;

/// A process: what it hangs below, and its program.
type Processes = BTreeMap<u32, (u32, String)>;

/// The pane of each process that has one.
pub fn of(pids: &[u32]) -> BTreeMap<u32, Pane> {
    let mut found: BTreeMap<u32, Vec<Pane>> = BTreeMap::new();
    if pids.is_empty() {
        return BTreeMap::new();
    }
    #[cfg(target_os = "linux")]
    for &pid in pids {
        if let Ok(raw) = std::fs::read(format!("/proc/{pid}/environ")) {
            let env = String::from_utf8_lossy(&raw);
            found.insert(pid, named(env.split('\0')));
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        // BSD ps prints the environment after the command with -E.
        let list = pids
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let Ok(o) = std::process::Command::new("ps")
            .args(["-wwE", "-o", "pid=,command=", "-p", &list])
            .output()
        else {
            return BTreeMap::new();
        };
        for line in String::from_utf8_lossy(&o.stdout).lines() {
            let line = line.trim_start();
            let Some((pid, rest)) = line.split_once(' ') else {
                continue;
            };
            if let Ok(pid) = pid.parse() {
                found.insert(pid, named(rest.split(' ')));
            }
        }
    }
    let all = found.values().any(|p| p.len() > 1).then(processes);
    let all = all.unwrap_or_default();
    let nearest = |(pid, panes)| Some((pid, nearest(panes, &all, pid)?));
    found.into_iter().filter_map(nearest).collect()
}

/// The pane this command itself runs in.
pub fn mine() -> Option<Pane> {
    let env: Vec<String> = std::env::vars_os()
        .map(|(k, v)| format!("{}={}", k.to_string_lossy(), v.to_string_lossy()))
        .collect();
    let panes = named(env.iter().map(String::as_str));
    let all = if panes.len() > 1 {
        processes()
    } else {
        Processes::new()
    };
    nearest(panes, &all, std::process::id())
}

/// The panes named among `KEY=value` words, at most one of each kind. herdr and
/// tmux come first: they may run in a terminal of the app and pass its mark on,
/// and herdr may run inside tmux.
fn named<'a>(words: impl Iterator<Item = &'a str>) -> Vec<Pane> {
    const MARKS: [(&str, &str); 3] = [
        ("HERDR_PANE_ID=", "herdr"),
        ("TMUX_PANE=", "tmux"),
        ("HC_TERMINAL_ID=", "hc"),
    ];
    let mut found = [None, None, None];
    for w in words {
        for (slot, (mark, _)) in found.iter_mut().zip(MARKS) {
            // The last one: a task that names such a mark comes before the
            // environment in what `ps` prints.
            if let Some(id) = w.strip_prefix(mark).filter(|v| !v.is_empty()) {
                *slot = Some(id);
            }
        }
    }
    let pane = |(id, (_, mux)): (Option<&str>, (_, &str))| {
        Some(Pane {
            mux: mux.into(),
            id: id?.into(),
        })
    };
    found.into_iter().zip(MARKS).filter_map(pane).collect()
}

/// Of several, the one whose program is the nearest above the process: any of
/// the three can be started inside another, and its marks stay in the
/// environment. The first if none is found above.
fn nearest(panes: Vec<Pane>, all: &Processes, pid: u32) -> Option<Pane> {
    let mut at = pid;
    for _ in 0..40 {
        let Some((parent, program)) = all.get(&at) else {
            break;
        };
        if let Some(p) = panes.iter().find(|p| p.mux == mux_of(program)) {
            return Some(p.clone());
        }
        at = *parent;
    }
    panes.into_iter().next()
}

/// The kind of pane a program keeps, by its name as `ps` prints it.
fn mux_of(program: &str) -> &str {
    let last = program.rsplit('/').next().unwrap_or(program);
    // tmux calls its server "tmux: server" on Linux.
    match last.split(':').next().unwrap_or(last) {
        "herdr-core" | "hc" => "hc",
        other => other,
    }
}

fn processes() -> Processes {
    let o = std::process::Command::new("ps")
        .args(["-axo", "pid=,ppid=,comm="])
        .output();
    o.map(|o| read(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default()
}

fn read(ps: &str) -> Processes {
    let one = |line: &str| {
        let (pid, rest) = line.trim_start().split_once(' ')?;
        let (parent, program) = rest.trim_start().split_once(' ')?;
        let parent = parent.parse().ok()?;
        Some((pid.parse().ok()?, (parent, program.trim().to_string())))
    };
    ps.lines().filter_map(one).collect()
}

/// Does `wanted` name this pane? Either the bare id or `mux:id`.
pub fn matches(p: &Pane, wanted: &str) -> bool {
    wanted == p.id
        || wanted
            .split_once(':')
            .is_some_and(|(m, id)| m == p.mux && id == p.id)
}

/// A pane in words: "herdr pane w32:pE6".
pub fn words(p: &Pane) -> String {
    match p.mux.as_str() {
        "hc" => format!("terminal {} of the Herdr app", p.id),
        mux => format!("{mux} pane {}", p.id),
    }
}

/// For an agent in the Herdr app, which can't see that by itself: it knows of a
/// `herdr` command, and that belongs to the other Herdr, which then says that
/// nothing runs. None elsewhere: herdr and tmux are what their commands say.
pub fn told(p: &Pane) -> Option<String> {
    (p.mux == "hc").then(|| {
        format!(
            "Fleet: you run in the Herdr desktop app, in its terminal {}. The `herdr` command is \
             another program (Herdr for the terminal) and doesn't see this one; `hc` does. When the \
             person wants a worker, `fleet run <account> --in <folder> --detach --json -- \"<task>\"` \
             opens it in a tab of the app, where it goes on without you; `fleet handoff` does that \
             for your own work.",
            p.id
        )
    })
}

/// The command that prints what is on a pane's screen.
pub fn reads(p: &Pane) -> String {
    match p.mux.as_str() {
        "herdr" => format!("herdr pane read {}", p.id),
        "hc" => format!("hc read {}", p.id),
        _ => format!("tmux capture-pane -p -t {}", p.id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(mux: &str, id: &str) -> Pane {
        Pane {
            mux: mux.into(),
            id: id.into(),
        }
    }

    #[test]
    fn a_pane_is_read_from_the_environment() {
        let one = |env: &str| named(env.split(' '));
        assert_eq!(one("claude TMUX_PANE=%3 HOME=/h"), [pane("tmux", "%3")]);
        assert_eq!(one("claude HC_TERMINAL_ID=t6"), [pane("hc", "t6")]);
        assert_eq!(one("claude HERDR_PANE_ID= HOME=/h"), []);
        let told = "claude about HC_TERMINAL_ID=t1 here HC_TERMINAL_ID=t6";
        assert_eq!(one(told), [pane("hc", "t6")]);
        // Whatever the order, herdr and tmux come before what they may run in.
        assert_eq!(
            one("claude HC_TERMINAL_ID=t6 TMUX_PANE=%3 HERDR_PANE_ID=w32:pE6"),
            [
                pane("herdr", "w32:pE6"),
                pane("tmux", "%3"),
                pane("hc", "t6")
            ]
        );
    }

    #[test]
    fn the_nearest_program_decides_between_two_marks() {
        let all = read(
            "    1     0 /sbin/launchd\n\
             \x20 700     1 /Users/me/Apps/Herdr Core.app/Contents/MacOS/herdr-core\n\
             \x20 710   700 -zsh\n\
             \x20 720   710 claude\n\
             \x20 800     1 herdr\n\
             \x20 810   800 -zsh\n\
             \x20 820   810 claude\n\
             \x20 900     1 tmux: server\n\
             \x20 910   900 claude\n",
        );
        let both = || vec![pane("herdr", "w1:p1"), pane("tmux", "%3"), pane("hc", "t6")];
        // The app's core was started in a herdr pane, and herdr in the app's.
        assert_eq!(nearest(both(), &all, 720), Some(pane("hc", "t6")));
        assert_eq!(nearest(both(), &all, 820), Some(pane("herdr", "w1:p1")));
        assert_eq!(nearest(both(), &all, 910), Some(pane("tmux", "%3")));
        // Nobody knows: herdr and tmux are likelier inside the app than around it.
        let two = vec![pane("tmux", "%3"), pane("hc", "t6")];
        assert_eq!(nearest(two, &Processes::new(), 5), Some(pane("tmux", "%3")));
        assert_eq!(nearest(vec![], &all, 720), None);
    }

    #[test]
    fn only_an_agent_in_the_app_is_told_where_it_is() {
        let t = told(&pane("hc", "t6")).unwrap();
        assert!(t.contains("terminal t6") && t.contains("--detach"), "{t}");
        assert_eq!(told(&pane("herdr", "w1:p1")), None);
        assert_eq!(told(&pane("tmux", "%3")), None);
    }

    #[test]
    fn a_pane_is_named_bare_or_with_its_mux() {
        let p = pane("herdr", "w32:pE6");
        assert!(matches(&p, "w32:pE6"));
        assert!(matches(&p, "herdr:w32:pE6"));
        assert!(!matches(&p, "tmux:w32:pE6"));
        assert!(!matches(&p, "w32:pE7"));
        assert!(matches(&pane("hc", "t6"), "hc:t6"));
    }
}
