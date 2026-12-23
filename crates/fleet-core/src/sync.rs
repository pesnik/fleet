//! Sync engine: runs every adapter and records what it reports.
//!
//! Discovery proposes homes (M6); only followed homes are read. Each pass
//! records every followed home's login (M2) before its limits and activity, so
//! limits and requests can be attributed through the timeline (M3). Probing is
//! per account, through one followed home currently signed in to it.

use crate::adapter::{AgentAdapter, LimitMode, LoginModel, Registry};
use crate::host::Host;
use crate::model::{AccountKey, Event, Home, LimitWindow, LoginObservation, LoginSource};
use crate::store::{HomeStatus, Store};
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// Cursor namespace for Fleet's own bookkeeping (not tied to one agent).
const FLEET: &str = "fleet";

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
    /// The stamps of its sign-in files, when they changed since its agent was
    /// last asked: someone signed in or out there.
    marks: Option<Value>,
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
    sync_with(registry, host, store, mode, activity, now, None)
}

/// Like [`sync_at`]; with `probe_max_age` (seconds), a probe refreshes any
/// account whose newest reading is older than that, instead of the adapter's
/// default interval. Failed probes still back off.
pub fn sync_with(
    registry: &Registry,
    host: &Host,
    store: &Store,
    mode: LimitMode,
    activity: bool,
    now: DateTime<Utc>,
    probe_max_age: Option<i64>,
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
            marks: None,
        };
        sync_home(host, store, &mut f, activity, now, &mut report);
        followed.push(f);
    }

    if mode == LimitMode::Probe {
        probe(host, store, &mut followed, now, probe_max_age, &mut report);
    }
    Ok(report)
}

/// Record a login observation; reports a change when the home had a previous one.
/// Whether a login reading is the one to record. The agent's own CLI answers
/// for the moment it is asked and outranks its state file, which can keep a
/// login the CLI no longer has (an expired or removed sign-in). So once the CLI
/// has spoken, the file is taken again only when it names someone new.
fn worth_recording(store: &Store, home_id: &str, obs: &LoginObservation) -> bool {
    let key = format!("login_file:{home_id}");
    let seen = store.get_cursor(FLEET, &key).ok().flatten();
    let claim = serde_json::json!([obs.account, obs.auth]);
    match obs.source {
        LoginSource::AuthStatus => {
            let file = seen.as_ref().map_or(Value::Null, |v| v["file"].clone());
            store
                .set_cursor(
                    FLEET,
                    &key,
                    &serde_json::json!({"file": file, "cli_since": true}),
                )
                .ok();
            true
        }
        LoginSource::StateFile => {
            let overruled = seen
                .as_ref()
                .is_some_and(|v| v["file"] == claim && v["cli_since"] == true);
            if !overruled {
                store
                    .set_cursor(
                        FLEET,
                        &key,
                        &serde_json::json!({"file": claim, "cli_since": false}),
                    )
                    .ok();
            }
            !overruled
        }
    }
}

/// When a home's agent was last asked who is signed in there, by any path:
/// the timer for signed-out homes counts from it.
fn asked_key(home_id: &str) -> String {
    format!("login_probe:{home_id}")
}

fn asked_now(store: &Store, home_id: &str, now: DateTime<Utc>) {
    store
        .set_cursor(
            FLEET,
            &asked_key(home_id),
            &serde_json::json!(now.timestamp()),
        )
        .ok();
}

fn marks_key(home_id: &str) -> String {
    format!("login_marks:{home_id}")
}

/// The stamps of a home's sign-in files when they changed since its agent was
/// last asked. The first time, they are only recorded: nothing to compare yet.
fn new_marks(
    host: &Host,
    store: &Store,
    home: &Home,
    adapter: &dyn AgentAdapter,
) -> Result<Option<Value>> {
    let files = adapter.login_markers(home);
    if files.is_empty() {
        return Ok(None);
    }
    let stamps = files
        .iter()
        .map(|p| host.stamp(adapter.manifest(), p))
        .collect::<Result<Vec<_>>>()?;
    let marks = serde_json::json!(stamps);
    match store.get_cursor(FLEET, &marks_key(&home.id))? {
        None => {
            store.set_cursor(FLEET, &marks_key(&home.id), &marks)?;
            Ok(None)
        }
        Some(seen) => Ok((seen != marks).then_some(marks)),
    }
}

/// A signed-out home whose sign-in only its agent's CLI can confirm: no file
/// names its account, or its file still names one the CLI said was gone. A
/// sign-in there changes nothing Fleet reads, so the CLI is asked again.
fn only_the_cli_can_tell(store: &Store, f: &Followed) -> bool {
    match f.adapter.login_model() {
        LoginModel::AskCli => true,
        LoginModel::OnDisk => store
            .get_cursor(FLEET, &format!("login_file:{}", f.home.id))
            .ok()
            .flatten()
            .is_some_and(|v| v["cli_since"] == true && !v["file"][0].is_null()),
        LoginModel::PerProvider => false,
    }
}

fn observe(
    store: &Store,
    f: &mut Followed,
    obs: &LoginObservation,
    now: DateTime<Utc>,
    report: &mut SyncReport,
) {
    if !worth_recording(store, &f.home.id, obs) {
        // The CLI's word stands: what this home is signed in as is what the
        // timeline already says.
        if let Ok(Some(cur)) = store.current_login(&f.home.id) {
            f.account = cur.account;
        }
        return;
    }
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

    match new_marks(host, store, &f.home, &*adapter) {
        Ok(m) => f.marks = m,
        Err(e) => report.errors.push(format!("{id}: sign-in files: {e:#}")),
    }
    // Fall back to the stored login when this pass can't tell.
    f.account = store
        .current_login(&id)
        .ok()
        .flatten()
        .and_then(|l| l.account);
    match adapter.login(host, &f.home, LimitMode::Cached) {
        Ok(Some(obs)) => {
            store.clear_home_problem(&id).ok();
            observe(store, f, &obs, now, report)
        }
        Ok(None) if adapter.login_model() != LoginModel::OnDisk => {} // can't tell from files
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
        Err(e) => {
            store.set_home_problem(&id, now, &format!("{e:#}")).ok();
            report.errors.push(format!("{id}: login: {e:#}"))
        }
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

/// Follows running sessions between full passes, cheaply: only folders whose
/// session files changed are read again.
#[derive(Default)]
pub struct SessionWatch {
    marks: BTreeMap<String, u64>,
    /// Changed last time. Read once more: an agent may write why it stopped
    /// just after saying that it did.
    again: BTreeSet<String>,
}

impl SessionWatch {
    /// Re-read what changed since the last call. True if anything was read.
    pub fn poll(
        &mut self,
        registry: &Registry,
        host: &Host,
        store: &Store,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        let first = self.marks.is_empty();
        let mut read = false;
        let again = std::mem::take(&mut self.again);
        for rec in store.home_records(Some(HomeStatus::Followed))? {
            let Some(adapter) = registry.get(&rec.agent) else {
                continue;
            };
            let home = rec.to_home();
            let Some(dir) = adapter.sessions_dir(&home) else {
                continue;
            };
            let m = adapter.manifest();
            let mut files = host.read_dir(m, &dir).unwrap_or_default();
            files.sort();
            let mut h = std::hash::DefaultHasher::new();
            for f in files {
                let at = host.metadata(m, &f).and_then(|d| Ok(d.modified()?)).ok();
                (f, at).hash(&mut h);
            }
            let mark = h.finish();
            let changed = self.marks.insert(rec.id.clone(), mark) != Some(mark);
            if first || !(changed || again.contains(&rec.id)) {
                continue;
            }
            if changed {
                self.again.insert(rec.id.clone());
            }
            let list = adapter.sessions(host, &home)?;
            store.record_sessions(&rec.agent, &rec.id, &list, now)?;
            read = true;
        }
        Ok(read)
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
/// Accounts are probed in parallel; results are recorded one by one.
fn probe(
    host: &Host,
    store: &Store,
    followed: &mut [Followed],
    now: DateTime<Utc>,
    max_age: Option<i64>,
    report: &mut SyncReport,
) {
    // Homes whose sign-in files changed: someone signed in or out there. Ask
    // now, whatever the timers say, and keep the files as they were when asked
    // (also when asking fails: the problem shows on the home, and the timers
    // below try again).
    for f in followed.iter_mut() {
        let Some(marks) = f.marks.take() else {
            continue;
        };
        if f.adapter.login_model() != LoginModel::PerProvider {
            ask(host, store, f, now, report);
        }
        store.set_cursor(FLEET, &marks_key(&f.home.id), &marks).ok();
    }
    let accounts: BTreeSet<AccountKey> =
        followed.iter().filter_map(|f| f.account.clone()).collect();
    // Per account due for a refresh, every home signed in to it: if the first
    // turns out not to be on that account (its CLI says otherwise), try the next.
    let mut due: Vec<(Vec<usize>, AccountKey)> = Vec::new();
    for account in accounts {
        let homes: Vec<usize> = followed
            .iter()
            .enumerate()
            .filter(|(_, f)| f.account.as_ref() == Some(&account))
            .map(|(i, _)| i)
            .collect();
        let Some(&idx) = homes.first() else { continue };
        let agent = followed[idx].adapter.manifest().id;
        let interval = max_age
            .unwrap_or(followed[idx].adapter.manifest().min_probe_interval_secs as i64)
            .max(30);
        // A failing probe backs off: 5 min after the first failure, doubling to an hour.
        let fail_key = format!("probe_fail:{account}");
        let fails = store
            .get_cursor(FLEET, &fail_key)
            .ok()
            .flatten()
            .and_then(|v| Some((v["at"].as_i64()?, v["n"].as_i64()?)));
        if let Some((at, n)) = fails {
            let wait = (300i64 << (n - 1).clamp(0, 4)).min(3600);
            if now.timestamp() - at < wait {
                continue;
            }
        }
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
        store
            .set_cursor(agent, &attempt_key, &serde_json::json!(now.timestamp()))
            .ok();
        due.push((homes, account));
    }

    // Per home tried: its login check, and its usage report if it is on the account.
    type Tried = (
        usize,
        Result<Option<LoginObservation>>,
        Option<Result<Vec<LimitWindow>>>,
    );
    let results: Vec<Vec<Tried>> = {
        let shared: &[Followed] = followed;
        std::thread::scope(|sc| {
            let handles: Vec<_> = due
                .iter()
                .map(|(homes, account)| {
                    sc.spawn(move || {
                        let mut tried = Vec::new();
                        for &idx in homes {
                            let f = &shared[idx];
                            let login = f.adapter.login(host, &f.home, LimitMode::Probe);
                            let on_account = match &login {
                                Ok(Some(o)) => o.account.as_ref() == Some(account),
                                // No word from the CLI: go by the state file.
                                _ => true,
                            };
                            let limits = on_account
                                .then(|| f.adapter.limits(host, &f.home, LimitMode::Probe));
                            tried.push((idx, login, limits));
                            if on_account {
                                break;
                            }
                        }
                        tried
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_default())
                .collect()
        })
    };

    for ((_, account), tried) in due.into_iter().zip(results) {
        let fail_key = format!("probe_fail:{account}");
        let mut outcome: Option<(usize, Result<()>)> = None;
        for (idx, login, limits) in tried {
            report.probed.push(followed[idx].home.id.clone());
            followed[idx].login_probed = true;
            let id = followed[idx].home.id.clone();
            asked_now(store, &id, now);
            match login {
                Ok(Some(obs)) => {
                    store.clear_home_problem(&id).ok();
                    observe(store, &mut followed[idx], &obs, now, report)
                }
                Ok(None) => {}
                Err(e) => {
                    store.set_home_problem(&id, now, &format!("{e:#}")).ok();
                    report
                        .errors
                        .push(format!("{id}: login probe failed: {e:#}"))
                }
            }
            if let Some(l) = limits {
                let f = &followed[idx];
                outcome = Some((idx, l.and_then(|l| record_limits(store, f, l, now, report))));
            }
        }
        match outcome {
            Some((_, Ok(()))) => {
                store.delete_cursor(FLEET, &fail_key).ok();
            }
            Some((idx, Err(e))) => {
                let n = store
                    .get_cursor(FLEET, &fail_key)
                    .ok()
                    .flatten()
                    .and_then(|v| v["n"].as_i64())
                    .unwrap_or(0)
                    + 1;
                store
                    .set_cursor(
                        FLEET,
                        &fail_key,
                        &serde_json::json!({
                            "at": now.timestamp(),
                            "n": n,
                            "home": followed[idx].home.label,
                            "error": format!("{e:#}"),
                        }),
                    )
                    .ok();
                report
                    .errors
                    .push(format!("{}: probe failed: {e:#}", followed[idx].home.id));
            }
            // Every home's CLI says it is signed in elsewhere now: the logins were
            // recorded above, and the account has no home to read it from.
            None => {}
        }
    }
    // Signed-out homes whose sign-in only the CLI can confirm: ask it, at most
    // every 5 minutes (an account already known was asked above, when it was
    // due; a home whose sign-in files changed, at the start).
    for f in followed.iter_mut() {
        if f.login_probed || f.account.is_some() || !only_the_cli_can_tell(store, f) {
            continue;
        }
        let key = asked_key(&f.home.id);
        let interval = max_age
            .unwrap_or(f.adapter.manifest().min_probe_interval_secs as i64)
            .max(300);
        let last = store
            .get_cursor(FLEET, &key)
            .ok()
            .flatten()
            .and_then(|v| v.as_i64());
        if last.is_some_and(|t| now.timestamp() - t < interval) {
            continue;
        }
        ask(host, store, f, now, report);
    }
    // Homes whose login changed in this pass get the CLI's word on it too.
    for f in followed.iter_mut() {
        if f.changed && f.account.is_some() && !f.login_probed {
            probe_login(host, store, f, now, report);
        }
    }
}

/// Ask the CLI who is signed in, then for that account's limits.
fn ask(host: &Host, store: &Store, f: &mut Followed, now: DateTime<Utc>, report: &mut SyncReport) {
    probe_login(host, store, f, now, report);
    if f.account.is_none() {
        return;
    }
    let read = f
        .adapter
        .limits(host, &f.home, LimitMode::Probe)
        .and_then(|l| record_limits(store, f, l, now, report));
    if let Err(e) = read {
        report
            .errors
            .push(format!("{}: limits probe failed: {e:#}", f.home.id));
    }
}

/// Read one home's login right after someone signed in there, without waiting
/// for the next refresh. For agents whose files name the account, a plain sync
/// already did.
pub fn read_login(
    registry: &Registry,
    host: &Host,
    store: &Store,
    home: &Home,
) -> Result<SyncReport> {
    let adapter = registry
        .get(&home.agent)
        .cloned()
        .with_context(|| format!("no adapter for {}", home.agent))?;
    let mut report = SyncReport::default();
    if adapter.login_model() == LoginModel::AskCli {
        let mut f = Followed {
            adapter,
            home: home.clone(),
            account: None,
            login_probed: false,
            changed: false,
            marks: None,
        };
        ask(host, store, &mut f, Utc::now(), &mut report);
    }
    let _ = store.set_last_sync(Utc::now());
    Ok(report)
}

fn probe_login(
    host: &Host,
    store: &Store,
    f: &mut Followed,
    now: DateTime<Utc>,
    report: &mut SyncReport,
) {
    f.login_probed = true;
    asked_now(store, &f.home.id, now);
    match f.adapter.login(host, &f.home, LimitMode::Probe) {
        Ok(Some(obs)) => {
            store.clear_home_problem(&f.home.id).ok();
            observe(store, f, &obs, now, report)
        }
        Ok(None) => {}
        Err(e) => {
            store
                .set_home_problem(&f.home.id, now, &format!("{e:#}"))
                .ok();
            report
                .errors
                .push(format!("{}: login probe failed: {e:#}", f.home.id))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::{ActivityBatch, AdapterManifest, ContinuePlan, LaunchSpec};
    use crate::model::*;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    fn said(account: Option<&str>, source: LoginSource) -> LoginObservation {
        LoginObservation {
            agent: "fake".into(),
            home_id: "h".into(),
            auth: if account.is_some() {
                AuthKind::Subscription
            } else {
                AuthKind::None
            },
            account: account.map(Into::into),
            org_name: None,
            email: None,
            plan: None,
            provider: None,
            login_expires_at: None,
            source,
            observed_at: "2026-03-01T12:00:00Z".parse().unwrap(),
        }
    }

    /// A state file that keeps a sign-in its CLI no longer has doesn't flip
    /// the home back and forth; a file naming someone new is taken at once.
    #[test]
    fn the_cli_outranks_a_file_it_overruled() {
        use LoginSource::{AuthStatus, StateFile};
        let s = Store::open_in_memory().unwrap();
        assert!(worth_recording(&s, "h", &said(Some("a:1"), StateFile)));
        assert!(worth_recording(&s, "h", &said(None, AuthStatus)));
        // The same file, read again between the CLI's answers.
        assert!(!worth_recording(&s, "h", &said(Some("a:1"), StateFile)));
        assert!(worth_recording(&s, "h", &said(None, AuthStatus)));
        assert!(!worth_recording(&s, "h", &said(Some("a:1"), StateFile)));
        // A new sign-in writes the file anew.
        assert!(worth_recording(&s, "h", &said(Some("a:2"), StateFile)));
        assert!(worth_recording(&s, "h", &said(Some("a:2"), StateFile)));
        // Other homes are their own.
        assert!(worth_recording(&s, "g", &said(Some("a:1"), StateFile)));
    }

    /// (home id, auto, account now). Accounts can be switched between syncs.
    struct Fake {
        manifest: AdapterManifest,
        homes: Mutex<Vec<(&'static str, bool, Option<&'static str>)>>,
        cached_observed: &'static str,
        probes: Mutex<Vec<String>>,
        login_probes: Mutex<Vec<String>>,
        fail_sessions: bool,
        fail_probes: bool,
        /// Homes whose CLI reports no account (the state file still names one).
        cli_signed_out: Mutex<Vec<&'static str>>,
        /// No file says who is signed in; only the CLI does.
        only_cli: bool,
        /// The file that changes when someone signs in (every home shares it).
        marker: Option<PathBuf>,
        /// Asking the CLI who is signed in fails.
        fail_login_probes: Mutex<bool>,
    }

    fn fake(homes: Vec<(&'static str, bool, Option<&'static str>)>, cached: &'static str) -> Fake {
        Fake {
            manifest: AdapterManifest {
                id: "fake",
                name: "Fake",
                reads: vec![],
                writes: vec![],
                runs: vec![],
                db_tables: vec![],
                watches: vec![],
                vendor_terms: vec![],
                min_probe_interval_secs: 900,
            },
            homes: Mutex::new(homes),
            cached_observed: cached,
            probes: Mutex::new(vec![]),
            login_probes: Mutex::new(vec![]),
            fail_sessions: false,
            fail_probes: false,
            cli_signed_out: Mutex::new(vec![]),
            only_cli: false,
            marker: None,
            fail_login_probes: Mutex::new(false),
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
        fn login_model(&self) -> LoginModel {
            if self.only_cli {
                LoginModel::AskCli
            } else {
                LoginModel::OnDisk
            }
        }
        fn login_markers(&self, _: &Home) -> Vec<PathBuf> {
            self.marker.iter().cloned().collect()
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
            if self.only_cli && mode == LimitMode::Cached {
                return Ok(None);
            }
            if mode == LimitMode::Probe {
                self.login_probes.lock().unwrap().push(h.id.clone());
                if *self.fail_login_probes.lock().unwrap() {
                    anyhow::bail!("the CLI isn't there");
                }
            }
            let signed_out = self.cli_signed_out.lock().unwrap().contains(&h.id.as_str());
            let acct = if mode == LimitMode::Probe && signed_out {
                None
            } else {
                self.account(&h.id)
            };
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
                // A probe is the CLI's own answer; otherwise it's the state file.
                source: if mode == LimitMode::Probe {
                    LoginSource::AuthStatus
                } else {
                    LoginSource::StateFile
                },
                observed_at: "2026-03-01T12:00:10Z".parse().unwrap(),
            }))
        }
        fn limits(&self, _: &Host, h: &Home, mode: LimitMode) -> Result<Vec<LimitWindow>> {
            let observed = if mode == LimitMode::Probe {
                self.probes.lock().unwrap().push(h.id.clone());
                if self.fail_probes {
                    anyhow::bail!("no plan limits here");
                }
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
        fn login_args(&self, _: bool) -> Vec<String> {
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
        run_at(f, store, mode, 0)
    }

    /// A pass `secs` seconds after [`now`].
    fn run_at(f: &Arc<Fake>, store: &Store, mode: LimitMode, secs: i64) -> SyncReport {
        let mut reg = Registry::new();
        reg.register(f.clone());
        let at = now() + chrono::Duration::seconds(secs);
        sync_at(
            &reg,
            &Host::with_home("/nonexistent"),
            store,
            mode,
            true,
            at,
        )
        .unwrap()
    }

    fn signed_in_as(store: &Store, home: &str) -> Option<String> {
        store.current_login(home).unwrap().and_then(|l| l.account)
    }

    /// Someone signs in where only the CLI can say who: the file that holds
    /// the sign-in changes, and the next active pass asks at once instead of
    /// waiting for the 5-minute timer. A file check alone never runs the agent.
    #[test]
    fn a_sign_in_file_that_changes_gets_the_agent_asked_at_once() {
        let dir = std::env::temp_dir().join(format!("fleet-marks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let auth = dir.join("auth.json");
        std::fs::remove_file(&auth).ok();
        let mut f = fake(vec![("/a", true, None)], "2026-03-01T00:00:00Z");
        f.only_cli = true;
        f.manifest.watches = vec![auth.display().to_string()];
        f.marker = Some(auth.clone());
        let f = Arc::new(f);
        let store = Store::open_in_memory().unwrap();
        let asked = |f: &Fake| f.login_probes.lock().unwrap().len();

        run_at(&f, &store, LimitMode::Probe, 0);
        assert_eq!(asked(&f), 1, "signed out: the timer asks");
        assert_eq!(signed_in_as(&store, "/a"), None);

        f.homes.lock().unwrap()[0].2 = Some("v:u1:");
        std::fs::write(&auth, "tokens").unwrap();
        let r = run_at(&f, &store, LimitMode::Cached, 60);
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(asked(&f), 1, "a file check never runs the agent");

        run_at(&f, &store, LimitMode::Probe, 90);
        assert_eq!(asked(&f), 2, "the file changed: asked before the timer");
        assert_eq!(signed_in_as(&store, "/a").as_deref(), Some("v:u1:"));

        run_at(&f, &store, LimitMode::Probe, 120);
        assert_eq!(asked(&f), 2, "nothing changed since");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The CLI said the home was signed out while its state file still named
    /// the account. Signing in again as that account leaves the file as it
    /// was, so the CLI is asked again on the timer.
    #[test]
    fn signing_in_again_as_the_same_account_is_noticed() {
        let f = fake(vec![("/a", true, Some("v:u1:"))], "2026-03-01T00:00:00Z");
        *f.cli_signed_out.lock().unwrap() = vec!["/a"];
        let f = Arc::new(f);
        let store = Store::open_in_memory().unwrap();
        run_at(&f, &store, LimitMode::Probe, 0);
        assert_eq!(signed_in_as(&store, "/a"), None, "the CLI's word");

        f.cli_signed_out.lock().unwrap().clear();
        run_at(&f, &store, LimitMode::Probe, 60);
        assert_eq!(signed_in_as(&store, "/a"), None, "not due yet");
        // Without --max-age, the adapter's own interval (15 minutes here).
        run_at(&f, &store, LimitMode::Probe, 1000);
        assert_eq!(signed_in_as(&store, "/a").as_deref(), Some("v:u1:"));
    }

    /// When Fleet can't tell who is signed in at a home, the home says why
    /// until a reading works.
    #[test]
    fn a_failed_reading_shows_on_the_home_until_one_works() {
        let mut f = fake(vec![("/a", true, Some("v:u1:"))], "2026-03-01T00:00:00Z");
        f.only_cli = true;
        *f.fail_login_probes.lock().unwrap() = true;
        let f = Arc::new(f);
        let store = Store::open_in_memory().unwrap();
        let problem = |s: &Store| {
            s.homes().unwrap()[0]
                .problem
                .as_ref()
                .map(|p| p.error.clone())
        };
        run_at(&f, &store, LimitMode::Probe, 0);
        assert_eq!(problem(&store).as_deref(), Some("the CLI isn't there"));

        *f.fail_login_probes.lock().unwrap() = false;
        run_at(&f, &store, LimitMode::Probe, 1000);
        assert_eq!(problem(&store), None);
        assert_eq!(signed_in_as(&store, "/a").as_deref(), Some("v:u1:"));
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
                home: "a".into(),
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
        // Accounts are probed in parallel: any order.
        let mut probes = f.probes.lock().unwrap().clone();
        probes.sort();
        assert_eq!(probes, ["/a", "/c"]);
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
    fn max_age_refreshes_sooner_and_failures_back_off_and_are_kept() {
        let mut f = fake(vec![("/a", true, Some("v:u1:"))], "2026-03-01T11:58:00Z");
        f.fail_probes = true;
        let f = Arc::new(f);
        let store = Store::open_in_memory().unwrap();
        let mut reg = Registry::new();
        reg.register(f.clone());
        let host = Host::with_home("/nonexistent");
        let go = |at: DateTime<Utc>| {
            sync_with(&reg, &host, &store, LimitMode::Probe, false, at, Some(60)).unwrap()
        };
        // A 2-minute-old reading is under the default interval but over --max-age 60.
        let r = go(now());
        assert_eq!(f.probes.lock().unwrap().len(), 1);
        assert!(r.errors[0].contains("no plan limits here"));
        let fail = store.refresh_failure("v:u1:").unwrap().unwrap();
        assert_eq!(
            (fail["n"].as_i64(), fail["home"].as_str()),
            (Some(1), Some("a"))
        );
        // Failed: no retry for 5 minutes even though max-age allows one.
        go(now() + chrono::Duration::minutes(2));
        assert_eq!(f.probes.lock().unwrap().len(), 1);
        go(now() + chrono::Duration::minutes(6));
        assert_eq!(f.probes.lock().unwrap().len(), 2);
        // The second failure in a row waits 10 minutes.
        go(now() + chrono::Duration::minutes(12));
        assert_eq!(f.probes.lock().unwrap().len(), 2);
        drop(store);
    }

    #[test]
    fn an_account_is_read_through_its_next_home_when_the_first_is_not_on_it() {
        let mut f = fake(
            vec![("/a", true, Some("v:u1:")), ("/b", true, Some("v:u1:"))],
            "2026-03-01T00:00:00Z",
        );
        f.cli_signed_out = Mutex::new(vec!["/a"]);
        let (f, _store, r) = run(f, LimitMode::Probe);
        // Within one account, homes are tried in order.
        assert_eq!(*f.login_probes.lock().unwrap(), ["/a", "/b"]);
        assert_eq!(*f.probes.lock().unwrap(), ["/b"]);
        assert!(r.errors.is_empty(), "{:?}", r.errors);
    }

    #[test]
    fn a_login_only_the_cli_knows_is_asked_for_and_kept() {
        let mut f = fake(vec![("/a", true, Some("v:u1:"))], "2026-03-01T00:00:00Z");
        f.only_cli = true;
        let (f, store, _) = run(f, LimitMode::Cached);
        assert!(
            store.current_login("/a").unwrap().is_none(),
            "can't tell yet"
        );
        assert!(f.login_probes.lock().unwrap().is_empty());

        let r = run_on(&f, &store, LimitMode::Probe);
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(*f.login_probes.lock().unwrap(), ["/a"]);
        assert_eq!(*f.probes.lock().unwrap(), ["/a"]);
        let account = |s: &Store| s.current_login("/a").unwrap().and_then(|l| l.account);
        assert_eq!(account(&store).as_deref(), Some("v:u1:"));

        // A file check that can't tell doesn't sign the home out.
        run_on(&f, &store, LimitMode::Cached);
        assert_eq!(account(&store).as_deref(), Some("v:u1:"));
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
