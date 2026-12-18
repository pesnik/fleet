//! Sync engine: runs every adapter and records what it reports.
//!
//! Discovery proposes homes (M6); only followed homes are read. Each pass
//! records every followed home's login (M2) before its limits and activity, so
//! limits and requests can be attributed through the timeline (M3). Probing is
//! per account, through one followed home currently signed in to it.

use crate::adapter::{AgentAdapter, LimitMode, Registry};
use crate::host::Host;
use crate::model::{AccountKey, Event, Home, LimitWindow, LoginObservation};
use crate::store::{HomeStatus, Store};
use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::collections::BTreeSet;
use std::sync::Arc;

/// A home whose login differs from the previous observation.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct LoginChange {
    pub home_id: String,
    pub home: String,
    pub from: Option<AccountKey>,
    pub to: Option<AccountKey>,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct SyncReport {
    /// Followed homes read in this pass.
    pub homes: usize,
    pub login_changes: Vec<LoginChange>,
    /// Ids of every home still waiting for the user's decision.
    pub proposed_homes: Vec<String>,
    /// Homes a probe ran through (at most one per account).
    pub probed: Vec<String>,
    /// Non-fatal problems, one line each. Never contains secrets.
    pub errors: Vec<String>,
    /// Events and requests that were new to the store.
    pub new_events: usize,
}

struct Followed {
    adapter: Arc<dyn AgentAdapter>,
    home: Home,
    /// Who the home is signed in as, as of this pass.
    account: Option<AccountKey>,
    login_probed: bool,
    changed: bool,
}

/// `activity: false` skips transcript ingestion (the slow part), for callers
/// that only need logins, limits and sessions.
pub fn sync(
    registry: &Registry,
    host: &Host,
    store: &Store,
    mode: LimitMode,
    activity: bool,
) -> Result<SyncReport> {
    sync_at(registry, host, store, mode, activity, Utc::now())
}

/// Like [`sync`] with an explicit clock.
pub fn sync_at(
    registry: &Registry,
    host: &Host,
    store: &Store,
    mode: LimitMode,
    activity: bool,
    now: DateTime<Utc>,
) -> Result<SyncReport> {
    let mut report = SyncReport::default();

    for adapter in registry.adapters() {
        match adapter.discover(host) {
            Ok(homes) => {
                for h in homes {
                    if let Err(e) = store.upsert_home(&h, now) {
                        report.errors.push(format!("{}: {e:#}", h.id));
                    }
                }
            }
            Err(e) => report
                .errors
                .push(format!("{}: discover failed: {e:#}", adapter.manifest().id)),
        }
    }
    report.proposed_homes = store
        .home_records(Some(HomeStatus::Proposed))?
        .into_iter()
        .map(|h| h.id)
        .collect();

    let mut followed: Vec<Followed> = Vec::new();
    for rec in store.home_records(Some(HomeStatus::Followed))? {
        let Some(adapter) = registry.get(&rec.agent) else {
            continue;
        };
        report.homes += 1;
        let home = rec.to_home();
        let mut f = Followed {
            adapter: adapter.clone(),
            home,
            account: None,
            login_probed: false,
            changed: false,
        };
        sync_home(host, store, &mut f, activity, now, &mut report);
        followed.push(f);
    }

    if mode == LimitMode::Probe {
        probe(host, store, &mut followed, now, &mut report);
    }
    Ok(report)
}

/// Record a login observation; reports a change when the home had a previous one.
fn observe(
    store: &Store,
    f: &mut Followed,
    obs: &LoginObservation,
    now: DateTime<Utc>,
    report: &mut SyncReport,
) {
    let result = store.current_login(&f.home.id).and_then(|prev| {
        let changed = store.observe_login(obs, now)?;
        Ok((prev, changed))
    });
    match result {
        Ok((prev, changed)) => {
            f.account = obs.account.clone();
            report.new_events += usize::from(changed);
            if let (true, Some(prev)) = (changed, prev) {
                f.changed = true;
                report.login_changes.push(LoginChange {
                    home_id: f.home.id.clone(),
                    home: f.home.label.clone(),
                    from: prev.account,
                    to: obs.account.clone(),
                });
            }
        }
        Err(e) => report.errors.push(format!("{}: login: {e:#}", f.home.id)),
    }
}

fn record_limits(
    store: &Store,
    f: &Followed,
    limits: Vec<LimitWindow>,
    now: DateTime<Utc>,
    report: &mut SyncReport,
) -> Result<()> {
    let mut events = Vec::new();
    for mut l in limits {
        if l.account.is_none() {
            // The login at observation time; before the first observed login,
            // this pass's login.
            l.account = match store.login_at(&f.home.id, l.observed_at)? {
                Some(a) => a,
                None => f.account.clone(),
            };
        }
        events.push(Event::Limit(l));
    }
    report.new_events += store.append_all(&events, now)?;
    Ok(())
}

/// Passive read of one followed home. Login, limits, sessions and activity
/// failures are isolated from each other.
fn sync_home(
    host: &Host,
    store: &Store,
    f: &mut Followed,
    activity: bool,
    now: DateTime<Utc>,
    report: &mut SyncReport,
) {
    let adapter = f.adapter.clone();
    let id = f.home.id.clone();
    let agent = adapter.manifest().id;

    // Fall back to the stored login when this pass can't tell.
    f.account = store
        .current_login(&id)
        .ok()
        .flatten()
        .and_then(|l| l.account);
    match adapter.login(host, &f.home, LimitMode::Cached) {
        Ok(Some(obs)) => observe(store, f, &obs, now, report),
        Ok(None) => {
            // No state file. A home that was signed in has been signed out.
            if store
                .current_login(&id)
                .ok()
                .flatten()
                .is_some_and(|l| l.account.is_some())
            {
                let out = signed_out(agent, &id, now);
                observe(store, f, &out, now, report);
            }
        }
        Err(e) => report.errors.push(format!("{id}: login: {e:#}")),
    }

    match adapter.limits(host, &f.home, LimitMode::Cached) {
        Ok(l) => {
            if let Err(e) = record_limits(store, f, l, now, report) {
                report.errors.push(format!("{id}: limits: {e:#}"));
            }
        }
        Err(e) => report.errors.push(format!("{id}: limits: {e:#}")),
    }
    match adapter.sessions(host, &f.home) {
        Ok(s) => match store.record_sessions(agent, &id, &s, now) {
            Ok(changed) => report.new_events += usize::from(changed),
            Err(e) => report.errors.push(format!("{id}: sessions: {e:#}")),
        },
        Err(e) => report.errors.push(format!("{id}: sessions: {e:#}")),
    }
    if !activity {
        return;
    }
    let result = store.get_cursor(agent, &id).and_then(|cursor| {
        let batch = match adapter.activity(host, &f.home, cursor.as_ref()) {
            Ok(b) => b,
            Err(e) => return Ok(Err(e)),
        };
        let events: Vec<Event> = batch.requests.into_iter().map(Event::Request).collect();
        let n = store.append_all(&events, now)?;
        // Only advance after the batch is safely stored.
        store.set_cursor(agent, &id, &batch.cursor)?;
        Ok(Ok(n))
    });
    match result {
        Ok(Ok(n)) => report.new_events += n,
        Ok(Err(e)) | Err(e) => report.errors.push(format!("{id}: activity: {e:#}")),
    }
}

fn signed_out(agent: &str, home_id: &str, now: DateTime<Utc>) -> LoginObservation {
    LoginObservation {
        agent: agent.into(),
        home_id: home_id.into(),
        auth: crate::model::AuthKind::None,
        account: None,
        org_name: None,
        email: None,
        plan: None,
        provider: None,
        login_expires_at: None,
        source: crate::model::LoginSource::StateFile,
        observed_at: now,
    }
}

/// Active reads, the only calls that run the agent. Never through a signed-out home.
fn probe(
    host: &Host,
    store: &Store,
    followed: &mut [Followed],
    now: DateTime<Utc>,
    report: &mut SyncReport,
) {
    let accounts: BTreeSet<AccountKey> =
        followed.iter().filter_map(|f| f.account.clone()).collect();
    for account in accounts {
        let Some(idx) = followed
            .iter()
            .position(|f| f.account.as_ref() == Some(&account))
        else {
            continue;
        };
        let agent = followed[idx].adapter.manifest().id;
        let interval = followed[idx].adapter.manifest().min_probe_interval_secs as i64;
        // Remember attempts too, so a failing probe isn't retried every run.
        let attempt_key = format!("probe:{account}");
        let last_attempt = store
            .get_cursor(agent, &attempt_key)
            .ok()
            .flatten()
            .and_then(|v| v.as_i64());
        if last_attempt.is_some_and(|t| now.timestamp() - t < interval) {
            continue;
        }
        match store.newest_limit_observed(&account) {
            Ok(Some(n)) if (now - n).num_seconds() < interval => continue,
            Ok(_) => {}
            Err(e) => {
                report.errors.push(format!("{account}: {e:#}"));
                continue;
            }
        }
        report.probed.push(followed[idx].home.id.clone());
        store
            .set_cursor(agent, &attempt_key, &serde_json::json!(now.timestamp()))
            .ok();
        probe_login(host, store, &mut followed[idx], now, report);
        // The probe may reveal that the home is no longer signed in to this account.
        if followed[idx].account.as_ref() != Some(&account) {
            continue;
        }
        let f = &followed[idx];
        let res = f
            .adapter
            .limits(host, &f.home, LimitMode::Probe)
            .and_then(|l| record_limits(store, f, l, now, report));
        if let Err(e) = res {
            report
                .errors
                .push(format!("{}: probe failed: {e:#}", f.home.id));
        }
    }
    // Homes whose login changed in this pass get the CLI's word on it too.
    for f in followed.iter_mut() {
        if f.changed && f.account.is_some() && !f.login_probed {
            probe_login(host, store, f, now, report);
        }
    }
}

fn probe_login(
    host: &Host,
    store: &Store,
    f: &mut Followed,
    now: DateTime<Utc>,
    report: &mut SyncReport,
) {
    f.login_probed = true;
    match f.adapter.login(host, &f.home, LimitMode::Probe) {
        Ok(Some(obs)) => observe(store, f, &obs, now, report),
        Ok(None) => {}
        Err(e) => report
            .errors
            .push(format!("{}: login probe failed: {e:#}", f.home.id)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::{ActivityBatch, AdapterManifest, ContinuePlan, LaunchSpec};
    use crate::model::*;
    use std::path::Path;
    use std::sync::Mutex;

    /// (home id, auto, account now). Accounts can be switched between syncs.
    struct Fake {
        manifest: AdapterManifest,
        homes: Mutex<Vec<(&'static str, bool, Option<&'static str>)>>,
        cached_observed: &'static str,
        probes: Mutex<Vec<String>>,
        login_probes: Mutex<Vec<String>>,
        fail_sessions: bool,
    }

    fn fake(homes: Vec<(&'static str, bool, Option<&'static str>)>, cached: &'static str) -> Fake {
        Fake {
            manifest: AdapterManifest {
                id: "fake",
                name: "Fake",
                reads: vec![],
                writes: vec![],
                runs: vec![],
                vendor_terms: vec![],
                min_probe_interval_secs: 900,
            },
            homes: Mutex::new(homes),
            cached_observed: cached,
            probes: Mutex::new(vec![]),
            login_probes: Mutex::new(vec![]),
            fail_sessions: false,
        }
    }

    impl Fake {
        fn account(&self, id: &str) -> Option<&'static str> {
            self.homes
                .lock()
                .unwrap()
                .iter()
                .find(|h| h.0 == id)
                .unwrap()
                .2
        }
    }

    impl AgentAdapter for Fake {
        fn manifest(&self) -> &AdapterManifest {
            &self.manifest
        }
        fn discover(&self, _: &Host) -> Result<Vec<Home>> {
            Ok(self
                .homes
                .lock()
                .unwrap()
                .iter()
                .map(|(id, auto, _)| Home {
                    agent: "fake".into(),
                    id: (*id).into(),
                    label: (*id).into(),
                    path: (*id).into(),
                    layout: "t".into(),
                    auto: *auto,
                })
                .collect())
        }
        fn home_at(&self, _: &Host, p: &Path, layout: &str) -> Result<Home> {
            Ok(Home {
                agent: "fake".into(),
                id: p.display().to_string(),
                label: "x".into(),
                path: p.into(),
                layout: layout.into(),
                auto: true,
            })
        }
        fn login(&self, _: &Host, h: &Home, mode: LimitMode) -> Result<Option<LoginObservation>> {
            if mode == LimitMode::Probe {
                self.login_probes.lock().unwrap().push(h.id.clone());
            }
            let acct = self.account(&h.id);
            Ok(Some(LoginObservation {
                agent: "fake".into(),
                home_id: h.id.clone(),
                auth: if acct.is_some() {
                    AuthKind::Subscription
                } else {
                    AuthKind::None
                },
                account: acct.map(Into::into),
                org_name: None,
                email: None,
                plan: None,
                provider: None,
                login_expires_at: None,
                source: LoginSource::StateFile,
                observed_at: "2026-03-01T12:00:10Z".parse().unwrap(),
            }))
        }
        fn limits(&self, _: &Host, h: &Home, mode: LimitMode) -> Result<Vec<LimitWindow>> {
            let observed = if mode == LimitMode::Probe {
                self.probes.lock().unwrap().push(h.id.clone());
                "2026-03-01T12:00:00Z"
            } else {
                self.cached_observed
            };
            Ok(vec![LimitWindow {
                agent: "fake".into(),
                home_id: h.id.clone(),
                account: None,
                kind: LimitKind::Rolling,
                native_kind: "five_hour".into(),
                scope: None,
                unit: Unit::Percent,
                percent: Some(42.0),
                used: None,
                limit: None,
                resets_at: None,
                severity: None,
                source: if mode == LimitMode::Probe {
                    Source::UsageProbe
                } else {
                    Source::Cache
                },
                observed_at: observed.parse().unwrap(),
            }])
        }
        fn sessions(&self, _: &Host, _: &Home) -> Result<Vec<Session>> {
            if self.fail_sessions {
                anyhow::bail!("boom");
            }
            Ok(vec![])
        }
        fn activity(
            &self,
            _: &Host,
            h: &Home,
            cursor: Option<&serde_json::Value>,
        ) -> Result<ActivityBatch> {
            let n = cursor.and_then(|c| c.as_u64()).unwrap_or(0);
            let requests = if n == 0 {
                vec![RequestRecord {
                    agent: "fake".into(),
                    home_id: h.id.clone(),
                    session_id: "s".into(),
                    request_id: format!("r-{}", h.id),
                    ts: Some("2026-03-01T12:00:15Z".parse().unwrap()),
                    output_tokens: 3,
                    ..Default::default()
                }]
            } else {
                vec![]
            };
            Ok(ActivityBatch {
                requests,
                cursor: serde_json::json!(n + 1),
            })
        }
        fn login_command(&self, _: &Home) -> LaunchSpec {
            unimplemented!()
        }
        fn launch_command(&self, _: &Home, _: &[String]) -> LaunchSpec {
            unimplemented!()
        }
        fn continue_session(&self, _: &Host, _: &Home, _: &Home, _: &str) -> Result<ContinuePlan> {
            unimplemented!()
        }
    }

    fn now() -> DateTime<Utc> {
        "2026-03-01T12:00:10Z".parse().unwrap()
    }

    fn run_on(f: &Arc<Fake>, store: &Store, mode: LimitMode) -> SyncReport {
        let mut reg = Registry::new();
        reg.register(f.clone());
        sync_at(
            &reg,
            &Host::with_home("/nonexistent"),
            store,
            mode,
            true,
            now(),
        )
        .unwrap()
    }

    fn run(f: Fake, mode: LimitMode) -> (Arc<Fake>, Store, SyncReport) {
        let f = Arc::new(f);
        let store = Store::open_in_memory().unwrap();
        let r = run_on(&f, &store, mode);
        (f, store, r)
    }

    #[test]
    fn cached_mode_never_probes_and_fills_accounts() {
        let (f, store, r) = run(
            fake(
                vec![
                    ("/a", true, Some("v:u1:")),
                    ("/b", true, Some("v:u1:")),
                    ("/c", true, None),
                ],
                "2026-03-01T00:00:00Z",
            ),
            LimitMode::Cached,
        );
        assert!(f.probes.lock().unwrap().is_empty() && f.login_probes.lock().unwrap().is_empty());
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert!(r.login_changes.is_empty(), "first sight is not a change");
        let accts = store.accounts(now()).unwrap();
        assert_eq!(accts.len(), 1);
        assert_eq!(accts[0].homes_now.len(), 2);
        // The signed-out home's cache belongs to nobody.
        assert_eq!(accts[0].limits.len(), 1);
        let req = store.request("fake", "r-/a").unwrap().unwrap();
        assert_eq!(req.account.as_deref(), Some("v:u1:"));
        assert_eq!(req.attribution, Attribution::Timeline);
        assert_eq!(
            store.request("fake", "r-/c").unwrap().unwrap().attribution,
            Attribution::Unknown
        );
    }

    #[test]
    fn proposed_homes_are_reported_and_not_read_until_followed() {
        let (f, store, r) = run(
            fake(
                vec![("/a", true, Some("v:u1:")), ("/p", false, Some("v:u2:"))],
                "2026-03-01T00:00:00Z",
            ),
            LimitMode::Cached,
        );
        assert_eq!(r.proposed_homes, ["/p"]);
        assert_eq!(r.homes, 1);
        assert_eq!(store.accounts(now()).unwrap().len(), 1);
        store.set_home_status("/p", HomeStatus::Followed).unwrap();
        let r = run_on(&f, &store, LimitMode::Cached);
        assert!(r.proposed_homes.is_empty());
        assert_eq!(store.accounts(now()).unwrap().len(), 2);
    }

    #[test]
    fn login_change_is_reported_and_timeline_attributes() {
        let (f, store, r) = run(
            fake(vec![("/a", true, Some("v:u1:"))], "2026-03-01T00:00:00Z"),
            LimitMode::Cached,
        );
        assert!(r.login_changes.is_empty());
        f.homes.lock().unwrap()[0].2 = Some("v:u2:");
        let r = run_on(&f, &store, LimitMode::Cached);
        assert_eq!(
            r.login_changes,
            [LoginChange {
                home_id: "/a".into(),
                home: "/a".into(),
                from: Some("v:u1:".into()),
                to: Some("v:u2:".into())
            }]
        );
        assert_eq!(store.login_history("/a").unwrap().len(), 2);
        // Unchanged third pass reports nothing.
        assert!(run_on(&f, &store, LimitMode::Cached)
            .login_changes
            .is_empty());
        // Signed out.
        f.homes.lock().unwrap()[0].2 = None;
        let r = run_on(&f, &store, LimitMode::Cached);
        assert_eq!(r.login_changes[0].to, None);
    }

    #[test]
    fn probes_one_signed_in_home_per_stale_account() {
        let (f, _, r) = run(
            fake(
                vec![
                    ("/a", true, Some("v:u1:")),
                    ("/b", true, Some("v:u1:")),
                    ("/c", true, Some("v:u2:")),
                    ("/d", true, None),
                ],
                "2026-03-01T00:00:00Z",
            ),
            LimitMode::Probe,
        );
        assert_eq!(*f.probes.lock().unwrap(), ["/a", "/c"]);
        assert_eq!(r.probed, ["/a", "/c"]);
        assert!(!f.login_probes.lock().unwrap().contains(&"/d".to_string()));
    }

    #[test]
    fn fresh_limit_or_recent_attempt_suppresses_probe() {
        let (f, store, _) = run(
            fake(
                vec![("/a", true, Some("v:u1:")), ("/b", true, Some("v:u1:"))],
                "2026-03-01T12:00:00Z",
            ),
            LimitMode::Probe,
        );
        assert!(f.probes.lock().unwrap().is_empty());
        // Stale cache: first probe runs, the attempt throttle blocks the next.
        let (f, store2, _) = run(
            fake(vec![("/a", true, Some("v:u1:"))], "2026-03-01T00:00:00Z"),
            LimitMode::Probe,
        );
        assert_eq!(f.probes.lock().unwrap().len(), 1);
        run_on(&f, &store2, LimitMode::Probe);
        assert_eq!(f.probes.lock().unwrap().len(), 1);
        drop(store);
    }

    #[test]
    fn changed_homes_get_a_login_probe() {
        let (f, store, _) = run(
            fake(vec![("/a", true, Some("v:u1:"))], "2026-03-01T12:00:00Z"),
            LimitMode::Probe,
        );
        assert!(f.login_probes.lock().unwrap().is_empty());
        f.homes.lock().unwrap()[0].2 = Some("v:u2:");
        run_on(&f, &store, LimitMode::Probe);
        assert_eq!(*f.login_probes.lock().unwrap(), ["/a"]);
    }

    #[test]
    fn errors_are_isolated_and_cursor_advances() {
        let mut f = fake(vec![("/a", true, Some("v:u1:"))], "2026-03-01T00:00:00Z");
        f.fail_sessions = true;
        let (_, store, r) = run(f, LimitMode::Cached);
        assert_eq!(r.errors.len(), 1);
        assert_eq!(store.request_count().unwrap(), 1);
        assert_eq!(
            store.get_cursor("fake", "/a").unwrap().unwrap(),
            serde_json::json!(1)
        );
    }
}
