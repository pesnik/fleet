//! `fleet pick`: which account to use next, and why. A recommendation only:
//! Fleet never switches accounts by itself (decision R6).

use crate::model::LimitKind;
use crate::store::{AccountView, LimitView};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Use it; the first of these is the recommendation.
    Use,
    /// Usable, but the user asked to be asked first.
    AskFirst,
    /// Little left in one of its windows.
    NearlyOut,
    /// No current numbers (run `fleet status --refresh`).
    Unknown,
    /// A window is at 100% until `available_at`.
    Blocked,
    /// Not signed in to any followed home.
    NotSignedIn,
    /// The user set it to never.
    Never,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Pick {
    pub account: String,
    pub name: String,
    /// Accounts are only comparable within one agent: a conversation
    /// can't go on in another agent's account.
    #[serde(default)]
    pub agent: Option<String>,
    pub verdict: Verdict,
    pub reason: String,
    /// See `AccountView::yours`.
    #[serde(default)]
    pub yours: Option<bool>,
    /// The folders on this computer that are signed in to it.
    pub homes: Vec<String>,
    /// The other machines where it is signed in.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub machines: Vec<String>,
    pub five_hour: Option<f64>,
    pub week: Option<f64>,
    pub week_resets_at: Option<DateTime<Utc>>,
    /// For plans counted by the month.
    #[serde(default)]
    pub month: Option<f64>,
    #[serde(default)]
    pub month_resets_at: Option<DateTime<Utc>>,
    pub available_at: Option<DateTime<Utc>>,
    /// Weekly allowance left per hour until it resets: higher means it is
    /// lost sooner if unused, so it should be spent first.
    pub urgency: Option<f64>,
}

fn fresh(l: &LimitView) -> bool {
    !l.reset_passed && l.window.percent.is_some()
}

fn short_window(a: &AccountView) -> Option<&LimitView> {
    a.limits
        .iter()
        .filter(|l| fresh(l) && l.window.native_kind == "five_hour")
        .max_by(|x, y| x.window.percent.partial_cmp(&y.window.percent).unwrap())
}

/// The account-wide weekly window (not one scoped to a single model).
fn week_window(a: &AccountView) -> Option<&LimitView> {
    let weekly = |l: &&LimitView| fresh(l) && l.window.native_kind.starts_with("seven_day");
    a.limits
        .iter()
        .filter(weekly)
        .filter(|l| l.window.scope.is_none() && l.window.native_kind == "seven_day")
        .chain(a.limits.iter().filter(weekly))
        .next()
}

fn month_window(a: &AccountView) -> Option<&LimitView> {
    a.limits
        .iter()
        .find(|l| fresh(l) && l.window.scope.is_none() && l.window.kind == LimitKind::Monthly)
}

fn dur(secs: i64) -> String {
    let s = secs.max(0);
    if s >= 86_400 {
        format!("{}d {}h", s / 86_400, s % 86_400 / 3600)
    } else if s >= 3600 {
        format!("{}h", s / 3600)
    } else {
        format!("{}m", s / 60)
    }
}

pub fn rank(
    accounts: &[AccountView],
    policies: &BTreeMap<String, String>,
    now: DateTime<Utc>,
) -> Vec<Pick> {
    let mut out: Vec<Pick> = accounts
        .iter()
        .map(|a| {
            let five = short_window(a);
            let week = week_window(a);
            let month = month_window(a);
            let pct = |l: Option<&LimitView>| l.and_then(|l| l.window.percent);
            let here = a.homes_now.iter().filter(|h| h.machine.is_none());
            let mut machines: Vec<String> = a
                .homes_now
                .iter()
                .filter_map(|h| h.machine.clone())
                .collect();
            machines.dedup();
            let mut p = Pick {
                account: a.account.clone(),
                name: a.name.clone(),
                agent: a.agent.clone(),
                verdict: Verdict::Use,
                reason: String::new(),
                yours: a.yours,
                homes: here.map(|h| h.label.clone()).collect(),
                machines,
                five_hour: pct(five),
                week: pct(week),
                week_resets_at: week.and_then(|l| l.window.resets_at),
                month: pct(month),
                month_resets_at: month.and_then(|l| l.window.resets_at),
                available_at: None,
                urgency: None,
            };
            let policy = policies.get(&a.account).map(String::as_str).unwrap_or("ok");
            let mut parts = Vec::new();
            for (name, used, resets) in [
                ("weekly", p.week, p.week_resets_at),
                ("monthly", p.month, p.month_resets_at),
            ] {
                let Some(u) = used else { continue };
                let r = resets.map_or(String::new(), |t| {
                    format!(", resets in {}", dur((t - now).num_seconds()))
                });
                parts.push(format!("{name} {u:.0}% used{r}"));
            }
            if let Some(f) = p.five_hour {
                parts.push(format!("5-hour {f:.0}%"));
            }
            let blocked = [five, week, month]
                .into_iter()
                .flatten()
                .filter(|l| l.window.percent.unwrap_or(0.0) >= 100.0)
                .filter_map(|l| l.window.resets_at)
                .max();
            if policy == "never" {
                p.verdict = Verdict::Never;
                parts.insert(0, "set to never".into());
            } else if a.homes_now.is_empty() {
                p.verdict = Verdict::NotSignedIn;
                parts.insert(0, "not signed in anywhere".into());
            } else if let Some(t) = blocked {
                p.verdict = Verdict::Blocked;
                p.available_at = Some(t);
                parts.insert(
                    0,
                    format!("at its limit for another {}", dur((t - now).num_seconds())),
                );
            } else if p.week.is_none() && p.month.is_none() && p.five_hour.is_none() {
                p.verdict = Verdict::Unknown;
                parts.push("no current numbers (fleet status --refresh)".into());
            } else {
                // The long window with the least left decides.
                let (long_used, long_resets) = match (p.week, p.month) {
                    (Some(w), Some(m)) if m > w => (m, p.month_resets_at),
                    (None, Some(m)) => (m, p.month_resets_at),
                    (w, _) => (w.unwrap_or(0.0), p.week_resets_at),
                };
                let long_left = 100.0 - long_used;
                let five_left = 100.0 - p.five_hour.unwrap_or(0.0);
                let hours = long_resets.map_or(168.0, |t| {
                    ((t - now).num_seconds() as f64 / 3600.0).max(1.0)
                });
                p.urgency = Some(long_left / hours);
                p.verdict = if long_left < 5.0 || five_left < 10.0 {
                    Verdict::NearlyOut
                } else if policy == "ask" {
                    Verdict::AskFirst
                } else {
                    Verdict::Use
                };
                if policy == "ask" {
                    parts.push("ask before using".into());
                }
            }
            p.reason = parts.join("; ");
            p
        })
        .collect();
    out.sort_by(|a, b| {
        a.agent.cmp(&b.agent).then(a.verdict.cmp(&b.verdict)).then(
            b.urgency
                .unwrap_or(0.0)
                .partial_cmp(&a.urgency.unwrap_or(0.0))
                .unwrap_or(std::cmp::Ordering::Equal),
        )
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;
    use crate::store::HomeRef;

    fn lim(kind: &str, pct: f64, resets_h: i64, now: DateTime<Utc>) -> LimitView {
        LimitView {
            name: crate::model::window_name(kind),
            window: LimitWindow {
                agent: "a".into(),
                home_id: "h".into(),
                account: None,
                kind: LimitKind::Rolling,
                native_kind: kind.into(),
                scope: None,
                unit: Unit::Percent,
                percent: Some(pct),
                used: None,
                limit: None,
                resets_at: Some(now + chrono::Duration::hours(resets_h)),
                severity: None,
                source: Source::Cache,
                observed_at: now,
            },
            reset_passed: false,
            age_secs: 60,
        }
    }

    fn acct(key: &str, limits: Vec<LimitView>, signed_in: bool) -> AccountView {
        AccountView {
            account: key.into(),
            label: None,
            name: key.into(),
            vendor: "v".into(),
            agent: Some("a".into()),
            plan: None,
            org_name: None,
            yours: None,
            email: None,
            homes_now: if signed_in {
                vec![HomeRef {
                    machine: None,
                    id: format!("h-{key}"),
                    label: format!("h-{key}"),
                }]
            } else {
                vec![]
            },
            homes_seen: 1,
            limits,
            last_activity: None,
        }
    }

    #[test]
    fn spends_the_allowance_that_expires_first() {
        let now = Utc::now();
        let accounts = vec![
            acct(
                "late",
                vec![
                    lim("five_hour", 5.0, 3, now),
                    lim("seven_day", 73.0, 48, now),
                ],
                true,
            ),
            acct(
                "soon",
                vec![
                    lim("five_hour", 10.0, 3, now),
                    lim("seven_day", 54.0, 20, now),
                ],
                true,
            ),
            acct("full", vec![lim("seven_day", 100.0, 30, now)], true),
            acct("out", vec![lim("seven_day", 10.0, 30, now)], false),
            acct("nodata", vec![], true),
            acct("mine", vec![lim("seven_day", 0.0, 100, now)], true),
            acct("paid", vec![lim("seven_day", 0.0, 1, now)], true),
        ];
        let mut pol = BTreeMap::new();
        pol.insert("mine".to_string(), "ask".to_string());
        pol.insert("paid".to_string(), "never".to_string());
        let r = rank(&accounts, &pol, now);
        let order: Vec<(&str, Verdict)> =
            r.iter().map(|p| (p.account.as_str(), p.verdict)).collect();
        assert_eq!(
            order,
            [
                ("soon", Verdict::Use),
                ("late", Verdict::Use),
                ("mine", Verdict::AskFirst),
                ("nodata", Verdict::Unknown),
                ("full", Verdict::Blocked),
                ("out", Verdict::NotSignedIn),
                ("paid", Verdict::Never),
            ]
        );
        assert!(r[0].reason.contains("weekly 54% used"));
        assert!(r[4].available_at.is_some());
    }

    #[test]
    fn nearly_out_ranks_after_usable() {
        let now = Utc::now();
        let accounts = vec![
            acct(
                "tight",
                vec![
                    lim("five_hour", 95.0, 1, now),
                    lim("seven_day", 10.0, 5, now),
                ],
                true,
            ),
            acct(
                "roomy",
                vec![
                    lim("five_hour", 20.0, 1, now),
                    lim("seven_day", 50.0, 100, now),
                ],
                true,
            ),
        ];
        let r = rank(&accounts, &BTreeMap::new(), now);
        assert_eq!(r[0].account, "roomy");
        assert_eq!(r[1].verdict, Verdict::NearlyOut);
    }

    #[test]
    fn agents_rank_apart_and_a_monthly_plan_counts() {
        let now = Utc::now();
        let month = |p: f64| {
            let mut l = lim("monthly", p, 400, now);
            l.window.kind = LimitKind::Monthly;
            l
        };
        let grok = |key: &str, p: f64| {
            let mut a = acct(key, vec![month(p)], true);
            a.agent = Some("g".into());
            a
        };
        let r = rank(
            &[
                grok("g-full", 100.0),
                grok("g-ok", 82.6),
                acct("other", vec![lim("seven_day", 97.0, 40, now)], true),
            ],
            &BTreeMap::new(),
            now,
        );
        let got: Vec<(&str, Verdict)> = r.iter().map(|p| (p.name.as_str(), p.verdict)).collect();
        assert_eq!(
            got,
            [
                ("other", Verdict::NearlyOut),
                ("g-ok", Verdict::Use),
                ("g-full", Verdict::Blocked),
            ]
        );
        assert!(
            r[1].reason.starts_with("monthly 83% used, resets in 16d"),
            "{}",
            r[1].reason
        );
    }
}
