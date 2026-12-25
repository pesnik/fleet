//! Bringing a running session in front of the person: the pane or tab it is in,
//! then the window around that.
//!
//! A session's process says where it is. Under herdr and tmux it hangs below
//! their server, so they are asked to turn to its pane, and the window is the
//! one where somebody is attached to them, not the one the server came from.
//! The terminals of Herdr's desktop app hang below `herdr-core`, and the app is
//! asked. New terminals open there too, while its window is open.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
struct Process {
    parent: u32,
    /// None: it has no terminal, like a server.
    tty: Option<String>,
    program: String,
}

type Processes = HashMap<u32, Process>;

#[derive(Debug, PartialEq)]
pub enum Shown {
    /// It is in front.
    Yes,
    /// It runs, but nobody is attached to what it runs in: open a terminal with
    /// this command.
    Attach(Vec<String>),
}

const LOST: &str = "Its window couldn't be found.";

fn read(ps: &str) -> Processes {
    let one = |line: &str| {
        let (pid, rest) = line.trim_start().split_once(' ')?;
        let (parent, rest) = rest.trim_start().split_once(' ')?;
        let (tty, program) = rest.trim_start().split_once(' ')?;
        let tty = Some(tty).filter(|t| !t.starts_with('?') && *t != "-");
        let p = Process {
            parent: parent.parse().ok()?,
            tty: tty.map(str::to_string),
            program: program.trim().to_string(),
        };
        Some((pid.parse().ok()?, p))
    };
    ps.lines().filter_map(one).collect()
}

/// The process and everything it hangs below, nearest first.
fn line_of(all: &Processes, pid: u32) -> Vec<u32> {
    let mut out = vec![];
    let mut at = pid;
    while let Some(p) = all.get(&at).filter(|_| at > 1 && out.len() < 40) {
        out.push(at);
        at = p.parent;
    }
    out
}

fn name(program: &str) -> &str {
    let last = program.rsplit('/').next().unwrap_or(program);
    // tmux calls its server "tmux: server" on Linux.
    let last = last.split(':').next().unwrap_or(last);
    last.trim_start_matches('-')
}

/// The outermost app bundle a program is in.
fn app_of(program: &str) -> Option<&str> {
    if !program.contains(".app/Contents/MacOS/") {
        return None; // a helper tool shipped inside some app
    }
    let end = program.find(".app/")? + 4;
    Some(&program[..end])
}

fn run(program: &PathBuf, args: &[&str]) -> Option<String> {
    let o = Command::new(program).args(args).output().ok()?;
    let ok = o.status.success();
    ok.then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// Where a program is; apps started at login have a short PATH.
fn find(program: &str, running: &str) -> PathBuf {
    if running.starts_with('/') && running.ends_with(program) {
        return running.into();
    }
    let home = dirs::home_dir().unwrap_or_default();
    [
        home.join(".local/bin"),
        "/opt/homebrew/bin".into(),
        "/usr/local/bin".into(),
        "/opt/local/bin".into(),
        home.join(".cargo/bin"),
    ]
    .iter()
    .map(|d: &PathBuf| d.join(program))
    .find(|p| p.is_file())
    .unwrap_or_else(|| program.into())
}

/// The window that `pid` is in, brought forward; its tab too, where the app
/// can be told.
fn window(all: &Processes, pid: u32) -> Result<(), String> {
    if !cfg!(target_os = "macos") {
        return Err(LOST.into());
    }
    let line = line_of(all, pid);
    let app = line.iter().find_map(|p| app_of(&all[p].program));
    let app = app.ok_or(LOST)?;
    if app.ends_with("/Terminal.app") {
        if let Some(t) = line.iter().find_map(|p| all[p].tty.as_deref()) {
            terminal_tab(t);
        }
    }
    match Command::new("open").arg(app).status() {
        Ok(s) if s.success() => Ok(()),
        _ => Err(LOST.into()),
    }
}

fn terminal_tab(tty: &str) {
    if !tty.chars().all(|c| c.is_ascii_alphanumeric()) {
        return;
    }
    let script = format!(
        "tell application \"Terminal\"\nrepeat with w in windows\nrepeat with t in tabs of w\n\
         if tty of t is \"/dev/{tty}\" then\nset selected tab of w to t\nset index of w to 1\n\
         return\nend if\nend repeat\nend repeat\nend tell"
    );
    // Without it, the window is still brought forward.
    let _ = Command::new("osascript").args(["-e", &script]).output();
}

/// herdr's running sessions, as `herdr session list` prints them.
fn herdr_sessions(table: &str) -> Vec<String> {
    let rows = table.lines().skip(1).filter_map(|l| {
        let mut w = l.split_whitespace();
        let name = w.next()?;
        (w.next()? == "running" && !name.starts_with('-')).then(|| name.to_string())
    });
    rows.collect()
}

fn herdr(all: &Processes, line: &[u32], server: u32) -> Result<Shown, String> {
    let bin = find("herdr", &all[&server].program);
    let names = herdr_sessions(&run(&bin, &["session", "list"]).unwrap_or_default());
    let ask = |session: &str, args: &[&str]| -> Option<Value> {
        let args = [&["--session", session], args].concat();
        serde_json::from_str(&run(&bin, &args)?).ok()
    };
    for s in &names {
        let Some(agents) = ask(s, &["agent", "list"]) else {
            continue;
        };
        let agents = agents["result"]["agents"].as_array().cloned();
        for a in agents.unwrap_or_default() {
            let Some(pane) = a["pane_id"].as_str().filter(|p| !p.starts_with('-')) else {
                continue;
            };
            let info = ask(s, &["pane", "process-info", "--pane", pane]).unwrap_or_default();
            let shell = info["result"]["process_info"]["shell_pid"].as_u64();
            if !shell.is_some_and(|p| line.iter().any(|x| u64::from(*x) == p)) {
                continue;
            }
            ask(s, &["agent", "focus", pane]).ok_or("herdr didn't turn to its pane.")?;
            // Whoever is attached has a terminal; the server has none.
            let mut seen: Vec<u32> = all
                .iter()
                .filter(|(_, p)| name(&p.program) == "herdr" && p.tty.is_some())
                .map(|(pid, _)| *pid)
                .collect();
            seen.sort();
            if seen.iter().any(|c| window(all, *c).is_ok()) {
                return Ok(Shown::Yes);
            }
            let bin = bin.display().to_string();
            let attach = [&bin, "session", "attach", s];
            return Ok(Shown::Attach(attach.map(str::to_string).into()));
        }
    }
    Err("herdr doesn't show it in any pane.".into())
}

/// The pane, by the process it started, in what `tmux list-panes` said.
fn tmux_pane(list: &str, line: &[u32]) -> Option<(String, String)> {
    list.lines().find_map(|l| {
        let mut w = l.split(' ');
        let pid: u32 = w.next()?.parse().ok()?;
        let (pane, session) = (w.next()?, w.next()?);
        line.contains(&pid).then(|| (pane.into(), session.into()))
    })
}

fn tmux(all: &Processes, line: &[u32], server: u32) -> Result<Shown, String> {
    let bin = find("tmux", &all[&server].program);
    let format = "#{pane_pid} #{pane_id} #{session_id}";
    let list = run(&bin, &["list-panes", "-a", "-F", format]).unwrap_or_default();
    let (pane, session) = tmux_pane(&list, line).ok_or("tmux doesn't show it in any pane.")?;
    run(&bin, &["select-window", "-t", &pane]);
    run(&bin, &["select-pane", "-t", &pane]);
    let format = "#{client_pid} #{session_id}";
    let clients = run(&bin, &["list-clients", "-F", format]).unwrap_or_default();
    for c in clients.lines() {
        let (pid, on) = c.split_once(' ').unwrap_or((c, ""));
        if let (true, Ok(pid)) = (on == session, pid.parse()) {
            if window(all, pid).is_ok() {
                return Ok(Shown::Yes);
            }
        }
    }
    let bin = bin.display().to_string();
    let attach = [&bin, "attach-session", "-t", &pane];
    Ok(Shown::Attach(attach.map(str::to_string).into()))
}

/// What Herdr's app shows, if its window is open. Asking never opens one.
fn herdr_window() -> Option<(PathBuf, Value)> {
    let bin = find("herdr-app", "");
    let shown = serde_json::from_str(&run(&bin, &["ls"])?).ok()?;
    Some((bin, shown))
}

/// Bring Herdr's app forward, or open it.
fn herdr_forward(bin: &PathBuf) -> bool {
    let real = std::fs::canonicalize(bin).unwrap_or_default();
    let real = real.to_string_lossy();
    let app = app_of(&real).filter(|_| cfg!(target_os = "macos"));
    app.is_some_and(|a| {
        let s = Command::new("open").arg(a).status();
        s.is_ok_and(|s| s.success())
    })
}

/// The space for a new tab: the one that is shown, unless it is on another
/// computer, where the command would run too. Then the first one that is here.
fn space(shown: &Value) -> Option<&str> {
    let all = shown["spaces"].as_array()?;
    let here = || all.iter().filter(|s| s["machine"].is_null());
    let active = here().find(|s| s["active"] == true);
    active.or(here().next())?["id"].as_str()
}

/// Run a command in a new tab of Herdr's app, in front of the person. False if
/// the app isn't open or didn't do it.
pub fn tab(words: &[String]) -> bool {
    let Some((bin, shown)) = herdr_window() else {
        return false;
    };
    let folder = dirs::home_dir().unwrap_or_default();
    let mut to = json!({"argv": words, "folder": folder});
    let command = match space(&shown) {
        Some(id) => {
            to["space"] = json!(id);
            "tab.new"
        }
        None => {
            to["name"] = json!("fleet");
            to["machine"] = json!("");
            "space.new"
        }
    };
    if run(&bin, &["do", command, &to.to_string()]).is_none() {
        return false;
    }
    herdr_forward(&bin);
    true
}

/// A session in a terminal of Herdr's app. The terminals go on without its
/// window, so it may have to be opened first.
fn herdr_app(all: &Processes, line: &[u32], server: u32) -> Result<Shown, String> {
    let core = find("herdr-core", &all[&server].program);
    let ask = |args: &[&str]| -> Option<Value> { serde_json::from_str(&run(&core, args)?).ok() };
    let list = ask(&["ls", "--json"]).unwrap_or_default();
    let here = |t: &Value| -> Option<String> {
        let id = t["address"].as_str()?;
        let id = Some(id).filter(|i| !i.starts_with('-') && !i.contains('/'))?;
        let t = ask(&["get", id, "--json"])?;
        let pid = t.get("terminal").unwrap_or(&t)["pid"].as_u64()?;
        let mine = line.iter().any(|p| u64::from(*p) == pid);
        mine.then(|| id.to_string())
    };
    let all = list["terminals"].as_array();
    let t = all.and_then(|l| l.iter().find_map(here));
    let t = t.ok_or("Herdr doesn't show it in any terminal.")?;
    let bin = find("herdr-app", "");
    if herdr_window().is_none() && herdr_forward(&bin) {
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(250));
            if herdr_window().is_some() {
                break;
            }
        }
    }
    if run(&bin, &["do", "agent.focus", "--terminal", &t]).is_some() {
        herdr_forward(&bin);
        return Ok(Shown::Yes);
    }
    // No window, or it shows no tab for that one: a helper of another agent.
    let core = core.display().to_string();
    Ok(Shown::Attach(
        [&core, "attach", &t].map(str::to_string).into(),
    ))
}

pub fn show(pid: u32) -> Result<Shown, String> {
    let ps = run(&"ps".into(), &["-axo", "pid=,ppid=,tty=,comm="]).ok_or(LOST)?;
    let all = read(&ps);
    let line = line_of(&all, pid);
    if line.is_empty() {
        return Err("It isn't running any more.".into());
    }
    // The nearest one: a tmux inside a herdr pane is where it can be seen.
    for p in &line {
        match name(&all[p].program) {
            "herdr" => return herdr(&all, &line, *p),
            "tmux" => return tmux(&all, &line, *p),
            "herdr-core" => return herdr_app(&all, &line, *p),
            _ => {}
        }
    }
    window(&all, pid).map(|()| Shown::Yes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PS: &str = "\
    1     0 ??       /sbin/launchd
  700     1 ??       /Applications/Ghostty.app/Contents/MacOS/ghostty
  710   700 ttys000  -/bin/zsh
  720   710 ttys000  herdr
  730     1 ??       /Users/me/.local/bin/herdr
  740   730 ttys004  -zsh
  750   740 ttys004  claude
  760     1 ??       tmux: server
";

    #[test]
    fn a_session_is_followed_up_to_what_it_runs_in() {
        let all = read(PS);
        assert_eq!(line_of(&all, 750), [750, 740, 730]);
        assert_eq!(name(&all[&730].program), "herdr");
        assert_eq!(name(&all[&760].program), "tmux");
        assert_eq!(name(&all[&710].program), "zsh");
        assert_eq!(
            (&all[&730].tty, all[&720].tty.as_deref()),
            (&None, Some("ttys000"))
        );
        assert!(line_of(&all, 999).is_empty());
    }

    #[test]
    fn panes_are_found_by_the_process_they_started() {
        let list = "11 %1 $0\n740 %7 $2\n";
        assert_eq!(
            tmux_pane(list, &[750, 740, 730]),
            Some(("%7".into(), "$2".into()))
        );
        assert_eq!(tmux_pane(list, &[5]), None);
        let table = "name   status   directory\ndefault  running  /x\nold  stopped  /y\n";
        assert_eq!(herdr_sessions(table), ["default"]);
    }

    /// By hand: `FLEET_PID=<pid> cargo test -p fleet-tray -- --ignored turns`.
    #[test]
    #[ignore = "moves windows"]
    fn turns_to_a_real_session() {
        let pid = std::env::var("FLEET_PID").unwrap().parse().unwrap();
        println!("{:?}", show(pid));
    }

    /// By hand, with Herdr's app open.
    #[test]
    #[ignore = "opens a tab"]
    fn opens_a_real_tab() {
        let words = ["echo", "it's a \"tab\"", "$HOME"].map(str::to_string);
        assert!(tab(&words));
    }

    #[test]
    fn a_new_tab_goes_to_a_space_on_this_computer() {
        let here = |id: &str, active: bool| json!({"id": id, "machine": null, "active": active});
        let there = json!({"id": "far", "machine": "build-server", "active": true});
        let of = |spaces: Value| space(&json!({ "spaces": spaces })).map(str::to_string);
        assert_eq!(
            of(json!([here("a", false), here("b", true)])),
            Some("b".into())
        );
        assert_eq!(of(json!([there, here("a", false)])), Some("a".into()));
        assert_eq!(of(json!([there])), None);
        assert_eq!(of(json!([])), None);
    }

    #[test]
    fn finds_the_app_around_a_terminal() {
        let ghostty = "/Applications/Ghostty.app/Contents/MacOS/ghostty";
        assert_eq!(app_of(ghostty), Some("/Applications/Ghostty.app"));
        assert_eq!(app_of("-/bin/zsh"), None);
        assert_eq!(app_of("/Applications/X.app/Contents/Resources/bin/x"), None);
    }
}
