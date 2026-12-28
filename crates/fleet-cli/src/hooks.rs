//! `fleet hook <event>`: called by the Claude Code plugin's hooks. Hooks must be
//! quick and must never fail the agent: every error ends in silence, exit 0.
//! They read what the last sync stored; when that is older than [`FRESH`], they
//! start a sync in the background for the next hook instead of waiting for one.
//!
//! - `session-start`: adds one line of context when it matters (this account is
//!   near or at a limit; a resumed conversation is large and its cache is cold),
//!   naming the account with room and the command that moves work there. Another
//!   when the skill the agent was given is from an earlier Fleet, and one when it
//!   runs in the Herdr app, which it would not find out by itself. It is said again
//!   after a compaction, whose summary may have lost it or got it wrong.
//! - `stop-failure`: when a turn ends on a usage limit, a desktop notification
//!   (terminal escape) naming the next account. Claude Code shows nothing else
//!   from this event.

use anyhow::Result;
use chrono::Utc;
use fleet_core::pick::{rank, Verdict};
use fleet_core::store::{account_name, HomeStatus, Store};
use serde_json::{json, Value};
use std::io::Read;
use std::path::PathBuf;

const BIG_CONTEXT: i64 = 150_000;

/// Seconds a stored sync counts as fresh for a hook.
const FRESH: i64 = 120;

/// Start `fleet sync` in the background when the stored data is stale, unless
/// another hook started one in the last [`FRESH`] seconds.
fn refresh_later(store: &Store) {
    let now = Utc::now();
    let stale =
        |t: Option<chrono::DateTime<Utc>>| t.is_none_or(|t| (now - t).num_seconds() > FRESH);
    if !stale(store.last_sync().ok().flatten()) {
        return;
    }
    let spawned = store
        .get_cursor("fleet", "hook_sync_started")
        .ok()
        .flatten()
        .and_then(|v| v.as_i64())
        .and_then(|t| chrono::DateTime::from_timestamp(t, 0));
    if !stale(spawned) {
        return;
    }
    let _ = store.set_cursor("fleet", "hook_sync_started", &json!(now.timestamp()));
    if let Ok(exe) = std::env::current_exe() {
        use std::process::{Command, Stdio};
        let _ = Command::new(exe)
            .arg("sync")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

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
    next: Option<(String, String)>,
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
    let labels = store.names()?;
    let account = store.current_login(&h.id)?.and_then(|l| l.account);
    let now = Utc::now();
    let accounts = crate::accounts(store, now)?;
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
        .map(|p| (p.name, p.reason));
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

/// The context line for SessionStart, or None when nothing is worth saying.
fn session_start_text(h: &Here, input: &Value) -> Option<String> {
    let mut said = Vec::new();
    let hot: Vec<String> = h
        .windows
        .iter()
        .filter(|(_, p, _)| *p >= 80.0)
        .map(|(w, p, r)| {
            let r = r.map_or(String::new(), |r| format!(", resets in {}", dur(r)));
            format!("{} {p:.0}%{r}", fleet_core::model::window_name(w))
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
    if let Some((name, reason)) = &h.next {
        let sid = input["session_id"].as_str().unwrap_or("<session>");
        let sid = if sid.starts_with('<') {
            sid
        } else {
            &sid[..sid.len().min(8)]
        };
        let to = crate::sh_quote(name);
        said.push(format!(
            "If work must move, the account with room is {name} ({reason}). The user decides; the command is `fleet continue {sid} --as {to} --fresh` (a new session with a brief).",
        ));
    }
    Some(said.join(" "))
}

/// The line the person sees when a session starts on an account near its limit.
fn person_note(h: &Here) -> Option<String> {
    let hot: Vec<String> = h
        .windows
        .iter()
        .filter(|(_, p, _)| *p >= 80.0)
        .map(|(w, p, _)| format!("{} {p:.0}%", fleet_core::model::window_name(w)))
        .collect();
    if hot.is_empty() {
        return None;
    }
    let mut s = format!(
        "Fleet: {} is at {}.",
        h.account_name.as_deref().unwrap_or(&h.home),
        hot.join(" and ")
    );
    if let Some((name, _)) = &h.next {
        s.push_str(&format!(" Room on {name}."));
    }
    Some(s)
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
    if let Some((name, _)) = h.and_then(|h| h.next.as_ref()) {
        let sid = input["session_id"].as_str().unwrap_or("<session>");
        let to = crate::sh_quote(name);
        msg.push_str(&format!(
            " Room on {name}: fleet continue {} --as {to} --fresh",
            if sid.starts_with('<') {
                sid
            } else {
                &sid[..sid.len().min(8)]
            }
        ));
    }
    Some(msg)
}

/// For an agent whose skill is from an earlier Fleet, and for the person.
const OLD_SKILL: &str = "Fleet: the fleet skill you were given is from an earlier version. Before you use fleet, read the current one: `fleet setup --print skill`.";
const OLD_SKILL_NOTE: &str =
    "Fleet: your agents' instructions are from an earlier version; `fleet setup --renew` updates them.";

/// What a hook prints when a session starts, if there is something to say.
fn session_start(
    h: Option<&Here>,
    input: &Value,
    old: bool,
    place: Option<String>,
) -> Option<Value> {
    let join = |all: Vec<Option<String>>| {
        let all: Vec<String> = all.into_iter().flatten().collect();
        (!all.is_empty()).then(|| all.join(" "))
    };
    let when_old = |s: &str| old.then(|| s.to_string());
    let text = join(vec![
        place,
        h.and_then(|h| session_start_text(h, input)),
        when_old(OLD_SKILL),
    ])?;
    let mut out =
        json!({"hookSpecificOutput": {"hookEventName": "SessionStart", "additionalContext": text}});
    // The context reaches the agent only; agents seldom pass it on, so the
    // person gets one short line of their own. After a compaction they had it.
    let note = join(vec![h.and_then(person_note), when_old(OLD_SKILL_NOTE)]);
    if let Some(note) = note.filter(|_| input["source"] != "compact") {
        out["systemMessage"] = json!(note);
    }
    Some(out)
}

pub fn run(event: &str) -> u8 {
    let mut raw = String::new();
    let _ = std::io::stdin().read_to_string(&mut raw);
    let input: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
    let Ok(store) = Store::open_default() else {
        return 0;
    };
    refresh_later(&store);
    let h = here(&store).ok().flatten();
    match event {
        "session-start" => {
            let place = crate::panes::mine().and_then(|p| crate::panes::told(&p));
            let old = crate::setup::is_old(&store);
            if let Some(out) = session_start(h.as_ref(), &input, old, place) {
                println!("{out}");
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
            next: Some(("spare".into(), "week 54% used".into())),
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
            t.contains("fleet continue abcdef12 --as spare --fresh"),
            "{t}"
        );
        assert!(t.contains("The user decides"));
    }

    #[test]
    fn the_person_gets_a_short_line_near_a_limit_only() {
        let h = here(vec![("seven_day".into(), 97.0, Some(90_000))]);
        assert_eq!(
            person_note(&h).as_deref(),
            Some("Fleet: work is at weekly 97%. Room on spare.")
        );
        assert_eq!(
            person_note(&here(vec![("seven_day".into(), 40.0, None)])),
            None
        );
    }

    #[test]
    fn an_old_skill_is_mentioned_to_both() {
        let input = json!({"source": "startup"});
        let quiet = here(vec![("seven_day".into(), 40.0, None)]);
        assert_eq!(session_start(Some(&quiet), &input, false, None), None);
        for h in [Some(&quiet), None] {
            let out = session_start(h, &input, true, None).unwrap();
            assert_eq!(
                out["hookSpecificOutput"]["additionalContext"], OLD_SKILL,
                "{out}"
            );
            assert_eq!(out["systemMessage"], OLD_SKILL_NOTE);
        }
        // Next to a limit, not instead of it.
        let hot = here(vec![("seven_day".into(), 97.0, None)]);
        let out = session_start(Some(&hot), &input, true, None).unwrap();
        let note = out["systemMessage"].as_str().unwrap();
        assert!(
            note.contains("97%") && note.contains("fleet setup"),
            "{note}"
        );
    }

    #[test]
    fn an_agent_hears_where_it_runs_and_the_person_does_not() {
        let place = || Some("in the app".to_string());
        let input = json!({"source": "startup"});
        let out = session_start(None, &input, false, place()).unwrap();
        assert_eq!(out["hookSpecificOutput"]["additionalContext"], "in the app");
        assert_eq!(out.get("systemMessage"), None);
        // Again after a compaction, without repeating the person's line.
        let hot = here(vec![("seven_day".into(), 97.0, None)]);
        let input = json!({"source": "compact"});
        let out = session_start(Some(&hot), &input, true, place()).unwrap();
        let text = out["hookSpecificOutput"]["additionalContext"].as_str();
        assert!(text.unwrap().starts_with("in the app Fleet: "), "{out}");
        assert_eq!(out.get("systemMessage"), None);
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
        assert_eq!(t, "Fleet: ess (work) hit a usage limit. Room on spare: fleet continue 12345678 --as spare --fresh");
    }
}
