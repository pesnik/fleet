//! Append-only event log (SQLite, WAL) and the projections read from it.
//!
//! Everything an adapter reports is appended to `events`; quota groups,
//! sessions and usage are folded from that log on demand.

use crate::model::{Event, Identity, LimitWindow, Profile, Session, SessionStatus};
use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Event kind of a full per-profile session snapshot (not part of `Event`).
const SESSION_SNAPSHOT: &str = "session_snapshot";

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS events(
    id INTEGER PRIMARY KEY,
    recorded_at TEXT NOT NULL,
    agent TEXT NOT NULL,
    kind TEXT NOT NULL,
    profile_id TEXT NOT NULL,
    dedupe_key TEXT,
    data TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS events_dedupe ON events(kind, dedupe_key) WHERE dedupe_key IS NOT NULL;
CREATE INDEX IF NOT EXISTS events_kind_profile ON events(kind, profile_id, id);
CREATE TABLE IF NOT EXISTS cursors(
    agent TEXT NOT NULL,
    profile_id TEXT NOT NULL,
    cursor TEXT NOT NULL,
    PRIMARY KEY(agent, profile_id)
);
";

pub struct Store {
    conn: Connection,
}

/// A profile with its latest identity.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProfileView {
    pub profile: Profile,
    pub identity: Option<Identity>,
    pub quota_group: Option<String>,
}

/// A limit as shown to clients: freshest observation across the quota group.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LimitView {
    #[serde(flatten)]
    pub window: LimitWindow,
    /// True when `resets_at` is in the past; `window.percent` is then 0.
    pub reset_passed: bool,
    pub age_secs: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GroupProfile {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct QuotaGroupView {
    /// Quota-group key, or the profile id for profiles without one.
    pub group: String,
    pub agent: String,
    pub profiles: Vec<GroupProfile>,
    pub plan: Option<String>,
    pub org_name: Option<String>,
    /// Local use only; text output hides it unless asked.
    pub email: Option<String>,
    pub limits: Vec<LimitView>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupBy {
    Project,
    Model,
    Day,
    Profile,
    Session,
}

impl std::str::FromStr for GroupBy {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        Ok(match s {
            "project" => Self::Project,
            "model" => Self::Model,
            "day" => Self::Day,
            "profile" => Self::Profile,
            "session" => Self::Session,
            _ => bail!("unknown grouping '{s}' (project|model|day|profile|session)"),
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct UsageRow {
    pub key: String,
    pub requests: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_5m_tokens: u64,
    pub cache_write_1h_tokens: u64,
    pub thinking_tokens: u64,
    pub total_tokens: u64,
}

/// Parse "90m", "12h", "7d", "2w" into a duration.
pub fn parse_since(s: &str) -> Result<Duration> {
    let s = s.trim();
    let (num, unit) = s.split_at(s.len().saturating_sub(1));
    let n: i64 = num
        .parse()
        .map_err(|_| anyhow!("invalid duration '{s}' (use e.g. 90m, 12h, 7d, 2w)"))?;
    Ok(match unit {
        "m" => Duration::minutes(n),
        "h" => Duration::hours(n),
        "d" => Duration::days(n),
        "w" => Duration::weeks(n),
        _ => bail!("invalid duration '{s}' (use e.g. 90m, 12h, 7d, 2w)"),
    })
}

/// Default database path: `$FLEET_DB` or `<data dir>/fleet/fleet.db`.
pub fn default_db_path() -> PathBuf {
    if let Some(p) = std::env::var_os("FLEET_DB") {
        return PathBuf::from(p);
    }
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("fleet")
        .join("fleet.db")
}

fn ts(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn event_meta(e: &Event) -> (&str, &str, &str, Option<String>) {
    match e {
        Event::Profile(p) => (&p.agent, "profile", &p.id, None),
        Event::Identity(i) => (&i.agent, "identity", &i.profile_id, None),
        Event::Limit(l) => (&l.agent, "limit", &l.profile_id, None),
        Event::Session(s) => (&s.agent, "session", &s.profile_id, None),
        Event::Request(r) => (
            &r.agent,
            "request",
            &r.profile_id,
            Some(format!("{}:{}", r.agent, r.request_id)),
        ),
    }
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        Self::init(Connection::open(path).with_context(|| format!("opening {}", path.display()))?)
    }

    pub fn open_default() -> Result<Self> {
        Self::open(&default_db_path())
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.busy_timeout(std::time::Duration::from_secs(10))?;
        // `journal_mode` returns a row, so read it back.
        conn.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(()))?;
        conn.execute_batch("PRAGMA synchronous=NORMAL;")?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn })
    }

    /// Append one event. Returns false if it was a duplicate that changed nothing.
    ///
    /// Requests are deduplicated on `agent:request_id`; a later copy replaces
    /// the stored one only when it has more output tokens (streaming repeats).
    /// Limits and identities are observations: exact repeats (same source and
    /// observation time) are ignored as they carry no information.
    pub fn append(&self, event: &Event, now: DateTime<Utc>) -> Result<bool> {
        let (agent, kind, profile_id, mut key) = event_meta(event);
        match event {
            Event::Limit(l) => {
                key = Some(format!(
                    "{}|{}|{}|{:?}|{}|{}",
                    l.profile_id,
                    l.native_kind,
                    l.scope.as_deref().unwrap_or(""),
                    l.source,
                    ts(l.observed_at),
                    l.percent.map(|p| p.to_bits()).unwrap_or(0)
                ))
            }
            Event::Identity(i) => {
                key = Some(format!("{}|{}", i.profile_id, serde_json::to_string(i)?))
            }
            _ => {}
        }
        let data = serde_json::to_string(event)?;
        let n = if let Event::Request(_) = event {
            self.conn.execute(
                "INSERT INTO events(recorded_at, agent, kind, profile_id, dedupe_key, data)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(kind, dedupe_key) WHERE dedupe_key IS NOT NULL DO UPDATE SET
                   data = excluded.data, recorded_at = excluded.recorded_at
                 WHERE json_extract(excluded.data, '$.data.output_tokens') > json_extract(events.data, '$.data.output_tokens')",
                params![ts(now), agent, kind, profile_id, key, data],
            )?
        } else {
            self.conn.execute(
                "INSERT OR IGNORE INTO events(recorded_at, agent, kind, profile_id, dedupe_key, data)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![ts(now), agent, kind, profile_id, key, data],
            )?
        };
        Ok(n > 0)
    }

    /// Append many events in one transaction; returns how many changed the log.
    pub fn append_all(&self, events: &[Event], now: DateTime<Utc>) -> Result<usize> {
        let tx = self.conn.unchecked_transaction()?;
        let mut n = 0;
        for e in events {
            if self.append(e, now)? {
                n += 1;
            }
        }
        tx.commit()?;
        Ok(n)
    }

    /// Append `data` for (kind, profile) unless the latest stored one is identical.
    fn append_if_changed(
        &self,
        agent: &str,
        kind: &str,
        profile_id: &str,
        data: &str,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        let last: Option<String> = self
            .conn
            .query_row(
                "SELECT data FROM events WHERE kind=?1 AND profile_id=?2 ORDER BY id DESC LIMIT 1",
                params![kind, profile_id],
                |r| r.get(0),
            )
            .optional()?;
        if last.as_deref() == Some(data) {
            return Ok(false);
        }
        self.conn.execute(
            "INSERT INTO events(recorded_at, agent, kind, profile_id, dedupe_key, data) VALUES (?1,?2,?3,?4,NULL,?5)",
            params![ts(now), agent, kind, profile_id, data],
        )?;
        Ok(true)
    }

    /// Record a profile; appended only when it differs from the latest record.
    pub fn record_profile(&self, p: &Profile, now: DateTime<Utc>) -> Result<bool> {
        self.append_if_changed(
            &p.agent,
            "profile",
            &p.id,
            &serde_json::to_string(&Event::Profile(p.clone()))?,
            now,
        )
    }

    /// Record the full current session list of a profile. A session missing
    /// from the newest snapshot is gone. Unchanged snapshots are not repeated.
    pub fn record_sessions(
        &self,
        agent: &str,
        profile_id: &str,
        sessions: &[Session],
        now: DateTime<Utc>,
    ) -> Result<bool> {
        self.append_if_changed(
            agent,
            SESSION_SNAPSHOT,
            profile_id,
            &serde_json::to_string(sessions)?,
            now,
        )
    }

    pub fn get_cursor(&self, agent: &str, profile_id: &str) -> Result<Option<serde_json::Value>> {
        let s: Option<String> = self
            .conn
            .query_row(
                "SELECT cursor FROM cursors WHERE agent=?1 AND profile_id=?2",
                params![agent, profile_id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(s.map(|s| serde_json::from_str(&s)).transpose()?)
    }

    pub fn set_cursor(
        &self,
        agent: &str,
        profile_id: &str,
        cursor: &serde_json::Value,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO cursors(agent, profile_id, cursor) VALUES (?1,?2,?3)
             ON CONFLICT(agent, profile_id) DO UPDATE SET cursor=excluded.cursor",
            params![agent, profile_id, serde_json::to_string(cursor)?],
        )?;
        Ok(())
    }

    /// Newest `observed_at` among stored limits of the given profiles.
    pub fn newest_limit_observed(&self, profile_ids: &[String]) -> Result<Option<DateTime<Utc>>> {
        let mut newest = None;
        let mut stmt = self.conn.prepare(
            "SELECT data FROM events WHERE kind='limit' AND profile_id=?1
             ORDER BY julianday(json_extract(data,'$.data.observed_at')) DESC LIMIT 1",
        )?;
        for id in profile_ids {
            if let Some(d) = stmt
                .query_row(params![id], |r| r.get::<_, String>(0))
                .optional()?
            {
                if let Event::Limit(l) = serde_json::from_str(&d)? {
                    newest = newest.max(Some(l.observed_at));
                }
            }
        }
        Ok(newest)
    }

    /// Latest record of every known profile with its latest identity.
    pub fn profiles(&self) -> Result<Vec<ProfileView>> {
        let mut identities: BTreeMap<String, Identity> = BTreeMap::new();
        for d in self.latest_data("identity")? {
            if let Event::Identity(i) = serde_json::from_str(&d)? {
                identities.insert(i.profile_id.clone(), i);
            }
        }
        let mut out = Vec::new();
        for d in self.latest_data("profile")? {
            if let Event::Profile(profile) = serde_json::from_str(&d)? {
                let identity = identities.remove(&profile.id);
                let quota_group = identity.as_ref().and_then(|i| i.quota_group());
                out.push(ProfileView {
                    profile,
                    identity,
                    quota_group,
                });
            }
        }
        out.sort_by(|a, b| a.profile.id.cmp(&b.profile.id));
        Ok(out)
    }

    fn latest_data(&self, kind: &str) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT data FROM events WHERE id IN (SELECT MAX(id) FROM events WHERE kind=?1 GROUP BY profile_id)",
        )?;
        let rows = stmt.query_map(params![kind], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Per profile, the newest observation of each (normalized kind, scope).
    fn latest_limits(&self) -> Result<Vec<LimitWindow>> {
        let mut stmt = self.conn.prepare(
            "SELECT data FROM (
               SELECT data, ROW_NUMBER() OVER (
                 PARTITION BY profile_id, CASE json_extract(data,'$.data.kind') WHEN 'other' THEN 'other:' || json_extract(data,'$.data.native_kind') ELSE json_extract(data,'$.data.kind') END, COALESCE(json_extract(data,'$.data.scope'),'')
                 ORDER BY julianday(json_extract(data,'$.data.observed_at')) DESC, id DESC) AS rn
               FROM events WHERE kind='limit') WHERE rn = 1",
        )?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for d in rows {
            if let Event::Limit(l) = serde_json::from_str(&d?)? {
                out.push(l);
            }
        }
        Ok(out)
    }

    /// Quota groups with, per `(normalized kind, scope)`, the freshest limit seen
    /// by any profile of the group. A window whose reset time has passed is
    /// reported as 0% with `reset_passed`.
    pub fn quota_groups(&self, now: DateTime<Utc>) -> Result<Vec<QuotaGroupView>> {
        let profiles = self.profiles()?;
        let mut groups: BTreeMap<String, QuotaGroupView> = BTreeMap::new();
        let mut group_of: BTreeMap<String, String> = BTreeMap::new();
        for pv in &profiles {
            let key = pv
                .quota_group
                .clone()
                .unwrap_or_else(|| pv.profile.id.clone());
            group_of.insert(pv.profile.id.clone(), key.clone());
            let g = groups.entry(key.clone()).or_insert_with(|| QuotaGroupView {
                group: key,
                agent: pv.profile.agent.clone(),
                profiles: vec![],
                plan: None,
                org_name: None,
                email: None,
                limits: vec![],
            });
            g.profiles.push(GroupProfile {
                id: pv.profile.id.clone(),
                label: pv.profile.label.clone(),
            });
            if let Some(i) = &pv.identity {
                g.plan = g.plan.take().or_else(|| i.plan.clone());
                g.org_name = g.org_name.take().or_else(|| i.org_name.clone());
                g.email = g.email.take().or_else(|| i.email.clone());
            }
        }
        let mut best: BTreeMap<(String, String, String), LimitWindow> = BTreeMap::new();
        for l in self.latest_limits()? {
            let Some(group) = group_of.get(&l.profile_id) else {
                continue;
            };
            let k = (
                group.clone(),
                limit_key(&l),
                l.scope.clone().unwrap_or_default(),
            );
            if !best.get(&k).is_some_and(|b| l.observed_at <= b.observed_at) {
                best.insert(k, l);
            }
        }
        for ((group, _, _), mut w) in best {
            let reset_passed = w.resets_at.is_some_and(|r| r < now);
            if reset_passed {
                w.percent = Some(0.0);
            }
            w.group = Some(group.clone());
            let age_secs = (now - w.observed_at).num_seconds().max(0);
            if let Some(g) = groups.get_mut(&group) {
                g.limits.push(LimitView {
                    window: w,
                    reset_passed,
                    age_secs,
                });
            }
        }
        Ok(groups.into_values().collect())
    }

    /// Sessions from the newest snapshot of each profile.
    pub fn sessions(&self, alive_only: bool) -> Result<Vec<Session>> {
        let mut out = Vec::new();
        for d in self.latest_data(SESSION_SNAPSHOT)? {
            let list: Vec<Session> = serde_json::from_str(&d)?;
            out.extend(list.into_iter().filter(|s| !alive_only || s.alive));
        }
        out.sort_by(|a, b| (&a.profile_id, &a.session_id).cmp(&(&b.profile_id, &b.session_id)));
        Ok(out)
    }

    pub fn waiting_sessions(&self) -> Result<Vec<Session>> {
        Ok(self
            .sessions(true)?
            .into_iter()
            .filter(|s| s.status == SessionStatus::Waiting)
            .collect())
    }

    /// Token sums per group, for requests at or after `since`.
    pub fn usage(&self, since: Option<DateTime<Utc>>, by: GroupBy) -> Result<Vec<UsageRow>> {
        let key = match by {
            GroupBy::Project => "COALESCE(json_extract(data,'$.data.project'),'(unknown)')",
            GroupBy::Model => "COALESCE(json_extract(data,'$.data.model'),'(unknown)')",
            GroupBy::Day => "COALESCE(substr(json_extract(data,'$.data.ts'),1,10),'(unknown)')",
            GroupBy::Profile => "profile_id",
            GroupBy::Session => "json_extract(data,'$.data.session_id')",
        };
        let sum = |f: &str| format!("COALESCE(SUM(json_extract(data,'$.data.{f}')),0)");
        let sql = format!(
            "SELECT {key} AS k, COUNT(*), {}, {}, {}, {}, {}, {}
             FROM events WHERE kind='request'
               AND (?1 IS NULL OR julianday(json_extract(data,'$.data.ts')) >= julianday(?1))
             GROUP BY k ORDER BY k",
            sum("input_tokens"),
            sum("output_tokens"),
            sum("cache_read_tokens"),
            sum("cache_write_5m_tokens"),
            sum("cache_write_1h_tokens"),
            sum("thinking_tokens"),
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![since.map(ts)], |r| {
            let n = |i: usize| r.get::<_, i64>(i).map(|v| v.max(0) as u64);
            let mut row = UsageRow {
                key: r
                    .get::<_, Option<String>>(0)?
                    .unwrap_or_else(|| "(unknown)".into()),
                requests: n(1)?,
                input_tokens: n(2)?,
                output_tokens: n(3)?,
                cache_read_tokens: n(4)?,
                cache_write_5m_tokens: n(5)?,
                cache_write_1h_tokens: n(6)?,
                thinking_tokens: n(7)?,
                total_tokens: 0,
            };
            // Thinking tokens are already inside output tokens.
            row.total_tokens = row.input_tokens
                + row.output_tokens
                + row.cache_read_tokens
                + row.cache_write_5m_tokens
                + row.cache_write_1h_tokens;
            Ok(row)
        })?;
        let mut out: Vec<UsageRow> = rows.collect::<rusqlite::Result<_>>()?;
        if by != GroupBy::Day {
            out.sort_by(|a, b| b.total_tokens.cmp(&a.total_tokens).then(a.key.cmp(&b.key)));
        }
        Ok(out)
    }

    /// Stored requests, for tests and diagnostics.
    pub fn request_count(&self) -> Result<u64> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM events WHERE kind='request'",
            [],
            |r| r.get::<_, i64>(0),
        )? as u64)
    }
}

/// Sources name the same window differently (e.g. a cache's "five_hour" and a
/// probe's "session"); limits are matched on their normalized kind instead.
fn limit_key(l: &LimitWindow) -> String {
    match &l.kind {
        crate::model::LimitKind::Other => format!("other:{}", l.native_kind),
        k => serde_json::to_value(k)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AuthKind, LimitKind, RequestRecord, Source, Unit};

    fn t(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    fn profile(id: &str, label: &str) -> Profile {
        Profile {
            agent: "a".into(),
            id: id.into(),
            label: label.into(),
            home: id.into(),
        }
    }

    fn ident(pid: &str, acct: Option<&str>) -> Identity {
        Identity {
            agent: "a".into(),
            profile_id: pid.into(),
            auth: AuthKind::Subscription,
            account_id: acct.map(Into::into),
            org_id: Some("o".into()),
            org_name: Some("Org".into()),
            email: Some("x@example.com".into()),
            plan: Some("team".into()),
            login_expires_at: None,
            observed_at: t("2026-01-01T00:00:00Z"),
        }
    }

    fn limit(pid: &str, kind: &str, pct: f64, observed: &str, resets: Option<&str>) -> Event {
        Event::Limit(LimitWindow {
            agent: "a".into(),
            profile_id: pid.into(),
            group: None,
            kind: LimitKind::Rolling,
            native_kind: kind.into(),
            scope: None,
            unit: Unit::Percent,
            percent: Some(pct),
            used: None,
            limit: None,
            resets_at: resets.map(t),
            severity: None,
            source: Source::Cache,
            observed_at: t(observed),
        })
    }

    fn req(pid: &str, id: &str, out: u64, day: &str, project: &str) -> Event {
        Event::Request(RequestRecord {
            agent: "a".into(),
            profile_id: pid.into(),
            session_id: "s1".into(),
            request_id: id.into(),
            ts: Some(t(&format!("{day}T10:00:00Z"))),
            model: Some("m".into()),
            project: Some(project.into()),
            input_tokens: 10,
            output_tokens: out,
            cache_read_tokens: 100,
            thinking_tokens: Some(2),
            ..Default::default()
        })
    }

    fn seed(s: &Store) {
        let now = t("2026-03-01T00:00:00Z");
        for (id, l, acct) in [
            ("/p1", "one", Some("acct")),
            ("/p2", "two", Some("acct")),
            ("/p3", "solo", None),
        ] {
            s.record_profile(&profile(id, l), now).unwrap();
            s.append(&Event::Identity(ident(id, acct)), now).unwrap();
        }
    }

    #[test]
    fn groups_dedupe_and_freshest_wins() {
        let s = Store::open_in_memory().unwrap();
        seed(&s);
        let now = t("2026-03-01T12:00:00Z");
        let fut = Some("2026-03-01T15:00:00Z");
        s.append(
            &limit("/p1", "five_hour", 10.0, "2026-03-01T10:00:00Z", fut),
            now,
        )
        .unwrap();
        s.append(
            &limit("/p2", "five_hour", 30.0, "2026-03-01T11:00:00Z", fut),
            now,
        )
        .unwrap();
        s.append(
            &limit("/p1", "five_hour", 5.0, "2026-03-01T09:00:00Z", fut),
            now,
        )
        .unwrap();
        s.append(
            &limit("/p3", "five_hour", 70.0, "2026-03-01T11:30:00Z", fut),
            now,
        )
        .unwrap();
        let groups = s.quota_groups(now).unwrap();
        assert_eq!(groups.len(), 2);
        let shared = groups.iter().find(|g| g.profiles.len() == 2).unwrap();
        assert_eq!(shared.limits.len(), 1);
        assert_eq!(shared.limits[0].window.percent, Some(30.0));
        assert_eq!(shared.limits[0].window.profile_id, "/p2");
        assert_eq!(shared.limits[0].age_secs, 3600);
        assert_eq!(shared.plan.as_deref(), Some("team"));
        let solo = groups.iter().find(|g| g.profiles.len() == 1).unwrap();
        assert_eq!(solo.limits[0].window.percent, Some(70.0));
        assert!(!solo.limits[0].reset_passed);
    }

    #[test]
    fn same_window_from_two_sources_is_one_row() {
        let s = Store::open_in_memory().unwrap();
        seed(&s);
        let now = t("2026-03-01T12:00:00Z");
        let fut = Some("2026-03-01T15:00:00Z");
        s.append(
            &limit("/p1", "five_hour", 10.0, "2026-03-01T10:00:00Z", fut),
            now,
        )
        .unwrap();
        s.append(
            &limit("/p2", "session", 20.0, "2026-03-01T11:00:00Z", fut),
            now,
        )
        .unwrap();
        let groups = s.quota_groups(now).unwrap();
        let shared = groups.iter().find(|g| g.profiles.len() == 2).unwrap();
        assert_eq!(shared.limits.len(), 1);
        assert_eq!(shared.limits[0].window.native_kind, "session");
    }

    #[test]
    fn reset_passed_reports_zero() {
        let s = Store::open_in_memory().unwrap();
        seed(&s);
        let now = t("2026-03-01T12:00:00Z");
        s.append(
            &limit(
                "/p3",
                "seven_day",
                90.0,
                "2026-03-01T01:00:00Z",
                Some("2026-03-01T05:00:00Z"),
            ),
            now,
        )
        .unwrap();
        let g = s.quota_groups(now).unwrap();
        let l = &g.iter().find(|g| g.profiles[0].id == "/p3").unwrap().limits[0];
        assert!(l.reset_passed);
        assert_eq!(l.window.percent, Some(0.0));
    }

    #[test]
    fn request_dedupe_keeps_largest_output() {
        let s = Store::open_in_memory().unwrap();
        let now = t("2026-03-01T00:00:00Z");
        assert!(s
            .append(&req("/p1", "r1", 5, "2026-02-27", "proj"), now)
            .unwrap());
        assert!(s
            .append(&req("/p1", "r1", 50, "2026-02-27", "proj"), now)
            .unwrap());
        assert!(!s
            .append(&req("/p1", "r1", 20, "2026-02-27", "proj"), now)
            .unwrap());
        s.append(&req("/p1", "r2", 7, "2026-02-28", "other"), now)
            .unwrap();
        assert_eq!(s.request_count().unwrap(), 2);
        let rows = s.usage(None, GroupBy::Project).unwrap();
        assert_eq!(rows[0].key, "proj");
        assert_eq!(rows[0].output_tokens, 50);
        assert_eq!(rows[0].total_tokens, 10 + 50 + 100);
        let days = s.usage(None, GroupBy::Day).unwrap();
        assert_eq!(
            days.iter().map(|d| d.key.as_str()).collect::<Vec<_>>(),
            ["2026-02-27", "2026-02-28"]
        );
        let recent = s
            .usage(Some(t("2026-02-28T00:00:00Z")), GroupBy::Profile)
            .unwrap();
        assert_eq!((recent[0].requests, recent[0].output_tokens), (1, 7));
    }

    #[test]
    fn sessions_use_newest_snapshot() {
        let s = Store::open_in_memory().unwrap();
        let mk = |id: &str, alive: bool, status| Session {
            agent: "a".into(),
            profile_id: "/p1".into(),
            session_id: id.into(),
            pid: Some(1),
            alive,
            cwd: None,
            name: None,
            status,
            version: None,
            started_at: None,
            status_updated_at: None,
        };
        let now = t("2026-03-01T00:00:00Z");
        s.record_sessions(
            "a",
            "/p1",
            &[
                mk("x", true, SessionStatus::Idle),
                mk("y", true, SessionStatus::Waiting),
            ],
            now,
        )
        .unwrap();
        s.record_sessions(
            "a",
            "/p1",
            &[
                mk("y", true, SessionStatus::Waiting),
                mk("z", false, SessionStatus::Idle),
            ],
            now,
        )
        .unwrap();
        assert!(!s
            .record_sessions(
                "a",
                "/p1",
                &[
                    mk("y", true, SessionStatus::Waiting),
                    mk("z", false, SessionStatus::Idle)
                ],
                now
            )
            .unwrap());
        assert_eq!(s.sessions(false).unwrap().len(), 2);
        assert_eq!(s.sessions(true).unwrap()[0].session_id, "y");
        assert_eq!(s.waiting_sessions().unwrap().len(), 1);
        s.record_sessions("a", "/p1", &[], now).unwrap();
        assert!(s.sessions(false).unwrap().is_empty());
    }

    #[test]
    fn cursor_round_trip_and_parse_since() {
        let s = Store::open_in_memory().unwrap();
        assert!(s.get_cursor("a", "/p1").unwrap().is_none());
        s.set_cursor("a", "/p1", &serde_json::json!({"f": 12}))
            .unwrap();
        s.set_cursor("a", "/p1", &serde_json::json!({"f": 99}))
            .unwrap();
        assert_eq!(s.get_cursor("a", "/p1").unwrap().unwrap()["f"], 99);
        assert_eq!(parse_since("7d").unwrap(), Duration::days(7));
        assert!(parse_since("7x").is_err());
        assert!(parse_since("").is_err());
    }
}
