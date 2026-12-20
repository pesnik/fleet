use fleet_claude::ClaudeCode;
use fleet_core::{
    AgentAdapter, Attribution, AuthKind, Home, Host, LimitKind, LimitMode, LoginSource,
    RequestRecord, SessionStatus, Source,
};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

static N: AtomicU32 = AtomicU32::new(0);

struct T(PathBuf);
impl T {
    /// A copy of the synthetic fixture home (canonical path: temp dirs may be symlinks).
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
        T(std::fs::canonicalize(dir).unwrap())
    }
    fn host(&self) -> Host {
        Host::with_home(&self.0)
    }
    fn adapter(&self) -> ClaudeCode {
        ClaudeCode::custom(self.0.join("fleet-homes"), vec![], vec![])
    }
    fn write(&self, rel: &str, body: &str) {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }
    fn default_home(&self) -> Home {
        self.adapter().discover(&self.host()).unwrap().remove(0)
    }
}
impl Drop for T {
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

const STATE: &str = r#"{"oauthAccount":{"accountUuid":"a1","organizationUuid":"o1","organizationName":"Org","emailAddress":"u@example.invalid","organizationType":"claude_max"}}"#;

fn find<'a>(hs: &'a [Home], label: &str) -> &'a Home {
    hs.iter()
        .find(|h| h.label == label)
        .unwrap_or_else(|| panic!("no home {label}: {hs:?}"))
}

fn rline(id: &str, out: u32) -> String {
    format!(
        r#"{{"type":"assistant","timestamp":"2026-12-18T02:00:00.000Z","sessionId":"x","requestId":"r_{id}","message":{{"id":"m_{id}","model":"model-a","usage":{{"input_tokens":1,"output_tokens":{out}}}}}}}"#
    ) + "\n"
}

fn owner(acc: &str) -> String {
    format!(r#"{{"type":"session-owner","accountUuid":"{acc}","organizationUuid":"o"}}"#) + "\n"
}

#[test]
fn manifest_matches_spec() {
    let a = ClaudeCode::custom(
        "/data/fleet/homes/claude-code".into(),
        vec!["~/envhome".into()],
        vec!["/x/extra/".into()],
    );
    let m = a.manifest();
    assert_eq!(m.id, "claude-code");
    assert_eq!(m.runs, vec!["claude"]);
    assert_eq!(m.min_probe_interval_secs, 900);
    assert_eq!(m.vendor_terms.len(), 3);
    for r in [
        "~/.claude.json",
        "~/.claude/**",
        "~/.claude-*/**",
        "~/.config/claude/**",
        "~/.cloak/profiles/**",
        "~/.claudenv/accounts/**",
        "/data/fleet/homes/claude-code/**",
        "~/envhome/**",
        "/x/extra",
        "/x/extra/**",
    ] {
        assert!(m.reads.contains(&r.to_string()), "reads {r}");
    }
    for w in [
        "~/.claude/projects/**",
        "~/.claude-*/projects/**",
        "~/envhome/projects/**",
        "/x/extra/projects/**",
    ] {
        assert!(m.writes.contains(&w.to_string()), "writes {w}");
    }
}

#[test]
fn discovers_every_layout_with_auto_flags() {
    let t = T::new();
    t.write(".config/claude/projects/p/x.jsonl", "");
    t.write("fleet-homes/work/.claude.json", "{}");
    t.write("envhome/.claude.json", "{}");
    t.write(".cloak/profiles/c1/.claude.json", "{}");
    t.write(".cloak/profiles/c2/projects/p/x.jsonl", "");
    t.write(".cloak/profiles/empty/readme", "");
    t.write(".claudenv/accounts/n1/.claude.json", "{}");
    t.write(".claude-dash/.claude.json", "{}");
    let a = ClaudeCode::custom(
        t.0.join("fleet-homes"),
        vec!["~/envhome/".into(), "~/nothere".into()],
        vec![],
    );
    let hs = a.discover(&t.host()).unwrap();
    let got: Vec<(&str, &str, bool)> = hs
        .iter()
        .map(|h| (h.layout.as_str(), h.label.as_str(), h.auto))
        .collect();
    // `.claude-work` from the fixture is a dash home; `.claude-nostate` has no state file.
    assert_eq!(
        got,
        [
            ("default", "default", true),
            ("xdg", "xdg", true),
            ("fleet", "work", true),
            ("env", "envhome", true),
            ("claude-dash", "dash", false),
            ("claude-dash", "work", false),
            ("cloak", "c1", false),
            ("cloak", "c2", false),
            ("claudenv", "n1", false),
        ]
    );
    assert_eq!(
        hs[0].id,
        format!("claude-code:{}", t.0.join(".claude").display())
    );
    assert!(hs.iter().all(|h| h.agent == "claude-code"));
}

#[test]
fn discovery_dedupes_by_canonical_path_and_handles_state_file_only() {
    let t = T::new();
    // The same dir named by env and found as dash home: first layout wins.
    let a = ClaudeCode::custom(
        t.0.join("fleet-homes"),
        vec!["~/.claude-work".into()],
        vec![],
    );
    let hs = a.discover(&t.host()).unwrap();
    assert_eq!(
        hs.iter()
            .filter(|h| h.label == ".claude-work" || h.label == "work")
            .count(),
        1
    );
    assert_eq!(find(&hs, ".claude-work").layout, "env");
    // A symlink to a home is the same home.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(t.0.join(".claude-work"), t.0.join(".claude-alias")).unwrap();
        let hs = t.adapter().discover(&t.host()).unwrap();
        assert_eq!(hs.iter().filter(|h| h.layout == "claude-dash").count(), 1);
    }
    // Only the state file exists: still a default home.
    std::fs::remove_dir_all(t.0.join(".claude")).unwrap();
    let hs = t.adapter().discover(&t.host()).unwrap();
    assert_eq!(hs[0].label, "default");
}

#[test]
fn home_at_canonicalizes_and_labels() {
    let t = T::new();
    let h = t
        .adapter()
        .home_at(&t.host(), &t.0.join(".claude-work"), "user")
        .unwrap();
    assert_eq!(
        (h.label.as_str(), h.layout.as_str(), h.auto),
        (".claude-work", "user", true)
    );
    assert_eq!(
        h.id,
        format!("claude-code:{}", t.0.join(".claude-work").display())
    );
}

#[test]
fn login_cached_signed_in_and_out() {
    let t = T::new();
    let (a, h) = (t.adapter(), t.host());
    let hs = a.discover(&h).unwrap();
    let o = a.login(&h, &hs[0], LimitMode::Cached).unwrap().unwrap();
    assert_eq!(o.auth, AuthKind::Subscription);
    assert_eq!(o.account.as_deref(), Some("anthropic:acc-0001:org-0001"));
    assert_eq!(o.org_name.as_deref(), Some("Example Org"));
    assert_eq!(o.email.as_deref(), Some("user@example.invalid"));
    assert_eq!(o.plan.as_deref(), Some("team"));
    assert_eq!(o.provider.as_deref(), Some("anthropic"));
    assert_eq!(o.source, LoginSource::StateFile);
    assert_eq!(o.home_id, hs[0].id);
    // billingType fallback.
    let work = a
        .login(&h, find(&hs, "work"), LimitMode::Cached)
        .unwrap()
        .unwrap();
    assert_eq!(work.plan.as_deref(), Some("stripe_subscription"));
    // Signed out: state file without oauthAccount.
    t.write(".claude.json", "{}");
    let o = a.login(&h, &hs[0], LimitMode::Cached).unwrap().unwrap();
    assert_eq!((o.auth, o.account), (AuthKind::None, None));
    // No state file at all.
    std::fs::remove_file(t.0.join(".claude.json")).unwrap();
    assert!(a.login(&h, &hs[0], LimitMode::Cached).unwrap().is_none());
}

#[test]
fn non_default_home_reads_its_own_state_file() {
    let t = T::new();
    t.write(".claude-work/.claude.json", STATE);
    let h = t.host();
    let a = t.adapter();
    let hs = a.discover(&h).unwrap();
    let o = a
        .login(&h, find(&hs, "work"), LimitMode::Cached)
        .unwrap()
        .unwrap();
    assert_eq!(o.account.as_deref(), Some("anthropic:a1:o1"));
    assert_eq!(o.plan.as_deref(), Some("max"));
}

#[test]
fn commands_set_config_dir_except_for_default() {
    let t = T::new();
    let a = t.adapter();
    let def = t.default_home();
    let work = a
        .home_at(&t.host(), &t.0.join(".claude-work"), "user")
        .unwrap();
    let l = a.login_command(&def);
    assert_eq!(
        (l.program.as_str(), l.args.clone()),
        ("claude", vec!["auth".to_string(), "login".into()])
    );
    assert_eq!(l.env, vec![("CLAUDE_CONFIG_DIR".to_string(), None)]);
    let l = a.launch_command(&work, &["--model".into(), "x".into()]);
    assert_eq!(l.args, ["--model", "x"]);
    assert_eq!(
        l.env,
        vec![(
            "CLAUDE_CONFIG_DIR".to_string(),
            Some(work.path.to_string_lossy().to_string())
        )]
    );
}

#[test]
fn cached_limits() {
    let t = T::new();
    let (a, h) = (t.adapter(), t.host());
    let hs = a.discover(&h).unwrap();
    let l = a.limits(&h, &hs[0], LimitMode::Cached).unwrap();
    let get = |k: &str| {
        l.iter()
            .find(|w| w.native_kind == k)
            .unwrap_or_else(|| panic!("missing {k}"))
    };
    let five = get("five_hour");
    assert_eq!(five.kind, LimitKind::Rolling);
    assert_eq!(five.percent, Some(12.5));
    assert_eq!(five.source, Source::Cache);
    assert_eq!(five.home_id, hs[0].id);
    assert!(five.account.is_none());
    assert_eq!(five.observed_at.timestamp_millis(), 1797561435984);
    assert_eq!(get("seven_day").kind, LimitKind::Weekly);
    assert_eq!(get("seven_day_sonnet").scope.as_deref(), Some("sonnet"));
    assert_eq!(get("future_window").kind, LimitKind::Other);
    let extra = get("extra_usage");
    assert_eq!(
        (extra.kind.clone(), extra.used, extra.limit),
        (LimitKind::Credits, Some(1250.0), Some(5000.0))
    );
    assert_eq!(l.len(), 6);
    assert_eq!(
        a.limits(&h, find(&hs, "work"), LimitMode::Cached)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn a_limits_probe_fails_loudly_and_the_login_probe_falls_back_when_claude_is_unavailable() {
    // One test: it scrubs PATH so `claude` is never executed.
    let t = T::new();
    let (a, h) = (t.adapter(), t.host());
    let home = t.default_home();
    let saved = std::env::var_os("PATH");
    std::env::set_var("PATH", "/nonexistent");
    let l = a.limits(&h, &home, LimitMode::Probe);
    let o = a.login(&h, &home, LimitMode::Probe);
    if let Some(p) = saved {
        std::env::set_var("PATH", p);
    }
    // No live reading: an error, so the old one is shown with its age, not as new.
    assert!(l.is_err());
    let cached = a.limits(&h, &home, LimitMode::Cached).unwrap();
    assert!(cached.iter().all(|w| w.source == Source::Cache));
    assert_eq!(cached.len(), 6);
    let o = o.unwrap().unwrap();
    assert_eq!(o.source, LoginSource::StateFile);
    assert_eq!(o.auth, AuthKind::Subscription);
}

#[test]
fn sessions_mapping() {
    let t = T::new();
    let (a, h) = (t.adapter(), t.host());
    let home = t.default_home();
    let me = std::process::id();
    t.write(
        &format!(".claude/sessions/{me}.json"),
        &format!(r#"{{"pid":{me},"sessionId":"sess-a","cwd":"/tmp/proj","name":"demo","status":"busy","version":"1.2.3","startedAt":1797561435984,"statusUpdatedAt":1797561436984}}"#),
    );
    t.write(
        ".claude/sessions/4000000.json",
        r#"{"pid":4000000,"status":"waiting"}"#,
    );
    t.write(".claude/sessions/5.json", "not json");
    t.write(".claude/sessions/notes.json", r#"{"pid":1}"#);
    t.write(".claude/sessions/6.json", r#"{"sessionId":"no-pid"}"#);
    let s = a.sessions(&h, &home).unwrap();
    assert_eq!(s.len(), 2);
    let live = s.iter().find(|x| x.session_id == "sess-a").unwrap();
    assert!(live.alive);
    assert_eq!(
        (live.status, live.name.as_deref()),
        (SessionStatus::Working, Some("demo"))
    );
    assert_eq!(live.home_id, home.id);
    let dead = s.iter().find(|x| x.pid == Some(4000000)).unwrap();
    assert!(!dead.alive);
    assert_eq!(dead.status, SessionStatus::Waiting);
    let hs = a.discover(&h).unwrap();
    assert!(a.sessions(&h, find(&hs, "work")).unwrap().is_empty());
}

fn by_id<'a>(rs: &'a [RequestRecord], id: &str) -> &'a RequestRecord {
    rs.iter()
        .find(|r| r.request_id == id)
        .unwrap_or_else(|| panic!("missing {id}"))
}

#[test]
fn activity_parses_dedupes_and_stamps() {
    let t = T::new();
    let (a, h) = (t.adapter(), t.host());
    let home = t.default_home();
    let b1 = a.activity(&h, &home, None).unwrap();
    assert_eq!(b1.requests.len(), 3, "{:#?}", b1.requests);
    let r1 = by_id(&b1.requests, "msg_1:req_1");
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
    assert_eq!(
        (r1.thinking_tokens, r1.effort.as_deref()),
        (Some(7), Some("high"))
    );
    assert_eq!(
        (
            r1.session_id.as_str(),
            r1.project.as_deref(),
            r1.git_branch.as_deref()
        ),
        ("s1", Some("/tmp/proj"), Some("main"))
    );
    assert_eq!(r1.home_id, home.id);
    assert_eq!(r1.account.as_deref(), Some("anthropic:acc-0001:org-0001"));
    assert_eq!(r1.attribution, Attribution::Stamped);
    assert_eq!(
        (r1.provider.as_deref(), r1.credential.as_deref()),
        (Some("anthropic"), Some("login"))
    );
    assert_eq!(by_id(&b1.requests, "msg_2:req_2").cache_write_5m_tokens, 9);
    // The subagent file has no owner line: it inherits its parent's.
    let sub = by_id(&b1.requests, "msg_3:req_3");
    assert!(sub.is_subagent);
    assert_eq!(sub.session_id, "s1");
    assert_eq!(sub.account.as_deref(), Some("anthropic:acc-0001:org-0001"));
    assert_eq!(sub.attribution, Attribution::Stamped);
    assert!(b1
        .requests
        .iter()
        .all(|r| r.model.as_deref() != Some("<synthetic>")));
}

#[test]
fn activity_cursor_resumes_preserves_owner_and_handles_partial_and_shrunk_files() {
    let t = T::new();
    let (a, h) = (t.adapter(), t.host());
    let home = t.default_home();
    let b1 = a.activity(&h, &home, None).unwrap();
    let b2 = a.activity(&h, &home, Some(&b1.cursor)).unwrap();
    assert!(b2.requests.is_empty());
    assert_eq!(b2.cursor, b1.cursor);

    let f = t.0.join(".claude/projects/-tmp-proj/s1.jsonl");
    let mut file = std::fs::OpenOptions::new().append(true).open(&f).unwrap();
    file.write_all(rline("4", 1).as_bytes()).unwrap();
    let partial = rline("5", 2);
    let (p1, p2) = partial.split_at(40);
    file.write_all(p1.as_bytes()).unwrap();
    drop(file);
    // Owner stamp from the first call still applies; the partial line waits.
    let b3 = a.activity(&h, &home, Some(&b2.cursor)).unwrap();
    assert_eq!(b3.requests.len(), 1);
    assert_eq!(b3.requests[0].request_id, "m_4:r_4");
    assert_eq!(b3.requests[0].attribution, Attribution::Stamped);
    assert_eq!(
        b3.requests[0].account.as_deref(),
        Some("anthropic:acc-0001:org-0001")
    );
    assert_eq!(b3.requests[0].provider.as_deref(), Some("anthropic"));
    let mut file = std::fs::OpenOptions::new().append(true).open(&f).unwrap();
    file.write_all(p2.as_bytes()).unwrap();
    drop(file);
    let b4 = a.activity(&h, &home, Some(&b3.cursor)).unwrap();
    assert_eq!(b4.requests.len(), 1);
    assert_eq!(b4.requests[0].request_id, "m_5:r_5");
    // The cursor is keyed by canonical path and records the owner.
    let key = f.to_string_lossy().to_string();
    assert_eq!(b4.cursor[&key]["a"], "anthropic:acc-0001:org-0001");
    assert_eq!(b4.cursor[&key]["p"], "anthropic");
    // A shrunk file restarts at zero (and forgets its old owner).
    std::fs::write(&f, rline("9", 1)).unwrap();
    let b5 = a.activity(&h, &home, Some(&b4.cursor)).unwrap();
    assert_eq!(b5.requests.len(), 1);
    assert_eq!(b5.requests[0].attribution, Attribution::Unknown);
    assert!(b5.requests[0].account.is_none());
}

#[test]
fn activity_owner_change_midfile_unknown_before_owner_and_unrecorded_route() {
    let t = T::new();
    let (a, h) = (t.adapter(), t.host());
    let home = t.default_home();
    let body = [
        rline("1", 1),
        owner("accA"),
        r#"{"type":"api-request-route","provider":"anthropic","credential":"unrecorded"}"#
            .to_string()
            + "\n",
        rline("2", 1),
        owner("accB"),
        r#"{"type":"api-request-route","provider":"bedrock","credential":"api_key"}"#.to_string()
            + "\n",
        rline("3", 1),
        "not json at all\n".to_string(),
        rline("4", 1),
    ]
    .concat();
    t.write(".claude/projects/-p2/sx.jsonl", &body);
    let rs = a.activity(&h, &home, None).unwrap().requests;
    let r = |id| by_id(&rs, id);
    assert_eq!(
        (r("m_1:r_1").account.clone(), r("m_1:r_1").attribution),
        (None, Attribution::Unknown)
    );
    assert_eq!(r("m_2:r_2").account.as_deref(), Some("anthropic:accA:o"));
    assert_eq!(
        (
            r("m_2:r_2").provider.as_deref(),
            r("m_2:r_2").credential.clone()
        ),
        (Some("anthropic"), None)
    );
    assert_eq!(r("m_3:r_3").account.as_deref(), Some("anthropic:accB:o"));
    assert_eq!(
        (
            r("m_3:r_3").provider.as_deref(),
            r("m_3:r_3").credential.as_deref()
        ),
        (Some("bedrock"), Some("api_key"))
    );
    assert_eq!(r("m_4:r_4").account.as_deref(), Some("anthropic:accB:o"));
}

#[test]
fn subagent_with_own_owner_keeps_it_and_orphan_is_unknown() {
    let t = T::new();
    let (a, h) = (t.adapter(), t.host());
    let home = t.default_home();
    t.write(
        ".claude/projects/-p3/s9.jsonl",
        &(owner("parent") + &rline("p", 1)),
    );
    t.write(
        ".claude/projects/-p3/s9/subagents/a.jsonl",
        &(owner("own") + &rline("a", 1)),
    );
    t.write(".claude/projects/-p3/s9/subagents/b.jsonl", &rline("b", 1));
    t.write(".claude/projects/-p3/s8/subagents/c.jsonl", &rline("c", 1));
    let rs = a.activity(&h, &home, None).unwrap().requests;
    assert_eq!(
        by_id(&rs, "m_a:r_a").account.as_deref(),
        Some("anthropic:own:o")
    );
    assert_eq!(
        by_id(&rs, "m_b:r_b").account.as_deref(),
        Some("anthropic:parent:o")
    );
    assert_eq!(by_id(&rs, "m_c:r_c").attribution, Attribution::Unknown);
}

#[cfg(unix)]
#[test]
fn symlinked_projects_tree_is_read_once() {
    let t = T::new();
    let (a, h) = (t.adapter(), t.host());
    // A shared tree used by the default home and by a second home; plus an alias inside one home.
    t.write("shared/-sp/ss.jsonl", &(owner("acc") + &rline("s", 1)));
    t.write(".claude-link/.claude.json", "{}");
    std::os::unix::fs::symlink(t.0.join("shared"), t.0.join(".claude-link/projects")).unwrap();
    let link = a.home_at(&h, &t.0.join(".claude-link"), "user").unwrap();
    assert_eq!(a.activity(&h, &link, None).unwrap().requests.len(), 1);
    std::os::unix::fs::symlink(t.0.join("shared/-sp"), t.0.join("shared/-alias")).unwrap();
    let b = a.activity(&h, &link, None).unwrap();
    assert_eq!(b.requests.len(), 1);
    assert_eq!(b.cursor.as_object().unwrap().len(), 1);
    assert!(b
        .cursor
        .as_object()
        .unwrap()
        .keys()
        .all(|k| k.contains("/shared/-sp/ss.jsonl")));
}

#[test]
fn continue_session_copies_never_overwrites_and_warns() {
    let t = T::new();
    let (a, h) = (t.adapter(), t.host());
    let from = t.default_home();
    let to = a.home_at(&h, &t.0.join(".claude-work"), "user").unwrap();
    let plan = a.continue_session(&h, &from, &to, "s1").unwrap();
    let dst = t.0.join(".claude-work/projects/-tmp-proj/s1.jsonl");
    let sub =
        t.0.join(".claude-work/projects/-tmp-proj/s1/subagents/agent-1.jsonl");
    assert_eq!(plan.copied, vec![dst.clone(), sub.clone()]);
    assert_eq!(
        std::fs::read(&dst).unwrap(),
        std::fs::read(t.0.join(".claude/projects/-tmp-proj/s1.jsonl")).unwrap()
    );
    assert_eq!(plan.launch.program, "claude");
    // The fixture's main thread ran at effort high (and named no claude-* model).
    assert_eq!(plan.launch.args, ["--resume", "s1", "--effort", "high"]);
    assert!(plan.warnings[0].contains("--effort high"));
    assert_eq!(
        plan.launch.env,
        vec![(
            "CLAUDE_CONFIG_DIR".to_string(),
            Some(to.path.to_string_lossy().to_string())
        )]
    );
    assert_eq!(plan.launch.cwd, None); // /tmp/proj does not exist in the sandbox
    assert_eq!(plan.warnings.len(), 5);
    assert!(plan.warnings[1].contains("prompt cache"));
    assert!(plan.warnings[2].contains("auto-continue"));
    assert_eq!(
        plan.warnings[3],
        "The copy in default stays as history; new turns are saved in .claude-work."
    );
    // Second time: nothing is copied and the target is untouched.
    std::fs::write(&dst, "edited\n").unwrap();
    let again = a.continue_session(&h, &from, &to, "s1").unwrap();
    assert!(again.copied.is_empty());
    assert_eq!(std::fs::read_to_string(&dst).unwrap(), "edited\n");
    // Unknown session, bad id.
    assert!(a.continue_session(&h, &from, &to, "nope").is_err());
    assert!(a.continue_session(&h, &from, &to, "../x").is_err());
}

#[test]
fn continue_session_uses_transcript_cwd_when_it_exists() {
    let t = T::new();
    let (a, h) = (t.adapter(), t.host());
    let work = t.0.join("workdir");
    std::fs::create_dir_all(&work).unwrap();
    t.write(
        ".claude/projects/-w/sw.jsonl",
        &format!(
            "{{\"type\":\"user\"}}\n{{\"type\":\"user\",\"cwd\":{}}}\n",
            serde_json::to_string(&work).unwrap()
        ),
    );
    let to = a.home_at(&h, &t.0.join(".claude-work"), "user").unwrap();
    let plan = a
        .continue_session(&h, &t.default_home(), &to, "sw")
        .unwrap();
    assert_eq!(plan.launch.cwd, Some(work));
}

#[test]
fn continue_session_refuses_target_outside_manifest() {
    let t = T::new();
    let (a, h) = (t.adapter(), t.host());
    let outside = std::env::temp_dir().join(format!("fleet-outside-{}", std::process::id()));
    std::fs::create_dir_all(&outside).unwrap();
    let to = a.home_at(&h, &outside, "user").unwrap();
    assert!(a
        .continue_session(&h, &t.default_home(), &to, "s1")
        .is_err());
    assert!(!outside.join("projects").exists());
    std::fs::remove_dir_all(&outside).ok();
    // The same home passed as an extra dir is allowed.
    let a2 = ClaudeCode::custom(t.0.join("fleet-homes"), vec![], vec![t.0.join("extra")]);
    let to = a2.home_at(&h, &t.0.join("extra"), "user").unwrap();
    assert!(a2
        .continue_session(&h, &t.default_home(), &to, "s1")
        .is_ok());
    assert!(t.0.join("extra/projects/-tmp-proj/s1.jsonl").exists());
}

#[test]
fn credentials_and_settings_are_never_read() {
    let t = T::new();
    let secret = "SECRET-TOKEN-VALUE";
    for dir in [".claude", ".claude-work", ".claude/projects/-tmp-proj"] {
        t.write(
            &format!("{dir}/.credentials.json"),
            &format!(r#"{{"accessToken":"{secret}"}}"#),
        );
    }
    t.write(
        ".claude/settings.json",
        &format!(r#"{{"env":{{"ANTHROPIC_AUTH_TOKEN":"{secret}"}}}}"#),
    );
    let (a, h) = (t.adapter(), t.host());
    assert!(h
        .read_to_string(a.manifest(), &t.0.join(".claude/.credentials.json"))
        .is_err());
    let hs = a.discover(&h).unwrap();
    let mut dump = format!("{hs:?}");
    for p in &hs {
        dump += &format!("{:?}", a.login(&h, p, LimitMode::Cached).unwrap());
        dump += &format!("{:?}", a.limits(&h, p, LimitMode::Cached).unwrap());
        dump += &format!("{:?}", a.sessions(&h, p).unwrap());
        dump += &format!("{:?}", a.activity(&h, p, None).unwrap());
    }
    to_dump_check(&dump, secret);
}

fn to_dump_check(dump: &str, secret: &str) {
    assert!(!dump.contains(secret));
    assert!(!dump.contains("credentials"));
    assert!(!dump.contains("settings.json"));
}

#[test]
fn session_title_prefers_the_users_name_then_the_latest_generated_one() {
    let t = T::new();
    let (a, h) = (t.adapter(), t.host());
    let home = t.default_home();
    let line = |ty: &str, key: &str, v: &str| {
        format!("{{\"type\":\"{ty}\",\"{key}\":\"{v}\",\"sessionId\":\"x\"}}\n")
    };
    t.write(
        ".claude/projects/-tmp-t/t1.jsonl",
        &(line("ai-title", "aiTitle", "First guess")
            + &line("ai-title", "aiTitle", "Better guess")),
    );
    assert_eq!(
        a.session_title(&h, &home, "t1").as_deref(),
        Some("Better guess")
    );
    t.write(
        ".claude/projects/-tmp-t/t2.jsonl",
        &(line("custom-title", "customTitle", "My name")
            + &line("ai-title", "aiTitle", "Generated")),
    );
    assert_eq!(a.session_title(&h, &home, "t2").as_deref(), Some("My name"));
    assert_eq!(a.session_title(&h, &home, "missing"), None);
    assert_eq!(a.session_title(&h, &home, "../t1"), None);
}

#[test]
fn a_session_stopped_by_a_limit_is_limited_until_the_reset() {
    let t = T::new();
    let (a, h) = (t.adapter(), t.host());
    let home = t.default_home();
    let me = std::process::id();
    let reset = chrono::Utc::now().timestamp() + 3600;
    t.write(
        &format!(".claude/sessions/{me}.json"),
        &format!(r#"{{"pid":{me},"sessionId":"lim","cwd":"/tmp/p.x","status":"idle"}}"#),
    );
    // Claude Code's project folder: every non-alphanumeric character becomes '-'.
    let ok = r#"{"type":"assistant","isSidechain":false,"message":{"content":[{"type":"text","text":"working"}]}}"#;
    let stop = format!(
        r#"{{"type":"assistant","isSidechain":false,"isApiErrorMessage":true,"error":"rate_limit","apiErrorParams":{{"rate_limit_info":{{"resetsAt":{reset},"rateLimitType":"seven_day"}}}}}}"#
    );
    t.write(
        ".claude/projects/-tmp-p-x/lim.jsonl",
        &format!("{ok}\n{stop}\n"),
    );
    let s = a.sessions(&h, &home).unwrap();
    let lim = s.iter().find(|x| x.session_id == "lim").unwrap();
    assert_eq!(lim.status, SessionStatus::Limited);
    assert_eq!(lim.limit_kind.as_deref(), Some("seven_day"));
    assert_eq!(lim.limit_resets_at.map(|r| r.timestamp()), Some(reset));

    // A later successful reply means it carried on: no longer limited.
    t.write(
        ".claude/projects/-tmp-p-x/lim.jsonl",
        &format!("{stop}\n{ok}\n"),
    );
    let s = a.sessions(&h, &home).unwrap();
    assert_eq!(
        s.iter().find(|x| x.session_id == "lim").unwrap().status,
        SessionStatus::Idle
    );
}

#[test]
fn digest_reads_request_replies_and_the_cut_off_call() {
    let t = T::new();
    let (a, h) = (t.adapter(), t.host());
    let home = t.default_home();
    let lines = [
        r#"{"type":"user","cwd":"/w","gitBranch":"feat","message":{"content":"Fix the login bug"}}"#,
        r#"{"type":"assistant","message":{"model":"claude-opus-5-5","content":[{"type":"text","text":"Looking."},{"type":"tool_use","id":"t1","name":"Read","input":{"file_path":"/w/a.rs"}}]},"effort":"high"}"#,
        r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"..."}]}}"#,
        r#"{"type":"user","isSidechain":true,"message":{"content":"subagent prompt"}}"#,
        r#"{"type":"user","message":{"content":"<command-name>/clear</command-name>"}}"#,
        r#"{"type":"user","message":{"content":"Also add a test"}}"#,
        r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Running the tests."},{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"cargo test"}}]}}"#,
        r#"{"type":"assistant","isApiErrorMessage":true,"error":"rate_limit","message":{"content":[{"type":"text","text":"You've hit your limit"}]}}"#,
        r#"{"type":"ai-title","aiTitle":"Login bug"}"#,
    ];
    t.write(".claude/projects/-w/d1.jsonl", &(lines.join("\n") + "\n"));
    let d = a.session_digest(&h, &home, "d1").unwrap();
    assert_eq!(d.first_prompt.as_deref(), Some("Fix the login bug"));
    assert_eq!(d.last_prompt.as_deref(), Some("Also add a test"));
    assert_eq!(d.last_replies, ["Looking.", "Running the tests."]);
    assert_eq!(d.cut_off.as_deref(), Some("Bash: cargo test"));
    assert_eq!(
        (d.cwd.as_deref(), d.git_branch.as_deref()),
        (Some(Path::new("/w")), Some("feat"))
    );
    assert_eq!(d.title.as_deref(), Some("Login bug"));
    assert_eq!(
        d.settings,
        ["--model", "claude-opus-5-5", "--effort", "high"]
    );
}
