//! Live sessions from `<home>/sessions/<pid>.json`.

use crate::ID;
use anyhow::Result;
use chrono::{DateTime, Utc};
use fleet_core::{AdapterManifest, Host, Profile, Session, SessionStatus};
use serde_json::Value;

fn is_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        match i32::try_from(pid) {
            // pid 0 would signal our own process group.
            Ok(p) if p > 0 => unsafe { libc::kill(p, 0) == 0 },
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        true
    }
}

fn millis(v: &Value, key: &str) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp_millis(v.get(key)?.as_i64()?)
}

pub(crate) fn list(m: &AdapterManifest, host: &Host, profile: &Profile) -> Result<Vec<Session>> {
    let dir = profile.home.join("sessions");
    if !host.exists(m, &dir) {
        return Ok(vec![]);
    }
    let mut out = Vec::new();
    for path in host.read_dir(m, &dir)? {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let Some(stem) = name.strip_suffix(".json") else {
            continue;
        };
        if stem.is_empty() || !stem.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(text) = host.read_to_string(m, &path) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let Some(pid) = v
            .get("pid")
            .and_then(Value::as_u64)
            .and_then(|p| u32::try_from(p).ok())
        else {
            continue;
        };
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        out.push(Session {
            agent: ID.into(),
            profile_id: profile.id.clone(),
            session_id: s("sessionId").unwrap_or_else(|| pid.to_string()),
            pid: Some(pid),
            alive: is_alive(pid),
            cwd: s("cwd").map(Into::into),
            name: s("name"),
            status: match v.get("status").and_then(Value::as_str) {
                Some("busy") => SessionStatus::Working,
                Some("idle") => SessionStatus::Idle,
                Some("waiting") => SessionStatus::Waiting,
                Some("shell") => SessionStatus::Shell,
                _ => SessionStatus::Unknown,
            },
            version: s("version"),
            started_at: millis(&v, "startedAt"),
            status_updated_at: millis(&v, "statusUpdatedAt"),
        });
    }
    Ok(out)
}
