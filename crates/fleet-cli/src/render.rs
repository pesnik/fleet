//! Plain-text output. Email addresses are only shown when asked for.

use crate::StatusData;
use chrono::{DateTime, Utc};
use fleet_core::machine::clean_text;
use fleet_core::store::{
    account_name, AccountView, Conversation, HomeRecord, HomeView, LoginInterval, SessionView,
    UsageRow,
};
use fleet_core::sync::SyncReport;
use fleet_core::SessionStatus;
use std::collections::BTreeMap;
use std::fmt::Write;

pub fn fmt_secs(secs: i64) -> String {
    let (d, h, m) = (secs / 86400, secs % 86400 / 3600, secs % 3600 / 60);
    match (d, h, m) {
        (0, 0, 0) => "<1m".into(),
        (0, 0, m) => format!("{m}m"),
        (0, h, m) => format!("{h}h{m:02}m"),
        (d, h, _) => format!("{d}d{h}h"),
    }
}

fn pct(p: Option<f64>) -> String {
    p.map_or("   ?".into(), |p| format!("{p:>3.0}%"))
}

pub fn ago(t: DateTime<Utc>, now: DateTime<Utc>) -> String {
    format!("{} ago", fmt_secs((now - t).num_seconds().max(0)))
}

/// Replace anything that looks like an email address (personal orgs are often
/// named after one).
pub fn mask_emails(text: &str, show: bool) -> String {
    if show {
        return text.to_string();
    }
    text.split(' ')
        .map(|w| match w.find('@') {
            Some(i) if i > 0 && w[i + 1..].contains('.') => {
                let tail = w[i + 1..]
                    .find(['\'', ','])
                    .map(|j| &w[i + 1 + j..])
                    .unwrap_or("");
                format!("<email>{tail}")
            }
            _ => w.to_string(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn details(
    plan: &Option<String>,
    org: &Option<String>,
    email: &Option<String>,
    show: bool,
) -> String {
    let mut s = String::new();
    if let Some(p) = plan {
        write!(s, "  plan {p}").ok();
    }
    if let Some(o) = org {
        write!(s, "  org {}", mask_emails(o, show)).ok();
    }
    if let (true, Some(e)) = (show, email) {
        write!(s, "  {e}").ok();
    }
    s
}

fn labels_of(refs: &[fleet_core::store::HomeRef]) -> String {
    refs.iter()
        .map(|h| match &h.machine {
            Some(m) => format!("{} on {m}", h.label),
            None => h.label.clone(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn status(data: &StatusData, show_email: bool, now: DateTime<Utc>) -> String {
    let mut o = String::new();
    if data.accounts.is_empty() {
        o.push_str("no signed-in accounts found\n");
    }
    for a in &data.accounts {
        let mut head = a.name.clone();
        head.push_str(&details(&a.plan, &a.org_name, &a.email, show_email));
        writeln!(o, "{head}").ok();
        if a.homes_now.is_empty() {
            writeln!(o, "  signed in at: (nowhere right now)").ok();
        } else {
            writeln!(o, "  signed in at: {}", labels_of(&a.homes_now)).ok();
        }
        if a.limits.is_empty() {
            writeln!(o, "  no limit data").ok();
        }
        for l in &a.limits {
            let w = &l.window;
            let name = w.name();
            let resets = if l.reset_passed {
                "reset".to_string()
            } else {
                w.resets_at.map_or("-".into(), |r| {
                    format!("resets in {}", fmt_secs((r - now).num_seconds().max(0)))
                })
            };
            let src = format!("{:?}", w.source).to_lowercase();
            // A window that has reset since it was read says nothing about now.
            let shown = if l.reset_passed {
                "   ?".to_string()
            } else {
                pct(w.percent)
            };
            let resets = if l.reset_passed {
                "unknown now".to_string()
            } else {
                resets
            };
            let stale = if l.age_secs > 6 * 3600 {
                "  (old: --refresh)"
            } else {
                ""
            };
            writeln!(
                o,
                "  {name:<22} {shown}  {resets:<18} {src} {} ago{stale}",
                fmt_secs(l.age_secs)
            )
            .ok();
        }
    }
    for m in &data.mixed_homes {
        let on: Vec<String> = m
            .sessions_on
            .iter()
            .map(|(a, n)| format!("{n} on {a}"))
            .collect();
        writeln!(
            o,
            "Note: {} is signed in as {}, but its running sessions use another account ({}).",
            m.home.label,
            m.signed_in_as.as_deref().unwrap_or("nobody"),
            on.join(", ")
        )
        .ok();
    }
    if !data.not_signed_in.is_empty() {
        writeln!(o, "Not signed in: {}", labels_of(&data.not_signed_in)).ok();
    }
    if !data.login_unknown.is_empty() {
        writeln!(
            o,
            "Account not read yet: {} (fleet status --refresh asks the agent)",
            labels_of(&data.login_unknown)
        )
        .ok();
    }
    if let [one] = data.machines.as_slice() {
        writeln!(o, "{}: {}", one.name, crate::machines::line(one, now)).ok();
    } else if !data.machines.is_empty() {
        writeln!(o, "Machines:").ok();
        for m in &data.machines {
            writeln!(o, "  {}: {}", m.name, crate::machines::line(m, now)).ok();
        }
    }
    if data.proposed_homes > 0 {
        writeln!(
            o,
            "{} homes found but not followed: run fleet homes",
            data.proposed_homes
        )
        .ok();
    }
    o
}

/// 0 ok, 10 any limit >= 80%, 11 any >= 100%, 20 no limit data.
pub fn check_code(accounts: &[AccountView]) -> u8 {
    let pcts: Vec<f64> = accounts
        .iter()
        .flat_map(|a| &a.limits)
        .filter(|l| !l.reset_passed)
        .filter_map(|l| l.window.percent)
        .collect();
    if pcts.is_empty() {
        return 20;
    }
    let max = pcts.iter().copied().fold(0.0, f64::max);
    if max >= 100.0 {
        11
    } else if max >= 80.0 {
        10
    } else {
        0
    }
}

pub fn accounts(list: &[AccountView], show_email: bool) -> String {
    if list.is_empty() {
        return "no accounts found\n".into();
    }
    let mut o = String::new();
    for a in list {
        let key = if a.label.is_some() {
            format!("  ({})", account_name(&a.account, &BTreeMap::new()))
        } else {
            String::new()
        };
        writeln!(
            o,
            "{}{key}{}",
            a.name,
            details(&a.plan, &a.org_name, &a.email, show_email)
        )
        .ok();
        let now = if a.homes_now.is_empty() {
            "nowhere right now".to_string()
        } else {
            labels_of(&a.homes_now)
        };
        let last = a
            .last_activity
            .map_or("no activity".into(), |t| ago(t, Utc::now()));
        writeln!(
            o,
            "  signed in at: {now}; seen in {} homes; {last}",
            a.homes_seen
        )
        .ok();
    }
    o
}

/// `per_provider`: agents whose homes have no one account.
pub fn homes(
    list: &[HomeView],
    per_provider: &[String],
    show_email: bool,
    now: DateTime<Utc>,
) -> String {
    if list.is_empty() {
        return "no homes found\n".into();
    }
    let mut o = String::new();
    for h in list {
        let status = serde_json::to_value(h.home.status)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default();
        writeln!(
            o,
            "{:<14} {status:<9} {:<12} {}",
            h.home.label,
            h.home.layout,
            match &h.machine {
                Some(m) => format!("{} on {m}", h.home.path.display()),
                None => h.home.path.display().to_string(),
            }
        )
        .ok();
        match &h.current {
            Some(c) if c.account.is_some() => {
                writeln!(
                    o,
                    "  signed in as {}{}  since {}",
                    c.account_name.as_deref().unwrap_or("?"),
                    details(&c.plan, &c.org_name, &c.email, show_email),
                    ago(c.since, now)
                )
                .ok();
            }
            Some(_) => {
                writeln!(o, "  not signed in").ok();
            }
            None if per_provider.contains(&h.home.agent) => {
                writeln!(o, "  signs in per provider").ok();
            }
            None => {
                writeln!(o, "  no login observed").ok();
            }
        }
        if let Some(p) = &h.problem {
            writeln!(
                o,
                "  can't tell who is signed in: {} ({})",
                mask_emails(&p.error, show_email),
                ago(p.at, now)
            )
            .ok();
        }
        if h.accounts_seen.len() > 1 || h.login_changes > 0 {
            let seen: Vec<String> = h
                .accounts_seen
                .iter()
                .map(|a| format!("{} ({} requests)", a.name, a.requests))
                .collect();
            writeln!(
                o,
                "  accounts seen: {}; login changed {} times",
                seen.join(", "),
                h.login_changes
            )
            .ok();
        }
    }
    o
}

pub fn history(
    home: &HomeRecord,
    list: &[LoginInterval],
    show_email: bool,
    now: DateTime<Utc>,
) -> String {
    if list.is_empty() {
        return format!("no logins observed in {} yet\n", home.label);
    }
    let mut o = String::new();
    writeln!(o, "{} ({})", home.label, home.path.display()).ok();
    for i in list {
        let who = match &i.account {
            Some(a) => i
                .account_label
                .clone()
                .unwrap_or_else(|| account_name(a, &BTreeMap::new())),
            None => "signed out".into(),
        };
        let provider = i
            .provider
            .as_deref()
            .map_or(String::new(), |p| format!("  via {p}"));
        writeln!(
            o,
            "  {} .. {}  {who}{}{provider}",
            i.first_seen.format("%Y-%m-%d %H:%M"),
            ago(i.last_seen, now),
            details(&i.plan, &i.org_name, &i.email, show_email),
        )
        .ok();
    }
    o
}

/// `fleet sessions --recent`: id prefix (enough for `fleet continue`), age, where, title.
pub fn conversations(list: &[Conversation], now: DateTime<Utc>) -> String {
    if list.is_empty() {
        return "no conversations in that time\n".into();
    }
    let mut o = String::new();
    for c in list {
        let age = c
            .last_ts
            .as_deref()
            .and_then(|t| t.parse::<DateTime<Utc>>().ok())
            .map_or("-".into(), |t| fmt_secs((now - t).num_seconds().max(0)));
        let project = c
            .project
            .as_deref()
            .and_then(|p| p.rsplit('/').next())
            .unwrap_or("-");
        let project = match &c.machine {
            Some(m) => format!("{project} on {m}"),
            None => project.to_string(),
        };
        let title = c.title.as_deref().unwrap_or("(untitled)");
        let title: String = if title.chars().count() > 60 {
            title.chars().take(59).chain(['…']).collect()
        } else {
            title.to_string()
        };
        let live = if c.alive { "  [running]" } else { "" };
        writeln!(
            o,
            "{}  {age:>6}  {:<16} {:<14} {project:<20} {title}{live}",
            &c.session_id[..c.session_id.len().min(8)],
            c.home_label,
            c.account_name.as_deref().unwrap_or("-"),
        )
        .ok();
    }
    o.push_str("Continue one elsewhere: fleet continue <id> --as <account or folder>\n");
    if list.iter().any(|c| c.machine.is_some()) {
        o.push_str("For one on another machine, add: --on <machine>\n");
    }
    o
}

pub fn sessions(list: &[SessionView], now: DateTime<Utc>) -> String {
    if list.is_empty() {
        return "no sessions\n".into();
    }
    let mut o = String::new();
    for v in list {
        let s = &v.session;
        let status = match s.status {
            SessionStatus::Working => "working",
            SessionStatus::Idle => "idle",
            SessionStatus::Waiting => "WAITING",
            SessionStatus::Limited => "LIMIT",
            SessionStatus::Shell => "shell",
            SessionStatus::Unknown => "unknown",
        };
        let since = s
            .status_updated_at
            .map_or("-".into(), |t| fmt_secs((now - t).num_seconds().max(0)));
        let cwd = s
            .cwd
            .as_ref()
            .map_or("-".into(), |c| c.display().to_string());
        let alive = if s.alive { "" } else { "  (gone)" };
        let limit = match (s.status == SessionStatus::Limited, s.limit_resets_at) {
            (true, Some(r)) => format!(
                "  [{} limit, resets in {}]",
                s.limit_kind.as_deref().unwrap_or("usage"),
                fmt_secs((r - now).num_seconds().max(0))
            ),
            _ => String::new(),
        };
        let on = v.machine.as_deref().map_or(String::new(), |m| {
            let then = v
                .as_of
                .map_or(String::new(), |t| format!(", as of {}", ago(t, now)));
            format!("  [on {m}{then}]")
        });
        // Names are other programs' text.
        writeln!(
            o,
            "{status:<8} {since:>6}  {}  {:<14} {}  {}{on}{limit}{alive}",
            s.session_id.chars().take(8).collect::<String>(),
            v.account_name.as_deref().unwrap_or("-"),
            clean_text(s.name.as_deref().unwrap_or(&s.session_id)),
            clean_text(&cwd)
        )
        .ok();
    }
    o
}

pub fn usage(rows: &[UsageRow], by: &str) -> String {
    if rows.is_empty() {
        return "no usage recorded\n".into();
    }
    let mut o = String::new();
    writeln!(
        o,
        "{by:<36} {:>8} {:>12} {:>12} {:>14} {:>12}  attribution (stamped/timeline/unknown/elsewhere)",
        "requests", "input", "output", "cache read", "cache write"
    )
    .ok();
    for r in rows {
        let key: String = r
            .key
            .chars()
            .rev()
            .take(36)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        writeln!(
            o,
            "{key:<36} {:>8} {:>12} {:>12} {:>14} {:>12}  {}/{}/{}/{}",
            r.requests,
            r.input_tokens,
            r.output_tokens,
            r.cache_read_tokens,
            r.cache_write_5m_tokens + r.cache_write_1h_tokens,
            r.stamped,
            r.timeline,
            r.unknown,
            r.elsewhere
        )
        .ok();
    }
    o
}

pub fn sync_summary(r: &SyncReport, labels: &BTreeMap<String, String>) -> String {
    let mut o = format!(
        "synced {} homes, {} new events, {} probed, {} login changes, {} errors\n",
        r.homes,
        r.new_events,
        r.probed.len(),
        r.login_changes.len(),
        r.errors.len()
    );
    let name = |a: &Option<String>| {
        a.as_deref()
            .map_or("signed out".to_string(), |a| account_name(a, labels))
    };
    for c in &r.login_changes {
        writeln!(o, "  {}: {} -> {}", c.home, name(&c.from), name(&c.to)).ok();
    }
    if !r.proposed_homes.is_empty() {
        writeln!(
            o,
            "{} homes found but not followed: run fleet homes",
            r.proposed_homes.len()
        )
        .ok();
    }
    o
}

/// `fleet pick`: the recommendation first, then everything else with why.
/// Where an account can be used: its folders here, and other machines.
fn places(p: &fleet_core::pick::Pick) -> String {
    let there = p.machines.iter().map(|m| format!("on {m}"));
    let all: Vec<String> = p.homes.iter().cloned().chain(there).collect();
    all.join(", ")
}

pub fn picks(list: &[fleet_core::pick::Pick]) -> String {
    use fleet_core::pick::Verdict;
    let mut o = String::new();
    // One recommendation per agent: their accounts can't stand in for each other.
    let agents: std::collections::BTreeSet<&str> =
        list.iter().filter_map(|p| p.agent.as_deref()).collect();
    let several = agents.len() > 1;
    let of = |p: &fleet_core::pick::Pick| match (&p.agent, several) {
        (Some(a), true) => format!(" [{a}]"),
        _ => String::new(),
    };
    let best: Vec<_> = agents
        .iter()
        .filter_map(|a| {
            list.iter()
                .find(|p| p.verdict == Verdict::Use && p.agent.as_deref() == Some(a))
        })
        .collect();
    for p in &best {
        {
            writeln!(o, "Use {}{} ({}): {}", p.name, of(p), places(p), p.reason).ok();
            let on = match (&p.homes[..], &p.machines[..]) {
                ([], [m, ..]) => format!(" --on {m}"),
                _ => String::new(),
            };
            writeln!(
                o,
                "  fleet run {0}{on}   or   fleet continue <session> --as {0}{on}",
                crate::sh_quote(&p.name)
            )
            .ok();
        }
    }
    if best.is_empty() {
        writeln!(o, "No account is free to use right now.").ok();
    }
    writeln!(o).ok();
    for p in list {
        let v = match p.verdict {
            Verdict::Use => "use",
            Verdict::AskFirst => "ask first",
            Verdict::NearlyOut => "nearly out",
            Verdict::Unknown => "unknown",
            Verdict::Blocked => "at limit",
            Verdict::NotSignedIn => "not signed in",
            Verdict::Never => "never",
        };
        writeln!(o, "  {v:<13} {:<26} {}{}", p.name, p.reason, of(p)).ok();
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_core::store::{HomeRef, LimitView};
    use fleet_core::{LimitKind, LimitWindow, Source, Unit};

    fn account(pcts: &[f64]) -> AccountView {
        AccountView {
            account: "anthropic:abcdef123456:o1".into(),
            label: Some("work".into()),
            name: "work".into(),
            vendor: "anthropic".into(),
            agent: None,
            plan: Some("max".into()),
            org_name: Some("a.b@example.com's Organization".into()),
            yours: None,
            email: Some("a.b@example.com".into()),
            homes_now: vec![HomeRef {
                machine: None,
                id: "h".into(),
                label: "default".into(),
            }],
            homes_seen: 1,
            limits: pcts
                .iter()
                .map(|p| LimitView {
                    name: "5-hour".into(),
                    window: LimitWindow {
                        agent: "a".into(),
                        home_id: "h".into(),
                        account: None,
                        kind: LimitKind::Rolling,
                        native_kind: "five_hour".into(),
                        scope: None,
                        unit: Unit::Percent,
                        percent: Some(*p),
                        used: None,
                        limit: None,
                        resets_at: None,
                        severity: None,
                        source: Source::Cache,
                        observed_at: Utc::now(),
                    },
                    reset_passed: false,
                    age_secs: 60,
                })
                .collect(),
            last_activity: None,
        }
    }

    #[test]
    fn durations() {
        assert_eq!(fmt_secs(30), "<1m");
        assert_eq!(fmt_secs(2 * 3600 + 13 * 60), "2h13m");
        assert_eq!(fmt_secs(3 * 86400 + 4 * 3600), "3d4h");
    }

    #[test]
    fn check_codes() {
        assert_eq!(check_code(&[]), 20);
        assert_eq!(check_code(&[account(&[10.0, 79.9])]), 0);
        assert_eq!(check_code(&[account(&[10.0, 80.0])]), 10);
        assert_eq!(check_code(&[account(&[100.0])]), 11);
        assert_eq!(check_code(&[account(&[])]), 20);
    }

    #[test]
    fn status_hides_emails_unless_asked() {
        let data = StatusData {
            machines: vec![],
            accounts: vec![account(&[42.0])],
            not_signed_in: vec![HomeRef {
                machine: None,
                id: "x".into(),
                label: "old".into(),
            }],
            per_provider_agents: vec![],
            login_unknown: vec![HomeRef {
                machine: None,
                id: "g".into(),
                label: "grok".into(),
            }],
            proposed_homes: 2,
            mixed_homes: vec![crate::MixedHome {
                home: HomeRef {
                    machine: None,
                    id: "h".into(),
                    label: "work".into(),
                },
                signed_in_as: Some("new".into()),
                sessions_on: vec![("old".into(), 3)],
            }],
        };
        let plain = status(&data, false, Utc::now());
        assert!(
            plain.contains(
                "work is signed in as new, but its running sessions use another account (3 on old)"
            ),
            "{plain}"
        );
        assert!(!plain.contains("example.com"), "{plain}");
        assert!(plain.contains("signed in at: default"));
        assert!(plain.contains("Not signed in: old"));
        assert!(plain.contains("Account not read yet: grok"));
        assert!(plain.contains("2 homes found but not followed: run fleet homes"));
        assert!(status(&data, true, Utc::now()).contains("a.b@example.com"));
    }

    #[test]
    fn masks_email_in_org_name() {
        assert_eq!(
            mask_emails("a.b@example.com's Organization", false),
            "<email>'s Organization"
        );
        assert_eq!(mask_emails("Acme AI", false), "Acme AI");
        assert_eq!(mask_emails("x@y.io", true), "x@y.io");
    }
}
