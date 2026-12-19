use fleet_core::{AgentAdapter, Host, LimitMode, LoginModel, SessionStatus};
use fleet_opencode::OpenCode;
use std::path::PathBuf;

struct T(PathBuf);

impl T {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("fleet-oc-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let data = dir.join("share/opencode");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("auth.json"), "secret").unwrap();
        let t = T(dir.canonicalize().unwrap());
        t.sql(
            "CREATE TABLE credential(id TEXT, label TEXT, value TEXT);
             INSERT INTO credential VALUES ('c1','work','sk-secret');
             CREATE TABLE session(id TEXT, parent_id TEXT, title TEXT, directory TEXT, time_updated INTEGER);
             CREATE TABLE message(id TEXT, session_id TEXT, time_created INTEGER, data TEXT);
             CREATE TABLE session_v2(id TEXT, parent_id TEXT, title TEXT, directory TEXT, version TEXT,
               time_created INTEGER, time_updated INTEGER, time_archived INTEGER, time_busy INTEGER, time_idle INTEGER);
             CREATE TABLE session_message(id TEXT, session_id TEXT, type TEXT, seq INTEGER, time_created INTEGER, data TEXT);",
        );
        t
    }
    fn sql(&self, s: &str) {
        rusqlite::Connection::open(self.0.join("share/opencode/opencode.db"))
            .unwrap()
            .execute_batch(s)
            .unwrap();
    }
    fn adapter(&self) -> OpenCode {
        OpenCode::custom(self.0.join("share/opencode"), vec![])
    }
    fn host(&self) -> Host {
        Host::with_home(&self.0)
    }
}

impl Drop for T {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn reply(provider: &str, input: u32) -> String {
    format!(
        r#"{{"model":{{"id":"m1","providerID":"{provider}","variant":"high"}},"text":"private","finish":"stop",
            "tokens":{{"input":{input},"output":20,"reasoning":5,"cache":{{"read":100,"write":7}}}}}}"#
    )
}

#[test]
fn usage_comes_from_both_tables_once_and_by_provider() {
    let t = T::new("usage");
    t.sql(&format!(
        "INSERT INTO session_v2 VALUES ('ses_1',NULL,'Fix it','/w/p','2.4',1,2,NULL,NULL,NULL),
                                       ('ses_2','ses_1','Sub','/w/p','2.4',1,2,NULL,NULL,NULL);
         INSERT INTO session_message VALUES ('msg_1','ses_1','assistant',1,90000000,'{}'),
           ('msg_2','ses_2','assistant',1,90000001,'{}'), ('msg_3','ses_1','user',2,90000002,'{{}}'),
           ('msg_4','ses_1','assistant',3,90000003,'{{\"model\":{{\"id\":\"m1\"}}}}');
         INSERT INTO session VALUES ('ses_1',NULL,'Fix it','/w/p',5),('ses_old',NULL,'Old','/w/o',5);
         INSERT INTO message VALUES ('msg_0','ses_old',4,'{{\"role\":\"assistant\",\"providerID\":\"p0\",
           \"modelID\":\"m0\",\"time\":{{\"completed\":5}},\"tokens\":{{\"input\":1,\"output\":2}}}}');",
        reply("alpha", 10),
        reply("beta", 11),
    ));
    let (a, h) = (t.adapter(), t.host());
    let home = a.discover(&h).unwrap().remove(0);
    assert_eq!((home.label.as_str(), home.auto), ("opencode", true));
    let b = a.activity(&h, &home, None).unwrap();
    let got: Vec<_> = b
        .requests
        .iter()
        .map(|r| {
            (
                r.request_id.as_str(),
                r.provider.as_deref().unwrap(),
                r.is_subagent,
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            ("opencode:msg_1", "alpha", false),
            ("opencode:msg_2", "beta", true),
            ("opencode:msg_0", "p0", false)
        ]
    );
    let r = &b.requests[0];
    // Reasoning is counted inside output.
    assert_eq!(
        (r.input_tokens, r.output_tokens, r.thinking_tokens),
        (10, 25, Some(5))
    );
    assert_eq!((r.cache_read_tokens, r.cache_write_5m_tokens), (100, 7));
    assert_eq!(r.effort.as_deref(), Some("high"));
    assert_eq!(b.cursor, serde_json::json!({"v2": 90000001, "v1": 4}));
    // A later pass looks back, so a reply finished since then is found.
    t.sql(&format!(
        "UPDATE session_message SET data='{}' WHERE id='msg_4'",
        reply("alpha", 1)
    ));
    let again = a.activity(&h, &home, Some(&b.cursor)).unwrap();
    assert!(again
        .requests
        .iter()
        .any(|r| r.request_id == "opencode:msg_4"));
}

#[test]
fn sessions_of_the_last_hour_with_their_state() {
    let t = T::new("sessions");
    let now = chrono::Utc::now().timestamp_millis();
    let (m1, d2) = (now - 60_000, now - 172_800_000);
    t.sql(&format!(
        "INSERT INTO session_v2 VALUES ('ses_w',NULL,'Working','/w','2.4',1,{now},NULL,{now},{m1}),
           ('ses_q',NULL,'Out','/w','2.4',1,{m1},NULL,{d2},{m1}), ('ses_i',NULL,'Done','/w','2.4',1,{d2}+172000000,NULL,{d2},{m1}),
           ('ses_stale',NULL,'Stale','/w','2.4',1,{d2},NULL,{d2},NULL), ('ses_sub','ses_w','Sub','/w','2.4',1,{now},NULL,{now},NULL),
           ('ses_arch',NULL,'Archived','/w','2.4',1,{now},{now},{now},NULL);
         INSERT INTO session_message VALUES ('m','ses_q','assistant',1,1,'{{\"error\":{{\"type\":\"provider.quota\"}}}}');"
    ));
    let (a, h) = (t.adapter(), t.host());
    let home = a.discover(&h).unwrap().remove(0);
    let got: Vec<_> = a
        .sessions(&h, &home)
        .unwrap()
        .into_iter()
        .map(|s| (s.session_id, s.status))
        .collect();
    assert_eq!(
        got,
        [
            ("ses_w".to_string(), SessionStatus::Working),
            ("ses_q".to_string(), SessionStatus::Limited),
            ("ses_i".to_string(), SessionStatus::Idle),
        ]
    );
    assert_eq!(
        a.session_title(&h, &home, "ses_w").as_deref(),
        Some("Working")
    );
    assert_eq!(a.session_title(&h, &home, "x' OR '1'='1"), None);
    let plan = a.continue_session(&h, &home, &home, "ses_w").unwrap();
    assert_eq!(plan.launch.args, ["--session", "ses_w"]);
}

#[test]
fn credentials_stay_closed_and_nothing_runs() {
    let t = T::new("creds");
    let (a, h) = (t.adapter(), t.host());
    let home = a.discover(&h).unwrap().remove(0);
    let m = a.manifest();
    assert!(m.runs.is_empty() && m.writes.is_empty());
    assert_eq!(a.login_model(), LoginModel::PerProvider);
    assert!(a.login(&h, &home, LimitMode::Probe).unwrap().is_none());
    let db = home.path.join("opencode.db");
    assert!(h
        .query(m, &db, "SELECT label FROM credential", &[])
        .is_err());
    assert!(h.read_to_string(m, &home.path.join("auth.json")).is_err());
    assert!(h
        .read_to_string(m, &home.path.join("account.json"))
        .is_err());
}

#[test]
fn an_older_or_newer_database_is_not_an_error() {
    let t = T::new("schema");
    t.sql("DROP TABLE session_v2; DROP TABLE session_message;");
    let (a, h) = (t.adapter(), t.host());
    let home = a.discover(&h).unwrap().remove(0);
    assert!(a.sessions(&h, &home).unwrap().is_empty());
    assert!(a.activity(&h, &home, None).unwrap().requests.is_empty());
}

#[test]
fn another_home_gets_its_own_server() {
    let t = T::new("other");
    let a = t.adapter();
    let dir = t.0.join("work/opencode");
    std::fs::create_dir_all(&dir).unwrap();
    let home = a.home_at(&t.host(), &dir, "user").unwrap();
    assert_eq!(home.label, "opencode-work");
    let l = a.launch_command(&home, &["run".into()]);
    assert_eq!(l.args, ["--standalone", "run"]);
    let data = t.0.join("work").to_string_lossy().to_string();
    assert_eq!(l.env, [("XDG_DATA_HOME".to_string(), Some(data))]);
    assert!(a.home_at(&t.host(), &t.0, "user").is_err());
}
