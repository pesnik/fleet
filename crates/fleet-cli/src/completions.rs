//! Tab completion. The shell asks `fleet` itself, so it offers what is true
//! now: accounts with the room they have, folders, recent sessions by title.
//! It reads Fleet's database only: no agent runs, and nothing is changed.

use anyhow::{bail, Context, Result};
use clap_complete::engine::CompletionCandidate;
use clap_complete::env::Shells;
use fleet_core::pick::Verdict;
use fleet_core::store::{default_db_path, HomeRecord, HomeStatus, Store};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

// ------------------------------------------------------------------ values

static FOR_BASH: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// When a shell asks for completions, answer it and stop.
pub fn answer_shell(command: fn() -> clap::Command) {
    // Remembered here: the library clears the variable before it asks us.
    let _ = FOR_BASH.set(std::env::var("COMPLETE").is_ok_and(|s| s == "bash"));
    clap_complete::CompleteEnv::with_factory(command).complete();
}

/// Nothing at all before Fleet has been used: completing must not create files.
fn store() -> Option<Store> {
    default_db_path().exists().then(Store::open_default)?.ok()
}

fn offer(value: &str, help: String, typed: &OsStr) -> Option<CompletionCandidate> {
    let mut value = value.to_string();
    // bash puts the text on the line as it is; other shells quote it.
    if FOR_BASH.get() == Some(&true) {
        value = value.replace(' ', "\\ ");
    }
    let typed = typed.to_string_lossy().to_lowercase();
    let fits = value.to_lowercase().starts_with(&typed);
    fits.then(|| CompletionCandidate::new(value).help(Some(help.into())))
}

/// Accounts, best to use first; folders once the text looks like one.
pub fn targets(typed: &OsStr) -> Vec<CompletionCandidate> {
    if typed.to_string_lossy().starts_with('.') {
        return homes(typed, |h| h.status == HomeStatus::Followed);
    }
    accounts_where(typed, |v| v != Verdict::NotSignedIn)
}

/// Projects by name, the latest first.
pub fn projects(typed: &OsStr) -> Vec<CompletionCandidate> {
    let list = store().and_then(|s| crate::work::projects(&s).ok());
    let on = |m: &Option<String>| m.clone().unwrap_or_else(|| "this computer".into());
    let list = list.unwrap_or_default().into_iter();
    list.filter_map(|p| {
        let places: Vec<String> = p.machines.iter().map(on).collect();
        offer(&p.name, places.join(", "), typed)
    })
    .collect()
}

pub fn accounts(typed: &OsStr) -> Vec<CompletionCandidate> {
    accounts_where(typed, |_| true)
}

fn accounts_where(typed: &OsStr, keep: fn(Verdict) -> bool) -> Vec<CompletionCandidate> {
    let picks = store().and_then(|s| crate::picks(&s, None).ok());
    let picks = picks.unwrap_or_default().into_iter();
    picks
        .filter(|p| keep(p.verdict))
        .filter_map(|p| offer(&p.name, p.reason, typed))
        .collect()
}

pub fn brains(typed: &OsStr) -> Vec<CompletionCandidate> {
    let all = fleet_brain::Brains::load(&crate::setup::data_dir()).unwrap_or_default();
    let all = all.providers.into_iter();
    all.filter_map(|p| offer(&p.name, format!("{} at {}", p.model, p.host()), typed))
        .collect()
}

pub fn any_home(typed: &OsStr) -> Vec<CompletionCandidate> {
    homes(typed, |_| true)
}

pub fn new_homes(typed: &OsStr) -> Vec<CompletionCandidate> {
    homes(typed, |h| h.status != HomeStatus::Followed)
}

fn homes(typed: &OsStr, keep: fn(&HomeRecord) -> bool) -> Vec<CompletionCandidate> {
    let all = store().and_then(|s| s.home_records(None).ok());
    all.unwrap_or_default()
        .into_iter()
        .filter(keep)
        .filter_map(|h| offer(&h.label, h.path.display().to_string(), typed))
        .collect()
}

pub fn sessions(typed: &OsStr) -> Vec<CompletionCandidate> {
    let Some(store) = store() else {
        return vec![];
    };
    let registry = crate::registry(&store, None);
    let host = fleet_core::Host::new();
    let homes = store.home_records(None).unwrap_or_default();
    let title = |agent: &str, id: &str, home: &str| {
        let home = homes.iter().find(|h| h.id == home)?.to_home();
        let t = registry.get(agent)?.session_title(&host, &home, id)?;
        Some(short_title(&t))
    };
    let typed_id = typed.to_string_lossy().to_lowercase();
    let recent = store.latest_sessions(25).unwrap_or_default().into_iter();
    recent
        .filter(|(_, id, _)| id.starts_with(&typed_id))
        .filter_map(|(agent, id, home)| {
            let title = title(&agent, &id, &home).unwrap_or_else(|| "untitled".into());
            // More typed than the short form has: complete the whole id.
            let short: String = id.chars().take(8).collect();
            let value = if typed_id.len() > 8 { &id } else { &short };
            offer(value, title, typed)
        })
        .collect()
}

/// One short line. A title that starts with a path shows its file's name.
fn short_title(t: &str) -> String {
    let t = t.lines().next().unwrap_or("").trim();
    let t = match t.split_once(' ') {
        _ if !t.starts_with('/') => t.to_string(),
        Some((path, rest)) => format!("{} {rest}", path.rsplit('/').next().unwrap_or(path)),
        None => t.rsplit('/').next().unwrap_or(t).to_string(),
    };
    if t.chars().count() > 60 {
        t.chars().take(59).chain("…".chars()).collect()
    } else {
        t
    }
}

pub fn machines(typed: &OsStr) -> Vec<CompletionCandidate> {
    let all = store().and_then(|s| s.machines().ok()).unwrap_or_default();
    all.into_iter()
        .filter_map(|m| offer(&m.name, m.way.reach, typed))
        .collect()
}

/// Sessions running now, here and on other machines.
pub fn running(typed: &OsStr) -> Vec<CompletionCandidate> {
    let all = store().and_then(|s| crate::machines::sessions(&s, true, false).ok());
    let all = all.unwrap_or_default().into_iter();
    all.filter_map(|s| {
        let id: String = s.session.session_id.chars().take(8).collect();
        let title = short_title(&fleet_core::stuck::title(&s));
        let on = s.machine.map_or(String::new(), |m| format!(" on {m}"));
        offer(&id, format!("{title}{on}"), typed)
    })
    .collect()
}

pub fn agents(typed: &OsStr) -> Vec<CompletionCandidate> {
    let Some(store) = store() else {
        return vec![];
    };
    let all = crate::registry(&store, None);
    let all = all.adapters().iter().map(|a| a.manifest());
    all.filter_map(|m| offer(m.short(), m.name.into(), typed))
        .collect()
}

pub fn since(typed: &OsStr) -> Vec<CompletionCandidate> {
    [
        ("1d", "a day"),
        ("7d", "a week"),
        ("30d", "a month"),
        ("90d", "three months"),
    ]
    .into_iter()
    .filter_map(|(v, name)| offer(v, name.into(), typed))
    .collect()
}

// ------------------------------------------------------------ turning it on

const START: &str = "# >>> fleet completions >>>";
const END: &str = "# <<< fleet completions <<<";

/// Where a shell reads it from, and what goes there.
pub struct Target {
    pub shell: &'static str,
    pub file: PathBuf,
    text: &'static str,
}

/// For the person's login shell, if Fleet knows it.
pub fn target() -> Option<Target> {
    let shell = std::env::var_os("SHELL")?;
    let home = dirs::home_dir()?;
    let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty());
    Some(match Path::new(&shell).file_name()?.to_str()? {
        "zsh" => Target {
            shell: "zsh",
            file: env("ZDOTDIR").map_or(home, PathBuf::from).join(".zshrc"),
            text: "(( $+functions[compdef] )) || { autoload -Uz compinit && compinit }\n\
                   command -v fleet >/dev/null && source <(COMPLETE=zsh fleet)",
        },
        "bash" => Target {
            shell: "bash",
            // Terminals on macOS start login shells, which skip .bashrc.
            file: home.join(if cfg!(target_os = "macos") {
                ".bash_profile"
            } else {
                ".bashrc"
            }),
            text: "command -v fleet >/dev/null && source <(COMPLETE=bash fleet)",
        },
        "fish" => Target {
            shell: "fish",
            file: env("XDG_CONFIG_HOME")
                .map_or(home.join(".config"), PathBuf::from)
                .join("fish/completions/fleet.fish"),
            text: "COMPLETE=fish fleet | source",
        },
        _ => return None,
    })
}

/// `text` without Fleet's block.
fn without(text: &str) -> String {
    let (Some(a), Some(b)) = (text.find(START), text.find(END)) else {
        return text.into();
    };
    if b < a {
        return text.into();
    }
    let before = text[..a].trim_end_matches('\n');
    let after = text[b + END.len()..].trim_start_matches('\n');
    match (before.is_empty(), after.is_empty()) {
        (true, _) => after.into(),
        (false, true) => format!("{before}\n"),
        (false, false) => format!("{before}\n\n{after}"),
    }
}

impl Target {
    fn now(&self) -> Result<String> {
        match std::fs::read_to_string(&self.file) {
            Ok(t) => Ok(t),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
            Err(e) => Err(e).with_context(|| format!("reading {}", self.file.display())),
        }
    }

    fn block(&self) -> String {
        format!("{START}\n{}\n{END}\n", self.text)
    }

    pub fn is_on(&self) -> bool {
        self.now().is_ok_and(|t| t.contains(&self.block()))
    }

    pub fn show(&self) {
        println!(
            "Tab completion for {}: adds to {}",
            self.shell,
            self.file.display()
        );
        for l in self.text.lines() {
            println!("  {l}");
        }
    }

    pub fn turn_on(&self) -> Result<()> {
        let mut t = without(&self.now()?);
        if !t.is_empty() {
            t = format!("{}\n\n", t.trim_end_matches('\n'));
        }
        if let Some(d) = self.file.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(&self.file, t + &self.block())
            .with_context(|| format!("writing {}", self.file.display()))
    }

    pub fn turn_off(&self) -> Result<()> {
        let now = self.now()?;
        let rest = without(&now);
        if rest == now {
            return Ok(());
        }
        if rest.trim().is_empty() && self.shell == "fish" {
            return Ok(std::fs::remove_file(&self.file)?); // the file was ours
        }
        Ok(std::fs::write(&self.file, rest)?)
    }
}

pub fn run(shell: Option<&str>, remove: bool, yes: bool) -> Result<u8> {
    if let Some(name) = shell {
        let all = Shells::builtins();
        let s = all.completer(name).context("unknown shell")?;
        s.write_registration(
            "COMPLETE",
            "fleet",
            "fleet",
            "fleet",
            &mut std::io::stdout(),
        )?;
        return Ok(0);
    }
    let Some(t) = target() else {
        bail!(
            "Fleet can't tell which shell you use. `fleet completions <shell>` prints the script \
             for bash, elvish, fish, powershell or zsh."
        );
    };
    if remove {
        t.turn_off()?;
        println!("Removed from {}.", t.file.display());
        return Ok(0);
    }
    if t.is_on() {
        println!("Already on, in {}.", t.file.display());
        return Ok(0);
    }
    t.show();
    if !yes && !crate::confirm("Add it?")? {
        return Ok(1);
    }
    t.turn_on()?;
    println!("Done. Open a new terminal, then try: fleet run <Tab>");
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_fit_on_a_line() {
        assert_eq!(short_title("Fix the upload\nplease"), "Fix the upload");
        assert_eq!(short_title("/a/b/brief.md read this"), "brief.md read this");
        assert_eq!(short_title(&"x".repeat(80)).chars().count(), 60);
    }

    #[test]
    fn leaves_the_rest_of_the_file_as_it_was() {
        let d = tempfile::tempdir().unwrap();
        let t = Target {
            shell: "zsh",
            file: d.path().join(".zshrc"),
            text: "echo hi",
        };
        let mine = "alias a=b\n\nexport X=1\n";
        std::fs::write(&t.file, mine).unwrap();
        assert!(!t.is_on());
        t.turn_on().unwrap();
        t.turn_on().unwrap(); // twice is once
        let now = t.now().unwrap();
        assert!(t.is_on() && now.starts_with(mine));
        assert_eq!(now.matches(START).count(), 1);
        // Something added after it stays too.
        std::fs::write(&t.file, format!("{now}alias c=d\n")).unwrap();
        t.turn_off().unwrap();
        assert_eq!(t.now().unwrap(), format!("{mine}\nalias c=d\n"));
        t.turn_off().unwrap();
    }
}
