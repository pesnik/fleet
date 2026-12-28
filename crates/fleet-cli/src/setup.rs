//! `fleet setup`: introduce Fleet to the agents on this machine, showing each
//! change first; `fleet setup --undo` reverses what it did.
//!
//! - follows the config homes Fleet found (asks);
//! - teaches each agent in use to use Fleet, the way its adapter says
//!   (`teach.rs`), from texts built into this binary, so it works offline;
//! - turns on tab completion in the person's shell (asks);
//! - with --tray, starts the menu bar app at login.
//!
//! It never edits AGENTS.md or CLAUDE.md in anyone's repository:
//! `fleet setup --print agents-md` prints the block for a person to paste.

use crate::confirm;
use crate::teach::{self, Taught, SKILL};
use anyhow::{bail, Context, Result};
use chrono::Utc;
use fleet_core::store::{org_of, HomeStatus, Store};
use fleet_core::{Fit, Host, LimitMode};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub const AGENTS_MD: &str = include_str!("../../../docs/agents-md-snippet.md");

#[derive(Default, Serialize, Deserialize)]
struct Done {
    /// Homes the plugin was installed in.
    plugin_homes: Vec<PathBuf>,
    /// Folders plugins are installed from.
    #[serde(default)]
    plugin_sources: Vec<PathBuf>,
    /// Before 0.4 there was one.
    #[serde(default, skip_serializing)]
    marketplace_dir: Option<PathBuf>,
    /// Skill files written.
    #[serde(default)]
    skills: Vec<PathBuf>,
    autostart: Option<PathBuf>,
    /// The shell file completion was added to.
    #[serde(default)]
    completions: Option<PathBuf>,
}

impl Done {
    fn taught(&self) -> Taught {
        let old = self.marketplace_dir.iter();
        Taught {
            homes: self.plugin_homes.clone(),
            sources: self.plugin_sources.iter().chain(old).cloned().collect(),
            skills: self.skills.clone(),
        }
    }

    fn learn(&mut self, t: Taught) {
        (self.plugin_homes, self.plugin_sources, self.skills) = (t.homes, t.sources, t.skills);
        self.marketplace_dir = None;
    }
}

pub fn data_dir() -> PathBuf {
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

/// Are the agents' instructions from an earlier Fleet? `fleet setup --renew` updates them.
pub fn is_old(store: &Store) -> bool {
    teach::is_old(&crate::registry(store, None), &load_done().taught())
}

fn save_done(d: &Done) -> Result<()> {
    std::fs::create_dir_all(data_dir())?;
    std::fs::write(state_path(), serde_json::to_string_pretty(d)?)?;
    Ok(())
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
    /// Only what an earlier setup wrote.
    pub renew: bool,
    pub undo: bool,
    pub tray: bool,
    pub no_agents: bool,
}

pub fn print(what: &str) -> Result<u8> {
    let text = match what {
        "skill" => SKILL,
        "agents-md" => AGENTS_MD,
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
    // What would change.
    let mut follow = match o.renew {
        true => vec![],
        false => store.home_records(Some(HomeStatus::Proposed))?,
    };
    let reg = crate::registry(&store, None);
    let host = Host::new();
    let mut done = load_done();
    let mut taught = done.taught();
    let teach::Plan {
        mut lessons,
        mut notes,
    } = if o.no_agents {
        teach::Plan {
            lessons: vec![],
            notes: vec![],
        }
    } else {
        let mut homes = store.home_records(Some(HomeStatus::Followed))?;
        homes.extend(follow.iter().cloned());
        teach::plan(&reg, &host, &homes, &data_dir(), &taught.skills)
    };
    if o.renew {
        lessons.retain(|l| l.fit == Fit::Old);
    }
    let autostart = if o.tray {
        match (autostart_path(), tray_bin()) {
            (Some(p), Some(b)) if !p.exists() => Some((p, b)),
            (Some(p), Some(_)) => {
                notes.push(format!(
                    "The menu bar app already starts at login ({}).",
                    p.display()
                ));
                None
            }
            (None, _) => {
                notes.push(
                    "Starting the menu bar app at login is not supported on this system yet."
                        .into(),
                );
                None
            }
            (_, None) => {
                notes.push("fleet-tray is not installed next to fleet.".into());
                None
            }
        }
    } else {
        None
    };

    let completions = crate::completions::target().filter(|t| !o.renew && !t.is_on());

    // Organizations only the person can tell about. It matters once there are two.
    let accounts = crate::accounts(&store, Utc::now())?;
    let used = || accounts.iter().filter(|a| !a.homes_now.is_empty());
    let orgs: BTreeSet<&str> = used().map(|a| org_of(&a.account)).collect();
    let untold: Vec<_> = used()
        .filter(|a| !o.renew && orgs.len() > 1 && a.yours.is_none())
        .collect();
    let untold_names: Vec<&str> = untold.iter().map(|a| a.name.as_str()).collect();

    if o.plan {
        crate::print_json(&json!({
            "who_runs": untold_names,
            "follow_homes": follow.iter().map(|h| json!({"home": h.label, "path": h.path})).collect::<Vec<_>>(),
            "agents": lessons.iter().map(|l| l.to_json()).collect::<Vec<_>>(),
            "autostart": autostart.as_ref().map(|(p, _)| p),
            "completions": completions.as_ref().map(|t| &t.file),
            "notes": notes,
        }));
        return Ok(0);
    }

    println!("Fleet setup\n");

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
            // Change nothing in homes the person chose not to follow.
            lessons.retain(|l| !follow.iter().any(|f| Some(f.id.as_str()) == l.home_id()));
            follow.clear();
        }
    }

    // 2. Whose organizations these are. Not a thing --yes can answer.
    if !untold.is_empty() {
        println!("Accounts in organizations Fleet can't tell who runs:");
        println!("  {}", untold_names.join(", "));
        println!(
            "If they are all yours, your agents won't have to ask about that when work moves."
        );
        if !o.yes && confirm("Do you run all of them yourself, with no other admins?")? {
            for a in &untold {
                store.set_yours(&a.account, true)?;
            }
            println!("  noted\n");
        } else {
            println!("  skipped (later: fleet accounts mine <account>, or --all)\n");
        }
    }

    // 3. The agents.
    if !lessons.is_empty() {
        println!("So that your agents can use Fleet themselves:");
        let mut last = String::new();
        for l in &lessons {
            let head = format!("  {}: {}", l.agents.join(", "), l.about());
            if head != last {
                println!("{head}");
                last = head;
            }
            println!("    {}", l.line());
        }
        if o.yes || confirm("Make these changes?")? {
            for l in &lessons {
                match l.teach(&host, &mut taught) {
                    Ok(()) => println!("  done    {}", l.line()),
                    Err(e) => println!("  FAILED  {}: {e:#}", l.line()),
                }
            }
            done.learn(taught);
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

    for n in &notes {
        println!("Note: {n}");
    }
    if lessons.is_empty() && follow.is_empty() && completions.is_none() && !o.tray {
        println!("Nothing to change: every agent here knows the current Fleet.");
    }
    println!(
        "\nAny other agent that reads Agent Skills (agentskills.io):   fleet setup --print skill\n\
         For a manager agent's AGENTS.md or CLAUDE.md:   fleet setup --print agents-md\n\
         Undo all of this:   fleet setup --undo"
    );
    Ok(0)
}

fn undo(o: &Opts) -> Result<u8> {
    let done = load_done();
    let mut done = done;
    let mut taught = done.taught();
    if taught.homes.is_empty()
        && taught.skills.is_empty()
        && done.autostart.is_none()
        && done.completions.is_none()
    {
        println!("fleet setup has changed nothing here.");
        return Ok(0);
    }
    let store = Store::open_default()?;
    let homes = store.home_records(None)?;
    if o.plan {
        crate::print_json(&json!({
            "remove_plugin_from": taught.homes,
            "remove": taught.skills.iter().chain(&taught.sources).chain(&done.autostart).collect::<Vec<_>>(),
            "remove_completions_from": done.completions,
        }));
        return Ok(0);
    }
    println!("This removes:");
    for p in &taught.homes {
        println!("  the Fleet plugin from {}", p.display());
    }
    let files = taught.skills.iter().chain(&taught.sources);
    for p in files.chain(&done.autostart) {
        println!("  {}", p.display());
    }
    if let Some(p) = &done.completions {
        println!("  tab completion from {}", p.display());
    }
    println!("Followed homes stay followed (fleet homes unfollow <home> to change that).");
    if !o.yes && !confirm("Go ahead?")? {
        return Ok(1);
    }
    taught.undo(&crate::registry(&store, None), &Host::new(), &homes);
    if let Some(p) = &done.autostart {
        std::fs::remove_file(p).ok();
    }
    if let Some(t) =
        crate::completions::target().filter(|t| Some(&t.file) == done.completions.as_ref())
    {
        t.turn_off()?;
    }
    if taught.homes.is_empty() && taught.skills.is_empty() {
        std::fs::remove_file(state_path()).ok();
    } else {
        (done.autostart, done.completions) = (None, None);
        done.learn(taught);
        save_done(&done)?;
    }
    Ok(0)
}
