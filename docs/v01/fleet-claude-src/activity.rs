//! Token usage from transcripts, read incrementally with a per-file byte cursor.

use crate::ID;
use anyhow::Result;
use chrono::{DateTime, Utc};
use fleet_core::{ActivityBatch, AdapterManifest, Host, Profile, RequestRecord};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::BufRead;
use std::path::{Path, PathBuf};

/// All transcript files of a profile, with whether they are subagent logs.
fn transcripts(m: &AdapterManifest, host: &Host, home: &Path) -> Vec<(PathBuf, bool)> {
    let projects = home.join("projects");
    let mut out = Vec::new();
    let Ok(slugs) = host.read_dir(m, &projects) else {
        return out;
    };
    for slug in slugs.into_iter().filter(|p| p.is_dir()) {
        let Ok(entries) = host.read_dir(m, &slug) else {
            continue;
        };
        for e in entries {
            if e.is_dir() {
                let sub = e.join("subagents");
                for f in host.read_dir(m, &sub).unwrap_or_default() {
                    if f.extension().is_some_and(|x| x == "jsonl") {
                        out.push((f, true));
                    }
                }
            } else if e.extension().is_some_and(|x| x == "jsonl") {
                out.push((e, false));
            }
        }
    }
    out
}

fn u(v: &Value, k: &str) -> u64 {
    v.get(k).and_then(Value::as_u64).unwrap_or(0)
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

/// Parse one transcript line into a request, if it is a countable assistant line.
pub(crate) fn parse_line(
    profile: &Profile,
    line: &str,
    file_session: &str,
    in_subagents: bool,
) -> Option<RequestRecord> {
    if !line.contains("\"type\":\"assistant\"") {
        return None;
    }
    let v: Value = serde_json::from_str(line).ok()?;
    if v.get("type").and_then(Value::as_str) != Some("assistant") {
        return None;
    }
    let msg = v.get("message")?;
    let model = s(msg, "model");
    if model.as_deref() == Some("<synthetic>") {
        return None;
    }
    let msg_id = s(msg, "id").or_else(|| s(&v, "uuid"))?;
    let request_id = format!("{msg_id}:{}", s(&v, "requestId").unwrap_or_default());
    let usage = msg.get("usage")?;
    let (w5, w1) = match usage.get("cache_creation").filter(|c| c.is_object()) {
        Some(c) => (
            u(c, "ephemeral_5m_input_tokens"),
            u(c, "ephemeral_1h_input_tokens"),
        ),
        None => (u(usage, "cache_creation_input_tokens"), 0),
    };
    Some(RequestRecord {
        agent: ID.into(),
        profile_id: profile.id.clone(),
        session_id: s(&v, "sessionId").unwrap_or_else(|| file_session.to_string()),
        request_id,
        ts: v
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
            .map(Into::<DateTime<Utc>>::into),
        model,
        project: s(&v, "cwd"),
        git_branch: s(&v, "gitBranch"),
        is_subagent: in_subagents
            || v.get("isSidechain")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        input_tokens: u(usage, "input_tokens"),
        output_tokens: u(usage, "output_tokens"),
        cache_read_tokens: u(usage, "cache_read_input_tokens"),
        cache_write_5m_tokens: w5,
        cache_write_1h_tokens: w1,
        thinking_tokens: usage
            .get("output_tokens_details")
            .and_then(|d| d.get("thinking_tokens"))
            .and_then(Value::as_u64),
        speed: s(usage, "speed"),
        inference_geo: s(usage, "inference_geo"),
        effort: s(&v, "effort"),
    })
}

pub(crate) fn scan(
    m: &AdapterManifest,
    host: &Host,
    profile: &Profile,
    cursor: Option<&Value>,
) -> Result<ActivityBatch> {
    let old: Map<String, Value> = cursor
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut new_cursor = Map::new();
    let mut best: HashMap<String, RequestRecord> = HashMap::new();
    let mut order: Vec<String> = Vec::new();

    for (path, sub) in transcripts(m, host, &profile.home) {
        let key = path.to_string_lossy().to_string();
        let Ok(meta) = host.metadata(m, &path) else {
            continue;
        };
        let len = meta.len();
        let mut offset = old.get(&key).and_then(Value::as_u64).unwrap_or(0);
        if len < offset {
            offset = 0;
        }
        if len == offset {
            new_cursor.insert(key, json!(offset));
            continue;
        }
        let Ok(mut rd) = host.open_at(m, &path, offset) else {
            continue;
        };
        let file_session = if sub {
            path.parent()
                .and_then(Path::parent)
                .and_then(Path::file_name)
        } else {
            path.file_stem()
        }
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_string();
        let mut buf = Vec::new();
        loop {
            buf.clear();
            let Ok(n) = rd.read_until(b'\n', &mut buf) else {
                break;
            };
            if n == 0 || buf.last() != Some(&b'\n') {
                break; // EOF or a line still being written
            }
            offset += n as u64;
            let Ok(line) = std::str::from_utf8(&buf) else {
                continue;
            };
            let Some(rec) = parse_line(profile, line, &file_session, sub) else {
                continue;
            };
            match best.get_mut(&rec.request_id) {
                Some(prev) => {
                    if rec.output_tokens > prev.output_tokens {
                        *prev = rec;
                    }
                }
                None => {
                    order.push(rec.request_id.clone());
                    best.insert(rec.request_id.clone(), rec);
                }
            }
        }
        new_cursor.insert(key, json!(offset));
    }

    let requests = order.into_iter().filter_map(|k| best.remove(&k)).collect();
    Ok(ActivityBatch {
        requests,
        cursor: Value::Object(new_cursor),
    })
}
