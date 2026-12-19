use fleet_core::{AgentAdapter, Host, LimitMode, SessionStatus};
use fleet_grok::GrokBuild;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

static N: AtomicU32 = AtomicU32::new(0);

/// A synthetic user folder with a Grok home in `.grok`.
struct T(PathBuf);
impl T {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "fleet-grok-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let t = T(std::fs::canonicalize(dir).unwrap());
        let now = chrono::Utc::now().to_rfc3339();
        t.write(".grok/config.toml", "[models]\ndefault = \"grok-4.7\"\n");
        // A credential file the adapter must never open.
        t.write(
            ".grok/auth.json",
            "not json: reading this would fail the test",
        );
        t.write(
            ".grok/active_sessions.json",
            &format!(
                r#"[{{"session_id":"s1","pid":{},"pid_start":0,"cwd":"/work/app","opened_at":"{now}"}},
                    {{"session_id":"gone","pid":999999,"pid_start":0,"cwd":"/x","opened_at":"{now}"}}]"#,
                std::process::id()
            ),
        );
        t.write(
            ".grok/agent-host/sessions/s1/meta.json",
            r#"{"schemaVersion":1,"sessionId":"s1","title":"Fix the login page","workspacePaths":["/work/app"],"createdAtMs":1797646795236,"updatedAtMs":1797646811206}"#,
        );
        t.write(".grok/agent-host/sessions/s1/grok-last-active-at", &now);
        t.write(".grok/agent-host/sessions/s1/grok-session-effort", "high\n");
        t.write(
            ".grok/agent-host/sessions/s1/usage.json",
            r#"{"sessionId":"s1","turns":[
                {"turnNumber":1,"turnId":"t1","endedAt":"2026-12-18T10:00:00Z","primaryModelId":"grok-4.7",
                 "modelUsage":{"grok-4.7":{"inputTokens":1000,"outputTokens":40,"cachedReadTokens":900,"reasoningTokens":10}}},
                {"turnNumber":2,"turnId":"t2","endedAt":"2026-12-18T10:05:00Z","primaryModelId":"grok-4.7",
                 "modelUsage":{"grok-4.7":{"inputTokens":2000,"outputTokens":60,"cachedReadTokens":1900}}}
            ]}"#,
        );
        t
    }
    fn write(&self, rel: &str, body: &str) {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }
    fn host(&self) -> Host {
        Host::with_home(&self.0)
    }
    fn adapter(&self) -> GrokBuild {
        GrokBuild::custom(self.0.join("fleet-homes"), vec![], vec![])
    }
}
impl Drop for T {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

#[test]
fn finds_the_grok_home_and_its_running_session() {
    let t = T::new();
    let g = t.adapter();
    let homes = g.discover(&t.host()).unwrap();
    assert_eq!(homes.len(), 1);
    let h = &homes[0];
    assert_eq!(
        (h.label.as_str(), h.layout.as_str(), h.auto),
        ("grok", "default", true)
    );
    assert_eq!(h.agent, "grok-build");

    let s = g.sessions(&t.host(), h).unwrap();
    assert_eq!(s.len(), 1, "the session whose process is gone is left out");
    assert_eq!(s[0].session_id, "s1");
    assert_eq!(s[0].name.as_deref(), Some("Fix the login page"));
    assert_eq!(s[0].status, SessionStatus::Working);
    assert_eq!(s[0].cwd.as_deref(), Some(std::path::Path::new("/work/app")));
    assert_eq!(
        g.session_title(&t.host(), h, "s1").as_deref(),
        Some("Fix the login page")
    );
}

#[test]
fn reads_turn_usage_once_per_change() {
    let t = T::new();
    let g = t.adapter();
    let h = g.discover(&t.host()).unwrap().remove(0);
    let b = g.activity(&t.host(), &h, None).unwrap();
    assert_eq!(b.requests.len(), 2);
    let r = &b.requests[0];
    assert_eq!(
        (r.input_tokens, r.cache_read_tokens, r.output_tokens),
        (100, 900, 40)
    );
    assert_eq!(r.project.as_deref(), Some("/work/app"));
    assert_eq!(r.effort.as_deref(), Some("high"));
    // Nothing changed: nothing read again.
    let again = g.activity(&t.host(), &h, Some(&b.cursor)).unwrap();
    assert!(again.requests.is_empty());
}

#[test]
fn file_reads_never_run_grok_and_credentials_stay_closed() {
    let t = T::new();
    let g = t.adapter();
    let h = g.discover(&t.host()).unwrap().remove(0);
    // Cached reads: nothing to say, and no command run.
    assert_eq!(g.login_model(), fleet_core::LoginModel::AskCli);
    assert!(g.login(&t.host(), &h, LimitMode::Cached).unwrap().is_none());
    assert!(g
        .limits(&t.host(), &h, LimitMode::Cached)
        .unwrap()
        .is_empty());
    // The host refuses credential files even if an adapter asked.
    assert!(t
        .host()
        .read_to_string(g.manifest(), &h.path.join("auth.json"))
        .is_err());
}

#[test]
fn resumes_in_the_same_home_but_does_not_move_conversations_yet() {
    let t = T::new();
    let g = t.adapter();
    let h = g.discover(&t.host()).unwrap().remove(0);
    let plan = g.continue_session(&t.host(), &h, &h, "s1").unwrap();
    assert_eq!(plan.launch.args, ["--resume", "s1"]);
    let other = fleet_core::Home {
        id: "grok-build:/elsewhere".into(),
        path: "/elsewhere".into(),
        label: "work".into(),
        ..h.clone()
    };
    let e = g.continue_session(&t.host(), &h, &other, "s1").unwrap_err();
    // It can only go on where it is: no advice that would fail.
    assert!(e.to_string().contains("resume it in") && !e.to_string().contains("--fresh"));
    assert!(g.continue_session(&t.host(), &h, &h, "../x").is_err());
}
