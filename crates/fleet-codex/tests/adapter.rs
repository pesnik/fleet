use fleet_codex::Codex;
use fleet_core::{AgentAdapter, Attribution, Home, Host, LimitMode, SessionStatus};
use serde_json::{json, Value};
use std::path::PathBuf;

const SID: &str = "01a00000-0000-7000-8000-000000000001";

struct T(PathBuf);

impl T {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("fleet-cx-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(dir.join(".codex/sessions/2026/11/27")).unwrap();
        std::fs::write(dir.join(".codex/auth.json"), "secret").unwrap();
        std::fs::write(dir.join(".codex/config.toml"), "key = 'secret'").unwrap();
        T(dir.canonicalize().unwrap())
    }
    fn log(&self, sid: &str) -> PathBuf {
        self.0.join(format!(
            ".codex/sessions/2026/11/27/rollout-2026-11-27T10-00-00-{sid}.jsonl"
        ))
    }
    fn write(&self, sid: &str, lines: &[Value]) {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.log(sid))
            .unwrap();
        for l in lines {
            writeln!(f, "{l}").unwrap();
        }
    }
    fn adapter(&self) -> Codex {
        Codex::custom(self.0.join("fleet"), vec![], vec![])
    }
    fn host(&self) -> Host {
        Host::with_home(&self.0)
    }
    fn home(&self) -> Home {
        self.adapter().discover(&self.host()).unwrap().remove(0)
    }
}

impl Drop for T {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn line(kind: &str, payload: Value) -> Value {
    json!({"timestamp": "2026-11-27T10:00:00.000Z", "type": kind, "payload": payload})
}
fn meta(sid: &str, provider: &str) -> Value {
    line(
        "session_meta",
        json!({"id": sid, "cwd": "/w/p", "model_provider": provider, "source": "cli",
               "creator_user_id": "user-1", "creator_account_id": "acc-1", "cli_version": "0.172.0",
               "timestamp": "2026-11-27T10:00:00.000Z", "git": {"branch": "main"}}),
    )
}
fn turn() -> Value {
    line("turn_context", json!({"model": "gpt-x", "effort": "high"}))
}
fn usage(id: &str, input: u64) -> Value {
    line(
        "token_usage_record",
        json!({"response_id": id, "usage": {"input_tokens": input, "cached_input_tokens": 60,
               "cache_write_input_tokens": 10, "output_tokens": 9, "reasoning_output_tokens": 4}}),
    )
}
fn count(total: u64, limits: Value) -> Value {
    line(
        "event_msg",
        json!({"type": "token_count", "rate_limits": limits, "info": {
            "total_token_usage": {"total_tokens": total},
            "last_token_usage": {"input_tokens": 50, "cached_input_tokens": 20, "output_tokens": 5}}}),
    )
}
fn event(t: &str) -> Value {
    line("event_msg", json!({"type": t}))
}
fn limits(p: f64, reached: Value) -> Value {
    json!({"limit_id": "codex", "rate_limit_reached_type": reached, "secondary": null,
           "primary": {"used_percent": p, "window_minutes": 300, "resets_at": 1800000000}})
}

#[test]
fn each_request_once_stamped_with_its_owner() {
    let t = T::new("usage");
    t.write(
        SID,
        &[
            meta(SID, "openai"),
            turn(),
            count(85, json!(null)),
            usage("resp_1", 100),
            count(85, json!(null)),
        ],
    );
    let (a, h, home) = (t.adapter(), t.host(), t.home());
    let b = a.activity(&h, &home, None).unwrap();
    assert_eq!(
        b.requests.len(),
        1,
        "running totals are ignored beside records"
    );
    let r = &b.requests[0];
    assert_eq!(r.request_id, "codex:resp_1");
    assert_eq!(
        (
            r.input_tokens,
            r.cache_read_tokens,
            r.cache_write_5m_tokens,
            r.output_tokens
        ),
        (30, 60, 10, 9)
    );
    assert_eq!(
        (r.account.as_deref(), r.attribution),
        (Some("openai:user-1:acc-1"), Attribution::Stamped)
    );
    assert_eq!(
        (r.model.as_deref(), r.effort.as_deref()),
        (Some("gpt-x"), Some("high"))
    );
    // Only what was added is read next time, with the model still known.
    t.write(SID, &[usage("resp_2", 80)]);
    let b = a.activity(&h, &home, Some(&b.cursor)).unwrap();
    assert_eq!(b.requests.len(), 1);
    assert_eq!(b.requests[0].model.as_deref(), Some("gpt-x"));
}

#[test]
fn a_routers_requests_are_not_the_accounts() {
    let t = T::new("router");
    t.write(
        SID,
        &[
            meta(SID, "my-router"),
            turn(),
            usage("resp_1", 100),
            count(1, limits(50.0, json!(null))),
        ],
    );
    let (a, h, home) = (t.adapter(), t.host(), t.home());
    let r = a.activity(&h, &home, None).unwrap().requests.remove(0);
    assert_eq!((r.account, r.attribution), (None, Attribution::Elsewhere));
    assert_eq!(r.provider.as_deref(), Some("my-router"));
    assert!(a.limits(&h, &home, LimitMode::Cached).unwrap().is_empty());
}

#[test]
fn older_logs_count_by_their_running_total() {
    let t = T::new("old");
    let n = json!(null);
    t.write(
        SID,
        &[
            meta(SID, "openai"),
            turn(),
            count(55, n.clone()),
            count(55, n.clone()),
            count(110, n),
        ],
    );
    let (a, h, home) = (t.adapter(), t.host(), t.home());
    let ids: std::collections::BTreeSet<_> = a
        .activity(&h, &home, None)
        .unwrap()
        .requests
        .into_iter()
        .map(|r| (r.request_id, r.input_tokens))
        .collect();
    let want = [110, 55].map(|t| (format!("codex:{SID}:{t}"), 30));
    assert_eq!(ids, want.into());
}

#[test]
fn limits_and_state_from_the_end_of_the_log() {
    let t = T::new("state");
    t.write(
        SID,
        &[
            meta(SID, "openai"),
            event("task_started"),
            count(1, limits(42.0, json!(null))),
        ],
    );
    std::fs::write(
        t.0.join(".codex/session_index.jsonl"),
        format!("{{\"id\":\"{SID}\",\"thread_name\":\"Old\"}}\n{{\"id\":\"{SID}\",\"thread_name\":\"Fix it\"}}\n"),
    )
    .unwrap();
    let (a, h, home) = (t.adapter(), t.host(), t.home());
    let l = a.limits(&h, &home, LimitMode::Cached).unwrap();
    assert_eq!(
        (l[0].native_kind.as_str(), l[0].percent),
        ("five_hour", Some(42.0))
    );
    assert_eq!(l[0].account.as_deref(), Some("openai:user-1:acc-1"));
    let s = a.sessions(&h, &home).unwrap().remove(0);
    assert_eq!(
        (s.status, s.name.as_deref()),
        (SessionStatus::Working, Some("Fix it"))
    );
    t.write(
        SID,
        &[
            count(2, limits(100.0, json!("rate_limit_reached"))),
            event("task_complete"),
        ],
    );
    let s = a.sessions(&h, &home).unwrap().remove(0);
    assert_eq!(
        (s.status, s.limit_kind.as_deref()),
        (SessionStatus::Limited, Some("five_hour"))
    );
    assert!(s.limit_resets_at.is_some());
}

#[test]
fn resumes_here_and_briefs_elsewhere() {
    let t = T::new("brief");
    let say = |role: &str, s: &str| {
        line(
            "response_item",
            json!({"type": "message", "role": role, "content": [{"text": s}]}),
        )
    };
    t.write(
        SID,
        &[
            meta(SID, "openai"),
            turn(),
            say("user", "<environment_context>x</environment_context>"),
            say("user", "Fix the tests"),
            say("assistant", "On it"),
            line("response_item", json!({"type": "function_call", "name": "shell", "call_id": "c1", "arguments": "ls"})),
            line("response_item", json!({"type": "function_call_output", "call_id": "c1"})),
            line("response_item", json!({"type": "function_call", "name": "shell", "call_id": "c2", "arguments": "cargo test"})),
        ],
    );
    let (a, h, home) = (t.adapter(), t.host(), t.home());
    let plan = a.continue_session(&h, &home, &home, SID).unwrap();
    assert_eq!(plan.launch.args, ["resume", SID]);
    let other = a.home_at(&h, &t.0.join(".codex-work"), "user").unwrap();
    assert_eq!(other.label, "work");
    let e = a.continue_session(&h, &home, &other, SID).unwrap_err();
    assert!(e.to_string().contains("--fresh"), "{e}");
    let d = a.session_digest(&h, &home, SID).unwrap();
    assert_eq!(d.first_prompt.as_deref(), Some("Fix the tests"));
    assert_eq!(d.last_replies, ["On it"]);
    assert_eq!(d.cut_off.as_deref(), Some("shell: cargo test"));
    assert_eq!(d.settings, ["--model", "gpt-x"]);
    assert!(a.session_digest(&h, &home, "../../auth").is_none());
}

#[test]
fn keys_stay_closed() {
    let t = T::new("keys");
    let (a, h, home) = (t.adapter(), t.host(), t.home());
    for f in ["auth.json", "config.toml", "profiles/me.json"] {
        assert!(
            h.read_to_string(a.manifest(), &home.path.join(f)).is_err(),
            "{f}"
        );
    }
    assert!(a.login(&h, &home, LimitMode::Cached).unwrap().is_none());
    assert_eq!(a.manifest().runs, ["codex"]);
}
