//! Live sessions from `<home>/sessions/<pid>.json`.

use crate::ID;
use anyhow::Result;
use chrono::{DateTime, Utc};
use fleet_core::{AdapterManifest, Home, Host, Session, SessionStatus};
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

pub(crate) fn list(m: &AdapterManifest, host: &Host, home: &Home) -> Result<Vec<Session>> {
    let dir = home.path.join("sessions");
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
            home_id: home.id.clone(),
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
            limit_resets_at: None,
            limit_kind: None,
        });
    }
    // A session stopped by a usage limit shows as idle or waiting; its transcript
    // says why. Only live, not-working sessions are checked (a short tail read each).
    for s in &mut out {
        if !s.alive || s.status == SessionStatus::Working {
            continue;
        }
        let Some(path) = crate::find_transcript(m, host, home, &s.session_id, s.cwd.as_deref())
        else {
            continue;
        };
        if let Some((resets, kind)) = limit_stop(m, host, &path) {
            if resets > chrono::Utc::now() {
                s.status = SessionStatus::Limited;
                s.limit_resets_at = Some(resets);
                s.limit_kind = kind;
            }
        }
    }
    Ok(out)
}

/// If the conversation's latest main-thread reply is a usage-limit error:
/// when that limit resets, and which limit it was.
pub(crate) fn limit_stop(
    m: &AdapterManifest,
    host: &Host,
    path: &std::path::Path,
) -> Option<(chrono::DateTime<chrono::Utc>, Option<String>)> {
    const TAIL: u64 = 128 * 1024;
    let len = host.metadata(m, path).ok()?.len();
    let rd = host.open_at(m, path, len.saturating_sub(TAIL)).ok()?;
    let mut last: Option<Value> = None;
    for line in std::io::BufRead::lines(rd).map_while(|l| l.ok()) {
        if !line.contains("\"type\":\"assistant\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if v.get("type").and_then(Value::as_str) != Some("assistant")
            || v.get("isSidechain").and_then(Value::as_bool) == Some(true)
        {
            continue;
        }
        last = Some(v);
    }
    let v = last?;
    if v.get("isApiErrorMessage").and_then(Value::as_bool) != Some(true)
        || v.get("error").and_then(Value::as_str) != Some("rate_limit")
    {
        return None;
    }
    let info = v.pointer("/apiErrorParams/rate_limit_info")?;
    let resets = info.get("resetsAt").and_then(Value::as_i64)?;
    let resets = chrono::DateTime::from_timestamp(resets, 0)?;
    let kind = info
        .get("rateLimitType")
        .and_then(Value::as_str)
        .map(str::to_string);
    Some((resets, kind))
}
