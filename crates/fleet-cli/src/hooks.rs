//! `fleet hook <event>`: called by the Claude Code plugin's hooks. Hooks must be
//! quick and must never fail the agent: every error ends in silence, exit 0.
//!
//! - `session-start`: adds one line of context when it matters (this account is
//!   near or at a limit; a resumed conversation is large and its cache is cold),
//!   naming the account with room and the command that moves work there.
//! - `stop-failure`: when a turn ends on a usage limit, a desktop notification
//!   (terminal escape) naming the next account. Claude Code shows nothing else
//!   from this event.

use anyhow::Result;
use chrono::Utc;
use fleet_core::pick::{rank, Verdict};
use fleet_core::store::{account_name, HomeStatus, Store};
use fleet_core::LimitMode;
use serde_json::{json, Value};
use std::io::Read;
use std::path::PathBuf;

const BIG_CONTEXT: i64 = 150_000;

fn config_dir() -> Option<PathBuf> {
    match std::env::var_os("CLAUDE_CONFIG_DIR") {
        Some(d) if !d.is_empty() => Some(PathBuf::from(d)),
        _ => dirs::home_dir().map(|h| h.join(".claude")),
    }
}

/// What the hook knows: this home, its account, and the ranked accounts.
struct Here {
    home: String,
    account_name: Option<String>,
    /// Fresh windows of this account: (window, percent, seconds to reset)
    windows: Vec<(String, f64, Option<i64>)>,
    /// The first account recommended for use that is not this one.
    next: Option<(String, Vec<String>, String)>,
}

fn here(store: &Store) -> Result<Option<Here>> {
    let Some(dir) = config_dir() else {
        return Ok(None);
    };
    let Ok(h) = store.resolve_home(&dir.to_string_lossy()) else {
        return Ok(None);
    };
    if h.status != HomeStatus::Followed {
        return Ok(None);
    }
    let labels = store.labels()?;
    let account = store.current_login(&h.id)?.and_then(|l| l.account);
    let now = Utc::now();
    let accounts = store.accounts(now)?;
    let windows = accounts
        .iter()
        .find(|a| Some(&a.account) == account.as_ref())
        .map(|a| {
            a.limits
                .iter()
                .filter(|l| !l.reset_passed)
                .filter_map(|l| {
                    l.window.percent.map(|p| {
                        (
                            l.window.native_kind.clone(),
                            p,
                            l.window.resets_at.map(|r| (r - now).num_seconds()),
                        )
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let next = rank(&accounts, &store.policies()?, now)
        .into_iter()
        .find(|p| {
            p.verdict == Verdict::Use
                && p.agent.as_deref() == Some(h.agent.as_str())
                && Some(&p.account) != account.as_ref()
        })
        .map(|p| (p.name, p.homes, p.reason));
    Ok(Some(Here {
        home: h.label,
        account_name: account.as_deref().map(|a| account_name(a, &labels)),

        windows,
        next,
    }))
}

fn dur(secs: i64) -> String {
    let s = secs.max(0);
    if s >= 86_400 {
        format!("{}d {}h", s / 86_400, s % 86_400 / 3600)
    } else if s >= 3600 {
        format!("{}h {}m", s / 3600, s % 3600 / 60)
    } else {
        format!("{}m", s / 60)
    }
}

fn window_name(native: &str) -> &str {
    match native {
        "five_hour" => "5-hour",
        "seven_day" => "weekly",
        other => other,
    }
}

/// The context line for SessionStart, or None when nothing is worth saying.
fn session_start_text(h: &Here, input: &Value) -> Option<String> {
    let mut said = Vec::new();
    let hot: Vec<String> = h
        .windows
        .iter()
        .filter(|(_, p, _)| *p >= 80.0)
        .map(|(w, p, r)| {
            let r = r.map_or(String::new(), |r| format!(", resets in {}", dur(r)));
            format!("{} {p:.0}%{r}", window_name(w))
        })
        .collect();
    if !hot.is_empty() {
        said.push(format!(
            "Fleet: this session runs as {} (home {}), which is at {}.",
            h.account_name.as_deref().unwrap_or("an unknown account"),
            h.home,
            hot.join(" and ")
        ));
    }
    let ctx = input["context_tokens"].as_i64().unwrap_or(0);
    if input["source"] == "resume"
        && ctx > BIG_CONTEXT
        && input["prompt_cache_likely_expired"] == true
    {
        said.push(format!(
            "Fleet: this resumed conversation is about {}k tokens and its prompt cache has likely expired, so the next reply re-reads all of it.",
            ctx / 1000
        ));
    }
    if said.is_empty() {
        return None;
    }
    if let Some((name, homes, reason)) = &h.next {
        let sid = input["session_id"].as_str().unwrap_or("<session>");
        let sid = &sid[..sid.len().min(8)];
        let to = homes.first().map(String::as_str).unwrap_or(name);
        said.push(format!(
            "If work must move, the account with room is {name} ({reason}). The user decides; the command is `fleet continue {sid} --as {to} --fresh` (a new session with a brief).",
        ));
    }
    Some(said.join(" "))
}

fn stop_failure_text(h: Option<&Here>, input: &Value) -> Option<String> {
    if input["error"].as_str() != Some("rate_limit") {
        return None;
    }
    let mut msg = match h {
        Some(h) => format!(
            "Fleet: {} ({}) hit a usage limit.",
            h.home,
            h.account_name.as_deref().unwrap_or("?")
        ),
        None => "Fleet: a session hit a usage limit.".to_string(),
    };
    if let Some((name, homes, _)) = h.and_then(|h| h.next.as_ref()) {
        let sid = input["session_id"].as_str().unwrap_or("<session>");
        let to = homes.first().map(String::as_str).unwrap_or(name);
        msg.push_str(&format!(
            " Room on {name}: fleet continue {} --as {to} --fresh",
            &sid[..sid.len().min(8)]
        ));
    }
    Some(msg)
}

pub fn run(event: &str) -> u8 {
    let mut raw = String::new();
    let _ = std::io::stdin().read_to_string(&mut raw);
    let input: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
    let Ok(store) = Store::open_default() else {
        return 0;
    };
    let _ = crate::run_sync(&store, LimitMode::Cached, false);
    let h = here(&store).ok().flatten();
    match event {
        "session-start" => {
            if let Some(text) = h.as_ref().and_then(|h| session_start_text(h, &input)) {
                println!(
                    "{}",
                    json!({"hookSpecificOutput": {"hookEventName": "SessionStart", "additionalContext": text}})
                );
            }
        }
        "stop-failure" => {
            if let Some(text) = stop_failure_text(h.as_ref(), &input) {
                // OSC 9: a desktop notification in terminals that support it.
                let clean: String = text.chars().filter(|c| !c.is_control()).collect();
                println!(
                    "{}",
                    json!({"terminalSequence": format!("\u{1b}]9;{clean}\u{7}")})
                );
            }
        }
        _ => {}
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn here(windows: Vec<(String, f64, Option<i64>)>) -> Here {
        Here {
            home: "ess".into(),
            account_name: Some("work".into()),
            windows,
            next: Some((
                "spare".into(),
                vec!["mojess".into()],
                "week 54% used".into(),
            )),
        }
    }

    #[test]
    fn says_nothing_when_nothing_matters() {
        let h = here(vec![("seven_day".into(), 40.0, Some(3600))]);
        assert_eq!(session_start_text(&h, &json!({"source": "startup"})), None);
    }

    #[test]
    fn near_a_limit_names_the_account_with_room() {
        let h = here(vec![("seven_day".into(), 97.0, Some(90_000))]);
        let t = session_start_text(
            &h,
            &json!({"source": "startup", "session_id": "abcdef123456"}),
        )
        .unwrap();
        assert!(
            t.contains("work (home ess), which is at weekly 97%, resets in 1d 1h"),
            "{t}"
        );
        assert!(
            t.contains("fleet continue abcdef12 --as mojess --fresh"),
            "{t}"
        );
        assert!(t.contains("The user decides"));
    }

    #[test]
    fn cold_big_resume_is_mentioned() {
        let h = here(vec![]);
        let t = session_start_text(
            &h,
            &json!({"source": "resume", "context_tokens": 180_000, "prompt_cache_likely_expired": true}),
        )
        .unwrap();
        assert!(t.contains("about 180k tokens"), "{t}");
    }

    #[test]
    fn stop_failure_only_for_rate_limits() {
        let h = here(vec![]);
        assert_eq!(
            stop_failure_text(Some(&h), &json!({"error": "server_error"})),
            None
        );
        let t = stop_failure_text(
            Some(&h),
            &json!({"error": "rate_limit", "session_id": "12345678abc"}),
        )
        .unwrap();
        assert_eq!(t, "Fleet: ess (work) hit a usage limit. Room on spare: fleet continue 12345678 --as mojess --fresh");
    }
}
