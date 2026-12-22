//! Which project a folder belongs to, the same on every computer.
//!
//! A project is a git repository with its worktrees and its copies elsewhere.
//! Fleet reads git's own files and never runs git, which could run things a
//! repository asks for.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    /// The same for all of its folders on all computers; set by [`Projects`].
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub key: String,
    /// What its main folder is called.
    pub name: String,
    /// The main folder; worktrees are beside or inside it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub root: String,
    /// Where it is pushed and fetched, as `host/owner/name`, `origin` first.
    /// Never a user name or a password.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remotes: Vec<String>,
    /// Only the folder's name says so: that computer's Fleet is too old to tell.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub guessed: bool,
}

/// A folder with a project's files that an agent has worked in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Checkout {
    pub project: Project,
    pub folder: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The agent that worked there last, and when.
    pub agent: String,
    pub last_used: DateTime<Utc>,
}

/// A remote's address as `host/owner/name`. None for a folder on disk.
pub fn remote_id(url: &str) -> Option<String> {
    let url = url.trim();
    let (host, path) = match url.split_once("://") {
        Some(("file", _)) => return None,
        Some((_, rest)) => rest.split_once('/')?,
        // host:path, as scp writes it; one letter is a Windows drive.
        None => {
            let (h, p) = url.split_once(':')?;
            if h.contains(['/', '\\']) || h.len() < 2 {
                return None;
            }
            (h, p)
        }
    };
    // Whatever is in front of the last @ may be a password.
    let host = host.rsplit('@').next()?;
    let host = host.split(':').next()?.to_lowercase();
    // ssh over the https port has a host name of its own.
    let host = match host.as_str() {
        "ssh.github.com" => "github.com",
        "altssh.gitlab.com" => "gitlab.com",
        h => h,
    };
    let path = path.split(['?', '#']).next()?.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path).to_lowercase();
    if host.is_empty() || path.is_empty() || path.contains('@') {
        return None;
    }
    Some(format!("{host}/{path}"))
}

/// The remotes in a repository's `config`, `origin` first.
fn remotes(config: &str) -> Vec<String> {
    let mut found: Vec<(bool, String)> = vec![];
    let mut remote: Option<bool> = None;
    for line in config.lines().map(str::trim) {
        if let Some(section) = line.strip_prefix('[') {
            let name = section
                .strip_prefix("remote \"")
                .and_then(|s| s.split('"').next());
            remote = name.map(|n| n == "origin");
        } else if let (Some(origin), Some((k, v))) = (remote, line.split_once('=')) {
            if k.trim().eq_ignore_ascii_case("url") {
                found.extend(remote_id(v.trim().trim_matches('"')).map(|id| (origin, id)));
            }
        }
    }
    found.sort_by_key(|(origin, _)| !origin);
    let mut out: Vec<String> = vec![];
    for (_, id) in found {
        if !out.contains(&id) && out.len() < 10 {
            out.push(id);
        }
    }
    out
}

fn text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn short(p: &Path) -> String {
    p.file_name()
        .map_or_else(|| text(p), |n| n.to_string_lossy().into_owned())
}

/// What git's files say about `folder`: its project, the top of the checkout it
/// is in, and the branch there. `home` is never a project: a repository of
/// settings there would swallow everything below it.
pub fn look(folder: &Path, home: Option<&Path>) -> Option<(Project, PathBuf, Option<String>)> {
    if !folder.is_dir() {
        return None;
    }
    let top = folder
        .ancestors()
        .take_while(|d| Some(*d) != home)
        .find(|d| d.join(".git").exists())?;
    let dot = top.join(".git");
    // A worktree has a file here that points into the main folder's .git.
    let git = if dot.is_file() {
        let said = std::fs::read_to_string(&dot).ok()?;
        top.join(said.trim().strip_prefix("gitdir:")?.trim())
    } else {
        dot
    };
    let common = match std::fs::read_to_string(git.join("commondir")) {
        Ok(c) => git.join(c.trim()),
        Err(_) => git.clone(),
    };
    let common = common.canonicalize().unwrap_or(common);
    let config = std::fs::read_to_string(common.join("config")).ok()?;
    let worktree = git.join("commondir").exists();
    let root = match common.file_name() {
        Some(n) if n == ".git" => common.parent()?.to_path_buf(),
        // Worktrees of a repository without files of its own.
        _ if worktree => common.with_extension(""),
        // A submodule: its own project, where it is.
        _ => top.to_path_buf(),
    };
    let head = std::fs::read_to_string(git.join("HEAD")).unwrap_or_default();
    let branch = head.trim().strip_prefix("ref: refs/heads/");
    let project = Project {
        name: short(&root),
        root: text(&root),
        remotes: remotes(&config),
        ..Project::default()
    };
    Some((project, top.to_path_buf(), branch.map(str::to_string)))
}

/// A folder on some computer, for [`Projects`] to place.
#[derive(Debug, Clone, Copy)]
pub struct Found<'a> {
    pub machine: Option<&'a str>,
    pub folder: &'a str,
    pub project: Option<&'a Project>,
    /// Whether that computer's Fleet could have told.
    pub told: bool,
}

#[derive(Debug, Default)]
struct Group {
    key: String,
    name: String,
    origins: BTreeSet<String>,
    remotes: BTreeSet<String>,
    roots: BTreeSet<(Option<String>, String)>,
}

/// The projects over all computers. Two folders are one project when they are
/// one repository, or when the `origin` of one is a remote of the other. (A
/// remote both only fetch from, like a template, says nothing.)
#[derive(Debug, Default)]
pub struct Projects {
    groups: Vec<Group>,
}

fn key(p: &Project, machine: Option<&str>) -> String {
    match (p.remotes.first(), machine) {
        (Some(origin), _) => origin.clone(),
        (None, None) => p.root.clone(),
        (None, Some(m)) => format!("{m}:{}", p.root),
    }
}

impl Projects {
    /// The first folder of a project names it, so give this computer's first.
    pub fn of<'a>(all: impl IntoIterator<Item = Found<'a>>) -> Self {
        let mut groups: Vec<Group> = vec![];
        for f in all {
            let Some(p) = f.project else { continue };
            let root = (f.machine.map(str::to_string), p.root.clone());
            let origin = p.remotes.first();
            if groups
                .iter()
                .any(|g| g.roots.contains(&root) && origin.is_none_or(|o| g.origins.contains(o)))
            {
                continue;
            }
            let same = |g: &Group| {
                g.roots.contains(&root)
                    || origin.is_some_and(|o| g.remotes.contains(o))
                    || p.remotes.iter().any(|r| g.origins.contains(r))
            };
            let mut it = Group {
                key: key(p, f.machine),
                name: p.name.clone(),
                ..Group::default()
            };
            let mut at = None;
            let mut i = 0;
            while i < groups.len() {
                if !same(&groups[i]) {
                    i += 1;
                    continue;
                }
                // It may join what looked like several.
                let g = groups.remove(i);
                if at.is_none() {
                    at = Some(i);
                    (it.key, it.name) = (g.key, g.name);
                }
                it.origins.extend(g.origins);
                it.remotes.extend(g.remotes);
                it.roots.extend(g.roots);
            }
            it.roots.insert(root);
            it.origins.extend(origin.cloned());
            it.remotes.extend(p.remotes.iter().cloned());
            groups.insert(at.unwrap_or(groups.len()), it);
        }
        Self { groups }
    }

    /// The project a folder is in. One that is in no repository is its own.
    pub fn place(&self, f: Found) -> Project {
        let named = |g: &Group, guessed| Project {
            key: g.key.clone(),
            name: g.name.clone(),
            guessed,
            ..f.project.cloned().unwrap_or_default()
        };
        if let Some(p) = f.project {
            let root = (f.machine.map(str::to_string), p.root.clone());
            if let Some(g) = self.groups.iter().find(|g| g.roots.contains(&root)) {
                return named(g, false);
            }
            return Project {
                key: key(p, f.machine),
                ..p.clone()
            };
        }
        let name = short(Path::new(f.folder));
        if !f.told {
            let mut like = self
                .groups
                .iter()
                .filter(|g| g.name.eq_ignore_ascii_case(&name));
            if let (Some(g), None) = (like.next(), like.next()) {
                return named(g, true);
            }
        }
        Project {
            key: match f.machine {
                Some(m) => format!("{m}:{}", f.folder),
                None => f.folder.to_string(),
            },
            name,
            ..Project::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_the_same_however_it_is_written_and_carries_no_secret() {
        for url in [
            "git@github.com:Me/Shop.git",
            "https://github.com/me/shop",
            "https://me:s3cret@github.com/me/shop.git/",
            "ssh://git@ssh.github.com:443/me/shop.git",
            "https://github.com/me/shop.git?token=s3cret",
        ] {
            assert_eq!(remote_id(url).as_deref(), Some("github.com/me/shop"));
        }
        for url in [
            "/srv/shop.git",
            "../shop",
            "C:\\shop",
            "file:///srv/shop",
            "",
            "https://x",
        ] {
            assert_eq!(remote_id(url), None, "{url}");
        }
        assert_eq!(remote_id("https://host/a:s3cret@b/c"), None);
    }

    fn repo(at: &Path, config: &str) {
        std::fs::create_dir_all(at.join(".git")).unwrap();
        std::fs::write(at.join(".git/config"), config).unwrap();
        std::fs::write(at.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    }

    #[test]
    fn a_worktree_belongs_to_its_main_folder() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().canonicalize().unwrap();
        repo(
            &d.join("shop"),
            "[core]\n\tbare = false\n[remote \"up\"]\n\turl = git@host:team/shop\n\
             [remote \"origin\"]\n\turl = https://me:pw@github.com/me/shop.git\n[branch \"url\"]\n\turl = x:y/z\n",
        );
        let git = d.join("shop/.git/worktrees/fix");
        std::fs::create_dir_all(&git).unwrap();
        std::fs::write(git.join("commondir"), "../..\n").unwrap();
        std::fs::write(git.join("HEAD"), "ref: refs/heads/fix/it\n").unwrap();
        std::fs::create_dir_all(d.join("shop-fix/src")).unwrap();
        std::fs::write(
            d.join("shop-fix/.git"),
            format!("gitdir: {}\n", git.display()),
        )
        .unwrap();

        let (p, top, branch) = look(&d.join("shop-fix/src"), None).unwrap();
        assert_eq!((p.name.as_str(), top), ("shop", d.join("shop-fix")));
        assert_eq!(branch.as_deref(), Some("fix/it"));
        assert_eq!(p.remotes, ["github.com/me/shop", "host/team/shop"]);
        assert_eq!(look(&d.join("shop"), None).unwrap().0, p);

        // Settings kept in the home folder make no project of what is in it.
        assert!(look(&d.join("shop"), Some(&d.join("shop"))).is_none());
        assert!(look(&d.join("gone"), None).is_none());
        assert!(look(&d, Some(&d)).is_none());
    }

    fn p(name: &str, remotes: &[&str]) -> Project {
        Project {
            name: name.into(),
            root: format!("/w/{name}"),
            remotes: remotes.iter().map(|r| r.to_string()).collect(),
            ..Project::default()
        }
    }

    #[test]
    fn copies_are_one_project_and_users_of_a_template_are_not() {
        let mine = p("Shop", &["github.com/me/shop", "host/team/shop"]);
        let theirs = p("shop-server", &["host/team/shop"]);
        let (a, b) = (
            p("a", &["x/a", "x/template"]),
            p("b", &["x/b", "x/template"]),
        );
        let bare = p("notes", &[]);
        let at = |machine, project: Option<&'static Project>, folder, told| Found {
            machine,
            folder,
            project,
            told,
        };
        let leak = |p: Project| -> &'static Project { Box::leak(Box::new(p)) };
        let (mine, theirs, a, b, bare) = (leak(mine), leak(theirs), leak(a), leak(b), leak(bare));
        let all = [
            at(None, Some(mine), "/w/Shop", true),
            at(None, Some(a), "/w/a", true),
            at(None, Some(b), "/w/b", true),
            at(None, Some(bare), "/w/notes", true),
            at(Some("m"), Some(theirs), "/srv/shop-server", true),
            at(Some("m"), Some(bare), "/w/notes", true),
            at(Some("old"), None, "/srv/shop", false),
            at(None, None, "/tmp/shop", true),
        ];
        let known = Projects::of(all);
        let got: Vec<Project> = all.iter().map(|f| known.place(*f)).collect();
        assert_eq!(got[0].key, got[4].key);
        assert_eq!((got[4].name.as_str(), got[4].guessed), ("Shop", false));
        assert_ne!(got[1].key, got[2].key);
        assert_ne!(
            got[3].key, got[5].key,
            "no remote: nothing says they are one"
        );
        assert_eq!((&got[6].key, got[6].guessed), (&got[0].key, true));
        assert_eq!(
            (got[7].name.as_str(), got[7].key.as_str()),
            ("shop", "/tmp/shop")
        );
    }

    #[test]
    fn a_folder_can_join_what_looked_like_two_projects() {
        let (a, b) = (p("a", &["x/a"]), p("b", &["y/b"]));
        let both = p("c", &["x/a", "y/b"]);
        let f = |project| Found {
            machine: None,
            folder: "/w",
            project: Some(project),
            told: true,
        };
        let known = Projects::of([f(&a), f(&b), f(&both)]);
        assert!([&a, &b, &both]
            .iter()
            .all(|x| known.place(f(x)).key == "x/a"));
    }
}
