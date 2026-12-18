//! Sync engine: runs every adapter and appends what it reports to the store.

use crate::adapter::{AgentAdapter, LimitMode, Registry};
use crate::host::Host;
use crate::model::{Event, Profile};
use crate::store::Store;
use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Debug, Default, Clone, Serialize)]
pub struct SyncReport {
    pub profiles: usize,
    /// Events that were new to the log.
    pub new_events: usize,
    /// Profiles that were probed (at most one per quota group).
    pub probed: Vec<String>,
    /// Non-fatal problems, one line each. Never contains secrets.
    pub errors: Vec<String>,
}

struct Seen {
    adapter: Arc<dyn AgentAdapter>,
    profile: Profile,
    group: String,
    quota_group: Option<String>,
}

/// `activity: false` skips transcript ingestion (the slow part), for callers
/// that only need limits and sessions.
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
///
/// Pass 1 reads everything passively (cached limits, sessions, activity) for
/// every profile. Pass 2 (probe mode only) picks, per quota group, at most one
/// profile to probe, and only when the group's newest limit, including what
/// pass 1 just read, is older than the adapter's `min_probe_interval_secs`.
pub fn sync_at(
    registry: &Registry,
    host: &Host,
    store: &Store,
    mode: LimitMode,
    activity: bool,
    now: DateTime<Utc>,
) -> Result<SyncReport> {
    let mut report = SyncReport::default();
    let mut seen: Vec<Seen> = Vec::new();

    for adapter in registry.adapters() {
        let id = adapter.manifest().id;
        let profiles = match adapter.discover(host) {
            Ok(p) => p,
            Err(e) => {
                log(&mut report, format!("{id}: discover failed: {e:#}"));
                continue;
            }
        };
        for profile in profiles {
            report.profiles += 1;
            match sync_profile(
                adapter.as_ref(),
                host,
                store,
                &profile,
                activity,
                now,
                &mut report,
            ) {
                Ok(quota_group) => seen.push(Seen {
                    adapter: adapter.clone(),
                    group: quota_group.clone().unwrap_or_else(|| profile.id.clone()),
                    quota_group,
                    profile,
                }),
                Err(e) => log(&mut report, format!("{}: {e:#}", profile.id)),
            }
        }
    }

    if mode == LimitMode::Probe {
        let mut groups: BTreeMap<&str, Vec<&Seen>> = BTreeMap::new();
        for s in &seen {
            groups.entry(&s.group).or_default().push(s);
        }
        for members in groups.values() {
            let first = members[0];
            // Only signed-in profiles have plan limits to ask about.
            if first.quota_group.is_none() {
                continue;
            }
            // Remember attempts too, so a failing probe isn't retried every run.
            let attempt_key = format!("probe:{}", first.group);
            let last_attempt = store
                .get_cursor(first.adapter.manifest().id, &attempt_key)
                .ok()
                .flatten()
                .and_then(|v| v.as_i64());
            let interval = first.adapter.manifest().min_probe_interval_secs as i64;
            if last_attempt.is_some_and(|t| now.timestamp() - t < interval) {
                continue;
            }
            let ids: Vec<String> = members.iter().map(|m| m.profile.id.clone()).collect();
            let newest = match store.newest_limit_observed(&ids) {
                Ok(n) => n,
                Err(e) => {
                    log(&mut report, format!("{}: {e:#}", first.profile.id));
                    continue;
                }
            };
            if newest.is_some_and(|n| (now - n).num_seconds() < interval) {
                continue;
            }
            report.probed.push(first.profile.id.clone());
            store
                .set_cursor(
                    first.adapter.manifest().id,
                    &attempt_key,
                    &serde_json::json!(now.timestamp()),
                )
                .ok();
            let res = first
                .adapter
                .limits(host, &first.profile, LimitMode::Probe)
                .and_then(|l| {
                    append_limits(store, l, first.quota_group.as_deref(), now, &mut report)
                });
            if let Err(e) = res {
                log(
                    &mut report,
                    format!("{}: probe failed: {e:#}", first.profile.id),
                );
            }
        }
    }
    Ok(report)
}

fn append_limits(
    store: &Store,
    limits: Vec<crate::model::LimitWindow>,
    group: Option<&str>,
    now: DateTime<Utc>,
    report: &mut SyncReport,
) -> Result<()> {
    let events: Vec<Event> = limits
        .into_iter()
        .map(|mut l| {
            if l.group.is_none() {
                l.group = group.map(str::to_owned);
            }
            Event::Limit(l)
        })
        .collect();
    report.new_events += store.append_all(&events, now)?;
    Ok(())
}

/// Passive sync of one profile; returns its quota group. Identity, limits,
/// sessions and activity failures are isolated from each other.
fn sync_profile(
    adapter: &dyn AgentAdapter,
    host: &Host,
    store: &Store,
    profile: &Profile,
    activity: bool,
    now: DateTime<Utc>,
    report: &mut SyncReport,
) -> Result<Option<String>> {
    let agent = adapter.manifest().id;
    store.record_profile(profile, now)?;

    let identity = adapter.identity(host, profile).unwrap_or_else(|e| {
        log(report, format!("{}: identity: {e:#}", profile.id));
        None
    });
    let mut group = None;
    if let Some(i) = identity {
        group = i.quota_group();
        if store.append(&Event::Identity(i), now)? {
            report.new_events += 1;
        }
    }

    match adapter.limits(host, profile, LimitMode::Cached) {
        Ok(l) => append_limits(store, l, group.as_deref(), now, report)?,
        Err(e) => log(report, format!("{}: limits: {e:#}", profile.id)),
    }
    match adapter.sessions(host, profile) {
        Ok(s) => {
            if store.record_sessions(agent, &profile.id, &s, now)? {
                report.new_events += 1;
            }
        }
        Err(e) => log(report, format!("{}: sessions: {e:#}", profile.id)),
    }
    if !activity {
        return Ok(group);
    }
    let cursor = store.get_cursor(agent, &profile.id)?;
    match adapter.activity(host, profile, cursor.as_ref()) {
        Ok(batch) => {
            let events: Vec<Event> = batch.requests.into_iter().map(Event::Request).collect();
            report.new_events += store.append_all(&events, now)?;
            // Only advance after the batch is safely stored.
            store.set_cursor(agent, &profile.id, &batch.cursor)?;
        }
        Err(e) => log(report, format!("{}: activity: {e:#}", profile.id)),
    }
    Ok(group)
}

fn log(report: &mut SyncReport, msg: String) {
    eprintln!("fleet: {msg}");
    report.errors.push(msg);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::{ActivityBatch, AdapterManifest};
    use crate::model::*;
    use std::sync::Mutex;

    struct Fake {
        manifest: AdapterManifest,
        /// (profile id, account) pairs.
        profiles: Vec<(&'static str, &'static str)>,
        cached_observed: &'static str,
        probes: Mutex<Vec<String>>,
        fail_sessions: bool,
    }

    fn fake(profiles: Vec<(&'static str, &'static str)>, cached_observed: &'static str) -> Fake {
        Fake {
            manifest: AdapterManifest {
                id: "fake",
                name: "Fake",
                reads: vec![],
                runs: vec![],
                vendor_terms: vec![],
                min_probe_interval_secs: 900,
            },
            profiles,
            cached_observed,
            probes: Mutex::new(vec![]),
            fail_sessions: false,
        }
    }

    impl AgentAdapter for Fake {
        fn manifest(&self) -> &AdapterManifest {
            &self.manifest
        }
        fn discover(&self, _: &Host) -> Result<Vec<Profile>> {
            Ok(self
                .profiles
                .iter()
                .map(|(id, _)| Profile {
                    agent: "fake".into(),
                    id: (*id).into(),
                    label: (*id).into(),
                    home: (*id).into(),
                })
                .collect())
        }
        fn identity(&self, _: &Host, p: &Profile) -> Result<Option<Identity>> {
            let acct = self.profiles.iter().find(|(id, _)| *id == p.id).unwrap().1;
            Ok(Some(Identity {
                agent: "fake".into(),
                profile_id: p.id.clone(),
                auth: AuthKind::Subscription,
                account_id: Some(acct.into()),
                org_id: None,
                org_name: None,
                email: None,
                plan: None,
                login_expires_at: None,
                observed_at: Utc::now(),
            }))
        }
        fn limits(&self, _: &Host, p: &Profile, mode: LimitMode) -> Result<Vec<LimitWindow>> {
            let observed = if mode == LimitMode::Probe {
                self.probes.lock().unwrap().push(p.id.clone());
                "2026-03-01T12:00:00Z"
            } else {
                self.cached_observed
            };
            Ok(vec![LimitWindow {
                agent: "fake".into(),
                profile_id: p.id.clone(),
                group: None,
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
        fn sessions(&self, _: &Host, _: &Profile) -> Result<Vec<Session>> {
            if self.fail_sessions {
                anyhow::bail!("boom");
            }
            Ok(vec![])
        }
        fn activity(
            &self,
            _: &Host,
            p: &Profile,
            cursor: Option<&serde_json::Value>,
        ) -> Result<ActivityBatch> {
            let n = cursor.and_then(|c| c.as_u64()).unwrap_or(0);
            let requests = if n == 0 {
                vec![RequestRecord {
                    agent: "fake".into(),
                    profile_id: p.id.clone(),
                    session_id: "s".into(),
                    request_id: "r1".into(),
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
    }

    fn run(f: Fake, mode: LimitMode) -> (Arc<Fake>, Store, SyncReport) {
        let f = Arc::new(f);
        let mut reg = Registry::new();
        reg.register(f.clone());
        let store = Store::open_in_memory().unwrap();
        let now = "2026-03-01T12:00:10Z".parse().unwrap();
        let r = sync_at(
            &reg,
            &Host::with_home("/nonexistent"),
            &store,
            mode,
            true,
            now,
        )
        .unwrap();
        (f, store, r)
    }

    #[test]
    fn cached_mode_never_probes_and_fills_group() {
        let (f, store, r) = run(
            fake(vec![("/a", "u1"), ("/b", "u1")], "2026-03-01T00:00:00Z"),
            LimitMode::Cached,
        );
        assert!(f.probes.lock().unwrap().is_empty());
        assert!(r.errors.is_empty());
        let groups = store
            .quota_groups("2026-03-01T12:00:10Z".parse().unwrap())
            .unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].group, "fake:u1");
        assert_eq!(groups[0].limits[0].window.group.as_deref(), Some("fake:u1"));
    }

    #[test]
    fn probes_one_profile_per_stale_group() {
        let (f, _, r) = run(
            fake(
                vec![("/a", "u1"), ("/b", "u1"), ("/c", "u2")],
                "2026-03-01T00:00:00Z",
            ),
            LimitMode::Probe,
        );
        assert_eq!(*f.probes.lock().unwrap(), ["/a", "/c"]);
        assert_eq!(r.probed.len(), 2);
    }

    #[test]
    fn fresh_cache_suppresses_probe() {
        let (f, _, _) = run(
            fake(vec![("/a", "u1"), ("/b", "u1")], "2026-03-01T12:00:00Z"),
            LimitMode::Probe,
        );
        assert!(f.probes.lock().unwrap().is_empty());
    }

    #[test]
    fn errors_are_isolated_and_cursor_advances() {
        let mut f = fake(vec![("/a", "u1")], "2026-03-01T00:00:00Z");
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
