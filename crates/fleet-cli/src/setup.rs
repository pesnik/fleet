//! `fleet setup`: wire Fleet into the agents on this machine, showing each
//! change first; `fleet setup --undo` reverses what it did.
//!
//! - follows the config homes Fleet found (asks);
//! - adds the Fleet plugin (a skill and two quiet hooks) to Claude Code in each
//!   followed Claude home, from a copy Fleet writes next to its database, so
//!   it works offline and always matches this binary;
//! - turns on tab completion in the person's shell (asks);
//! - with --tray, starts the menu bar app at login.
//!
//! It never edits AGENTS.md or CLAUDE.md in anyone's repository:
//! `fleet setup --print agents-md` prints the block for a person to paste.

use crate::confirm;
use anyhow::{bail, Context, Result};
use fleet_core::store::{HomeRecord, HomeStatus, Store};
use fleet_core::LimitMode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const MARKETPLACE: &str = include_str!("../../../.claude-plugin/marketplace.json");
pub const PLUGIN: &str = include_str!("../../../plugins/fleet/.claude-plugin/plugin.json");
pub const HOOKS: &str = include_str!("../../../plugins/fleet/hooks/hooks.json");
pub const SKILL: &str = include_str!("../../../plugins/fleet/skills/fleet/SKILL.md");
pub const AGENTS_MD: &str = include_str!("../../../docs/agents-md-snippet.md");

const PLUGIN_ID: &str = "fleet@fleet";

#[derive(Default, Serialize, Deserialize)]
struct Done {
    /// Paths of the homes the plugin was installed in.
    plugin_homes: Vec<PathBuf>,
    marketplace_dir: Option<PathBuf>,
    autostart: Option<PathBuf>,
    /// The shell file completion was added to.
    #[serde(default)]
    completions: Option<PathBuf>,
}

fn data_dir() -> PathBuf {
    fleet_core::store::default_db_path()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn state_path() -> PathBuf {
    data_dir().join("setup.json")
}

fn load_done() -> Done {
    std::fs::read_to_string(state_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_done(d: &Done) -> Result<()> {
    std::fs::create_dir_all(data_dir())?;
    std::fs::write(state_path(), serde_json::to_string_pretty(d)?)?;
    Ok(())
}

/// Write the marketplace and plugin Fleet ships with into `dir`.
fn write_plugin(dir: &Path) -> Result<()> {
    let files = [
        (".claude-plugin/marketplace.json", MARKETPLACE),
        ("plugins/fleet/.claude-plugin/plugin.json", PLUGIN),
        ("plugins/fleet/hooks/hooks.json", HOOKS),
        ("plugins/fleet/skills/fleet/SKILL.md", SKILL),
    ];
    for (rel, text) in files {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap())?;
        std::fs::write(&p, text)?;
    }
    Ok(())
}

fn plugin_version() -> String {
    serde_json::from_str::<Value>(PLUGIN)
        .ok()
        .and_then(|v| v["version"].as_str().map(String::from))
        .unwrap_or_default()
}

/// Run `claude <args>` in a home; (success, stdout+stderr).
fn claude_in(home: &HomeRecord, args: &[&str]) -> Result<(bool, String)> {
    use fleet_core::AgentAdapter;
    let spec = fleet_claude::ClaudeCode::new().launch_command(
        &home.to_home(),
        &args.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
    );
    let mut cmd = Command::new(&spec.program);
    cmd.args(&spec.args);
    for (k, v) in &spec.env {
        match v {
            Some(v) => cmd.env(k, v),
            None => cmd.env_remove(k),
        };
    }
    let out = cmd
        .stdin(std::process::Stdio::null())
        .output()
        .with_context(|| format!("starting {}", spec.program))?;
    let mut text = String::from_utf8_lossy(&out.stdout).to_string();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok((out.status.success(), text))
}

#[derive(Debug, PartialEq)]
enum PluginState {
    Missing,
    /// Installed from Fleet's own copy, at this version.
    Current,
    /// Installed from Fleet's own copy, another version.
    Old(String),
    /// Installed from somewhere else (e.g. the GitHub marketplace): leave it.
    Elsewhere,
}

fn plugin_state(home: &HomeRecord, dir: &Path) -> Result<PluginState> {
    let (ok, out) = claude_in(home, &["plugin", "list", "--json"])?;
    if !ok {
        bail!(
            "`claude plugin list` failed in {}: {}",
            home.label,
            out.trim()
        );
    }
    let list: Value = serde_json::from_str(out.trim()).unwrap_or(Value::Null);
    let Some(p) = list
        .as_array()
        .and_then(|a| a.iter().find(|p| p["id"] == PLUGIN_ID))
    else {
        return Ok(PluginState::Missing);
    };
    let from = p["readFromFolder"].as_str().map(PathBuf::from);
    if from.as_deref().is_some_and(|f| f.starts_with(dir)) {
        let v = p["version"].as_str().unwrap_or("").to_string();
        Ok(if v == plugin_version() {
            PluginState::Current
        } else {
            PluginState::Old(v)
        })
    } else {
        Ok(PluginState::Elsewhere)
    }
}

fn autostart_path() -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    if cfg!(target_os = "macos") {
        Some(home.join("Library/LaunchAgents/io.github.pesnik.fleet-tray.plist"))
    } else if cfg!(target_os = "linux") {
        Some(dirs::config_dir()?.join("autostart/fleet-tray.desktop"))
    } else {
        None
    }
}

fn tray_bin() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let name = if cfg!(windows) {
        "fleet-tray.exe"
    } else {
        "fleet-tray"
    };
    let p = exe.parent()?.join(name);
    p.exists().then_some(p)
}

fn autostart_text(bin: &Path) -> String {
    let b = bin.to_string_lossy();
    if cfg!(target_os = "macos") {
        let b = b.replace('&', "&amp;").replace('<', "&lt;");
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>io.github.pesnik.fleet-tray</string>
  <key>ProgramArguments</key><array><string>{b}</string></array>
  <key>RunAtLoad</key><true/>
  <key>ProcessType</key><string>Interactive</string>
</dict>
</plist>
"#
        )
    } else {
        format!(
            "[Desktop Entry]\nType=Application\nName=Fleet\nComment=Coding-agent accounts in the tray\nExec=\"{b}\"\nX-GNOME-Autostart-enabled=true\n"
        )
    }
}

/// `fleet autostart [on|off]`: start the menu bar app at login, or stop
/// doing so, without the rest of setup. The Settings page uses it; a click
/// there is the person's yes. Recorded like setup's own step, so
/// `fleet setup --undo` removes it too.
pub fn autostart(action: Option<&str>, json_out: bool) -> Result<u8> {
    let path = autostart_path();
    let bin = tray_bin();
    match (action, &path) {
        (Some("on"), Some(p)) => {
            let Some(bin) = &bin else {
                bail!("fleet-tray is not installed next to fleet");
            };
            std::fs::create_dir_all(p.parent().context("autostart folder")?)?;
            std::fs::write(p, autostart_text(bin))?;
            let mut done = load_done();
            done.autostart = Some(p.clone());
            save_done(&done)?;
        }
        (Some("off"), Some(p)) => {
            if p.exists() {
                std::fs::remove_file(p)?;
            }
            let mut done = load_done();
            if done.autostart.take().is_some() {
                save_done(&done)?;
            }
        }
        (Some(_), None) => bail!("starting at login isn't supported on this system yet"),
        _ => {}
    }
    let on = path.as_ref().is_some_and(|p| p.exists());
    if json_out {
        crate::print_json(&json!({"supported": path.is_some(), "on": on, "path": path}));
    } else if path.is_none() {
        println!("Starting at login isn't supported on this system yet.");
    } else {
        println!(
            "The menu bar app {} at login.",
            if on { "starts" } else { "doesn't start" }
        );
    }
    Ok(0)
}

pub struct Opts {
    pub yes: bool,
    pub plan: bool,
    pub undo: bool,
    pub tray: bool,
    pub no_plugin: bool,
}

pub fn print(what: &str) -> Result<u8> {
    let text = match what {
        "skill" => SKILL,
        "agents-md" => AGENTS_MD,
        "hooks" => HOOKS,
        _ => bail!("unknown: {what}"),
    };
    print!("{text}");
    Ok(0)
}

pub fn run(o: &Opts) -> Result<u8> {
    if o.undo {
        return undo(o);
    }
    let store = Store::open_default()?;
    crate::run_sync(&store, LimitMode::Cached, false)?;
    let dir = data_dir().join("claude-plugin");
    let proposed = store.home_records(Some(HomeStatus::Proposed))?;
    let has_claude = Command::new("claude")
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .output()
        .is_ok_and(|o| o.status.success());

    // What would change.
    let mut follow: Vec<HomeRecord> = proposed;
    let claude_homes = |store: &Store, extra: &[HomeRecord]| -> Result<Vec<HomeRecord>> {
        let mut v: Vec<HomeRecord> = store
            .home_records(Some(HomeStatus::Followed))?
            .into_iter()
            .chain(extra.iter().cloned())
            .filter(|h| h.agent == fleet_claude::ID)
            .collect();
        v.dedup_by(|a, b| a.id == b.id);
        Ok(v)
    };
    let mut plugin_todo: Vec<(HomeRecord, PluginState)> = Vec::new();
    let mut plugin_notes: Vec<String> = Vec::new();
    if !o.no_plugin {
        if !has_claude {
            plugin_notes.push("Claude Code (`claude`) is not on PATH: no plugin to add.".into());
        } else {
            for h in claude_homes(&store, &follow)? {
                match plugin_state(&h, &dir) {
                    Ok(PluginState::Current) => {}
                    Ok(PluginState::Elsewhere) => plugin_notes.push(format!(
                        "{}: the Fleet plugin is installed from another marketplace; leaving it.",
                        h.label
                    )),
                    Ok(s) => plugin_todo.push((h, s)),
                    Err(e) => plugin_notes.push(format!("{}: {e}", h.label)),
                }
            }
        }
    }
    let autostart = if o.tray {
        match (autostart_path(), tray_bin()) {
            (Some(p), Some(b)) if !p.exists() => Some((p, b)),
            (Some(p), Some(_)) => {
                plugin_notes.push(format!(
                    "The menu bar app already starts at login ({}).",
                    p.display()
                ));
                None
            }
            (None, _) => {
                plugin_notes.push(
                    "Starting the menu bar app at login is not supported on this system yet."
                        .into(),
                );
                None
            }
            (_, None) => {
                plugin_notes.push("fleet-tray is not installed next to fleet.".into());
                None
            }
        }
    } else {
        None
    };

    let completions = crate::completions::target().filter(|t| !t.is_on());

    if o.plan {
        crate::print_json(&json!({
            "follow_homes": follow.iter().map(|h| json!({"home": h.label, "path": h.path})).collect::<Vec<_>>(),
            "plugin": plugin_todo.iter().map(|(h, s)| json!({
                "home": h.label,
                "action": if *s == PluginState::Missing { "install" } else { "update" },
            })).collect::<Vec<_>>(),
            "plugin_source": dir,
            "autostart": autostart.as_ref().map(|(p, _)| p),
            "completions": completions.as_ref().map(|t| &t.file),
            "notes": plugin_notes,
        }));
        return Ok(0);
    }

    println!("Fleet setup\n");
    let mut done = load_done();

    // 1. Homes.
    if !follow.is_empty() {
        println!("Config homes found, not followed yet:");
        for h in &follow {
            println!("  {:<20} {}", h.label, h.path.display());
        }
        if o.yes || confirm("Follow these homes?")? {
            for h in &follow {
                store.set_home_status(&h.id, HomeStatus::Followed)?;
            }
            println!(
                "  following {} home{}\n",
                follow.len(),
                if follow.len() == 1 { "" } else { "s" }
            );
            crate::run_sync(&store, LimitMode::Cached, false)?;
        } else {
            println!("  skipped (later: fleet homes adopt <home>)\n");
            // Don't install into homes the person chose not to follow.
            plugin_todo.retain(|(h, _)| !follow.iter().any(|f| f.id == h.id));
            follow.clear();
        }
    }

    // 2. Claude Code plugin.
    if !plugin_todo.is_empty() {
        println!("Claude Code plugin (a skill telling agents how to use fleet, a hook that adds");
        println!("one line of context when an account is near a limit, and a desktop notification");
        println!("naming the account with room when a turn stops at one). Homes:");
        for (h, s) in &plugin_todo {
            let what = match s {
                PluginState::Old(v) => format!("update from {v}"),
                _ => "install".into(),
            };
            println!("  {:<20} {what}", h.label);
        }
        if o.yes || confirm("Add the Fleet plugin to Claude Code in these homes?")? {
            write_plugin(&dir)?;
            let dir_s = dir.to_string_lossy().to_string();
            for (h, s) in &plugin_todo {
                let steps: Vec<Vec<&str>> = match s {
                    PluginState::Missing => vec![
                        vec!["plugin", "marketplace", "add", &dir_s, "--scope", "user"],
                        vec!["plugin", "install", PLUGIN_ID, "--scope", "user", "-y"],
                    ],
                    _ => vec![
                        vec!["plugin", "marketplace", "update", "fleet"],
                        vec!["plugin", "update", PLUGIN_ID, "--scope", "user", "-y"],
                    ],
                };
                let mut ok = true;
                for args in steps {
                    let (good, out) = claude_in(h, &args)?;
                    // Adding a marketplace that is already there is fine.
                    if !good && !out.contains("already") {
                        println!(
                            "  {}: claude {} failed: {}",
                            h.label,
                            args.join(" "),
                            out.trim()
                        );
                        ok = false;
                        break;
                    }
                }
                if ok {
                    println!("  {:<20} done", h.label);
                    if !done.plugin_homes.contains(&h.path) {
                        done.plugin_homes.push(h.path.clone());
                    }
                }
            }
            done.marketplace_dir = Some(dir.clone());
            save_done(&done)?;
            println!("  Sessions started from now on use it; running ones need a restart.\n");
        } else {
            println!("  skipped\n");
        }
    }

    // 3. Tab completion.
    if let Some(t) = &completions {
        t.show();
        if o.yes || confirm("Add it?")? {
            t.turn_on()?;
            done.completions = Some(t.file.clone());
            save_done(&done)?;
            println!("  done: it works in new terminals\n");
        } else {
            println!("  skipped (later: fleet completions)\n");
        }
    }

    // 4. Menu bar app at login.
    if let Some((path, bin)) = autostart {
        println!("Start the menu bar app at login: {}", path.display());
        if o.yes || confirm("Add it?")? {
            std::fs::create_dir_all(path.parent().unwrap())?;
            std::fs::write(&path, autostart_text(&bin))?;
            done.autostart = Some(path);
            save_done(&done)?;
            println!("  done: it starts at your next login\n");
        } else {
            println!("  skipped\n");
        }
    }

    for n in &plugin_notes {
        println!("Note: {n}");
    }
    if plugin_todo.is_empty() && follow.is_empty() && completions.is_none() && !o.tray {
        println!("Nothing to change: every followed Claude home has the current plugin.");
    }
    println!(
        "\nOther agents (Codex, Gemini CLI, OpenCode, Cursor, …) read the same skill:\n  \
         npx skills add pesnik/fleet -g      or      fleet setup --print skill\n\
         For a manager agent's AGENTS.md or CLAUDE.md:   fleet setup --print agents-md\n\
         Undo all of this:   fleet setup --undo"
    );
    Ok(0)
}

fn undo(o: &Opts) -> Result<u8> {
    let done = load_done();
    if done.plugin_homes.is_empty()
        && done.autostart.is_none()
        && done.marketplace_dir.is_none()
        && done.completions.is_none()
    {
        println!("fleet setup has changed nothing here.");
        return Ok(0);
    }
    let store = Store::open_default()?;
    let homes = store.home_records(None)?;
    if o.plan {
        crate::print_json(&json!({
            "remove_plugin_from": done.plugin_homes,
            "remove": [done.autostart, done.marketplace_dir],
            "remove_completions_from": done.completions,
        }));
        return Ok(0);
    }
    println!("This removes:");
    for p in &done.plugin_homes {
        println!("  the Fleet plugin from Claude Code in {}", p.display());
    }
    if let Some(p) = &done.autostart {
        println!("  {}", p.display());
    }
    if let Some(p) = &done.marketplace_dir {
        println!("  {}", p.display());
    }
    if let Some(p) = &done.completions {
        println!("  tab completion from {}", p.display());
    }
    println!("Followed homes stay followed (fleet homes unfollow <home> to change that).");
    if !o.yes && !confirm("Go ahead?")? {
        return Ok(1);
    }
    let mut left = Done::default();
    for p in &done.plugin_homes {
        let Some(h) = homes.iter().find(|h| &h.path == p) else {
            println!("  {}: no longer a known home; skipped", p.display());
            continue;
        };
        let (a, out_a) = claude_in(
            h,
            &["plugin", "uninstall", PLUGIN_ID, "--scope", "user", "-y"],
        )?;
        let (b, out_b) = claude_in(h, &["plugin", "marketplace", "remove", "fleet"])?;
        if (a || out_a.contains("not installed") || out_a.contains("not found"))
            && (b || out_b.contains("not found"))
        {
            println!("  {:<20} removed", h.label);
        } else {
            println!("  {}: {}{}", h.label, out_a.trim(), out_b.trim());
            left.plugin_homes.push(p.clone());
        }
    }
    if let Some(p) = &done.autostart {
        std::fs::remove_file(p).ok();
    }
    if let Some(t) =
        crate::completions::target().filter(|t| Some(&t.file) == done.completions.as_ref())
    {
        t.turn_off()?;
    }
    if left.plugin_homes.is_empty() {
        if let Some(d) = &done.marketplace_dir {
            std::fs::remove_dir_all(d).ok();
        }
        std::fs::remove_file(state_path()).ok();
    } else {
        left.marketplace_dir = done.marketplace_dir;
        save_done(&left)?;
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_plugin_matches_this_build() {
        assert_eq!(plugin_version(), env!("CARGO_PKG_VERSION"));
        let m: Value = serde_json::from_str(MARKETPLACE).unwrap();
        assert_eq!(m["plugins"][0]["name"], "fleet");
        let h: Value = serde_json::from_str(HOOKS).unwrap();
        assert!(h["hooks"]["StopFailure"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .contains("fleet hook stop-failure"));
        assert!(SKILL.starts_with("---\nname: fleet\ndescription: "));
    }

    #[test]
    fn writes_a_marketplace_claude_code_can_read() {
        let d = tempfile::tempdir().unwrap();
        write_plugin(d.path()).unwrap();
        assert!(d.path().join(".claude-plugin/marketplace.json").exists());
        assert!(d
            .path()
            .join("plugins/fleet/skills/fleet/SKILL.md")
            .exists());
    }
}
