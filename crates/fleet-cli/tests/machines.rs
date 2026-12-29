//! Two computers on one: the real `fleet` on both sides, with an `ssh` that
//! runs its command under another home, a `tmux` that keeps one session, and
//! an agent that writes down that it runs.
#![cfg(unix)]

use serde_json::Value;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Two {
    _dir: tempfile::TempDir,
    here: PathBuf,
    there: PathBuf,
}

fn exe(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

impl Two {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        // The system's temporary folder may be behind a link.
        let root = dir.path().canonicalize().unwrap();
        let (here, there) = (root.join("here"), root.join("there"));
        let bin = there.join(".local/bin");
        exe(
            &here.join("bin/ssh"),
            &format!(
                r#"[ "$1" = -G ] && {{ case "$3" in alias) echo 'remotecommand ssh -t inner';; esac; exit 0; }}
for a; do last=$a; done
case "$*" in
  *"-- down "*) echo "ssh: connect to host down port 22: Operation timed out" >&2; exit 255;;
  *"-- locked "*) echo "me@locked: Permission denied (publickey)." >&2; exit 255;;
esac
echo "Welcome to the other one"
exec env -i HOME='{}' PATH='{}:/usr/bin:/bin' SSH_CONNECTION=x TERM=xterm sh -c "$last""#,
                there.display(),
                bin.display()
            ),
        );
        // ssh inside ssh finds the same one.
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::copy(here.join("bin/ssh"), bin.join("ssh")).unwrap();
        std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_fleet"), bin.join("fleet")).unwrap();
        exe(
            &bin.join("claude"),
            r#"[ "$1" = agent-test ] || exit 0
mkdir -p "$HOME/.claude/sessions"
printf '{"pid":%s,"sessionId":"s-there-1","cwd":"%s","status":"busy","name":"Fix\\u001b[31m it"}' $$ "$(pwd)" > "$HOME/.claude/sessions/$$.json"
echo "asked: $2" > "$HOME/screen"
exec sleep 20"#,
        );
        exe(
            &bin.join("tmux"),
            r#"case "$1" in
new-session) for a; do last=$a; done; nohup sh -c "$last" >/dev/null 2>&1 & echo $! > "$HOME/pane";;
list-panes) echo "$(cat "$HOME/pane") %7";;
capture-pane) for a; do last=$a; done; echo "pane $last"; cat "$HOME/screen";;
esac"#,
        );
        for (home, account) in [(&here, "a-here"), (&there, "a-there")] {
            std::fs::create_dir_all(home.join(".claude")).unwrap();
            let state = format!(
                r#"{{"oauthAccount":{{"accountUuid":"{account}","organizationUuid":"org-{account}","organizationName":"Org","emailAddress":"u@example.invalid","organizationType":"claude_max"}}}}"#
            );
            std::fs::write(home.join(".claude.json"), state).unwrap();
        }
        std::fs::create_dir_all(there.join("work/my shop")).unwrap();
        Two {
            _dir: dir,
            here,
            there,
        }
    }

    fn run(&self, args: &[&str]) -> Output {
        self.run_at(&self.here, "bin", args)
    }

    fn run_at(&self, home: &Path, bin: &str, args: &[&str]) -> Output {
        self.run_in(home, bin, &[], args)
    }

    /// The same, in a terminal that sets `marks` in the environment.
    fn run_in(&self, home: &Path, bin: &str, marks: &[(&str, &str)], args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_fleet"))
            .args(args)
            .env_clear()
            .envs(marks.iter().copied())
            .env("HOME", home)
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", home.join(bin).display()),
            )
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap()
    }

    /// What Fleet says on the other computer, to somebody who sits there.
    fn there(&self, args: &[&str]) -> Value {
        let o = self.run_at(&self.there, ".local/bin", args);
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(o.status.success(), "{args:?}: {err}");
        serde_json::from_slice(&o.stdout).unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let o = self.run(args);
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(o.status.success(), "{args:?}: {err}");
        String::from_utf8(o.stdout).unwrap()
    }

    fn json(&self, args: &[&str]) -> Value {
        serde_json::from_str(&self.ok(args)).unwrap()
    }

    fn err(&self, args: &[&str]) -> String {
        let o = self.run(args);
        assert!(!o.status.success(), "{args:?} should fail");
        String::from_utf8(o.stderr).unwrap()
    }
}

#[test]
fn a_machine_is_added_seen_and_worked_on() {
    let t = Two::new();
    // Nothing about machines shows before there is one.
    assert!(t.json(&["status", "--json"]).get("machines").is_none());

    // An alias that is only a step to the next machine.
    let added = t.json(&["machines", "add", "alias", "--json"]);
    assert_eq!(
        (&added["ssh"], &added["via"]),
        (&"inner".into(), &"alias".into())
    );
    assert_eq!(
        (&added["state"], &added["accounts"]),
        (&"ok".into(), &1.into())
    );
    assert!(t
        .err(&["machines", "add", "again", "--ssh", "x"])
        .contains("already have as alias"));

    // One list: each account once, saying where it is signed in.
    let status = t.json(&["status", "--json"]);
    assert_eq!(status["accounts"].as_array().unwrap().len(), 2);
    assert!(!status.to_string().contains("a-there@") && status["machines"][0]["name"] == "alias");
    let there = t.json(&["status", "--on", "alias", "--json"]);
    let key = there["accounts"][0]["account"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(key.contains("a-there") && there["accounts"][0]["email"].is_null());
    assert_eq!(there["accounts"][0]["homes_now"][0]["machine"], "alias");

    // Work here is never sent to an account that is only there.
    let picks = t.json(&["pick", "--json"]).to_string();
    assert!(picks.contains("a-here") && !picks.contains("a-there"));
    let all = t.json(&["pick", "--anywhere", "--json"]).to_string();
    assert!(
        all.contains("a-there") && all.contains(r#""machines":["alias"]"#),
        "{all}"
    );
    assert!(t
        .err(&["run", "a-here", "--on", "alias"])
        .contains("isn't signed in on alias"));

    // Named here, for use there.
    t.ok(&["accounts", "label", &key, "far"]);
    let task = "fix it's \"$HOME\"";
    let go = [
        "run",
        "far",
        "--on",
        "alias",
        "--in",
        "~/work/my shop",
        "--detach",
        "--",
    ];
    let said = t.ok(&[&go[..], &["agent-test", task]].concat());
    assert!(
        said.contains("Started on alias, in tmux session fleet-far-"),
        "{said}"
    );

    let mut found = Value::Null;
    for _ in 0..40 {
        t.ok(&["machines", "check", "alias"]);
        found = t.json(&["sessions", "--json"])[0].clone();
        if found.is_object() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    assert_eq!(
        (&found["machine"], &found["account_name"]),
        (&"alias".into(), &"far".into())
    );
    assert_eq!(found["name"], "Fix[31m it", "no escapes from elsewhere");
    let cwd = found["cwd"].as_str().unwrap();
    assert_eq!(cwd, t.there.join("work/my shop").to_str().unwrap());
    let screen = t.ok(&["show", "s-there", "--print"]);
    assert_eq!(screen, format!("pane %7\nasked: {task}\n"));

    // Without a terminal nothing that needs a person is tried.
    assert!(t.err(&["run", "far", "--on", "alias"]).contains("--detach"));
    let plan = t.json(&["run", "far", "--on", "alias", "--plan"]);
    assert_eq!(
        (&plan["argv"][0], &plan["argv"][1]),
        (&"ssh".into(), &"-t".into())
    );

    // Paused, it is in no list; removed, nothing is left of it.
    t.ok(&["machines", "pause", "alias"]);
    assert_eq!(t.json(&["sessions", "--json"]), Value::Array(vec![]));
    t.ok(&["machines", "resume", "alias"]);
    t.ok(&["machines", "remove", "alias"]);
    assert!(t.json(&["status", "--json"]).get("machines").is_none());
    let pid = std::fs::read_to_string(t.there.join("pane")).unwrap();
    let _ = Command::new("kill").arg(pid.trim()).status();
}

/// What the account signed in on the other computer is called there.
fn called_there(t: &Two, key: &str) -> Value {
    let all = t.there(&["accounts", "--json"]);
    let one = all.as_array().unwrap().iter().find(|a| a["account"] == key);
    one.unwrap()["label"].clone()
}

#[test]
fn a_name_goes_to_the_machines_where_the_account_is_signed_in() {
    let t = Two::new();
    t.json(&["machines", "add", "far", "--json"]);
    let on_far = t.json(&["status", "--on", "far", "--json"]);
    let key = on_far["accounts"][0]["account"].as_str().unwrap();

    // It arrives as it was given, whatever is in it.
    let odd = "it's \"$HOME\" & co";
    let said = t.ok(&["accounts", "label", key, odd]);
    assert!(
        said.contains(&format!("Called '{odd}' on far too.")),
        "{said}"
    );
    assert_eq!(called_there(&t, key), odd);

    // Not one that is only used here, and none that is meant to stay here.
    t.ok(&["status"]);
    let said = t.ok(&["accounts", "label", "a-here", "home"]);
    assert!(!said.contains("far"), "{said}");
    let said = t.ok(&["accounts", "label", key, "private", "--here"]);
    assert!(!said.contains("far"), "{said}");
    assert_eq!(called_there(&t, key), odd);

    // The other one says no: it is called so here all the same.
    let two = t.there.join(".claude-two");
    std::fs::create_dir_all(&two).unwrap();
    let state = std::fs::read_to_string(t.there.join(".claude.json")).unwrap();
    std::fs::write(two.join(".claude.json"), state.replace("a-there", "a-two")).unwrap();
    for args in [
        &["homes", "follow", ".claude-two"][..],
        &["status"],
        &["accounts", "label", "a-two", "taken"],
    ] {
        let o = t.run_at(&t.there, ".local/bin", args);
        assert!(o.status.success(), "{args:?} {o:?}");
    }
    let said = t.ok(&["accounts", "label", key, "taken"]);
    assert!(
        said.contains("is now called 'taken'")
            && said.contains("Not on far: another account is already called 'taken'"),
        "{said}"
    );
    assert_eq!(called_there(&t, key), odd);

    // For the menu bar app.
    let said = t.json(&["accounts", "label", key, "far one", "--json"]);
    assert_eq!(said["label"], "far one");
    assert_eq!(said["machines"], serde_json::json!([{"name": "far"}]));

    // It went away: the name is kept here, and why it isn't there is said.
    exe(
        &t.here.join("bin/ssh"),
        "echo 'ssh: connect to host far port 22: Operation timed out' >&2; exit 255",
    );
    let said = t.json(&["accounts", "label", key, "later", "--json"]);
    let why = said["machines"][0]["problem"].as_str().unwrap();
    assert!(why.contains("Operation timed out"), "{why}");
    assert!(t.ok(&["accounts"]).contains("later"));
    assert_eq!(called_there(&t, key), "far one");
}

#[test]
fn two_computers_that_know_each_other_do_not_go_on_telling_names() {
    let t = Two::new();
    // The same account on both, and each has the other as a machine.
    std::fs::copy(t.there.join(".claude.json"), t.here.join(".claude.json")).unwrap();
    let fleet = t.here.join(".local/bin/fleet");
    std::fs::create_dir_all(fleet.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_fleet"), fleet).unwrap();
    let log = t.there.join("asked");
    exe(
        &t.there.join(".local/bin/ssh"),
        &format!(
            r#"[ "$1" = -G ] && exit 0
for a; do last=$a; done
echo x >> '{}'
exec env -i HOME='{}' PATH='{}:/usr/bin:/bin' sh -c "$last""#,
            log.display(),
            t.here.display(),
            t.here.join("bin").display()
        ),
    );
    t.there(&["machines", "add", "back", "--json"]);
    t.json(&["machines", "add", "far", "--json"]);
    let asked = || std::fs::read_to_string(&log).unwrap().len();
    let before = asked();
    let said = t.ok(&["accounts", "label", "a-there", "both"]);
    assert!(said.contains("Called 'both' on far too."), "{said}");
    assert_eq!(asked(), before, "the other one told this one again");

    // Named there by hand, it comes here the same way.
    let o = t.run_at(
        &t.there,
        ".local/bin",
        &["accounts", "label", "a-there", "from there"],
    );
    let said = String::from_utf8(o.stdout).unwrap();
    assert!(said.contains("Called 'from there' on back too."), "{said}");
    assert!(t.ok(&["accounts"]).contains("from there"));
}

#[test]
fn a_fleet_that_only_names_its_own_accounts_is_told_too() {
    let t = Two::new();
    let fleet = t.there.join(".local/bin/fleet");
    std::fs::remove_file(&fleet).unwrap();
    exe(
        &fleet,
        &format!(
            r#"case "$*" in
  "accounts label --help") echo "Usage: fleet accounts label <ACCOUNT> <LABEL>"; exit 0;;
  *--here*) echo "error: unexpected argument '--here' found" >&2; exit 2;;
esac
exec '{}' "$@""#,
            env!("CARGO_BIN_EXE_fleet")
        ),
    );
    t.json(&["machines", "add", "old", "--json"]);
    let on_old = t.json(&["status", "--on", "old", "--json"]);
    let key = on_old["accounts"][0]["account"].as_str().unwrap();
    let said = t.ok(&["accounts", "label", key, "work"]);
    assert!(said.contains("Called 'work' on old too."), "{said}");
    assert_eq!(called_there(&t, key), "work");
}

#[test]
fn a_machine_that_does_not_answer_says_what_to_do() {
    let t = Two::new();
    let e = t.err(&["machines", "add", "down"]);
    assert!(
        e.contains("Operation timed out") && e.contains("--anyway"),
        "{e}"
    );
    let e = t.err(&["machines", "add", "locked"]);
    assert!(
        e.contains("Permission denied") && e.contains("run `ssh locked` once"),
        "{e}"
    );
    assert!(t
        .err(&["machines", "add", "x", "--ssh=-oProxyCommand=y"])
        .contains("not a name"));
    t.ok(&["machines", "add", "down", "--anyway"]);
    let stuck = t.json(&["stuck", "--json"]);
    assert_eq!(stuck["cant_tell"][0]["machine"], "down");
    let text = t.ok(&["stuck"]);
    assert!(
        text.contains("as far as Fleet can tell") && text.contains("never seen"),
        "{text}"
    );
    assert!(t
        .err(&["status", "--on", "down"])
        .contains("can't reach down"));
    assert!(t.err(&["status", "--on", "dwon"]).contains("known: down"));
    assert!(t
        .err(&["accounts", "label", "a", "b", "--on", "down"])
        .contains("without --on"));
}

/// A download site: `curl -o FILE URL` finds what was published for this
/// version, or nothing if `reached` is false.
fn curl(bin: &Path, site: &Path, reached: bool) {
    let get = r#"while [ $# -gt 1 ]; do [ "$1" = -o ] && out=$2; shift; done"#;
    let from = format!(
        r#"case "$1" in */v{}/*) cp '{}'/"${{1##*/}}" "$out";; *) exit 22;; esac"#,
        env!("CARGO_PKG_VERSION"),
        site.display()
    );
    let body = if reached {
        format!("{get}\n{from}")
    } else {
        "exit 6".into()
    };
    exe(&bin.join("curl"), &body);
    exe(&bin.join("wget"), "exit 4");
}

fn sh(script: &str) -> String {
    let o = Command::new("sh").args(["-c", script]).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

/// The release archive for this system, as it is published.
fn publish(site: &Path) {
    let target = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", a) => format!("{a}-apple-darwin"),
        (_, a) => format!("{a}-unknown-linux-gnu"),
    };
    let (dir, file) = (format!("fleet-{target}"), format!("fleet-{target}.tar.xz"));
    // Stands for the program, which would take long to pack.
    let run = format!("exec '{}' \"$@\"", env!("CARGO_BIN_EXE_fleet"));
    exe(&site.join("fleet"), &run);
    sh(&format!(
        "cd '{0}' && mkdir {dir} && cp fleet {dir}/fleet && tar -cJf {file} {dir} && rm -r {dir} && \
         {{ sha256sum {file} 2>/dev/null || shasum -a 256 {file}; }} >{file}.sha256",
        site.display(),
    ));
}

#[test]
#[cfg(any(target_os = "macos", target_arch = "x86_64"))]
fn fleet_is_installed_where_it_is_missing() {
    let t = Two::new();
    let (bin, site) = (t.there.join(".local/bin"), t.here.join("site"));
    let fleet = bin.join("fleet");
    std::fs::create_dir_all(&site).unwrap();
    std::fs::remove_file(&fleet).unwrap();
    // `there` keeps its other programs where an install doesn't go.
    curl(&bin, &site, true);

    let e = t.err(&["machines", "add", "box"]);
    assert!(e.contains("Add --install") && !fleet.exists(), "{e}");
    let offer = t.json(&["machines", "add", "box", "--json", "--offer"]);
    assert_eq!(
        (&offer["added"], &offer["needs"]),
        (&false.into(), &"fleet".into())
    );
    assert!(t
        .json(&["machines", "--json"])
        .as_array()
        .unwrap()
        .is_empty());

    // Nothing to download anywhere, then a download that was changed.
    curl(&t.here.join("bin"), &site, false);
    let e = t.err(&["machines", "add", "box", "--install"]);
    assert!(e.contains("nor this computer could get"), "{e}");
    publish(&site);
    let sums = sh(&format!("ls '{}'/*.sha256", site.display()));
    let right = std::fs::read(&sums).unwrap();
    std::fs::write(&sums, "0000  x").unwrap();
    let e = t.err(&["machines", "add", "box", "--install"]);
    assert!(
        e.contains("doesn't match its checksum") && !fleet.exists(),
        "{e}"
    );
    std::fs::write(&sums, right).unwrap();

    let added = t.json(&["machines", "add", "box", "--install", "--json"]);
    assert_eq!(
        (&added["state"], &added["tmux"], &added["outdated"]),
        (&"ok".into(), &true.into(), &false.into())
    );
    let gone = added["missing_agents"].to_string();
    assert!(gone.contains("codex") && !gone.contains("claude"), "{gone}");
    let left = |t: &Two| {
        let all = std::fs::read_dir(t.there.join(".local/bin")).unwrap();
        all.filter(|f| {
            f.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".fleet-")
        })
        .count()
    };
    assert_eq!(left(&t), 0, "nothing is left of the download");

    // Without internet there, this computer sends it.
    std::fs::remove_file(&fleet).unwrap();
    curl(&bin, &site, false);
    curl(&t.here.join("bin"), &site, true);
    let said = t.ok(&["machines", "install", "box", "--yes"]);
    assert!(said.contains("sending it") && fleet.exists(), "{said}");
    assert_eq!(left(&t), 0);

    // One that something else put there is left alone, and so is a working one
    // when what comes doesn't run.
    let broken = t.here.join("broken");
    exe(&broken, "echo no >&2; exit 1");
    let b = broken.to_str().unwrap();
    let e = t.err(&["machines", "install", "box", "--yes", "--file", b]);
    assert!(e.contains("doesn't start there: no"), "{e}");
    assert!(t.ok(&["machines", "check", "box"]).contains("no sessions"));
    std::fs::remove_file(&fleet).unwrap();
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_fleet"), &fleet).unwrap();
    let e = t.err(&["machines", "install", "box", "--yes"]);
    assert!(e.contains("put there by something else"), "{e}");

    // Without tmux nothing can stay, and Fleet says so before it starts.
    std::fs::remove_file(bin.join("tmux")).unwrap();
    // This computer may have a real one in a place that is always looked in.
    t.ok(&["machines", "check", "box"]);
    if t.json(&["machines", "--json"])[0]["tmux"] == false {
        let account = t.json(&["accounts", "--on", "box", "--json"])[0]["account"].clone();
        let run = ["run", account.as_str().unwrap(), "--on", "box", "--detach"];
        let e = t.err(&[&run[..], &["--", "x"]].concat());
        assert!(e.contains("tmux isn't installed on box"), "{e}");
    }
}

#[test]
fn several_accounts_are_signed_in_one_after_another() {
    let t = Two::new();
    let e = t.err(&["account", "add", "claude:a", "codex:A"]);
    assert!(e.contains("there twice"), "{e}");
    // An agent whose sign-in is the account its folder is named after.
    exe(
        &t.here.join("bin/claude"),
        r#"case "$CLAUDE_CONFIG_DIR" in *no) exit 1;; esac
[ "$1 $2" = "auth login" ] || exit 0
n=${CLAUDE_CONFIG_DIR##*/}
printf '{"oauthAccount":{"accountUuid":"u-%s","organizationUuid":"o-%s","organizationName":"Org","emailAddress":"u@example.invalid","organizationType":"claude_max"}}' "$n" "$n" > "$CLAUDE_CONFIG_DIR/.claude.json""#,
    );
    let o = t.run(&["account", "add", "claude:work", "claude:no", "claude:home"]);
    let said = String::from_utf8(o.stdout).unwrap();
    assert!(!o.status.success() && said.contains("[3 of 3] Claude Code: home"));
    assert!(said.contains("Not signed in: claude:no"), "{said}");
    let names = t.json(&["accounts", "--json"]).to_string();
    assert!(names.contains(r#""name":"work""#) && names.contains(r#""name":"home""#));
}

fn repo(at: &Path, origin: &str) {
    std::fs::create_dir_all(at.join(".git")).unwrap();
    let config = format!("[remote \"origin\"]\n\turl = {origin}\n");
    std::fs::write(at.join(".git/config"), config).unwrap();
    std::fs::write(at.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
}

#[test]
fn a_project_is_one_on_both_computers_and_work_is_offered_where_it_is() {
    let t = Two::new();
    let ours = t.here.join("code/Shop");
    repo(&ours, "https://me:s3cret@example.com/me/shop.git");
    repo(&t.there.join("work/my shop"), "git@example.com:me/shop.git");
    t.ok(&["machines", "add", "m"]);

    // Only here so far. Without a project's files a machine is no first choice.
    let folder = ours.display().to_string();
    let w = t.json(&["where", &folder, "--json"]);
    assert_eq!(w["project"]["name"], "Shop");
    assert_eq!(w["spots"][0].get("machine"), None);
    assert_eq!(w["spots"][0]["folders"][0]["path"], folder.as_str());
    let last = &w["spots"][1];
    assert_eq!(last["machine"], "m");
    assert!(last["folders"].as_array().unwrap().is_empty());

    // An agent works on it there: the same project, with the folder it has there.
    let there = t.json(&["where", &folder, "--json"])["spots"][1]["account"].clone();
    t.ok(&[
        "run",
        there.as_str().unwrap(),
        "--on",
        "m",
        "--in",
        "~/work/my shop",
        "--detach",
        "--",
        "agent-test",
        "go",
    ]);
    let mut found = Value::Null;
    for _ in 0..20 {
        t.ok(&["machines", "check", "m"]);
        found = t.json(&["where", &folder, "--json"]);
        if found["spots"].to_string().contains("my shop") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    let on = found["spots"].as_array().unwrap();
    let m = on.iter().find(|s| s["machine"] == "m").unwrap();
    assert_eq!(m["why"][0], "has the code");
    assert_eq!(m["folders"][0]["working"], 1);
    assert!(m["background"] == true && m["command"].to_string().contains("my shop"));

    let sessions = t.json(&["sessions", "--json"]);
    assert_eq!(sessions[0]["project"]["key"], "example.com/me/shop");
    let projects = t.json(&["projects", "--json"]);
    assert_eq!(
        (&projects[0]["working"], &projects[0]["machines"][0]),
        (&1.into(), &"m".into())
    );

    // An address in git's settings can hold a password. It goes nowhere.
    for said in [&found, &sessions, &projects] {
        assert!(!said.to_string().contains("s3cret"));
    }
    assert!(t
        .err(&["where", "nothing-like-it"])
        .contains("knows no project"));
}

#[test]
fn signing_in_where_the_agent_is_missing_offers_to_install_it() {
    let t = Two::new();
    let program = t.there.join(".local/bin/claude");
    let body = std::fs::read_to_string(&program).unwrap();
    std::fs::remove_file(&program).unwrap();
    // Its folder is there, with nobody signed in.
    std::fs::write(t.there.join(".claude.json"), "{}").unwrap();
    let m = t.json(&["machines", "add", "m", "--json"]);
    assert!(m["missing_agents"].to_string().contains("claude-code"));

    // Nobody can answer here, so nothing is installed and nothing is started.
    let o = t.run(&["homes", "login", ".claude", "--on", "m"]);
    let said = String::from_utf8_lossy(&o.stdout);
    assert!(
        !o.status.success() && said.contains("isn't installed on m"),
        "{said}"
    );

    // Installed meanwhile: what was heard before doesn't stand in the way.
    exe(&program, body.trim_start_matches("#!/bin/sh\n"));
    let o = t.run(&["homes", "login", ".claude", "--on", "m"]);
    let said = String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr);
    assert!(
        said.contains("Signing in on m") && !said.contains("isn't installed"),
        "{said}"
    );
}

fn git(dir: &Path, args: &[&str]) {
    let who = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
    let o = Command::new("git")
        .args(who)
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("HOME", dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "git {args:?}: {err}");
}

/// One exchange as Claude Code writes it down.
fn turn(id: &str, cwd: &Path, n: u32) -> String {
    let both = format!(
        r#""sessionId":"{id}","cwd":"{}","gitBranch":"feature","version":"2.1.0""#,
        cwd.display()
    );
    let at = chrono::Utc::now().to_rfc3339();
    format!(
        r#"{{"type":"user","uuid":"u{n}","timestamp":"{at}","permissionMode":"auto",{both},"message":{{"role":"user","content":"question {n}"}}}}
{{"type":"assistant","uuid":"a{n}","requestId":"r{n}","timestamp":"{at}",{both},"message":{{"id":"m{n}","role":"assistant","model":"claude-test-1","content":[{{"type":"text","text":"answer {n}"}}],"usage":{{"input_tokens":5,"output_tokens":7}}}}}}
"#
    )
}

fn conversations(home: &Path, folder: &Path) -> PathBuf {
    let path = folder.to_string_lossy();
    let slug = path.replace(|c: char| !c.is_ascii_alphanumeric(), "-");
    home.join(".claude/projects").join(slug)
}

fn soon(file: &Path) -> String {
    for _ in 0..60 {
        match std::fs::read_to_string(file) {
            Ok(s) if s.ends_with("END\n") => return s,
            _ => std::thread::sleep(std::time::Duration::from_millis(100)),
        }
    }
    panic!("{} never came", file.display());
}

#[test]
fn a_machine_tells_its_room_how_long_conversations_are_and_the_recent_ones() {
    let t = Two::new();
    let added = t.json(&["machines", "add", "far", "--json"]);
    let disk = &added["disk"];
    assert!(disk["total"].as_u64() > disk["free"].as_u64(), "{added}");
    for (home, id) in [
        (&t.here, "c-here"),
        (&t.there, "s-there-1"),
        (&t.there, "c-over"),
    ] {
        let folder = home.join("work");
        std::fs::create_dir_all(conversations(home, &folder)).unwrap();
        let file = conversations(home, &folder).join(format!("{id}.jsonl"));
        std::fs::write(
            file,
            turn(id, &folder, 1)
                .replace("\"r1\"", &format!("\"{id}\""))
                .replace("\"m1\"", &format!("\"m-{id}\"")),
        )
        .unwrap();
    }
    // One of them still runs there, under a name.
    let running = t.there.join(".claude/sessions");
    std::fs::create_dir_all(&running).unwrap();
    let claude = t.there.join(".local/bin/claude");
    let mut child = Command::new(&claude)
        .args(["agent-test", "x"])
        .env("HOME", &t.there)
        .current_dir(t.there.join("work"))
        .spawn()
        .unwrap();
    let wait = |ok: &dyn Fn() -> bool| {
        for _ in 0..40 {
            if ok() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    };
    wait(&|| t.there.join("screen").exists());
    t.ok(&["machines", "check", "far"]);
    let sessions = t.json(&["sessions", "--json"]);
    assert_eq!(sessions[0]["context_tokens"], 5, "{sessions}");

    // Only this computer's, unless asked for all.
    let ids = |list: &Value| -> std::collections::BTreeSet<String> {
        let list = list.as_array().unwrap().iter();
        list.map(|c| {
            format!(
                "{}@{}",
                c["session_id"].as_str().unwrap(),
                c["machine"].as_str().unwrap_or("")
            )
        })
        .collect()
    };
    let here = t.json(&["sessions", "--recent", "--json"]);
    assert_eq!(ids(&here), ["c-here@".to_string()].into());
    let all = ["sessions", "--recent", "--anywhere"];
    let list = t.json(&[&all[..], &["--json"]].concat());
    let want = ["c-here@", "c-over@far", "s-there-1@far"].map(String::from);
    assert_eq!(ids(&list), want.into());
    let named = list.as_array().unwrap().iter().find(|c| c["alive"] == true);
    assert_eq!(named.unwrap()["title"], "Fix[31m it");
    assert!(t.ok(&all).contains("work on far"));
    assert_eq!(
        t.json(&[&all[..], &["--limit", "1", "--json"]].concat())
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let _ = child.kill();
    let _ = child.wait();

    // One that can't be asked is named, and the others are still there.
    std::fs::remove_file(t.there.join(".local/bin/fleet")).unwrap();
    let o = t.run(&all);
    assert!(o.status.success());
    let (out, err) = (
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr),
    );
    assert!(
        out.contains("c-here") && err.contains("without far: "),
        "{out}{err}"
    );
}

#[test]
fn a_conversation_goes_on_on_another_computer_and_comes_back() {
    let t = Two::new();
    let id = "5e55-move-1";
    let told = r#"{ pwd; printf '%s\n' "$@"; echo END; } > "$HOME/told.new"; mv "$HOME/told.new" "$HOME/told""#;
    for claude in [t.here.join("bin/claude"), t.there.join(".local/bin/claude")] {
        exe(&claude, told);
    }
    // A project that is pushed, with a branch, and with work that isn't.
    let (hub, ours) = (t.here.join("hub.git"), t.here.join("code/Shop"));
    std::fs::create_dir_all(ours.join("api")).unwrap();
    git(&t.here, &["init", "-q", "--bare", "hub.git"]);
    git(&ours, &["init", "-q", "-b", "feature"]);
    std::fs::write(ours.join("api/a.txt"), "1").unwrap();
    git(&ours, &["add", "."]);
    git(&ours, &["commit", "-q", "-m", "one"]);
    let url = "https://me:s3cret@example.invalid/me/shop.git";
    git(
        &ours,
        &["remote", "add", "origin", &hub.display().to_string()],
    );
    git(&ours, &["push", "-q", "-u", "origin", "feature"]);
    git(&ours, &["remote", "set-url", "origin", url]);
    git(&ours, &["commit", "-q", "--allow-empty", "-m", "two"]);
    std::fs::write(ours.join("notes.md"), "x").unwrap();
    // There, only the second of its addresses works.
    let config = format!(
        "[url \"{}\"]\n\tinsteadOf = git@example.invalid:me/shop.git\n\
         [url \"/nowhere\"]\n\tinsteadOf = https://example.invalid/\n[safe]\n\tdirectory = *\n",
        hub.display()
    );
    std::fs::write(t.there.join(".gitconfig"), config).unwrap();

    let cwd = ours.join("api");
    let mine = conversations(&t.here, &cwd).join(format!("{id}.jsonl"));
    std::fs::create_dir_all(mine.with_extension("").join("subagents")).unwrap();
    let first = turn(id, &cwd, 1);
    // The last line isn't finished.
    std::fs::write(&mine, format!("{first}{{\"type\":\"us")).unwrap();
    std::fs::write(mine.with_extension("").join("subagents/x.jsonl"), "{}\n").unwrap();
    t.ok(&["machines", "add", "m"]);

    // What would happen, and nothing happens.
    let p = t.json(&["move", "5e55", "--to", "m", "--plan"]);
    let shop = t.there.join("Shop");
    assert_eq!(
        (&p["clone"], &p["whole"], &p["project"]),
        (&true.into(), &true.into(), &"Shop".into())
    );
    assert_eq!(p["folder"], shop.display().to_string());
    assert_eq!(
        p["stays_behind"],
        serde_json::json!(["1 file not committed: notes.md", "1 commit not pushed"])
    );
    assert!(
        p["as"].is_string() && !p.to_string().contains("s3cret"),
        "{p}"
    );
    assert!(t
        .err(&["move", "5e55", "--to", "m"])
        .contains("needs a yes"));
    assert!(!shop.exists() && !t.there.join(".claude/projects").exists());

    // Somewhere else, nobody can guess as whom.
    let far = t.err(&["continue", "5e55", "--on", "m"]);
    assert!(far.contains("say which account"), "{far}");

    // It goes: the project, the conversation, and what the agent has to know.
    let go = ["move", "5e55", "--to", "m", "--yes", "--detach"];
    let said = t.ok(&[&go[..], &["--prompt", "Then fix it's \"a\"."]].concat());
    assert!(
        said.contains("cloned from https://example.invalid/me/shop.git"),
        "{said}"
    );
    let api = shop.join("api");
    let theirs = conversations(&t.there, &api).join(format!("{id}.jsonl"));
    assert_eq!(std::fs::read_to_string(&theirs).unwrap(), first);
    assert!(theirs.with_extension("").join("subagents/x.jsonl").exists());
    let heard = soon(&t.there.join("told"));
    let start = format!(
        "{}\n--resume\n{id}\n--model\nclaude-test-1\n--permission-mode\nauto\nThis conversation has moved",
        api.display()
    );
    assert!(heard.starts_with(&start), "{heard}");
    for part in [
        api.display().to_string(),
        cwd.display().to_string(),
        "notes.md; 1 commit not pushed".into(),
        "the latest commit from before isn't there yet".into(),
        "Then fix it's \"a\".".into(),
    ] {
        assert!(heard.contains(&part), "no {part:?} in {heard}");
    }
    assert!(!heard.contains("s3cret"));

    // It went on there. Back here it is only extended, in the folder it came from.
    let second = first.clone() + &turn(id, &api, 2);
    std::fs::write(&theirs, &second).unwrap();
    std::fs::write(&mine, &first).unwrap();
    t.ok(&["move", id, "--on", "m", "--to", "here", "--yes"]);
    assert_eq!(std::fs::read_to_string(&mine).unwrap(), second);
    let heard = soon(&t.here.join("told"));
    assert!(
        heard.starts_with(&format!("{}\n--resume\n{id}\n", cwd.display())),
        "{heard}"
    );

    // Both went on: neither is touched. A brief still can go.
    let (a, b) = (
        second.clone() + &turn(id, &cwd, 3),
        second + &turn(id, &api, 4),
    );
    std::fs::write(&mine, &a).unwrap();
    std::fs::write(&theirs, &b).unwrap();
    std::fs::remove_file(t.there.join("told")).unwrap();
    assert!(t.err(&go).contains("each in its own way"));
    assert_eq!(std::fs::read_to_string(&mine).unwrap(), a);
    assert_eq!(std::fs::read_to_string(&theirs).unwrap(), b);
    assert!(!t.there.join("told").exists());
    let said = t.ok(&[&go[..], &["--fresh"]].concat());
    assert!(
        said.contains("in ") && !said.contains("cloned from"),
        "{said}"
    );
    let heard = soon(&t.there.join("told"));
    assert!(
        heard.contains("question 1") && !heard.contains("--resume"),
        "{heard}"
    );
    // Read once, then gone.
    let kept = t.there.join(".cache/fleet/moved");
    let kept = if kept.exists() {
        kept
    } else {
        t.there.join("Library/Caches/fleet/moved")
    };
    assert_eq!(std::fs::read_dir(kept).unwrap().count(), 0);
}

#[test]
fn a_conversation_opens_again_where_it_is() {
    let t = Two::new();
    let told = r#"{ pwd; printf '%s\n' "$@"; echo END; } > "$HOME/told.new"; mv "$HOME/told.new" "$HOME/told""#;
    exe(&t.here.join("bin/claude"), told);
    let shop = t.here.join("shop");
    std::fs::create_dir_all(&shop).unwrap();
    let file = conversations(&t.here, &shop).join("5e55-again-1.jsonl");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let owner =
        r#"{"type":"session-owner","accountUuid":"a-here","organizationUuid":"org-a-here"}"#;
    let said = format!("{owner}\n{}", turn("5e55-again-1", &shop, 1));
    std::fs::write(&file, said).unwrap();

    // Nothing new to agree to, so nobody has to be there to say yes.
    let said = t.ok(&["continue", "5e55"]);
    assert!(
        said.starts_with("Continue 5e55-aga as ") && !said.contains("cache"),
        "{said}"
    );
    let heard = soon(&t.here.join("told"));
    let start = format!("{}\n--resume\n5e55-again-1\n", shop.display());
    assert!(heard.starts_with(&start), "{heard}");

    // Somebody else is signed in there now: that is told, and asked.
    let state = std::fs::read_to_string(t.here.join(".claude.json")).unwrap();
    let state = state.replace("a-here", "a-new");
    std::fs::write(t.here.join(".claude.json"), state).unwrap();
    assert!(t.err(&["continue", "5e55"]).contains("needs a yes"));
    let plan = t.json(&["continue", "5e55", "--plan"]);
    let first = plan["notes"][0].as_str().unwrap();
    assert!(first.starts_with("It ran as "), "{plan}");
}

/// An agent asks from inside its session, in a folder that several share.
#[test]
fn a_session_knows_itself_and_hands_over_with_notes() {
    let t = Two::new();
    let shop = t.here.join("shop");
    std::fs::create_dir_all(&shop).unwrap();
    git(&shop, &["init", "-q", "-b", "feature"]);
    git(
        &shop,
        &["commit", "-q", "--allow-empty", "-m", "first step"],
    );
    std::fs::write(shop.join("a.txt"), "x").unwrap();
    let (mine, other) = ("aaaa-mine", "bbbb-other");
    let logs = conversations(&t.here, &shop);
    std::fs::create_dir_all(&logs).unwrap();
    for id in [mine, other] {
        let more = "{\"type\":\"system\",\"subtype\":\"compact_boundary\"}\n";
        std::fs::write(
            logs.join(format!("{id}.jsonl")),
            turn(id, &shop, 1).replace("\"input_tokens\":5", "\"input_tokens\":200000") + more,
        )
        .unwrap();
    }
    // The agent is this shell; the other session is some other process.
    let live = t.here.join(".claude/sessions");
    std::fs::create_dir_all(&live).unwrap();
    let script = format!(
        r#"write() {{ printf '{{"pid":%s,"sessionId":"%s","cwd":"{cwd}","startedAt":1,"status":"busy","kind":"interactive"}}' "$1" "$2" > "{live}/$1.json"; }}
sleep 30 & o=$!
write $$ {mine}; write $o {other}
"$FLEET" here --json; echo ==; "$FLEET" handoff; echo ==
echo short | "$FLEET" handoff --notes - 2>&1; echo ==
printf '## Goal\nA shop that sells.\n## Next\nWrite the tests for "cart", then ask before the release.\n%80s' . | "$FLEET" handoff --notes -
kill $o"#,
        cwd = shop.display(),
        live = live.display()
    );
    let o = Command::new("sh")
        .args(["-c", &script])
        .env_clear()
        .env("HOME", &t.here)
        .env("FLEET", env!("CARGO_BIN_EXE_fleet"))
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", t.here.join("bin").display()),
        )
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let out = String::from_utf8(o.stdout).unwrap();
    let err = String::from_utf8_lossy(&o.stderr);
    let parts: Vec<&str> = out.split("==\n").collect();
    assert_eq!(parts.len(), 4, "{out}{err}");
    let h: Value = serde_json::from_str(parts[0]).unwrap();
    assert_eq!(h["session_id"], mine);
    assert_eq!(h["context_tokens"], 200_000);
    assert_eq!(
        (&h["summarized"], &h["others_working_here"]),
        (&1.into(), &1.into())
    );
    assert_eq!(h["advice"], "hand_over_soon");
    assert!(parts[1].contains("Nothing is handed over yet"), "{out}");
    assert!(parts[2].contains("too short"), "{out}");

    // No terminal that can open a tab: the command is printed, and works once.
    let line = parts[3].lines().find(|l| l.contains("--task-file"));
    let line = line.unwrap_or_else(|| panic!("{out}{err}")).trim();
    assert!(!line.contains("cart"), "{line}");
    let told = r#"{ pwd; printf '%s\n' "$@"; } > "$HOME/told""#;
    exe(&t.here.join("bin/claude"), told);
    let go = || {
        Command::new("sh")
            .args(["-c", line])
            .env_clear()
            .env("HOME", &t.here)
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", t.here.join("bin").display()),
            )
            .output()
            .unwrap()
    };
    let o = go();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let told = std::fs::read_to_string(t.here.join("told")).unwrap();
    assert!(told.lines().next().unwrap().ends_with("/shop"), "{told}");
    for part in [
        "--permission-mode",
        "Write the tests for \"cart\"",
        "Branch: feature",
        "1 file not committed: a.txt",
        "first step",
    ] {
        assert!(told.contains(part), "{part}: {told}");
    }
    assert!(!go().status.success(), "the message is read once");
}

/// Herdr's desktop app on a computer: a `herdr-core` that starts what it is
/// told, in a session of its own as a terminal does, and writes down how.
/// Terminal t1 is a tab of the space `sp1`; t2 is a helper that t1 started.
fn herdr_app(home: &Path) -> PathBuf {
    let (bin, terminals) = (home.join(".local/bin"), home.join("hc"));
    std::fs::create_dir_all(&terminals).unwrap();
    exe(
        &bin.join("herdr-core"),
        r#"case "$1" in
get) case "$2" in
  t1) echo '{"address":"t1","parent":null,"labels":{"herdr.space":"sp1","herdr.tab":"tb1"}}';;
  t2) echo '{"address":"t2","parent":"t1","labels":{}}';;
  t9) echo "{\"address\":\"t9\",\"status\":$(cat "$HOME/hc/status" 2>/dev/null || echo null)}";;
  *) echo '{"error":{"message":"no such terminal"}}'; exit 1;;
  esac;;
run) shift; how=
  while [ "$1" != -- ]; do
    case "$1" in --cwd) cwd=$2; shift 2;; --label) how="$how $2"; shift 2;; *) how="$how $1"; shift;; esac
  done; shift
  echo "$how" > "$HOME/hc/how"; cd "$cwd" || exit 1
  HC_TERMINAL_ID=t9 perl -e 'use POSIX; POSIX::setsid(); exec @ARGV' "$@" </dev/null >"$HOME/hc/out" 2>&1 &
  echo '{"address":"t9","state":"live"}';;
read) echo "the screen of $2";;
esac"#,
    );
    // The agent goes on as a program whose environment can be read: macOS hides
    // that of its own ones, like `sleep`.
    let agent = std::fs::read_to_string(bin.join("claude")).unwrap();
    let lasting = "exec perl -e 'alarm 90; exec @ARGV' fleet watch >/dev/null";
    let agent = agent.replace("exec sleep 20", lasting);
    std::fs::write(bin.join("claude"), agent).unwrap();
    // A login shell finds the agent as the person set it up.
    let own = "PATH=\"$HOME/.local/bin:$PATH\"; export PATH\n";
    std::fs::write(home.join(".profile"), own).unwrap();
    terminals
}

#[test]
fn work_starts_in_a_tab_of_the_herdr_app() {
    let t = Two::new();
    let app = herdr_app(&t.there);
    let how = || std::fs::read_to_string(app.join("how")).unwrap();
    let there = |marks: &[(&str, &str)], args: &[&str]| {
        let o = t.run_in(&t.there, ".local/bin", marks, args);
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(o.status.success(), "{args:?}: {err}");
        String::from_utf8(o.stdout).unwrap()
    };
    // From a helper of a tab: next to that tab, and neither its helper nor
    // gone with it.
    let helper = [("HC_TERMINAL_ID", "t2")];
    let task = ["--detach", "--json", "--", "agent-test", "do it"];
    let new = there(&helper, &[&["run", ".claude"], &task[..]].concat());
    let new: Value = serde_json::from_str(&new).unwrap();
    assert_eq!(new["pane"], serde_json::json!({"mux": "hc", "id": "t9"}));
    assert_eq!(
        (&new["space"], &new["session_id"]),
        (&"sp1".into(), &"s-there-1".into())
    );
    assert_eq!(how().trim(), "--json --bg --no-parent herdr.space=sp1");
    let asked = std::fs::read_to_string(t.there.join("screen")).unwrap();
    assert_eq!(asked, "asked: do it\n");

    // Fleet knows where it runs and reads its screen there, also from another
    // computer.
    for pane in ["t9", "hc:t9"] {
        let found = t.there(&["sessions", "--pane", pane, "--json"]);
        assert_eq!(found[0]["pane"], new["pane"]);
    }
    let screen = "the screen of t9\n";
    assert_eq!(there(&[], &["show", "s-there", "--print"]), screen);
    t.json(&["machines", "add", "box", "--json"]);
    let far = ["show", "s-there", "--on", "box"];
    assert_eq!(t.ok(&[&far[..], &["--print"]].concat()), screen);
    assert!(t.err(&far).contains("no terminal is attached"));

    // A handover opens a tab as well. Without a terminal of the app it goes to
    // the open window: to the space it shows, unless that is on another machine.
    let notes = t.there.join("notes.md");
    std::fs::write(&notes, format!("Goal: sell. Next: tests.{:>80}", ".")).unwrap();
    let notes = notes.display().to_string();
    let hand = ["handoff", "--session", "s-there", "--notes", &notes];
    let plan = |marks: &[(&str, &str)]| -> Value {
        serde_json::from_str(&there(marks, &[&hand[..], &["--plan"]].concat())).unwrap()
    };
    assert_eq!(plan(&helper)["opens_tab"], true);
    assert_eq!(plan(&[])["opens_tab"], false);
    exe(
        &t.there.join(".local/bin/herdr-app"),
        r#"[ "$1" = ls ] && echo '{"spaces":[
{"id":"far/sp7","machine":"far","active":true},{"id":"sp2","machine":null,"active":false},
{"id":"sp3","machine":null,"active":false}]}'"#,
    );
    let said = there(&[], &hand);
    assert!(said.contains("in a new tab of the Herdr app"), "{said}");
    assert_eq!(how().trim(), "--json --bg --no-parent herdr.space=sp2");
}

#[test]
fn an_agent_that_asks_before_it_begins_is_reported() {
    let t = Two::new();
    let app = herdr_app(&t.there);
    let status =
        r#"{"app":"claude-code","kind":"permission","msg":"trust this folder","state":"blocked"}"#;
    std::fs::write(app.join("status"), status).unwrap();
    // Without `agent-test` the agent writes no session down.
    let run = |more: &[&str]| {
        let args = [&["run", ".claude", "--detach"], more].concat();
        let marks = [("HC_TERMINAL_ID", "t1")];
        let o = t.run_in(&t.there, ".local/bin", &marks, &args);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    let since = std::time::Instant::now();
    let new: Value = serde_json::from_str(&run(&["--json"])).unwrap();
    // It doesn't look for the session until its time is up.
    assert!(since.elapsed().as_secs() < 15, "{:?}", since.elapsed());
    assert_eq!(new["session_id"], Value::Null);
    assert_eq!(new["state"], "waiting");
    assert_eq!(new["screen"], "the screen of t9");
    let said = run(&[]);
    assert!(
        said.contains("It asks something before it begins"),
        "{said}"
    );
    assert!(said.contains("the screen of t9"), "{said}");
}
