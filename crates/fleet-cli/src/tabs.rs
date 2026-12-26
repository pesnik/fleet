//! A new terminal tab for an agent, where the person looks: in what the command
//! runs in. That is herdr in a terminal, tmux, or Herdr's desktop app. One that
//! runs in none of them gets the app, if its window is open.
//!
//! The app's terminals belong to `herdr-core` (also called `hc`), which keeps
//! them running without the window. One that carries the label of a space gets a
//! tab there, now or when the window opens again.

use crate::panes;
use anyhow::{bail, Context, Result};
use fleet_core::store::Pane;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, PartialEq)]
pub enum Tabs {
    /// In this workspace, if it is known.
    Herdr(Option<String>),
    Tmux,
    /// Herdr's app, in this space.
    App(String),
}

/// Where a new tab goes, if there is such a place.
pub fn here() -> Option<Tabs> {
    let mine = panes::mine();
    let mux = mine.as_ref().map(|p| p.mux.as_str());
    match (mux, &mine) {
        (Some("herdr"), _) if find("herdr").is_some() => {
            let set = std::env::var("HERDR_WORKSPACE_ID").ok();
            Some(Tabs::Herdr(
                set.filter(|w| !w.is_empty() && !w.starts_with('-')),
            ))
        }
        (Some("tmux"), _) => Some(Tabs::Tmux),
        (Some("hc"), Some(p)) => space_of(&p.id).or_else(shown_space).map(Tabs::App),
        _ => shown_space().map(Tabs::App),
    }
}

/// Where a program is: on the PATH, or where Herdr's own installers put it.
fn find(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let home = dirs::home_dir().map(|h| h.join(".local/bin"));
    std::env::split_paths(&path)
        .chain(home)
        .map(|d| d.join(program))
        .find(|p| p.is_file())
}

fn said(program: &Path, args: &[&str]) -> Result<String> {
    let name = program.file_name().unwrap_or_default().to_string_lossy();
    let o = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("starting {name}"))?;
    if !o.status.success() {
        bail!("{name}: {}", String::from_utf8_lossy(&o.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

fn asked(program: &str, args: &[&str]) -> Option<Value> {
    serde_json::from_str(&said(&find(program)?, args).ok()?).ok()
}

/// The app's space that one of its terminals shows in. A helper without a tab of
/// its own belongs where the terminal is that started it.
fn space_of(terminal: &str) -> Option<String> {
    let mut at = terminal.to_string();
    for _ in 0..8 {
        let t = asked("herdr-core", &["get", &at, "--json"])?;
        let t = t.get("terminal").unwrap_or(&t);
        if let Some(space) = t["labels"]["herdr.space"].as_str() {
            return Some(space.into());
        }
        at = t["parent"].as_str().filter(|p| !p.contains('/'))?.into();
    }
    None
}

/// The space the app's window shows, or its first one if that is on another
/// computer. None without a window; asking never opens one.
fn shown_space() -> Option<String> {
    let all = asked("herdr-app", &["ls"])?;
    let here = |s: &&Value| s["machine"].is_null();
    let spaces: Vec<&Value> = all["spaces"].as_array()?.iter().filter(here).collect();
    let shown = spaces.iter().find(|s| s["active"] == true);
    Some(shown.or(spaces.first())?["id"].as_str()?.into())
}

/// Run `line` in a new tab called `label`, without taking the person away from
/// the one they are in. Says which pane it got.
pub fn open(tabs: &Tabs, label: &str, folder: &Path, line: &str) -> Result<(Pane, Value)> {
    let folder = folder.to_string_lossy();
    let (mux, id, more) = match tabs {
        Tabs::Tmux => {
            let to = ["new-window", "-d", "-P", "-F", "#{pane_id}", "-n", label];
            let to = [&to[..], &["-c", &folder, line]].concat();
            ("tmux", said(Path::new("tmux"), &to)?, json!({}))
        }
        Tabs::Herdr(space) => {
            let herdr = find("herdr").context("herdr isn't on the PATH")?;
            let mut to = vec!["tab", "create", "--no-focus", "--label", label];
            to.extend(["--cwd", &folder]);
            if let Some(s) = space {
                to.extend(["--workspace", s]);
            }
            let new: Value = serde_json::from_str(&said(&herdr, &to)?).context("herdr's answer")?;
            let new = &new["result"];
            let pane = new["root_pane"]["pane_id"].as_str();
            let pane = pane.context("herdr didn't say which pane it opened")?;
            said(&herdr, &["pane", "run", pane, line])?;
            ("herdr", pane.into(), json!({"tab": new["tab"]["tab_id"]}))
        }
        // It has no name on purpose: the app then calls it what the agent does.
        Tabs::App(space) => {
            let core = find("herdr-core").context("herdr-core isn't on the PATH")?;
            let label = format!("herdr.space={space}");
            let mut to = vec!["run", "--json", "--bg", "--no-parent", "--cwd", &folder];
            to.extend(["--label", &label, "--"]);
            let argv = in_shell(std::env::var("SHELL").ok(), line);
            to.extend(argv.iter().map(String::as_str));
            let new: Value = serde_json::from_str(&said(&core, &to)?).context("hc's answer")?;
            let id = new["address"].as_str();
            let id = id.context("hc didn't say which terminal it opened")?;
            ("hc", id.into(), json!({"space": space}))
        }
    };
    let pane = Pane {
        mux: mux.into(),
        id: id.trim().into(),
    };
    Ok((pane, more))
}

/// What is on the screen of a pane whose agent waits for the person. herdr and
/// the app are told so by the agent or see it themselves; tmux can't tell.
pub fn asks(pane: &Pane) -> Option<String> {
    let (program, status) = match pane.mux.as_str() {
        "hc" => {
            let t = asked("herdr-core", &["get", &pane.id, "--json"])?;
            let t = t.get("terminal").unwrap_or(&t);
            ("herdr-core", t["status"]["state"].clone())
        }
        "herdr" => {
            let all = asked("herdr", &["pane", "list"])?;
            let all = all["result"]["panes"].as_array()?;
            let one = all.iter().find(|p| p["pane_id"] == pane.id.as_str())?;
            ("herdr", one["agent_status"].clone())
        }
        _ => return None,
    };
    if status != "blocked" {
        return None;
    }
    let read = match program {
        "herdr" => vec!["pane", "read", &pane.id],
        _ => vec!["read", &pane.id],
    };
    // It waits, also when its screen can't be read.
    let screen = find(program).and_then(|p| said(&p, &read).ok());
    Some(tidy(&screen.unwrap_or_default()))
}

/// The last lines of a screen, without the empty ones and those that only draw.
fn tidy(screen: &str) -> String {
    let says = |l: &&str| l.chars().any(char::is_alphanumeric);
    let lines: Vec<&str> = screen.lines().map(str::trim).filter(says).collect();
    lines[lines.len().saturating_sub(12)..].join("\n")
}

/// The app starts an agent in the person's own shell, with all that it sets up,
/// and leaves them that shell when the agent ends. So does this.
fn in_shell(shell: Option<String>, line: &str) -> Vec<String> {
    let known = |s: &String| {
        let name = s.rsplit('/').next().unwrap_or_default();
        ["sh", "bash", "zsh", "dash", "ksh"].contains(&name)
    };
    let shell = shell.filter(known).unwrap_or("/bin/sh".into());
    let line = format!("{line}; exec \"$0\" -li");
    vec![shell.clone(), "-lic".into(), line, shell]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_is_what_the_screen_says_last() {
        let screen = "\n───────\n Trust this folder?\n\n /src/shop\n\n ❯ No, exit\n   Yes\n\n";
        assert_eq!(
            tidy(screen),
            "Trust this folder?\n/src/shop\n❯ No, exit\nYes"
        );
        let long: String = (0..40).map(|i| format!("line {i}\n")).collect();
        assert!(tidy(&long).starts_with("line 28\n"));
        assert_eq!(tidy(""), "");
    }

    #[test]
    fn a_line_runs_in_the_persons_shell_and_leaves_it_to_them() {
        let all = in_shell(Some("/bin/zsh".into()), "cd /x && claude 'a b'");
        let line = "cd /x && claude 'a b'; exec \"$0\" -li";
        assert_eq!(all, ["/bin/zsh", "-lic", line, "/bin/zsh"]);
        // One that reads other lines than ours isn't asked to.
        for other in [Some("/opt/homebrew/bin/fish".into()), None] {
            assert_eq!(in_shell(other, "claude")[0], "/bin/sh");
        }
    }
}
