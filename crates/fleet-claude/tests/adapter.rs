use fleet_claude::ClaudeCode;
use fleet_core::{
    AdapterManifest, AgentAdapter, AuthKind, Host, LimitKind, LimitMode, SessionStatus, Source,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

static N: AtomicU32 = AtomicU32::new(0);

struct TempHome(PathBuf);
impl TempHome {
    /// A copy of the synthetic fixture home.
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "fleet-claude-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        copy(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/home"),
            &dir,
        );
        TempHome(dir)
    }
    fn host(&self) -> Host {
        Host::with_home(&self.0)
    }
}
impl Drop for TempHome {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}
fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dst = to.join(e.file_name());
        if e.path().is_dir() {
            copy(&e.path(), &dst);
        } else {
            std::fs::copy(e.path(), dst).unwrap();
        }
    }
}

fn adapter() -> ClaudeCode {
    ClaudeCode::with_extra_dirs(vec![])
}

#[test]
fn manifest_matches_spec() {
    let a = adapter();
    let m: &AdapterManifest = a.manifest();
    assert_eq!(m.id, "claude-code");
    assert_eq!(m.runs, vec!["claude"]);
    assert_eq!(m.min_probe_interval_secs, 900);
    assert_eq!(m.vendor_terms.len(), 3);
    let a = ClaudeCode::with_extra_dirs(vec!["~/custom/".into()]);
    assert!(a.manifest().reads.contains(&"~/custom/**".to_string()));
}

#[test]
fn discovers_default_named_config_and_extra_profiles() {
    let t = TempHome::new();
    std::fs::create_dir_all(t.0.join("elsewhere")).unwrap();
    let a = ClaudeCode::with_extra_dirs(vec![
        "~/elsewhere".into(),
        "~/.claude-work/".into(),
        "~/missing".into(),
    ]);
    let ps = a.discover(&t.host()).unwrap();
    let labels: Vec<_> = ps.iter().map(|p| p.label.as_str()).collect();
    // `.claude-nostate` has no state file; the duplicate `.claude-work` entry is dropped.
    assert_eq!(labels, ["default", "work", "config", "elsewhere"]);
    assert_eq!(
        ps[0].id,
        format!("claude-code:{}", t.0.join(".claude").display())
    );
    assert!(ps.iter().all(|p| p.agent == "claude-code"));
}

#[test]
fn default_profile_included_with_only_state_file() {
    let t = TempHome::new();
    std::fs::remove_dir_all(t.0.join(".claude")).unwrap();
    let ps = adapter().discover(&t.host()).unwrap();
    assert_eq!(ps[0].label, "default");
}

#[test]
fn identity_from_state_file() {
    let t = TempHome::new();
    let h = t.host();
    let a = adapter();
    let ps = a.discover(&h).unwrap();
    let id = a.identity(&h, &ps[0]).unwrap().unwrap();
    assert_eq!(id.auth, AuthKind::Subscription);
    assert_eq!(id.account_id.as_deref(), Some("acc-0001"));
    assert_eq!(id.org_id.as_deref(), Some("org-0001"));
    assert_eq!(id.org_name.as_deref(), Some("Example Org"));
    assert_eq!(id.plan.as_deref(), Some("team"));
    assert_eq!(id.email.as_deref(), Some("user@example.invalid"));
    // No organizationType -> billingType.
    let work = a.identity(&h, &ps[1]).unwrap().unwrap();
    assert_eq!(work.plan.as_deref(), Some("stripe_subscription"));
    // No state file -> None.
    let cfg = a.identity(&h, &ps[2]).unwrap();
    assert!(cfg.is_none());
}

#[test]
fn identity_without_oauth_account_is_unknown() {
    let t = TempHome::new();
    std::fs::write(t.0.join(".claude.json"), "{}").unwrap();
    let a = adapter();
    let ps = a.discover(&t.host()).unwrap();
    let id = a.identity(&t.host(), &ps[0]).unwrap().unwrap();
    assert_eq!(id.auth, AuthKind::Unknown);
    assert!(id.account_id.is_none());
}

#[test]
fn cached_limits() {
    let t = TempHome::new();
    let h = t.host();
    let a = adapter();
    let ps = a.discover(&h).unwrap();
    let l = a.limits(&h, &ps[0], LimitMode::Cached).unwrap();
    let get = |k: &str| {
        l.iter()
            .find(|w| w.native_kind == k)
            .unwrap_or_else(|| panic!("missing {k}"))
    };
    let five = get("five_hour");
    assert_eq!(five.kind, LimitKind::Rolling);
    assert_eq!(five.percent, Some(12.5)); // precise wins
    assert_eq!(five.source, Source::Cache);
    assert_eq!(five.observed_at.timestamp_millis(), 1797561435984);
    assert!(five.resets_at.is_some());
    assert_eq!(get("seven_day").kind, LimitKind::Weekly);
    assert_eq!(get("seven_day").percent, Some(27.0));
    let sonnet = get("seven_day_sonnet");
    assert_eq!(
        (sonnet.kind.clone(), sonnet.scope.as_deref()),
        (LimitKind::Weekly, Some("sonnet"))
    );
    assert!(sonnet.resets_at.is_none());
    assert_eq!(get("future_window").kind, LimitKind::Other);
    let extra = get("extra_usage");
    assert_eq!(
        (extra.kind.clone(), extra.percent, extra.used, extra.limit),
        (LimitKind::Credits, Some(25.0), Some(1250.0), Some(5000.0))
    );
    // Null windows, non-objects and objects without numeric utilization are skipped.
    for k in ["seven_day_opus", "pace", "indicator", "usage_scopes"] {
        assert!(l.iter().all(|w| w.native_kind != k), "{k}");
    }
    assert_eq!(l.len(), 6);
    // Disabled extra usage is skipped.
    let w = a.limits(&h, &ps[1], LimitMode::Cached).unwrap();
    assert_eq!(w.len(), 1);
}

#[test]
fn probe_mode_falls_back_to_cache_when_claude_unavailable() {
    let t = TempHome::new();
    let h = t.host();
    let a = adapter();
    let ps = a.discover(&h).unwrap();
    // Not asserting on `claude`'s presence: this must never fail either way, and the
    // test environment must not trigger a real probe, so only run it with a scrubbed PATH.
    let saved = std::env::var_os("PATH");
    std::env::set_var("PATH", "/nonexistent");
    let l = a.limits(&h, &ps[0], LimitMode::Probe).unwrap();
    if let Some(p) = saved {
        std::env::set_var("PATH", p);
    }
    assert!(l.iter().all(|w| w.source == Source::Cache));
    assert_eq!(l.len(), 6);
}

#[test]
fn sessions_mapping() {
    let t = TempHome::new();
    let h = t.host();
    let a = adapter();
    let ps = a.discover(&h).unwrap();
    let dir = t.0.join(".claude/sessions");
    let me = std::process::id();
    std::fs::write(
        dir.join(format!("{me}.json")),
        format!(r#"{{"pid":{me},"sessionId":"sess-a","cwd":"/tmp/proj","name":"demo","status":"busy","version":"1.2.3","startedAt":1797561435984,"statusUpdatedAt":1797561436984}}"#),
    )
    .unwrap();
    std::fs::write(
        dir.join("4000000.json"),
        r#"{"pid":4000000,"status":"waiting"}"#,
    )
    .unwrap();
    std::fs::write(dir.join("5.json"), "not json").unwrap();
    std::fs::write(dir.join("notes.json"), r#"{"pid":1}"#).unwrap();
    std::fs::write(dir.join("12.json.bak"), r#"{"pid":12}"#).unwrap();
    std::fs::write(dir.join("6.json"), r#"{"sessionId":"no-pid"}"#).unwrap();
    let mut s = a.sessions(&h, &ps[0]).unwrap();
    s.sort_by_key(|x| x.pid);
    assert_eq!(s.len(), 2);
    let live = s.iter().find(|x| x.session_id == "sess-a").unwrap();
    assert!(live.alive);
    assert_eq!(live.status, SessionStatus::Working);
    assert_eq!(live.name.as_deref(), Some("demo"));
    assert_eq!(live.version.as_deref(), Some("1.2.3"));
    assert_eq!(live.started_at.unwrap().timestamp_millis(), 1797561435984);
    assert_eq!(
        live.status_updated_at.unwrap().timestamp_millis(),
        1797561436984
    );
    let dead = s.iter().find(|x| x.pid == Some(4000000)).unwrap();
    assert!(!dead.alive);
    assert_eq!(dead.status, SessionStatus::Waiting);
    assert_eq!(dead.session_id, "4000000");
    // Profile without a sessions dir.
    assert!(a.sessions(&h, &ps[1]).unwrap().is_empty());
}

#[test]
fn activity_dedupes_and_resumes_from_cursor() {
    let t = TempHome::new();
    let h = t.host();
    let a = adapter();
    let ps = a.discover(&h).unwrap();
    let b1 = a.activity(&h, &ps[0], None).unwrap();
    assert_eq!(b1.requests.len(), 3, "{:#?}", b1.requests);
    let r1 = b1
        .requests
        .iter()
        .find(|r| r.request_id == "msg_1:req_1")
        .unwrap();
    // The streamed repeat with the larger output wins.
    assert_eq!(r1.output_tokens, 50);
    assert_eq!(
        (
            r1.input_tokens,
            r1.cache_read_tokens,
            r1.cache_write_5m_tokens,
            r1.cache_write_1h_tokens
        ),
        (10, 100, 20, 30)
    );
    assert_eq!(r1.thinking_tokens, Some(7));
    assert_eq!(r1.effort.as_deref(), Some("high"));
    assert_eq!(
        (r1.speed.as_deref(), r1.inference_geo.as_deref()),
        (Some("standard"), Some("us"))
    );
    assert_eq!(r1.session_id, "s1");
    assert_eq!(r1.project.as_deref(), Some("/tmp/proj"));
    assert_eq!(r1.git_branch.as_deref(), Some("main"));
    assert!(!r1.is_subagent);
    assert!(r1.ts.is_some());
    let r2 = b1
        .requests
        .iter()
        .find(|r| r.request_id == "msg_2:req_2")
        .unwrap();
    assert_eq!(r2.cache_write_5m_tokens, 9); // fallback from cache_creation_input_tokens
    let sub = b1
        .requests
        .iter()
        .find(|r| r.request_id == "msg_3:req_3")
        .unwrap();
    assert!(sub.is_subagent);
    assert!(b1
        .requests
        .iter()
        .all(|r| r.model.as_deref() != Some("<synthetic>")));

    // Nothing new: empty batch, same cursor.
    let b2 = a.activity(&h, &ps[0], Some(&b1.cursor)).unwrap();
    assert!(b2.requests.is_empty());
    assert_eq!(b2.cursor, b1.cursor);

    // Append one complete line and one partial line: only the complete one is returned.
    use std::io::Write;
    let f = t.0.join(".claude/projects/-tmp-proj/s1.jsonl");
    let mut file = std::fs::OpenOptions::new().append(true).open(&f).unwrap();
    writeln!(file, r#"{{"type":"assistant","sessionId":"s1","requestId":"req_4","message":{{"id":"msg_4","model":"model-a","usage":{{"input_tokens":1,"output_tokens":1}}}}}}"#).unwrap();
    write!(
        file,
        r#"{{"type":"assistant","sessionId":"s1","requestId":"req_5","mess"#
    )
    .unwrap();
    drop(file);
    let b3 = a.activity(&h, &ps[0], Some(&b2.cursor)).unwrap();
    assert_eq!(b3.requests.len(), 1);
    assert_eq!(b3.requests[0].request_id, "msg_4:req_4");

    // The partial line is completed later and then picked up.
    let mut file = std::fs::OpenOptions::new().append(true).open(&f).unwrap();
    writeln!(
        file,
        r#"age":{{"id":"msg_5","model":"model-a","usage":{{"output_tokens":2}}}}}}"#
    )
    .unwrap();
    drop(file);
    let b4 = a.activity(&h, &ps[0], Some(&b3.cursor)).unwrap();
    assert_eq!(b4.requests.len(), 1);
    assert_eq!(b4.requests[0].request_id, "msg_5:req_5");

    // A shrunken file restarts from zero.
    std::fs::write(
        &f,
        std::fs::read_to_string(&f)
            .unwrap()
            .lines()
            .nth(1)
            .unwrap()
            .to_string()
            + "\n",
    )
    .unwrap();
    let b5 = a.activity(&h, &ps[0], Some(&b4.cursor)).unwrap();
    assert_eq!(b5.requests.len(), 1);
    assert_eq!(b5.requests[0].request_id, "msg_1:req_1");
}

#[test]
fn credentials_files_are_never_read() {
    let t = TempHome::new();
    let secret = "SECRET-TOKEN-VALUE";
    for dir in [".claude", ".claude-work", ".claude/projects/-tmp-proj"] {
        let p = t.0.join(dir).join(".credentials.json");
        std::fs::write(
            &p,
            format!(r#"{{"claudeAiOauth":{{"accessToken":"{secret}"}}}}"#),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o000)).unwrap();
        }
    }
    let h = t.host();
    let a = adapter();
    // The host refuses the file outright, even though the manifest covers it.
    assert!(h
        .read_to_string(a.manifest(), &t.0.join(".claude/.credentials.json"))
        .is_err());
    let ps = a.discover(&h).unwrap();
    let mut dump = format!("{ps:?}");
    for p in &ps {
        dump += &format!("{:?}", a.identity(&h, p).unwrap());
        dump += &format!("{:?}", a.limits(&h, p, LimitMode::Cached).unwrap());
        dump += &format!("{:?}", a.sessions(&h, p).unwrap());
        dump += &format!("{:?}", a.activity(&h, p, None).unwrap());
    }
    assert!(!dump.contains(secret));
    assert!(!dump.contains("credentials"));
    // Restore permissions so cleanup works everywhere.
    #[cfg(unix)]
    for dir in [".claude", ".claude-work", ".claude/projects/-tmp-proj"] {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            t.0.join(dir).join(".credentials.json"),
            std::fs::Permissions::from_mode(0o600),
        )
        .unwrap();
    }
}
