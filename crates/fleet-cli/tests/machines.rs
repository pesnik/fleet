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
        Command::new(env!("CARGO_BIN_EXE_fleet"))
            .args(args)
            .env_clear()
            .env("HOME", &self.here)
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.here.join("bin").display()),
            )
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap()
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
