//! Per-request activity from transcripts, read incrementally with a per-file
//! cursor that also carries the file's current owner and route stamps.

use crate::{canon, ID, VENDOR};
use anyhow::Result;
use chrono::{DateTime, Utc};
use fleet_core::{
    account_key, ActivityBatch, AdapterManifest, Attribution, Home, Host, RequestRecord,
};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::io::BufRead;
use std::path::{Path, PathBuf};

struct Entry {
    path: PathBuf,
    canon: PathBuf,
    sub: bool,
}

#[derive(Clone, Default)]
struct Route {
    provider: Option<String>,
    credential: Option<String>,
}

#[derive(Clone, Default)]
struct FileState {
    offset: u64,
    owner: Option<String>,
    route: Route,
}

impl FileState {
    fn from_cursor(v: Option<&Value>) -> Self {
        let Some(v) = v else { return Self::default() };
        FileState {
            offset: v.get("o").and_then(Value::as_u64).unwrap_or(0),
            owner: s(v, "a"),
            route: Route {
                provider: s(v, "p"),
                credential: s(v, "c"),
            },
        }
    }
    fn to_cursor(&self) -> Value {
        json!({"o": self.offset, "a": self.owner, "p": self.route.provider, "c": self.route.credential})
    }
}

/// Transcript files of a home, deduplicated by canonical path (a `projects/`
/// tree can be symlinked into several places). Parents come before subagents.
fn transcripts(m: &AdapterManifest, host: &Host, home: &Path) -> Vec<Entry> {
    let projects = home.join("projects");
    let mut out: Vec<(PathBuf, bool)> = Vec::new();
    let Ok(slugs) = host.read_dir(m, &projects) else {
        return Vec::new();
    };
    for slug in slugs.into_iter().filter(|p| p.is_dir()) {
        let Ok(entries) = host.read_dir(m, &slug) else {
            continue;
        };
        for e in entries {
            if e.is_dir() {
                for f in host.read_dir(m, &e.join("subagents")).unwrap_or_default() {
                    if f.extension().is_some_and(|x| x == "jsonl") {
                        out.push((f, true));
                    }
                }
            } else if e.extension().is_some_and(|x| x == "jsonl") {
                out.push((e, false));
            }
        }
    }
    let mut seen = HashSet::new();
    let mut v: Vec<Entry> = out
        .into_iter()
        .map(|(path, sub)| Entry {
            canon: canon(&path),
            path,
            sub,
        })
        .filter(|e| seen.insert(e.canon.clone()))
        .collect();
    v.sort_by_key(|e| e.sub);
    v
}

fn u(v: &Value, k: &str) -> u64 {
    v.get(k).and_then(Value::as_u64).unwrap_or(0)
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

/// Parse one transcript line into a request, if it is a countable assistant line.
fn parse_line(
    home: &Home,
    v: &Value,
    file_session: &str,
    in_subagents: bool,
    owner: Option<&str>,
    route: &Route,
) -> Option<RequestRecord> {
    if v.get("type").and_then(Value::as_str) != Some("assistant") {
        return None;
    }
    let msg = v.get("message")?;
    let model = s(msg, "model");
    if model.as_deref() == Some("<synthetic>") {
        return None;
    }
    let msg_id = s(msg, "id").or_else(|| s(v, "uuid"))?;
    let request_id = format!("{msg_id}:{}", s(v, "requestId").unwrap_or_default());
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
        home_id: home.id.clone(),
        session_id: s(v, "sessionId").unwrap_or_else(|| file_session.to_string()),
        request_id,
        ts: v
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
            .map(Into::<DateTime<Utc>>::into),
        account: owner.map(str::to_string),
        attribution: if owner.is_some() {
            Attribution::Stamped
        } else {
            Attribution::Unknown
        },
        provider: route.provider.clone(),
        credential: route.credential.clone(),
        model,
        project: s(v, "cwd"),
        git_branch: s(v, "gitBranch"),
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
        effort: s(v, "effort"),
    })
}

pub(crate) fn scan(
    m: &AdapterManifest,
    host: &Host,
    home: &Home,
    cursor: Option<&Value>,
) -> Result<ActivityBatch> {
    let old: Map<String, Value> = cursor
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut states: HashMap<PathBuf, FileState> = HashMap::new();
    let mut best: HashMap<String, RequestRecord> = HashMap::new();
    let mut order: Vec<String> = Vec::new();

    for e in transcripts(m, host, &home.path) {
        let key = e.canon.to_string_lossy().to_string();
        let Ok(meta) = host.metadata(m, &e.path) else {
            continue;
        };
        let len = meta.len();
        let mut st = FileState::from_cursor(old.get(&key));
        if len < st.offset {
            st = FileState::default();
        }
        // A subagent without an owner line of its own uses its parent's latest one.
        let parent = e.sub.then(|| parent_transcript(&e.path)).flatten();
        let parent_owner = |states: &HashMap<PathBuf, FileState>| {
            parent
                .as_ref()
                .and_then(|p| states.get(&canon(p)))
                .and_then(|p| p.owner.clone())
        };
        if len > st.offset {
            if let Ok(mut rd) = host.open_at(m, &e.path, st.offset) {
                let file_session = if e.sub {
                    e.path
                        .parent()
                        .and_then(Path::parent)
                        .and_then(Path::file_name)
                } else {
                    e.path.file_stem()
                }
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string();
                let inherited = parent_owner(&states);
                let mut buf = Vec::new();
                loop {
                    buf.clear();
                    let Ok(n) = rd.read_until(b'\n', &mut buf) else {
                        break;
                    };
                    if n == 0 || buf.last() != Some(&b'\n') {
                        break; // EOF or a line still being written
                    }
                    st.offset += n as u64;
                    let Ok(line) = std::str::from_utf8(&buf) else {
                        continue;
                    };
                    if !(line.contains("session-owner")
                        || line.contains("api-request-route")
                        || line.contains("assistant"))
                    {
                        continue;
                    }
                    let Ok(v) = serde_json::from_str::<Value>(line) else {
                        continue;
                    };
                    match v.get("type").and_then(Value::as_str) {
                        Some("session-owner") => {
                            if let Some(acct) = s(&v, "accountUuid") {
                                st.owner = Some(account_key(
                                    VENDOR,
                                    &acct,
                                    s(&v, "organizationUuid").as_deref(),
                                ));
                            }
                        }
                        Some("api-request-route") => {
                            let f = |k: &str| s(&v, k).filter(|x| x != "unrecorded");
                            st.route = Route {
                                provider: f("provider"),
                                credential: f("credential"),
                            };
                        }
                        Some("assistant") => {
                            let owner = st.owner.as_deref().or(inherited.as_deref());
                            let Some(rec) =
                                parse_line(home, &v, &file_session, e.sub, owner, &st.route)
                            else {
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
                        _ => {}
                    }
                }
            }
        }
        states.insert(e.canon, st);
    }

    let requests = order.into_iter().filter_map(|k| best.remove(&k)).collect();
    let cursor = states
        .into_iter()
        .map(|(k, v)| (k.to_string_lossy().to_string(), v.to_cursor()))
        .collect();
    Ok(ActivityBatch {
        requests,
        cursor: Value::Object(cursor),
    })
}

/// `<slug>/<session>/subagents/<file>` -> `<slug>/<session>.jsonl`.
fn parent_transcript(sub: &Path) -> Option<PathBuf> {
    let session_dir = sub.parent()?.parent()?;
    let name = session_dir.file_name()?.to_str()?;
    Some(session_dir.parent()?.join(format!("{name}.jsonl")))
}
