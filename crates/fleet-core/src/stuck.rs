//! What needs a step, the best one, and why (`docs/ARCHITECTURE.md` §4).
//!
//! [`decide`] is a pure function of what Fleet knows: the same state always
//! gives the same suggestions. Every face (commands, panel, pet, agents) shows
//! these; none decides anything itself.

use crate::model::SessionStatus;
use crate::pick::{Pick, Verdict};
use crate::store::{org_of, AccountView, SessionView};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// A limit that resets this soon is worth waiting for.
const SOON: i64 = 30 * 60;
/// Work that could go on again is offered for this long after the reset.
const BACK_FOR: i64 = 24 * 3600;
/// From here up, running work may not fit in what is left of a limit.
const LOW: f64 = 95.0;

/// Most urgent first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Situation {
    /// The agent asked the person something.
    NeedsYou,
    /// Stopped by a usage limit.
    Stopped,
    /// Work is running on an account with little left.
    RunningLow,
    /// The limit that stopped it has reset.
    CanGoOn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// Start fresh, with a brief, in another account.
    Move,
    /// Leave it until the reset.
    Wait,
    /// Go to its window.
    Show,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    pub step: Step,
    pub label: String,
    /// The command that does it. It shows what will happen and asks first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Suggestion {
    /// Stays the same while the facts do, so a dismissal holds exactly as long
    /// as it should.
    pub id: String,
    pub situation: Situation,
    pub agent: String,
    /// Which other machine the work is on; absent for this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// The session it is about; None when it is about an account.
    pub session_id: Option<String>,
    pub pid: Option<u32>,
    pub cwd: Option<std::path::PathBuf>,
    pub title: String,
    pub why: String,
    pub since: Option<DateTime<Utc>>,
    /// The best step first.
    pub choices: Vec<Choice>,
}

/// Everything at a glance, for a face that shows one thing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Overview {
    pub working: usize,
    pub waiting: usize,
    pub stopped: usize,
    /// Percent left in the account with the most room, in steps of 5.
    pub room: Option<u8>,
    pub suggestions: Vec<Suggestion>,
    /// Machines that haven't answered lately: nothing above speaks for them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cant_tell: Vec<CantTell>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CantTell {
    pub machine: String,
    pub last_seen: Option<DateTime<Utc>>,
    pub why: String,
}

/// "2d 14h", "3h", "12m".
pub fn dur(secs: i64) -> String {
    let s = secs.max(0);
    match (s / 86_400, s % 86_400 / 3600) {
        (0, 0) => format!("{}m", (s + 59) / 60),
        (0, h) => format!("{h}h"),
        (d, 0) => format!("{d}d"),
        (d, h) => format!("{d}d {h}h"),
    }
}

/// What people call this piece of work.
pub fn title(v: &SessionView) -> String {
    let project = || {
        let dir = v.session.cwd.as_deref().and_then(|d| d.file_name());
        dir.map_or("A session".into(), |n| n.to_string_lossy().to_string())
    };
    let name = v.session.name.as_deref().unwrap_or("").trim();
    // A name that is a path or an instruction isn't one.
    let name = if name.is_empty() || name.starts_with(['/', '<', '~']) {
        project()
    } else {
        name.to_string()
    };
    if name.chars().count() > 48 {
        name.chars().take(47).chain("…".chars()).collect()
    } else {
        name
    }
}

/// `may_move`: the agents whose provider's terms leave moving work to another
/// account at a limit to the person (see `AgentAdapter::may_move_at_limit`).
/// `picks`: the ranked accounts of each machine (None: this computer), because
/// work only moves to an account that is signed in where it runs.
pub fn decide(
    sessions: &[SessionView],
    accounts: &[AccountView],
    picks: &BTreeMap<Option<String>, Vec<Pick>>,
    may_move: &BTreeSet<String>,
    now: DateTime<Utc>,
) -> Overview {
    let count = |s: SessionStatus| sessions.iter().filter(|v| v.session.status == s).count();
    let room = picks
        .values()
        .flatten()
        .filter(|p| p.verdict == Verdict::Use)
        .map(|p| {
            let used = [p.five_hour, p.week, p.month];
            100.0 - used.into_iter().flatten().fold(0.0, f64::max)
        })
        .reduce(f64::max);
    let free = |at: &Option<String>, agent: &str, not: Option<&str>| {
        picks.get(at)?.iter().find(|p| {
            p.verdict == Verdict::Use
                && p.agent.as_deref() == Some(agent)
                && Some(p.account.as_str()) != not
        })
    };
    let blocked: BTreeSet<&str> = picks
        .values()
        .flatten()
        .filter(|p| p.verdict == Verdict::Blocked)
        .map(|p| p.account.as_str())
        .collect();

    let mut out: Vec<Suggestion> = Vec::new();
    for v in sessions {
        let s = &v.session;
        let from = v.account_name.as_deref().unwrap_or("Its account");
        let make = |situation, key: String, why, choices| Suggestion {
            id: match &v.machine {
                Some(m) => format!("{m}/{}:{}:{key}", s.agent, s.session_id),
                None => format!("{}:{}:{key}", s.agent, s.session_id),
            },
            situation,
            agent: s.agent.clone(),
            machine: v.machine.clone(),
            session_id: Some(s.session_id.clone()),
            // A number that means something on one machine only.
            pid: s.pid.filter(|_| v.machine.is_none()),
            cwd: s.cwd.clone(),
            title: title(v),
            why,
            since: s.status_updated_at,
            choices,
        };
        let show = Choice {
            step: Step::Show,
            label: "Show me".into(),
            command: v.machine.as_ref().map(|m| {
                let c = ["fleet", "show", &s.session_id, "--on", m];
                c.map(String::from).to_vec()
            }),
        };
        match (s.status, s.limit_resets_at) {
            (SessionStatus::Waiting, _) => {
                let at = s.status_updated_at.map_or(0, |t| t.timestamp());
                let on = v.machine.as_deref().map(|m| format!(" on {m}"));
                let on = on.unwrap_or_default();
                let why = format!("It asked something{on} and waits for your answer.");
                let key = format!("waiting:{at}");
                out.push(make(Situation::NeedsYou, key, why, vec![show]));
            }
            (SessionStatus::Limited, Some(reset)) => {
                let left = (reset - now).num_seconds();
                let kind = s
                    .limit_kind
                    .as_deref()
                    .map_or("usage".into(), crate::model::window_name);
                let mut why = format!("{from} is at its {kind} limit for another {}.", dur(left));
                let mut choices = vec![Choice {
                    step: Step::Wait,
                    label: format!("Wait {}", dur(left)),
                    command: None,
                }];
                let to = if may_move.contains(&s.agent) {
                    free(&v.machine, &s.agent, v.account.as_deref())
                } else {
                    None
                };
                if let Some(to) = to {
                    why.push_str(&format!(" {} has room", to.name));
                    // Worth a word only when somebody else may look in there.
                    let other = v.account.as_deref().map(org_of) != Some(org_of(&to.account));
                    why.push_str(if other && to.yours != Some(true) {
                        ", in another organization."
                    } else {
                        "."
                    });
                    // Names are this computer's; elsewhere only the key is sure.
                    let to_as = match &v.machine {
                        Some(_) => &to.account,
                        None => &to.name,
                    };
                    let mut command =
                        ["fleet", "continue", &s.session_id, "--as", to_as, "--fresh"]
                            .map(String::from)
                            .to_vec();
                    if let Some(m) = &v.machine {
                        command.extend(["--on".into(), m.clone()]);
                    }
                    let go = Choice {
                        step: Step::Move,
                        label: format!("Move to {}", to.name),
                        command: Some(command),
                    };
                    choices.insert(if left <= SOON { 1 } else { 0 }, go);
                }
                let key = format!("stopped:{}", reset.timestamp());
                out.push(make(Situation::Stopped, key, why, choices));
            }
            // Its last reply was the limit, and that limit has reset since.
            (SessionStatus::Idle, Some(reset))
                if now >= reset
                    && now - reset < Duration::seconds(BACK_FOR)
                    && !v.account.as_deref().is_some_and(|a| blocked.contains(a)) =>
            {
                let ago = dur((now - reset).num_seconds());
                let why = format!("The limit that stopped it reset {ago} ago.");
                let key = format!("back:{}", reset.timestamp());
                out.push(make(Situation::CanGoOn, key, why, vec![show]));
            }
            _ => {}
        }
    }

    // Running work, by account: is there enough left for it?
    let mut busy: BTreeMap<&str, Vec<&SessionView>> = BTreeMap::new();
    for v in sessions {
        if let (SessionStatus::Working, Some(a)) = (v.session.status, &v.account) {
            busy.entry(a).or_default().push(v);
        }
    }
    for (account, work) in busy {
        let Some(a) = accounts.iter().find(|a| a.account == account) else {
            continue;
        };
        let tight = a
            .limits
            .iter()
            .filter(|l| !l.reset_passed && l.window.scope.is_none())
            .filter_map(|l| Some((l.window.percent?, l)))
            .filter(|(p, _)| (LOW..100.0).contains(p))
            .max_by(|x, y| x.0.total_cmp(&y.0));
        let Some((p, l)) = tight else { continue };
        let left = l.window.resets_at.map(|t| (t - now).num_seconds());
        if left.is_some_and(|s| s <= SOON) {
            continue; // it resets before it matters
        }
        let kind = l.window.name();
        let mut why = format!("{} has {:.0}% of its {kind} limit left", a.name, 100.0 - p);
        if let Some(s) = left {
            why.push_str(&format!(" for {}", dur(s)));
        }
        why.push_str(". Bring it to a good stopping point.");
        let agent = work[0].session.agent.clone();
        let one_place = work.iter().all(|v| v.machine == work[0].machine);
        out.push(Suggestion {
            id: format!(
                "{account}:low:{}:{}",
                l.window.native_kind,
                l.window.resets_at.map_or(0, |t| t.timestamp())
            ),
            situation: Situation::RunningLow,
            agent,
            machine: work[0].machine.clone().filter(|_| one_place),
            session_id: None,
            pid: None,
            cwd: None,
            title: match work.as_slice() {
                [one] => title(one),
                many => format!("{} running sessions", many.len()),
            },
            why,
            since: None,
            choices: vec![],
        });
    }
    out.sort_by(|a, b| {
        (a.situation.cmp(&b.situation))
            .then(b.since.cmp(&a.since))
            .then(a.id.cmp(&b.id))
    });
    Overview {
        working: count(SessionStatus::Working),
        waiting: count(SessionStatus::Waiting),
        stopped: count(SessionStatus::Limited),
        room: room.map(|r| (r / 5.0).round().clamp(0.0, 20.0) as u8 * 5),
        suggestions: out,
        cant_tell: vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Session;

    fn now() -> DateTime<Utc> {
        "2026-03-01T12:00:00Z".parse().unwrap()
    }

    fn session(status: SessionStatus, account: &str, resets_in: Option<i64>) -> SessionView {
        SessionView {
            project: None,
            pane: None,
            context_tokens: None,
            machine: None,
            as_of: None,
            limit_name: None,
            session: Session {
                agent: "a".into(),
                home_id: "h".into(),
                session_id: "s1".into(),
                pid: Some(7),
                alive: true,
                cwd: Some("/w/shop".into()),
                name: Some("Upload fix".into()),
                status,
                version: None,
                started_at: None,
                status_updated_at: Some(now()),
                limit_resets_at: resets_in.map(|s| now() + Duration::seconds(s)),
                limit_kind: Some("seven_day".into()),
            },
            account: Some(account.into()),
            account_name: Some("work".into()),
            account_source: None,
        }
    }

    fn pick(account: &str, verdict: Verdict) -> Pick {
        Pick {
            account: account.into(),
            name: "spare".into(),
            agent: Some("a".into()),
            verdict,
            reason: "week 12% used".into(),
            yours: None,
            homes: vec![],
            machines: vec![],
            five_hour: None,
            week: Some(12.0),
            week_resets_at: None,
            month: None,
            month_resets_at: None,
            available_at: None,
            urgency: None,
        }
    }

    fn run(s: &[SessionView], p: &[Pick], moves: bool) -> Overview {
        let may = if moves { vec!["a".to_string()] } else { vec![] };
        decide(
            s,
            &[],
            &BTreeMap::from([(None, p.to_vec())]),
            &may.into_iter().collect(),
            now(),
        )
    }

    fn steps(o: &Overview) -> Vec<Step> {
        o.suggestions[0].choices.iter().map(|c| c.step).collect()
    }

    #[test]
    fn stopped_work_moves_or_waits_for_good_reasons() {
        let free = [pick("v:b:o2", Verdict::Use)];
        let long = [session(SessionStatus::Limited, "v:a:o1", Some(2 * 86_400))];
        let o = run(&long, &free, true);
        assert_eq!(steps(&o), [Step::Move, Step::Wait]);
        let s = &o.suggestions[0];
        assert_eq!((s.title.as_str(), o.room), ("Upload fix", Some(90)));
        assert_eq!(
            s.why,
            "work is at its weekly limit for another 2d. spare has room, \
             in another organization."
        );
        // The person's own organization is nothing to bring up.
        let mut own = free.clone();
        own[0].yours = Some(true);
        let why = &run(&long, &own, true).suggestions[0].why;
        assert!(why.ends_with("spare has room."), "{why}");
        let cmd = s.choices[0].command.as_ref().unwrap().join(" ");
        assert_eq!(cmd, "fleet continue s1 --as spare --fresh");
        // Back within the half hour: waiting is the better step.
        let soon = [session(SessionStatus::Limited, "v:a:o1", Some(600))];
        assert_eq!(steps(&run(&soon, &free, true)), [Step::Wait, Step::Move]);
        // Nowhere to go, or not ours to suggest: only waiting.
        assert_eq!(steps(&run(&long, &[], true)), [Step::Wait]);
        assert_eq!(steps(&run(&long, &free, false)), [Step::Wait]);
        let same = [pick("v:a:o1", Verdict::Use)];
        assert_eq!(steps(&run(&long, &same, true)), [Step::Wait]);
    }

    #[test]
    fn questions_come_first_and_a_reset_is_noticed() {
        let mut asks = session(SessionStatus::Waiting, "v:a:o1", None);
        asks.session.session_id = "s2".into();
        let back = session(SessionStatus::Idle, "v:a:o1", Some(-3600));
        let old = session(SessionStatus::Idle, "v:a:o1", Some(-3 * 86_400));
        let plain = session(SessionStatus::Idle, "v:a:o1", None);
        let o = run(&[back.clone(), old, plain, asks], &[], true);
        let got: Vec<_> = o.suggestions.iter().map(|s| s.situation).collect();
        assert_eq!(got, [Situation::NeedsYou, Situation::CanGoOn]);
        // Not while the account is at another limit.
        let full = [pick("v:a:o1", Verdict::Blocked)];
        assert!(run(&[back], &full, true).suggestions.is_empty());
    }

    #[test]
    fn work_elsewhere_moves_only_to_accounts_signed_in_there() {
        let mut there = session(SessionStatus::Limited, "v:a:o1", Some(2 * 86_400));
        there.machine = Some("build".into());
        let may = BTreeSet::from(["a".to_string()]);
        let look = |picks| decide(&[there.clone()], &[], &picks, &may, now());
        let here = BTreeMap::from([(None, vec![pick("v:b:o2", Verdict::Use)])]);
        let o = look(here);
        assert_eq!(steps(&o), [Step::Wait], "room here is no help there");
        assert_eq!((o.suggestions[0].pid, o.stopped), (None, 1));
        let both = BTreeMap::from([(Some("build".into()), vec![pick("v:b:o2", Verdict::Use)])]);
        let o = look(both);
        let s = &o.suggestions[0];
        assert_eq!(s.machine.as_deref(), Some("build"));
        assert!(s.id.starts_with("build/"));
        let cmd = s.choices[0].command.as_ref().unwrap().join(" ");
        assert_eq!(cmd, "fleet continue s1 --as v:b:o2 --fresh --on build");
        let mut asks = there.clone();
        asks.session.status = SessionStatus::Waiting;
        let o = decide(&[asks], &[], &BTreeMap::new(), &may, now());
        let show = o.suggestions[0].choices[0].command.as_ref().unwrap();
        assert_eq!(show.join(" "), "fleet show s1 --on build");
    }

    #[test]
    fn a_name_that_is_no_name_gives_way_to_the_project() {
        let mut v = session(SessionStatus::Waiting, "v:a:o1", None);
        v.session.name = Some("/w/shop/notes.md read this".into());
        assert_eq!(run(&[v], &[], true).suggestions[0].title, "shop");
    }
}
