//! Telling agents that Fleet is there. Each adapter says how its agent learns:
//! a folder it reads skills from, or a plugin system of its own. Nothing here
//! knows any agent by name.

use anyhow::{bail, Context, Result};
use fleet_core::store::HomeRecord;
use fleet_core::{AgentAdapter, Fit, Host, Registry};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const SKILL: &str = include_str!("../../../plugins/fleet/skills/fleet/SKILL.md");

/// One place to put something, for one or more agents.
pub struct Lesson {
    /// Who reads it there: the agents' names.
    pub agents: Vec<&'static str>,
    pub fit: Fit,
    to: To,
}

enum To {
    /// `<dir>/fleet/SKILL.md`
    Skill(PathBuf),
    Plugin {
        adapter: Arc<dyn AgentAdapter>,
        home: HomeRecord,
        source: PathBuf,
    },
}

pub struct Plan {
    pub lessons: Vec<Lesson>,
    pub notes: Vec<String>,
}

fn same(file: &Path, text: &str) -> bool {
    std::fs::read_to_string(file).is_ok_and(|t| t == text)
}

/// Did an earlier Fleet write what the agents read about it? Only looks at files
/// setup wrote, so it is quick; one that somebody removed is not old.
pub fn is_old(reg: &Registry, taught: &Taught) -> bool {
    let skill = |f: &PathBuf| f.exists() && !same(f, SKILL);
    let plugin = |dir: &PathBuf| {
        let of = |a: &Arc<dyn AgentAdapter>| {
            let p = a.plugins().filter(|p| dir.ends_with(p.folder()))?;
            let mut files = p.files(SKILL).into_iter();
            Some(files.any(|(rel, text)| !same(&dir.join(rel), text)))
        };
        dir.exists() && reg.adapters().iter().filter_map(of).any(|old| old)
    };
    taught.skills.iter().any(skill) || taught.sources.iter().any(plugin)
}

/// `ours`: skill files an earlier setup wrote.
fn skill_fit(file: &Path, ours: &[PathBuf]) -> Fit {
    if same(file, SKILL) {
        Fit::Current
    } else if !file.exists() {
        Fit::Missing
    } else if ours.iter().any(|p| p == file) {
        Fit::Old
    } else {
        Fit::Elsewhere
    }
}

/// Every plugin system's answer, by home id. Each takes a second or so to
/// start, so all are asked at once.
fn ask(
    reg: &Registry,
    host: &Host,
    homes: &[HomeRecord],
    data: &Path,
) -> Vec<(String, Result<Fit>)> {
    std::thread::scope(|s| {
        let asked: Vec<_> = homes
            .iter()
            .filter(|h| reg.get(&h.agent).is_some_and(|a| a.plugins().is_some()))
            .map(|h| {
                let ask = move || {
                    let p = reg.get(&h.agent).and_then(|a| a.plugins());
                    let p = p.context("no plugin system")?;
                    p.fit(host, &h.to_home(), &data.join(p.folder()))
                };
                (h.id.clone(), s.spawn(ask))
            })
            .collect();
        let wait = |t: std::thread::ScopedJoinHandle<Result<Fit>>| {
            t.join().unwrap_or_else(|_| Err(anyhow::anyhow!("stopped")))
        };
        asked.into_iter().map(|(id, t)| (id, wait(t))).collect()
    })
}

/// What the agents in these homes have and need.
pub fn plan(
    reg: &Registry,
    host: &Host,
    homes: &[HomeRecord],
    data: &Path,
    ours: &[PathBuf],
) -> Plan {
    let mut lessons: Vec<Lesson> = vec![];
    let mut notes = vec![];
    let fits = ask(reg, host, homes, data);
    for adapter in reg.adapters() {
        let name = adapter.manifest().name;
        for home in homes.iter().filter(|h| h.agent == adapter.manifest().id) {
            let Some(p) = adapter.plugins() else {
                let Some(dir) = adapter.skills_dir(&home.to_home()) else {
                    continue;
                };
                let there = lessons.iter_mut().find(|l| match &l.to {
                    To::Skill(d) => *d == dir,
                    To::Plugin { .. } => false,
                });
                match there {
                    Some(l) if l.agents.contains(&name) => {}
                    Some(l) => l.agents.push(name),
                    None => lessons.push(Lesson {
                        agents: vec![name],
                        fit: skill_fit(&dir.join("fleet/SKILL.md"), ours),
                        to: To::Skill(dir),
                    }),
                }
                continue;
            };
            let source = data.join(p.folder());
            let answer = fits.iter().find(|(id, _)| *id == home.id);
            match answer.map(|(_, r)| r) {
                None => {}
                Some(Ok(fit)) => {
                    // The version may be the same and the text not.
                    let fresh = || {
                        let mut files = p.files(SKILL).into_iter();
                        files.all(|(rel, text)| same(&source.join(rel), text))
                    };
                    let fit = if *fit == Fit::Current && !fresh() {
                        Fit::Old
                    } else {
                        *fit
                    };
                    lessons.push(Lesson {
                        agents: vec![name],
                        fit,
                        to: To::Plugin {
                            adapter: adapter.clone(),
                            home: home.clone(),
                            source,
                        },
                    });
                }
                Some(Err(e)) => notes.push(format!("{name} in {}: {e:#}", home.label)),
            }
        }
    }
    let theirs = lessons.iter().filter(|l| l.fit == Fit::Elsewhere);
    notes.extend(theirs.map(|l| {
        format!(
            "{}: Fleet's {} in {} was added some other way; leaving it.",
            l.agents.join(", "),
            l.kind(),
            l.place()
        )
    }));
    lessons.retain(|l| matches!(l.fit, Fit::Missing | Fit::Old));
    Plan { lessons, notes }
}

impl Lesson {
    fn kind(&self) -> &'static str {
        match self.to {
            To::Skill(_) => "skill",
            To::Plugin { .. } => "plugin",
        }
    }

    fn place(&self) -> String {
        match &self.to {
            To::Skill(d) => d.join("fleet").display().to_string(),
            To::Plugin { home, .. } => home.label.clone(),
        }
    }

    pub fn home_id(&self) -> Option<&str> {
        match &self.to {
            To::Skill(_) => None,
            To::Plugin { home, .. } => Some(&home.id),
        }
    }

    pub fn about(&self) -> &'static str {
        match &self.to {
            To::Skill(_) => "a skill: when and how to use fleet",
            To::Plugin { adapter, .. } => adapter.plugins().map_or("a plugin", |p| p.about()),
        }
    }

    fn action(&self) -> &'static str {
        if self.fit == Fit::Missing {
            "add"
        } else {
            "update"
        }
    }

    pub fn line(&self) -> String {
        format!("{:<7} {}", self.action(), self.place())
    }

    pub fn to_json(&self) -> Value {
        json!({
            "agents": self.agents,
            "kind": self.kind(),
            "where": self.place(),
            "action": self.action(),
        })
    }

    pub fn teach(&self, host: &Host, done: &mut Taught) -> Result<()> {
        match &self.to {
            To::Skill(dir) => {
                let file = dir.join("fleet/SKILL.md");
                write(&file, SKILL)?;
                remember(&mut done.skills, &file);
            }
            To::Plugin {
                adapter,
                home,
                source,
            } => {
                let p = adapter.plugins().context("no plugin system")?;
                for (rel, text) in p.files(SKILL) {
                    write(&source.join(rel), text)?;
                }
                remember(&mut done.sources, source);
                p.add(host, &home.to_home(), source, self.fit)?;
                remember(&mut done.homes, &home.path);
            }
        }
        Ok(())
    }
}

fn write(file: &Path, text: &str) -> Result<()> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(file, text).with_context(|| format!("writing {}", file.display()))
}

fn remember(list: &mut Vec<PathBuf>, p: &Path) {
    if !list.iter().any(|x| x == p) {
        list.push(p.into());
    }
}

/// What was added, for undo.
#[derive(Default)]
pub struct Taught {
    /// Homes with the plugin.
    pub homes: Vec<PathBuf>,
    /// Folders plugins are installed from.
    pub sources: Vec<PathBuf>,
    /// Skill files.
    pub skills: Vec<PathBuf>,
}

impl Taught {
    /// Take it all back; what couldn't be removed stays listed.
    pub fn undo(&mut self, reg: &Registry, host: &Host, known: &[HomeRecord]) {
        self.homes.retain(|path| {
            let off = || -> Result<()> {
                let Some(h) = known.iter().find(|h| &h.path == path) else {
                    return Ok(()); // gone from Fleet's list: nothing to call
                };
                match reg.get(&h.agent).and_then(|a| a.plugins()) {
                    Some(p) => p.remove(host, &h.to_home()),
                    None => bail!("its agent has no plugin system"),
                }
            };
            let r = off();
            match &r {
                Ok(()) => println!("  {:<24} removed", path.display()),
                Err(e) => println!("  {}: {e:#}", path.display()),
            }
            r.is_err()
        });
        self.skills.retain(|f| {
            // Only the file we wrote, then its folder if that leaves it empty.
            let gone = !f.exists() || std::fs::remove_file(f).is_ok();
            if let Some(d) = f.parent() {
                let _ = std::fs::remove_dir(d);
            }
            !gone
        });
        if self.homes.is_empty() {
            self.sources
                .retain(|d| d.exists() && std::fs::remove_dir_all(d).is_err());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_skill_names_no_agent() {
        assert!(SKILL.starts_with("---\nname: fleet\ndescription: "));
        let store = fleet_core::store::Store::open_in_memory().unwrap();
        let text = SKILL.to_lowercase();
        for a in crate::registry(&store, None).adapters() {
            let m = a.manifest();
            for n in [m.short().to_string(), m.name.to_lowercase()] {
                assert!(!text.contains(&n), "the skill mentions {n}");
            }
        }
    }

    #[test]
    fn every_agent_can_learn_about_fleet() {
        let store = fleet_core::store::Store::open_in_memory().unwrap();
        for a in crate::registry(&store, None).adapters() {
            let m = a.manifest();
            let d = tempfile::tempdir().unwrap();
            // Some agents insist on their folder's name.
            let dir = d.path().join(m.short());
            std::fs::create_dir(&dir).unwrap();
            let host = Host::with_home(d.path());
            let h = a.home_at(&host, &dir, "user").unwrap();
            let can = a.plugins().is_some() || a.skills_dir(&h).is_some();
            assert!(can, "{} has no way to learn", m.name);
        }
    }

    #[test]
    fn notices_what_an_earlier_fleet_wrote() {
        let store = fleet_core::store::Store::open_in_memory().unwrap();
        let reg = crate::registry(&store, None);
        let d = tempfile::tempdir().unwrap();
        let skill = d.path().join("fleet/SKILL.md");
        let all = reg.adapters();
        let host = all.iter().find_map(|a| a.plugins()).unwrap();
        let source = d.path().join(host.folder());
        let t = Taught {
            skills: vec![skill.clone()],
            sources: vec![source.clone()],
            ..Taught::default()
        };
        assert!(!is_old(&reg, &t), "nothing there");
        write(&skill, SKILL).unwrap();
        for (rel, text) in host.files(SKILL) {
            write(&source.join(rel), text).unwrap();
        }
        assert!(!is_old(&reg, &t), "all of it is this one's");
        write(&skill, "before").unwrap();
        assert!(is_old(&reg, &t));
        std::fs::remove_file(&skill).unwrap();
        assert!(!is_old(&reg, &t));
        write(&source.join(host.files(SKILL)[0].0), "before").unwrap();
        assert!(is_old(&reg, &t));
    }

    #[test]
    fn leaves_a_skill_it_did_not_write() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("fleet/SKILL.md");
        assert_eq!(skill_fit(&f, &[]), Fit::Missing);
        write(&f, "another version").unwrap();
        assert_eq!(skill_fit(&f, &[]), Fit::Elsewhere);
        assert_eq!(skill_fit(&f, std::slice::from_ref(&f)), Fit::Old);
        write(&f, SKILL).unwrap();
        assert_eq!(skill_fit(&f, &[]), Fit::Current);
        let mut t = Taught {
            skills: vec![f.clone()],
            ..Taught::default()
        };
        t.undo(&Registry::new(), &Host::new(), &[]);
        assert!(!f.parent().unwrap().exists() && t.skills.is_empty());
    }
}
