//! Usage limits: from the state-file cache, or from the official `/usage` probe.

use crate::{read_json, run_env, state_file, ID};
use anyhow::Result;
use chrono::{DateTime, Utc};
use fleet_core::{AdapterManifest, Home, Host, LimitKind, LimitWindow, Source, Unit};
use serde_json::Value;
use std::time::Duration;

fn base(
    home: &Home,
    native_kind: &str,
    kind: LimitKind,
    source: Source,
    observed_at: DateTime<Utc>,
) -> LimitWindow {
    LimitWindow {
        agent: ID.into(),
        home_id: home.id.clone(),
        account: None,
        kind,
        native_kind: native_kind.into(),
        scope: None,
        unit: Unit::Percent,
        percent: None,
        used: None,
        limit: None,
        resets_at: None,
        severity: None,
        source,
        observed_at,
    }
}

fn time(v: Option<&Value>) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(v?.as_str()?)
        .ok()
        .map(Into::into)
}

/// `extra_usage` object (same shape in the cache and the probe); only when enabled.
fn extra_usage(
    home: &Home,
    v: Option<&Value>,
    source: Source,
    at: DateTime<Utc>,
) -> Option<LimitWindow> {
    let e = v?.as_object()?;
    if e.get("is_enabled").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    let mut w = base(home, "extra_usage", LimitKind::Credits, source, at);
    w.percent = e.get("utilization").and_then(Value::as_f64);
    w.used = e.get("used_credits").and_then(Value::as_f64);
    w.limit = e.get("monthly_limit").and_then(Value::as_f64);
    Some(w)
}

/// Parse the `cachedUsageUtilization` object of a state file.
pub(crate) fn parse_cached(home: &Home, cache: &Value) -> Vec<LimitWindow> {
    let at = cache
        .get("fetchedAtMs")
        .and_then(Value::as_i64)
        .and_then(DateTime::from_timestamp_millis)
        .unwrap_or_else(Utc::now);
    let Some(util) = cache.get("utilization").and_then(Value::as_object) else {
        return vec![];
    };
    let mut out = Vec::new();
    for (key, v) in util {
        if key == "extra_usage" {
            continue;
        }
        let Some(o) = v.as_object() else { continue };
        let Some(plain) = o.get("utilization").and_then(Value::as_f64) else {
            continue;
        };
        let (kind, scope) = match key.as_str() {
            "five_hour" => (LimitKind::Rolling, None),
            "seven_day" => (LimitKind::Weekly, None),
            k => match k.strip_prefix("seven_day_") {
                Some(x) if !x.is_empty() => (LimitKind::Weekly, Some(x.to_string())),
                _ => (LimitKind::Other, None),
            },
        };
        let mut w = base(home, key, kind, Source::Cache, at);
        w.scope = scope;
        w.percent = Some(
            o.get("utilization_precise")
                .and_then(Value::as_f64)
                .unwrap_or(plain),
        );
        w.resets_at = time(o.get("resets_at"));
        out.push(w);
    }
    out.extend(extra_usage(
        home,
        util.get("extra_usage"),
        Source::Cache,
        at,
    ));
    out
}

pub(crate) fn cached(m: &AdapterManifest, host: &Host, home: &Home) -> Result<Vec<LimitWindow>> {
    let Some(json) = read_json(host, m, &state_file(host, home))? else {
        return Ok(vec![]);
    };
    Ok(json
        .get("cachedUsageUtilization")
        .map(|c| parse_cached(home, c))
        .unwrap_or_default())
}

/// Parse stdout of the `/usage` probe (JSON lines). `None` when no line carries a `usage_report`.
pub(crate) fn parse_probe(
    home: &Home,
    stdout: &str,
    now: DateTime<Utc>,
) -> Option<Vec<LimitWindow>> {
    let report = stdout
        .lines()
        .filter(|l| l.contains("usage_report"))
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find_map(|v| v.get("usage_report").cloned())?;
    let rl = report.get("rate_limits")?;
    let mut out = Vec::new();
    for item in rl
        .get("limits")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(native) = item.get("kind").and_then(Value::as_str) else {
            continue;
        };
        let kind = if native == "session" {
            LimitKind::Rolling
        } else if item.get("group").and_then(Value::as_str) == Some("weekly") {
            LimitKind::Weekly
        } else {
            LimitKind::Other
        };
        // One name per window whichever way it was read: the state-file cache
        // calls these five_hour / seven_day (scoped ones carry their scope).
        let name = match native {
            "session" => "five_hour".to_string(),
            "weekly_all" | "weekly_scoped" => "seven_day".to_string(),
            other => match other.strip_prefix("weekly_") {
                Some(model) => format!("seven_day_{model}"),
                None => other.to_string(),
            },
        };
        let mut w = base(home, &name, kind, Source::UsageProbe, now);
        w.scope = probe_scope(item.get("scope"), native);
        w.percent = item.get("percent").and_then(Value::as_f64);
        w.resets_at = time(item.get("resets_at"));
        w.severity = item
            .get("severity")
            .and_then(Value::as_str)
            .map(str::to_string);
        out.push(w);
    }
    out.extend(extra_usage(
        home,
        rl.get("extra_usage"),
        Source::UsageProbe,
        now,
    ));
    Some(out)
}

/// Run the official `/usage` probe (no model call). `Ok(None)` if it produced no report.
pub(crate) fn probe(m: &AdapterManifest, host: &Host, home: &Home) -> Result<Vec<LimitWindow>> {
    let (ek, ev) = run_env(home, host);
    let env = (ek.as_str(), ev.as_deref());
    let cwd = host.cache_dir().join("probe");
    let out = host.run(
        m,
        "claude",
        &[
            "-p",
            "/usage",
            "--output-format",
            "stream-json",
            "--verbose",
            "--no-session-persistence",
        ],
        &[env],
        Some(&cwd),
        Duration::from_secs(60),
    )?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    match parse_probe(home, &stdout, Utc::now()) {
        Some(v) => Ok(v),
        None => Err(anyhow::anyhow!(no_report_reason(&stdout))),
    }
}

/// Why `/usage` gave no plan limits, in words a person can act on.
fn no_report_reason(stdout: &str) -> &'static str {
    if stdout.contains("Estimated cost") {
        "Claude Code here reports pay-per-use cost, not plan limits, so it isn't using a \
         subscription now (an API key or token may be set for this home, or its login \
         expired; run /status in it)"
    } else {
        "Claude Code's /usage gave no plan limits"
    }
}

/// A probe scope is a string in some versions and an object in others
/// (`{"model":{"display_name":"Fable"},"surface":null}`). Normalize to a short
/// lowercase name; a scoped limit with an unreadable scope falls back to its
/// native kind so it never collides with the unscoped window.
fn probe_scope(v: Option<&Value>, native: &str) -> Option<String> {
    let v = v?;
    if v.is_null() {
        return None;
    }
    if let Some(s) = v.as_str() {
        return Some(s.to_string());
    }
    let mut parts = Vec::new();
    if let Some(m) = v.get("model") {
        let name = m
            .get("display_name")
            .or_else(|| m.get("id"))
            .and_then(Value::as_str)
            .or_else(|| m.as_str());
        if let Some(n) = name {
            parts.push(n.to_lowercase());
        }
    }
    if let Some(sfc) = v.get("surface").and_then(Value::as_str) {
        parts.push(sfc.to_lowercase());
    }
    if parts.is_empty() {
        Some(native.to_string())
    } else {
        Some(parts.join("/"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_core::LimitKind;

    fn home() -> Home {
        Home {
            agent: ID.into(),
            id: "claude-code:/h/.claude".into(),
            label: "default".into(),
            path: "/h/.claude".into(),
            layout: "default".into(),
            auto: true,
        }
    }

    const OUTPUT: &str = concat!(
        r#"{"type":"system","subtype":"init","session_id":"x"}"#,
        "\n",
        "garbage line\n",
        r#"{"type":"assistant","message":{"content":[]},"usage_report":{"session":{"total_cost_usd":0},"rate_limits":{"limits":["#,
        r#"{"kind":"session","group":"session","percent":42,"resets_at":"2026-12-18T07:30:00+00:00","scope":null,"severity":"normal","is_active":false},"#,
        r#"{"kind":"weekly_all","group":"weekly","percent":63.5,"resets_at":"2026-12-24T00:00:00+00:00","scope":null,"severity":"warning","is_active":true},"#,
        r#"{"kind":"weekly_sonnet","group":"weekly","percent":10,"resets_at":null,"scope":"sonnet","severity":"normal","is_active":false},"#,
        r#"{"kind":"mystery","group":"other","percent":1,"resets_at":null,"scope":null},"#,
        r#"{"group":"weekly","percent":5},"#,
        r#"{"kind":"weekly_scoped","group":"weekly","percent":0,"scope":{"model":{"display_name":"Fable"},"surface":null}}],"#,
        r#""extra_usage":{"is_enabled":true,"monthly_limit":2000,"used_credits":500,"utilization":25,"currency":"USD"}}}}"#,
        "\n",
        r#"{"type":"result","subtype":"success"}"#,
        "\n",
    );

    #[test]
    fn parses_probe_output() {
        let now = Utc::now();
        let l = parse_probe(&home(), OUTPUT, now).unwrap();
        assert_eq!(l.len(), 6); // item without a kind is skipped
        assert_eq!(
            (l[0].kind.clone(), l[0].native_kind.as_str(), l[0].percent),
            (LimitKind::Rolling, "five_hour", Some(42.0))
        );
        assert_eq!(l[0].severity.as_deref(), Some("normal"));
        assert_eq!(l[0].source, Source::UsageProbe);
        assert_eq!(l[0].observed_at, now);
        assert!(l[0].resets_at.is_some());
        assert_eq!(
            (l[1].kind.clone(), l[1].native_kind.as_str(), l[1].percent),
            (LimitKind::Weekly, "seven_day", Some(63.5))
        );
        assert_eq!(l[1].severity.as_deref(), Some("warning"));
        assert_eq!(l[2].scope.as_deref(), Some("sonnet"));
        assert_eq!(l[2].native_kind, "seven_day_sonnet");
        let scoped = l
            .iter()
            .find(|w| w.scope.as_deref() == Some("fable"))
            .unwrap();
        assert_eq!(scoped.native_kind, "seven_day");
        assert_eq!(l[3].kind, LimitKind::Other);
        let e = &l[5];
        assert_eq!(
            (e.kind.clone(), e.percent, e.used, e.limit),
            (LimitKind::Credits, Some(25.0), Some(500.0), Some(2000.0))
        );
    }

    #[test]
    fn probe_without_report_is_none_and_disabled_extra_skipped() {
        assert!(parse_probe(&home(), "{\"type\":\"result\"}\nnope\n", Utc::now()).is_none());
        let off = r#"{"usage_report":{"rate_limits":{"limits":[],"extra_usage":{"is_enabled":false,"monthly_limit":null,"used_credits":null,"utilization":null,"currency":null}}}}"#;
        assert!(parse_probe(&home(), off, Utc::now()).unwrap().is_empty());
    }
}
