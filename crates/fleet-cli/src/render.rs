//! Plain-text output. Email addresses are only shown when asked for.

use chrono::{DateTime, Utc};
use fleet_core::store::{ProfileView, QuotaGroupView, UsageRow};
use fleet_core::{Session, SessionStatus};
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

pub fn status(groups: &[QuotaGroupView], show_email: bool) -> String {
    let mut o = String::new();
    if groups.is_empty() {
        return "no profiles found\n".into();
    }
    for g in groups {
        let labels: Vec<&str> = g.profiles.iter().map(|p| p.label.as_str()).collect();
        let mut head = format!("{}  [{}]", g.agent, labels.join(", "));
        if let Some(p) = &g.plan {
            write!(head, "  plan {p}").ok();
        }
        if let Some(org) = &g.org_name {
            write!(head, "  org {}", mask_emails(org, show_email)).ok();
        }
        if show_email {
            if let Some(e) = &g.email {
                write!(head, "  {e}").ok();
            }
        }
        writeln!(o, "{head}").ok();
        if g.limits.is_empty() {
            writeln!(o, "  no limit data").ok();
        }
        for l in &g.limits {
            let w = &l.window;
            let name = match &w.scope {
                Some(s) => format!("{} ({s})", w.native_kind),
                None => w.native_kind.clone(),
            };
            let resets = if l.reset_passed {
                "reset".to_string()
            } else {
                w.resets_at.map_or("-".into(), |r| {
                    format!(
                        "resets in {}",
                        fmt_secs((r - Utc::now()).num_seconds().max(0))
                    )
                })
            };
            let src = format!("{:?}", w.source).to_lowercase();
            writeln!(
                o,
                "  {name:<22} {}  {resets:<18} {src} {} ago",
                pct(w.percent),
                fmt_secs(l.age_secs)
            )
            .ok();
        }
    }
    o
}

/// 0 ok, 10 any limit >= 80%, 11 any >= 100%, 20 no limit data.
pub fn check_code(groups: &[QuotaGroupView]) -> u8 {
    let pcts: Vec<f64> = groups
        .iter()
        .flat_map(|g| &g.limits)
        .filter_map(|l| l.window.percent)
        .collect();
    if pcts.is_empty() {
        return 20;
    }
    let max = pcts.iter().cloned().fold(0.0, f64::max);
    if max >= 100.0 {
        11
    } else if max >= 80.0 {
        10
    } else {
        0
    }
}

pub fn sessions(list: &[Session], now: DateTime<Utc>) -> String {
    if list.is_empty() {
        return "no sessions\n".into();
    }
    let mut o = String::new();
    for s in list {
        let status = match s.status {
            SessionStatus::Working => "working",
            SessionStatus::Idle => "idle",
            SessionStatus::Waiting => "WAITING",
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
        writeln!(
            o,
            "{status:<8} {since:>6}  {}  {}{alive}",
            s.name.as_deref().unwrap_or(&s.session_id),
            cwd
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
        "{by:<40} {:>8} {:>12} {:>12} {:>14} {:>12}",
        "requests", "input", "output", "cache read", "cache write"
    )
    .ok();
    for r in rows {
        let key: String = r
            .key
            .chars()
            .rev()
            .take(40)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        writeln!(
            o,
            "{key:<40} {:>8} {:>12} {:>12} {:>14} {:>12}",
            r.requests,
            r.input_tokens,
            r.output_tokens,
            r.cache_read_tokens,
            r.cache_write_5m_tokens + r.cache_write_1h_tokens
        )
        .ok();
    }
    o
}

pub fn profiles(list: &[ProfileView], show_email: bool) -> String {
    if list.is_empty() {
        return "no profiles found\n".into();
    }
    let mut o = String::new();
    for p in list {
        let mut line = format!(
            "{:<12} {}  {}",
            p.profile.label,
            p.profile.agent,
            p.profile.home.display()
        );
        if let Some(i) = &p.identity {
            write!(line, "  plan {}", i.plan.as_deref().unwrap_or("?")).ok();
            if let Some(org) = &i.org_name {
                write!(line, "  org {}", mask_emails(org, show_email)).ok();
            }
            if show_email {
                if let Some(e) = &i.email {
                    write!(line, "  {e}").ok();
                }
            }
        } else {
            line.push_str("  not signed in");
        }
        writeln!(o, "{line}").ok();
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(fmt_secs(30), "<1m");
        assert_eq!(fmt_secs(2 * 3600 + 13 * 60), "2h13m");
        assert_eq!(fmt_secs(3 * 86400 + 4 * 3600), "3d4h");
    }
}

/// Replace anything that looks like an email address (personal orgs are often named after one).
fn mask_emails(text: &str, show: bool) -> String {
    if show {
        return text.to_string();
    }
    text.split(' ')
        .map(|w| {
            let at = w.find('@');
            match at {
                Some(i) if i > 0 && w[i + 1..].contains('.') => {
                    let tail = w[i + 1..]
                        .find(['\'', ','])
                        .map(|j| &w[i + 1 + j..])
                        .unwrap_or("");
                    format!("<email>{tail}")
                }
                _ => w.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod mask_tests {
    use super::mask_emails;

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
