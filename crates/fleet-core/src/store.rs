//! Event log, typed request table, home registry, login timeline and the
//! projections read from them (docs/RESEARCH.md §8.1, rules M1–M8).
//!
//! * `events`: append-only log of homes, logins, limits and session snapshots.
//! * `requests`: one row per model request, deduplicated across homes.
//! * `homes`: every home ever seen, with the user's decision (`status`).
//! * `logins`: the login timeline of each home (M2).
//! * `labels`: names the user gave to accounts (M8).

use crate::model::*;
use crate::project::{look, Checkout, Project};
use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Event kind of a full per-home session snapshot (not part of `Event`).
const SESSION_SNAPSHOT: &str = "session_snapshot";
const SCHEMA_VERSION: i64 = 2;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS events(
    id INTEGER PRIMARY KEY,
    recorded_at TEXT NOT NULL,
    agent TEXT NOT NULL,
    kind TEXT NOT NULL,
    home_id TEXT NOT NULL,
    dedupe_key TEXT,
    data TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS events_dedupe ON events(kind, dedupe_key) WHERE dedupe_key IS NOT NULL;
CREATE INDEX IF NOT EXISTS events_kind_home ON events(kind, home_id, id);
CREATE INDEX IF NOT EXISTS events_limit_account
    ON events(json_extract(data,'$.data.account')) WHERE kind='limit';
CREATE TABLE IF NOT EXISTS requests(
    agent TEXT NOT NULL,
    request_id TEXT NOT NULL,
    home_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    ts TEXT,
    account TEXT,
    attribution TEXT NOT NULL,
    provider TEXT,
    credential TEXT,
    model TEXT,
    project TEXT,
    git_branch TEXT,
    is_subagent INTEGER NOT NULL,
    input_tokens INTEGER NOT NULL,
    output_tokens INTEGER NOT NULL,
    cache_read_tokens INTEGER NOT NULL,
    cache_write_5m_tokens INTEGER NOT NULL,
    cache_write_1h_tokens INTEGER NOT NULL,
    thinking_tokens INTEGER,
    speed TEXT,
    inference_geo TEXT,
    effort TEXT,
    PRIMARY KEY(agent, request_id)
);
DROP INDEX IF EXISTS requests_account;
CREATE INDEX IF NOT EXISTS requests_account_home ON requests(account, home_id, ts);
CREATE INDEX IF NOT EXISTS requests_ts ON requests(ts);
CREATE INDEX IF NOT EXISTS requests_home_ts ON requests(home_id, ts);
CREATE INDEX IF NOT EXISTS requests_session ON requests(agent, session_id);
CREATE TABLE IF NOT EXISTS homes(
    id TEXT PRIMARY KEY,
    agent TEXT NOT NULL,
    path TEXT NOT NULL,
    label TEXT NOT NULL,
    layout TEXT NOT NULL,
    status TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS logins(
    id INTEGER PRIMARY KEY,
    home_id TEXT NOT NULL,
    account TEXT,
    auth TEXT NOT NULL,
    provider TEXT,
    plan TEXT,
    org_name TEXT,
    email TEXT,
    first_seen TEXT NOT NULL,
    last_seen TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS logins_home ON logins(home_id, first_seen);
CREATE TABLE IF NOT EXISTS labels(
    account TEXT PRIMARY KEY,
    label TEXT NOT NULL UNIQUE
);
CREATE TABLE IF NOT EXISTS account_policies(
    account TEXT PRIMARY KEY,
    policy TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS orgs(
    org TEXT PRIMARY KEY,
    yours INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS forgotten(
    account TEXT PRIMARY KEY,
    at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS dismissed(
    suggestion TEXT PRIMARY KEY,
    at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS cursors(
    agent TEXT NOT NULL,
    home_id TEXT NOT NULL,
    cursor TEXT NOT NULL,
    PRIMARY KEY(agent, home_id)
);
";

/// Which limit a stored reading is of: its account, normalized kind and scope,
/// as one text. SQLite can jump from one limit to the next in an index on a
/// single expression, not in one on three. NULL when the account is unknown.
const LIMIT_OF: &str = "json_extract(data,'$.data.account') || char(31)
    || CASE json_extract(data,'$.data.kind')
         WHEN 'other' THEN 'other:' || json_extract(data,'$.data.native_kind')
         ELSE json_extract(data,'$.data.kind') END
    || char(31) || COALESCE(json_extract(data,'$.data.scope'),'')";
/// When it was observed, as text that sorts by time (all are UTC; without the Z
/// a whole second comes before its fractions). Not `julianday`: SQLite versions
/// round it differently, and an index made by one is damaged to the next.
const LIMIT_AT: &str = "rtrim(json_extract(data,'$.data.observed_at'),'Z')";

pub struct Store {
    pub(crate) conn: Connection,
}

// ---------------------------------------------------------------- views

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HomeStatus {
    Followed,
    Proposed,
    Ignored,
}

impl HomeStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Followed => "followed",
            Self::Proposed => "proposed",
            Self::Ignored => "ignored",
        }
    }
    fn parse(s: &str) -> Self {
        match s {
            "followed" => Self::Followed,
            "ignored" => Self::Ignored,
            _ => Self::Proposed,
        }
    }
}

/// A stored home with the user's decision about it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HomeRecord {
    pub id: String,
    pub agent: String,
    pub path: PathBuf,
    /// The folder's own name (`.claude-work`), so it never reads as an account.
    pub label: String,
    /// A shorter name that commands also accept (`work`), unless an account
    /// has it.
    #[serde(default)]
    pub alias: String,
    pub layout: String,
    pub status: HomeStatus,
}

impl HomeRecord {
    pub fn to_home(&self) -> Home {
        Home {
            agent: self.agent.clone(),
            id: self.id.clone(),
            label: self.label.clone(),
            path: self.path.clone(),
            layout: self.layout.clone(),
            auto: self.status == HomeStatus::Followed,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HomeRef {
    pub id: String,
    pub label: String,
    /// Which other machine it is on; absent for this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
}

/// One interval of the login timeline: the home was signed in as `account`
/// (or signed out, `account: None`) from `first_seen` to `last_seen`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LoginInterval {
    pub home_id: String,
    pub account: Option<AccountKey>,
    /// Label of the account, if the user named it.
    pub account_label: Option<String>,
    pub auth: AuthKind,
    pub provider: Option<String>,
    pub plan: Option<String>,
    pub org_name: Option<String>,
    pub email: Option<String>,
    pub first_seen: DateTime<Utc>,
    pub last_seen: DateTime<Utc>,
}

/// A limit as shown to clients: freshest observation across all homes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LimitView {
    #[serde(flatten)]
    pub window: LimitWindow,
    /// What people call it ([`LimitWindow::name`]), so every view says the same.
    #[serde(default)]
    pub name: String,
    /// True when `resets_at` is in the past; `window.percent` is then 0.
    pub reset_passed: bool,
    pub age_secs: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AccountView {
    pub account: AccountKey,
    pub label: Option<String>,
    /// Label, else a short form of the key.
    pub name: String,
    pub vendor: String,
    /// The agent whose homes it is used in.
    #[serde(default)]
    pub agent: Option<String>,
    pub plan: Option<String>,
    pub org_name: Option<String>,
    /// Whether the person alone runs the account's organization, so that nobody
    /// else can look into it: their own answer, else what the plan says. None
    /// when neither tells.
    #[serde(default)]
    pub yours: Option<bool>,
    /// Local use only; plain output hides it unless asked.
    pub email: Option<String>,
    /// Followed homes whose latest login is this account.
    pub homes_now: Vec<HomeRef>,
    pub homes_seen: usize,
    pub limits: Vec<LimitView>,
    pub last_activity: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CurrentLogin {
    pub account: Option<AccountKey>,
    pub account_name: Option<String>,
    pub auth: AuthKind,
    pub provider: Option<String>,
    pub plan: Option<String>,
    pub org_name: Option<String>,
    pub email: Option<String>,
    pub since: DateTime<Utc>,
    pub last_seen: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AccountSeen {
    pub account: AccountKey,
    pub name: String,
    pub requests: u64,
    /// The login timeline shows the home signed in as this account.
    pub signed_in: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HomeView {
    #[serde(flatten)]
    pub home: HomeRecord,
    pub current: Option<CurrentLogin>,
    pub accounts_seen: Vec<AccountSeen>,
    pub login_changes: usize,
    /// Why Fleet can't tell who is signed in here, until a reading works.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<HomeProblem>,
    /// Which other machine it is on; absent for this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
}

/// The last failed reading of who is signed in at a home.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HomeProblem {
    pub at: DateTime<Utc>,
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionView {
    #[serde(flatten)]
    pub session: Session,
    pub account: Option<AccountKey>,
    pub account_name: Option<String>,
    /// "stamped" (latest stamped request), "login" (the home's current login) or
    /// "elsewhere" (another backend: no account, and the name says which).
    pub account_source: Option<String>,
    /// What people call the limit it stopped at (see [`crate::model::window_name`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_name: Option<String>,
    /// Which other machine it is on; absent for this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// Set when that machine hasn't answered lately: this is how it was then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_of: Option<DateTime<Utc>>,
    /// The project its folder belongs to, the same on every computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<Project>,
    /// The terminal pane it runs in (herdr, tmux or the Herdr app), when Fleet
    /// can tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<Pane>,
    /// How large its conversation is: the input of its latest request, in tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_tokens: Option<i64>,
}

/// A terminal pane: `herdr` with herdr's pane id, `tmux` with tmux's (`%3`), or
/// `hc` with the terminal's address (`t7`) in the Herdr app, as its command has it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Pane {
    pub mux: String,
    pub id: String,
}

/// A conversation seen in the request history, alive or not.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Conversation {
    /// Which other machine it is on; absent for this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    pub agent: String,
    pub session_id: String,
    /// The home of its latest request (a continued conversation moves).
    pub home_id: String,
    pub home_label: String,
    pub account: Option<AccountKey>,
    pub account_name: Option<String>,
    pub project: Option<String>,
    pub git_branch: Option<String>,
    pub first_ts: Option<String>,
    pub last_ts: Option<String>,
    pub requests: i64,
    pub output_tokens: i64,
    /// Filled by the caller from the agent adapter.
    pub title: Option<String>,
    /// A live process is running it right now.
    pub alive: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupBy {
    Account,
    Home,
    Project,
    Model,
    Day,
    Session,
    Provider,
    Agent,
}

impl std::str::FromStr for GroupBy {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        Ok(match s {
            "account" => Self::Account,
            "home" => Self::Home,
            "project" => Self::Project,
            "model" => Self::Model,
            "day" => Self::Day,
            "session" => Self::Session,
            "provider" => Self::Provider,
            "agent" => Self::Agent,
            _ => bail!(
                "unknown grouping '{s}' (account|home|project|model|day|session|provider|agent)"
            ),
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct UsageRow {
    pub key: String,
    /// The account key, when grouped by account (None for the `unknown` row).
    pub account: Option<AccountKey>,
    pub requests: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_5m_tokens: u64,
    pub cache_write_1h_tokens: u64,
    pub thinking_tokens: u64,
    pub total_tokens: u64,
    /// How the requests in this row were attributed (M3).
    pub stamped: u64,
    pub timeline: u64,
    pub unknown: u64,
    /// Served by another backend than the home's account; grouped by account
    /// these are `via <provider>` rows.
    #[serde(default)]
    pub elsewhere: u64,
}

/// Where a known session lives, for `fleet continue`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionLocation {
    pub agent: String,
    pub session_id: String,
    pub home_id: String,
    pub account: Option<AccountKey>,
}

// ---------------------------------------------------------------- helpers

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

fn parse_ts(s: &str) -> DateTime<Utc> {
    s.parse().unwrap_or_default()
}

fn enum_str<T: Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn enum_parse<T: DeserializeOwned>(s: &str) -> Option<T> {
    serde_json::from_value(serde_json::Value::String(s.into())).ok()
}

pub fn vendor_of(account: &str) -> &str {
    account.split(':').next().unwrap_or("")
}

/// The organization part of an account's key; an account without one is its own.
pub fn org_of(account: &str) -> &str {
    let org = account.splitn(3, ':').nth(2).unwrap_or("");
    if org.is_empty() {
        account
    } else {
        org
    }
}

/// What a folder is called wherever Fleet shows it: its real name.
pub fn folder_name(path: &std::path::Path) -> String {
    path.file_name()
        .map_or_else(|| path.display(), |n| std::path::Path::new(n).display())
        .to_string()
}

/// What a name given to a command stands for.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Home(HomeRecord),
    Account(AccountKey),
}

/// " Did you mean X?" when one of `known` is close to what was typed.
fn did_you_mean<'a>(typed: &str, known: impl IntoIterator<Item = &'a String>) -> String {
    let typed = typed.to_lowercase();
    known
        .into_iter()
        .map(|k| (strsim::jaro_winkler(&typed, &k.to_lowercase()), k))
        .filter(|(near, _)| *near >= 0.8)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map_or(String::new(), |(_, k)| format!(". Did you mean {k}?"))
}

fn one_home(reference: &str, mut hits: Vec<HomeRecord>) -> Result<HomeRecord> {
    match hits.len() {
        1 => Ok(hits.remove(0)),
        0 => bail!("no home matches '{reference}' (see: fleet homes)"),
        _ => bail!(
            "'{reference}' is ambiguous: {}",
            hits.iter()
                .map(|h| h.path.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// The part of an account id Fleet shows and takes: ids like `user-AbCd…`
/// start with what they are, not whose.
fn shown_id(id: &str) -> &str {
    id.strip_prefix("user-").unwrap_or(id)
}

/// The fewest characters of an id a reference may give, as with git's short
/// hashes: fewer would match by accident.
const SHORT_ID: usize = 4;

/// Whether `r` picks out `account` by its id: the start of the id Fleet shows
/// (`xF3z`), the same after its vendor (`openai:xF3z`), the start of the whole
/// key, or the vendor alone (`openai`), which picks out each of its accounts.
fn id_fits(account: &str, r: &str) -> bool {
    let mut parts = account.splitn(3, ':');
    let vendor = parts.next().unwrap_or("");
    let id = parts.next().unwrap_or("");
    let starts = |id: &str, short: &str| {
        short.chars().count() >= SHORT_ID
            && id
                .get(..short.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(short))
    };
    match r.split_once(':') {
        Some((v, short)) => {
            v.eq_ignore_ascii_case(vendor) && (starts(shown_id(id), short) || starts(id, short))
                || (r.len() > vendor.len() + SHORT_ID && account.starts_with(r))
        }
        None => r.eq_ignore_ascii_case(vendor) || starts(shown_id(id), r) || starts(id, r),
    }
}

/// The name in `labels` (see [`Store::names`]), else
/// `vendor:<first 8 of id>` (plus `/<first 4 of org>`).
pub fn account_name(account: &str, labels: &BTreeMap<String, String>) -> String {
    if let Some(l) = labels.get(account) {
        return l.clone();
    }
    let mut parts = account.splitn(3, ':');
    let vendor = parts.next().unwrap_or("");
    let id: String = parts.next().unwrap_or("").chars().take(8).collect();
    let org: String = parts.next().unwrap_or("").chars().take(4).collect();
    if org.is_empty() {
        format!("{vendor}:{id}")
    } else {
        format!("{vendor}:{id}/{org}")
    }
}

/// Sources name the same window differently (e.g. a cache's "five_hour" and a
/// probe's "session"); limits are matched on their normalized kind instead.
fn limit_key(l: &LimitWindow) -> String {
    match &l.kind {
        LimitKind::Other => format!("other:{}", l.native_kind),
        k => enum_str(k),
    }
}

/// A 0.1 database has `events.profile_id`; move it aside, never read it.
fn retire_v01(path: &Path) -> Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let old = {
        let c = Connection::open(path)?;
        c.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('events') WHERE name='profile_id'",
            [],
            |r| r.get::<_, i64>(0),
        )? > 0
    };
    if old {
        let mut name = path.file_name().unwrap_or_default().to_os_string();
        name.push(".v01");
        std::fs::rename(path, path.with_file_name(name))
            .with_context(|| format!("moving old database {} aside", path.display()))?;
    }
    Ok(())
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        retire_v01(path)?;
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
        conn.execute_batch(&format!(
            "CREATE INDEX IF NOT EXISTS events_limit_newest
               ON events({LIMIT_OF}, {LIMIT_AT} DESC, id DESC) WHERE kind='limit';"
        ))?;
        conn.execute_batch(crate::machine::SCHEMA)?;
        conn.execute_batch(&format!("PRAGMA user_version={SCHEMA_VERSION};"))?;
        Ok(Self { conn })
    }

    // ------------------------------------------------------------ events

    /// Append one event. Returns false when it changed nothing.
    ///
    /// Requests go to the `requests` table (see [`Store::record_request`]).
    /// Homes and logins are recorded only when they differ from the latest one;
    /// limits are observations and exact repeats are ignored.
    pub fn append(&self, event: &Event, now: DateTime<Utc>) -> Result<bool> {
        match event {
            Event::Request(r) => self.record_request(r),
            Event::Home(h) => {
                self.append_if_changed(&h.agent, "home", &h.id, &serde_json::to_string(event)?, now)
            }
            Event::Login(o) => self.append_if_changed(
                &o.agent,
                "login",
                &o.home_id,
                &serde_json::to_string(event)?,
                now,
            ),
            Event::Session(s) => self.append_if_changed(
                &s.agent,
                "session",
                &s.home_id,
                &serde_json::to_string(event)?,
                now,
            ),
            Event::Limit(l) => {
                let key = format!(
                    "{}|{}|{}|{}|{:?}|{}|{}",
                    l.home_id,
                    l.account.as_deref().unwrap_or(""),
                    l.native_kind,
                    l.scope.as_deref().unwrap_or(""),
                    l.source,
                    ts(l.observed_at),
                    l.percent.map(f64::to_bits).unwrap_or(0)
                );
                let n = self.conn.execute(
                    "INSERT OR IGNORE INTO events(recorded_at, agent, kind, home_id, dedupe_key, data)
                     VALUES (?1, ?2, 'limit', ?3, ?4, ?5)",
                    params![ts(now), l.agent, l.home_id, key, serde_json::to_string(event)?],
                )?;
                Ok(n > 0)
            }
        }
    }

    /// Append many events in one transaction; returns how many changed anything.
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

    fn append_if_changed(
        &self,
        agent: &str,
        kind: &str,
        home_id: &str,
        data: &str,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        let last: Option<String> = self
            .conn
            .query_row(
                "SELECT data FROM events WHERE kind=?1 AND home_id=?2 ORDER BY id DESC LIMIT 1",
                params![kind, home_id],
                |r| r.get(0),
            )
            .optional()?;
        if last.as_deref() == Some(data) {
            return Ok(false);
        }
        self.conn.execute(
            "INSERT INTO events(recorded_at, agent, kind, home_id, dedupe_key, data) VALUES (?1,?2,?3,?4,NULL,?5)",
            params![ts(now), agent, kind, home_id, data],
        )?;
        Ok(true)
    }

    /// Record the full current session list of a home. A session missing from
    /// the newest snapshot is gone. Unchanged snapshots are not repeated.
    pub fn record_sessions(
        &self,
        agent: &str,
        home_id: &str,
        sessions: &[Session],
        now: DateTime<Utc>,
    ) -> Result<bool> {
        self.append_if_changed(
            agent,
            SESSION_SNAPSHOT,
            home_id,
            &serde_json::to_string(sessions)?,
            now,
        )
    }

    // ------------------------------------------------------------ cursors

    pub fn get_cursor(&self, agent: &str, key: &str) -> Result<Option<serde_json::Value>> {
        let s: Option<String> = self
            .conn
            .query_row(
                "SELECT cursor FROM cursors WHERE agent=?1 AND home_id=?2",
                params![agent, key],
                |r| r.get(0),
            )
            .optional()?;
        Ok(s.map(|s| serde_json::from_str(&s)).transpose()?)
    }

    /// Cursors are keyed by home id; the probe-attempt throttle uses `probe:<account>`.
    pub fn set_cursor(&self, agent: &str, key: &str, cursor: &serde_json::Value) -> Result<()> {
        self.conn.execute(
            "INSERT INTO cursors(agent, home_id, cursor) VALUES (?1,?2,?3)
             ON CONFLICT(agent, home_id) DO UPDATE SET cursor=excluded.cursor",
            params![agent, key, serde_json::to_string(cursor)?],
        )?;
        Ok(())
    }

    /// The last failed refresh of an account's limits, while it keeps failing:
    /// `{"at": unix secs, "n": failures in a row, "home": label, "error": text}`.
    /// A home's reading of who is signed in failed: kept until one works.
    pub fn set_home_problem(&self, home_id: &str, at: DateTime<Utc>, error: &str) -> Result<()> {
        let p = HomeProblem {
            at,
            error: error.to_string(),
        };
        self.set_cursor(
            "fleet",
            &format!("home_problem:{home_id}"),
            &serde_json::to_value(p)?,
        )
    }

    pub fn clear_home_problem(&self, home_id: &str) -> Result<()> {
        self.delete_cursor("fleet", &format!("home_problem:{home_id}"))
    }

    pub fn home_problem(&self, home_id: &str) -> Result<Option<HomeProblem>> {
        Ok(self
            .get_cursor("fleet", &format!("home_problem:{home_id}"))?
            .and_then(|v| serde_json::from_value(v).ok()))
    }

    /// When a sync last finished, so a quick reader (a hook) can skip its own.
    pub fn set_last_sync(&self, at: DateTime<Utc>) -> Result<()> {
        self.set_cursor("fleet", "last_sync", &serde_json::json!(at.timestamp()))
    }

    pub fn last_sync(&self) -> Result<Option<DateTime<Utc>>> {
        Ok(self
            .get_cursor("fleet", "last_sync")?
            .and_then(|v| v.as_i64())
            .and_then(|t| DateTime::from_timestamp(t, 0)))
    }

    pub fn refresh_failure(&self, account: &str) -> Result<Option<serde_json::Value>> {
        self.get_cursor("fleet", &format!("probe_fail:{account}"))
    }

    pub fn delete_cursor(&self, agent: &str, key: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM cursors WHERE agent=?1 AND home_id=?2",
            params![agent, key],
        )?;
        Ok(())
    }

    // ------------------------------------------------------------ homes

    /// Record a discovered home. New auto homes start `followed`, others
    /// `proposed`; a stored decision is never overwritten. Path, label and
    /// layout follow the adapter. Returns the stored status.
    pub fn upsert_home(&self, h: &Home, now: DateTime<Utc>) -> Result<HomeStatus> {
        let status = if h.auto {
            HomeStatus::Followed
        } else {
            HomeStatus::Proposed
        };
        self.conn.execute(
            "INSERT INTO homes(id, agent, path, label, layout, status) VALUES (?1,?2,?3,?4,?5,?6)
             ON CONFLICT(id) DO UPDATE SET path=excluded.path, label=excluded.label, layout=excluded.layout",
            params![
                h.id,
                h.agent,
                h.path.to_string_lossy(),
                h.label,
                h.layout,
                status.as_str()
            ],
        )?;
        self.append(&Event::Home(h.clone()), now)?;
        Ok(self.home_record(&h.id)?.map_or(status, |r| r.status))
    }

    /// The user's decision.
    pub fn set_home_status(&self, id: &str, status: HomeStatus) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE homes SET status=?2 WHERE id=?1",
            params![id, status.as_str()],
        )?;
        if n == 0 {
            bail!("unknown home {id}");
        }
        Ok(())
    }

    fn home_from_row(r: &rusqlite::Row) -> rusqlite::Result<HomeRecord> {
        Ok(HomeRecord {
            id: r.get(0)?,
            agent: r.get(1)?,
            path: PathBuf::from(r.get::<_, String>(2)?),
            label: folder_name(std::path::Path::new(&r.get::<_, String>(2)?)),
            alias: r.get(3)?,
            layout: r.get(4)?,
            status: HomeStatus::parse(&r.get::<_, String>(5)?),
        })
    }

    pub fn home_record(&self, id: &str) -> Result<Option<HomeRecord>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, agent, path, label, layout, status FROM homes WHERE id=?1",
                params![id],
                Self::home_from_row,
            )
            .optional()?)
    }

    /// All homes, or those with one status, ordered by id.
    pub fn home_records(&self, status: Option<HomeStatus>) -> Result<Vec<HomeRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, agent, path, label, layout, status FROM homes
             WHERE (?1 IS NULL OR status=?1) ORDER BY id",
        )?;
        let rows = stmt.query_map(params![status.map(HomeStatus::as_str)], Self::home_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What `reference` means in a command that takes an account or a home:
    /// an exact path or home id, then an account by name, then a home by its
    /// folder name or alias, then the start of an account id. A name therefore
    /// always means the account Fleet shows under it, even when a folder that
    /// is signed in to another account is called the same.
    pub fn resolve_target(&self, reference: &str) -> Result<Target> {
        let r = reference.trim();
        if r.is_empty() {
            bail!("empty account reference");
        }
        if let Some(h) = self.home_exact(r)? {
            return Ok(Target::Home(h));
        }
        if let Some(a) = self.account_named(r)? {
            return Ok(Target::Account(a));
        }
        let homes = self.homes_named(r)?;
        if !homes.is_empty() {
            return Ok(Target::Home(one_home(r, homes)?));
        }
        self.resolve_account(r).map(Target::Account)
    }

    fn home_exact(&self, reference: &str) -> Result<Option<HomeRecord>> {
        let canon = std::fs::canonicalize(reference).ok();
        Ok(self.home_records(None)?.into_iter().find(|h| {
            h.id == reference
                || h.path == std::path::Path::new(reference)
                || canon.as_ref() == Some(&h.path)
        }))
    }

    /// Homes by folder name, else by alias.
    fn homes_named(&self, name: &str) -> Result<Vec<HomeRecord>> {
        let all = self.home_records(None)?;
        let by = |f: fn(&HomeRecord) -> &str| -> Vec<HomeRecord> {
            all.iter()
                .filter(|h| f(h).eq_ignore_ascii_case(name))
                .cloned()
                .collect()
        };
        let hits = by(|h| &h.label);
        Ok(if hits.is_empty() {
            by(|h| &h.alias)
        } else {
            hits
        })
    }

    /// The account Fleet shows as `name`, or whose key it is.
    fn account_named(&self, name: &str) -> Result<Option<AccountKey>> {
        let names = self.names()?;
        let known = |k: &&AccountKey| k.as_str() == name;
        Ok(names
            .iter()
            .find(|(_, n)| n.eq_ignore_ascii_case(name))
            .map(|(k, _)| k)
            .or(names.keys().find(known))
            .cloned())
    }

    /// A home by id, path, folder name or alias. Ambiguity is an error listing
    /// candidates.
    pub fn resolve_home(&self, reference: &str) -> Result<HomeRecord> {
        if let Some(h) = self.home_exact(reference)? {
            return Ok(h);
        }
        let hits = self.homes_named(reference)?;
        if hits.is_empty() {
            let all = self.home_records(None)?;
            let hint = did_you_mean(reference, all.iter().map(|h| &h.label));
            bail!("no home matches '{reference}'{hint} (see: fleet homes)");
        }
        one_home(reference, hits)
    }

    // ------------------------------------------------------------ logins

    fn interval_from_row(
        r: &rusqlite::Row,
        labels: &BTreeMap<String, String>,
    ) -> rusqlite::Result<LoginInterval> {
        let account: Option<String> = r.get(1)?;
        Ok(LoginInterval {
            home_id: r.get(0)?,
            account_label: account.as_ref().and_then(|a| labels.get(a).cloned()),
            account,
            auth: enum_parse(&r.get::<_, String>(2)?).unwrap_or(AuthKind::Unknown),
            provider: r.get(3)?,
            plan: r.get(4)?,
            org_name: r.get(5)?,
            email: r.get(6)?,
            first_seen: parse_ts(&r.get::<_, String>(7)?),
            last_seen: parse_ts(&r.get::<_, String>(8)?),
        })
    }

    const INTERVAL_COLS: &'static str =
        "home_id, account, auth, provider, plan, org_name, email, first_seen, last_seen";

    /// Fold one login observation into the home's timeline: it extends the
    /// latest interval when account, auth and provider are unchanged, else it
    /// opens a new one. Returns true when a new interval was opened (the first
    /// observation of a home included; callers compare with the previous
    /// interval to tell a change from a first sight).
    pub fn observe_login(&self, o: &LoginObservation, now: DateTime<Utc>) -> Result<bool> {
        if let Some(a) = &o.account {
            // Signed in again: a forgotten account is back.
            self.conn
                .execute("DELETE FROM forgotten WHERE account=?1", params![a])?;
        }
        let seen = ts(o.observed_at);
        let auth = enum_str(&o.auth);
        let latest: Option<(i64, Option<String>, String, Option<String>)> = self
            .conn
            .query_row(
                "SELECT id, account, auth, provider FROM logins WHERE home_id=?1
                 ORDER BY first_seen DESC, id DESC LIMIT 1",
                params![o.home_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        if let Some((id, account, a, provider)) = latest {
            if account == o.account && a == auth && provider == o.provider {
                self.conn.execute(
                    "UPDATE logins SET last_seen=MAX(last_seen, ?2),
                       plan=COALESCE(?3, plan), org_name=COALESCE(?4, org_name), email=COALESCE(?5, email)
                     WHERE id=?1",
                    params![id, seen, o.plan, o.org_name, o.email],
                )?;
                return Ok(false);
            }
        }
        self.conn.execute(
            "INSERT INTO logins(home_id, account, auth, provider, plan, org_name, email, first_seen, last_seen)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?8)",
            params![o.home_id, o.account, auth, o.provider, o.plan, o.org_name, o.email, seen],
        )?;
        self.append(&Event::Login(o.clone()), now)?;
        Ok(true)
    }

    /// The home's latest login interval.
    pub fn current_login(&self, home_id: &str) -> Result<Option<LoginInterval>> {
        let labels = self.names()?;
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {} FROM logins WHERE home_id=?1 ORDER BY first_seen DESC, id DESC LIMIT 1",
                    Self::INTERVAL_COLS
                ),
                params![home_id],
                |r| Self::interval_from_row(r, &labels),
            )
            .optional()?)
    }

    /// The home's login timeline, oldest first.
    pub fn login_history(&self, home_id: &str) -> Result<Vec<LoginInterval>> {
        let labels = self.names()?;
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {} FROM logins WHERE home_id=?1 ORDER BY first_seen, id",
            Self::INTERVAL_COLS
        ))?;
        let rows = stmt.query_map(params![home_id], |r| Self::interval_from_row(r, &labels))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Who the home was signed in as at `t`: `None` before its first observed
    /// login, `Some(None)` when it was signed out.
    pub fn login_at(&self, home_id: &str, t: DateTime<Utc>) -> Result<Option<Option<AccountKey>>> {
        Ok(self
            .conn
            .query_row(
                "SELECT account FROM logins WHERE home_id=?1 AND first_seen<=?2
                 ORDER BY first_seen DESC, id DESC LIMIT 1",
                params![home_id, ts(t)],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?)
    }

    // ------------------------------------------------------------ labels

    pub fn labels(&self) -> Result<BTreeMap<AccountKey, String>> {
        let mut stmt = self.conn.prepare("SELECT account, label FROM labels")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What every account is called: the person's label, else its organization
    /// and the start of its id ("Acme · 1f3c"). Commands accept these names.
    pub fn names(&self) -> Result<BTreeMap<AccountKey, String>> {
        let labels = self.labels()?;
        let mut stmt = self.conn.prepare(
            "SELECT account, org_name FROM logins
             WHERE account IS NOT NULL AND org_name IS NOT NULL ORDER BY last_seen",
        )?;
        let orgs: BTreeMap<String, String> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut names = BTreeMap::new();
        for k in self.known_accounts()? {
            let mut parts = k.splitn(3, ':');
            let vendor = parts.next().unwrap_or("");
            let id: String = shown_id(parts.next().unwrap_or(""))
                .chars()
                .take(SHORT_ID)
                .collect();
            let group = match orgs.get(&k).map(|o| o.trim()) {
                // A personal organization is named after its owner's email.
                Some(o) if o.contains('@') => "Personal",
                Some(o) if !o.is_empty() => o,
                _ => vendor,
            };
            names.insert(k.clone(), format!("{group} · {id}"));
        }
        names.extend(labels.clone());
        // A default that isn't the only one of its name says more of its key.
        let mut count: BTreeMap<String, usize> = BTreeMap::new();
        for n in names.values() {
            *count.entry(n.to_lowercase()).or_default() += 1;
        }
        for (k, n) in names.iter_mut() {
            if count[&n.to_lowercase()] > 1 && !labels.contains_key(k) {
                *n = account_name(k, &BTreeMap::new());
            }
        }
        Ok(names)
    }

    /// Don't show this suggestion again unless its facts change (its id does).
    pub fn dismiss(&self, suggestion: &str, now: DateTime<Utc>) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO dismissed(suggestion, at) VALUES (?1, ?2)",
            params![suggestion, now.to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn dismissed(&self) -> Result<BTreeSet<String>> {
        let mut stmt = self.conn.prepare("SELECT suggestion FROM dismissed")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What the person said about each organization: true when they alone run it.
    pub fn org_answers(&self) -> Result<BTreeMap<String, bool>> {
        let mut stmt = self.conn.prepare("SELECT org, yours FROM orgs")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// One answer holds for every account of the same organization.
    pub fn set_yours(&self, account: &str, yours: bool) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO orgs(org, yours) VALUES(?1, ?2)",
            params![org_of(account), yours],
        )?;
        Ok(())
    }

    /// Leave an account out of every list and of names that fit several, once
    /// it is signed in nowhere. Its history stays, and it is back as soon as it
    /// is signed in somewhere again.
    pub fn forget_account(&self, account: &str, now: DateTime<Utc>) -> Result<()> {
        if let Some(homes) = self.signed_in_at()?.get(account) {
            bail!(
                "{} is signed in at {}: sign out there, or unfollow that home, first",
                account_name(account, &self.names()?),
                homes.join(", ")
            );
        }
        self.conn.execute(
            "INSERT OR REPLACE INTO forgotten(account, at) VALUES (?1, ?2)",
            params![account, ts(now)],
        )?;
        Ok(())
    }

    pub fn forgotten(&self) -> Result<BTreeSet<AccountKey>> {
        let mut stmt = self.conn.prepare("SELECT account FROM forgotten")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// How `fleet pick` may use each account: "ok" (default), "ask" or "never".
    pub fn policies(&self) -> Result<BTreeMap<AccountKey, String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT account, policy FROM account_policies")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_policy(&self, account: &str, policy: &str) -> Result<()> {
        match policy {
            "ok" => {
                self.conn.execute(
                    "DELETE FROM account_policies WHERE account=?1",
                    params![account],
                )?;
            }
            "ask" | "never" => {
                self.conn.execute(
                    "INSERT INTO account_policies(account, policy) VALUES(?1, ?2)
                     ON CONFLICT(account) DO UPDATE SET policy=excluded.policy",
                    params![account, policy],
                )?;
            }
            other => bail!("unknown policy '{other}' (use ok, ask or never)"),
        }
        Ok(())
    }

    /// Name an account. Labels are unique; an account has one label.
    pub fn set_label(&self, account: &str, label: &str) -> Result<()> {
        let label = label.trim();
        if label.is_empty() {
            bail!("a label can't be empty");
        }
        if let Some(other) = self
            .conn
            .query_row(
                "SELECT account FROM labels WHERE lower(label)=lower(?1) AND account<>?2",
                params![label, account],
                |r| r.get::<_, String>(0),
            )
            .optional()?
        {
            bail!(
                "another account is already called '{label}' ({})",
                account_name(&other, &BTreeMap::new())
            );
        }
        self.conn.execute(
            "INSERT INTO labels(account, label) VALUES (?1,?2)
             ON CONFLICT(account) DO UPDATE SET label=excluded.label",
            params![account, label],
        )?;
        Ok(())
    }

    /// Account keys Fleet knows: from logins, requests and limits.
    pub fn known_accounts(&self) -> Result<BTreeSet<AccountKey>> {
        let mut out = BTreeSet::new();
        for sql in [
            "SELECT DISTINCT account FROM logins WHERE account IS NOT NULL",
            // Hops through the index one account at a time: a plain DISTINCT
            // reads every request, which took most of a second.
            "WITH RECURSIVE a(x) AS (
               SELECT MIN(account) FROM requests WHERE account IS NOT NULL
               UNION ALL
               SELECT (SELECT MIN(account) FROM requests WHERE account > a.x) FROM a WHERE a.x IS NOT NULL
             ) SELECT x FROM a WHERE x IS NOT NULL",
            // The same for limits. The index is named because SQLite would pick
            // `events_kind_home` and read every limit ever recorded: a tenth of a
            // second each time, and one command asks for the names dozens of times.
            "WITH RECURSIVE a(x) AS (
               SELECT MIN(json_extract(data,'$.data.account'))
                 FROM events INDEXED BY events_limit_account
                 WHERE kind='limit' AND json_extract(data,'$.data.account') IS NOT NULL
               UNION ALL
               SELECT (SELECT MIN(json_extract(data,'$.data.account'))
                 FROM events INDEXED BY events_limit_account
                 WHERE kind='limit' AND json_extract(data,'$.data.account') > a.x)
               FROM a WHERE a.x IS NOT NULL
             ) SELECT x FROM a WHERE x IS NOT NULL",
        ] {
            let mut stmt = self.conn.prepare(sql)?;
            for a in stmt.query_map([], |r| r.get::<_, String>(0))? {
                out.insert(a?);
            }
        }
        Ok(out)
    }

    /// The sessions used last, newest first: (agent, session id, home id). Reads
    /// only as far back as it has to, so it is quick enough for a key press.
    pub fn latest_sessions(&self, limit: usize) -> Result<Vec<(String, String, String)>> {
        const LOOK_BACK: usize = 50_000;
        let mut stmt = self.conn.prepare(
            "SELECT agent, session_id, home_id FROM requests
             WHERE is_subagent=0 AND session_id IS NOT NULL ORDER BY ts DESC",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
        let mut out: Vec<(String, String, String)> = Vec::new();
        for row in rows.take(LOOK_BACK) {
            let (agent, id, home) = row?;
            if seen.insert((String::clone(&agent), String::clone(&id))) {
                out.push((agent, id, home));
            }
            if out.len() == limit {
                break;
            }
        }
        Ok(out)
    }

    /// An account from the name Fleet shows for it, its id (see [`id_fits`]),
    /// or a home (that home's current account). A name wins; otherwise ids and
    /// homes are pooled, and more than one is an error naming each, never a
    /// guess.
    pub fn resolve_account(&self, reference: &str) -> Result<AccountKey> {
        let r = reference.trim();
        if r.is_empty() {
            bail!("empty account reference");
        }
        if let Some(k) = self.account_named(r)? {
            return Ok(k);
        }
        let labels = self.names()?;
        let mut hits: BTreeSet<AccountKey> = self
            .known_accounts()?
            .into_iter()
            .filter(|k| id_fits(k, r))
            .collect();
        // A forgotten account answers to its own name only.
        let forgotten = self.forgotten()?;
        hits.retain(|k| !forgotten.contains(k));
        for h in self.homes_named(r)? {
            if let Some(a) = self.current_login(&h.id)?.and_then(|l| l.account) {
                hits.insert(a);
            }
        }
        match hits.len() {
            1 => Ok(hits.into_iter().next().unwrap_or_default()),
            0 => {
                let folders = self.home_records(None)?;
                let known = labels.values().chain(folders.iter().map(|h| &h.label));
                let hint = did_you_mean(r, known);
                bail!("no account matches '{reference}'{hint} (see: fleet accounts)")
            }
            _ => {
                let at = self.signed_in_at()?;
                let each: Vec<String> = hits
                    .iter()
                    .map(|k| {
                        let name = account_name(k, &labels);
                        match at.get(k) {
                            Some(homes) => format!("  {name}  (signed in: {})", homes.join(", ")),
                            None => format!("  {name}  (signed in nowhere)"),
                        }
                    })
                    .collect();
                bail!(
                    "'{reference}' fits more than one account:\n{}\n\
                     Give one of these names, or name an account yourself: \
                     fleet accounts label <account> <name>",
                    each.join("\n")
                )
            }
        }
    }

    /// The followed homes each account is signed in to now, by folder name.
    fn signed_in_at(&self) -> Result<BTreeMap<AccountKey, Vec<String>>> {
        let followed: BTreeMap<String, String> = self
            .home_records(Some(HomeStatus::Followed))?
            .into_iter()
            .map(|h| (h.id, h.label))
            .collect();
        let mut at: BTreeMap<AccountKey, Vec<String>> = BTreeMap::new();
        for i in self.current_logins()?.into_values() {
            if let (Some(a), Some(home)) = (i.account, followed.get(&i.home_id)) {
                at.entry(a).or_default().push(home.clone());
            }
        }
        Ok(at)
    }

    // ------------------------------------------------------------ requests

    /// Store one request. Deduplicated on `(agent, request_id)`: the copy with
    /// more output tokens fills the row, the first home wins, and a stamped
    /// owner is never replaced. An `Unknown` request gets the account of its
    /// home's login interval containing `ts` (graded `Timeline`), or stays
    /// `Unknown` when `ts` precedes the home's first observed login (M3).
    /// Returns true when the table changed.
    pub fn record_request(&self, r: &RequestRecord) -> Result<bool> {
        let mut r = r.clone();
        if r.attribution == Attribution::Elsewhere {
            r.account = None;
        } else if r.attribution != Attribution::Stamped || r.account.is_none() {
            r.account = None;
            r.attribution = Attribution::Unknown;
            if let Some(t) = r.ts {
                if let Some(Some(a)) = self.login_at(&r.home_id, t)? {
                    r.account = Some(a);
                    r.attribution = Attribution::Timeline;
                }
            }
        }
        let attr = enum_str(&r.attribution);
        let old: Option<(i64, String)> = self
            .conn
            .prepare_cached(
                "SELECT output_tokens, attribution FROM requests WHERE agent=?1 AND request_id=?2",
            )?
            .query_row(params![r.agent, r.request_id], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?;
        let n = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
        let Some((old_out, old_attr)) = old else {
            self.conn
                .prepare_cached(
                    "INSERT INTO requests(agent, request_id, home_id, session_id, ts, account, attribution,
                       provider, credential, model, project, git_branch, is_subagent, input_tokens,
                       output_tokens, cache_read_tokens, cache_write_5m_tokens, cache_write_1h_tokens,
                       thinking_tokens, speed, inference_geo, effort)
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22)",
                )?
                .execute(params![
                    r.agent,
                    r.request_id,
                    r.home_id,
                    r.session_id,
                    r.ts.map(ts),
                    r.account,
                    attr,
                    r.provider,
                    r.credential,
                    r.model,
                    r.project,
                    r.git_branch,
                    r.is_subagent,
                    n(r.input_tokens),
                    n(r.output_tokens),
                    n(r.cache_read_tokens),
                    n(r.cache_write_5m_tokens),
                    n(r.cache_write_1h_tokens),
                    r.thinking_tokens.map(n),
                    r.speed,
                    r.inference_geo,
                    r.effort,
                ])?;
            return Ok(true);
        };
        let mut changed = false;
        if n(r.output_tokens) > old_out {
            self.conn.execute(
                "UPDATE requests SET ts=COALESCE(?3, ts), model=COALESCE(?4, model),
                   input_tokens=?5, output_tokens=?6, cache_read_tokens=?7,
                   cache_write_5m_tokens=?8, cache_write_1h_tokens=?9, thinking_tokens=?10,
                   speed=?11, inference_geo=?12, effort=?13
                 WHERE agent=?1 AND request_id=?2",
                params![
                    r.agent,
                    r.request_id,
                    r.ts.map(ts),
                    r.model,
                    n(r.input_tokens),
                    n(r.output_tokens),
                    n(r.cache_read_tokens),
                    n(r.cache_write_5m_tokens),
                    n(r.cache_write_1h_tokens),
                    r.thinking_tokens.map(n),
                    r.speed,
                    r.inference_geo,
                    r.effort,
                ],
            )?;
            changed = true;
        }
        if r.attribution == Attribution::Stamped && old_attr != "stamped" {
            self.conn.execute(
                "UPDATE requests SET account=?3, attribution='stamped', provider=?4, credential=?5
                 WHERE agent=?1 AND request_id=?2",
                params![r.agent, r.request_id, r.account, r.provider, r.credential],
            )?;
            changed = true;
        }
        Ok(changed)
    }

    pub fn request_count(&self) -> Result<u64> {
        Ok(self
            .conn
            .query_row("SELECT COUNT(*) FROM requests", [], |r| r.get::<_, i64>(0))?
            as u64)
    }

    /// A stored request, for tests and diagnostics.
    pub fn request(&self, agent: &str, request_id: &str) -> Result<Option<RequestRecord>> {
        Ok(self
            .conn
            .query_row(
                "SELECT home_id, session_id, ts, account, attribution, provider, credential, model,
                        project, input_tokens, output_tokens
                 FROM requests WHERE agent=?1 AND request_id=?2",
                params![agent, request_id],
                |r| {
                    Ok(RequestRecord {
                        agent: agent.into(),
                        request_id: request_id.into(),
                        home_id: r.get(0)?,
                        session_id: r.get(1)?,
                        ts: r.get::<_, Option<String>>(2)?.map(|s| parse_ts(&s)),
                        account: r.get(3)?,
                        attribution: enum_parse(&r.get::<_, String>(4)?).unwrap_or_default(),
                        provider: r.get(5)?,
                        credential: r.get(6)?,
                        model: r.get(7)?,
                        project: r.get(8)?,
                        input_tokens: r.get::<_, i64>(9)? as u64,
                        output_tokens: r.get::<_, i64>(10)? as u64,
                        ..Default::default()
                    })
                },
            )
            .optional()?)
    }

    /// Time of the home's newest recorded request.
    pub fn home_last_activity(&self, home_id: &str) -> Result<Option<DateTime<Utc>>> {
        let s: Option<String> = self.conn.query_row(
            "SELECT MAX(ts) FROM requests WHERE home_id=?1",
            params![home_id],
            |r| r.get(0),
        )?;
        Ok(s.map(|s| parse_ts(&s)))
    }

    // ------------------------------------------------------------ limits

    /// Newest `observed_at` among stored limits of an account.
    pub fn newest_limit_observed(&self, account: &str) -> Result<Option<DateTime<Utc>>> {
        let s: Option<String> = self
            .conn
            .query_row(
                "SELECT json_extract(data,'$.data.observed_at') AS o FROM events
                 WHERE kind='limit' AND json_extract(data,'$.data.account')=?1
                 ORDER BY julianday(o) DESC LIMIT 1",
                params![account],
                |r| r.get(0),
            )
            .optional()?;
        Ok(s.map(|s| parse_ts(&s)))
    }

    /// Per account, the newest observation of each (normalized kind, scope).
    /// Jumps from limit to limit in an index that has the newest reading of each
    /// first: Fleet keeps every reading, so going through them all took longer
    /// by the day.
    fn latest_limits(&self) -> Result<Vec<LimitWindow>> {
        let first_after = |limit: &str| {
            format!(
                "(SELECT id FROM events INDEXED BY events_limit_newest
                  WHERE kind='limit' AND {LIMIT_OF} > {limit}
                  ORDER BY {LIMIT_OF}, {LIMIT_AT} DESC, id DESC LIMIT 1)"
            )
        };
        let mut stmt = self.conn.prepare(&format!(
            "WITH RECURSIVE newest(id) AS (
               SELECT {}
               UNION ALL
               SELECT {} FROM newest WHERE newest.id IS NOT NULL
             ) SELECT data FROM newest JOIN events USING (id)",
            first_after("''"),
            first_after(&format!(
                "(SELECT {LIMIT_OF} FROM events WHERE id=newest.id)"
            )),
        ))?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for d in rows {
            if let Event::Limit(l) = serde_json::from_str(&d?)? {
                out.push(l);
            }
        }
        Ok(out)
    }

    // ------------------------------------------------------------ projections

    /// The home an account was last seen signed in at, and when.
    pub fn last_signed_in(&self, account: &str) -> Result<Option<(String, DateTime<Utc>)>> {
        Ok(self
            .all_intervals()?
            .into_iter()
            .filter(|i| i.account.as_deref() == Some(account))
            .max_by_key(|i| i.last_seen)
            .map(|i| (i.home_id, i.last_seen)))
    }

    fn all_intervals(&self) -> Result<Vec<LoginInterval>> {
        self.all_intervals_named(&self.names()?)
    }

    fn all_intervals_named(
        &self,
        labels: &BTreeMap<AccountKey, String>,
    ) -> Result<Vec<LoginInterval>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {} FROM logins ORDER BY first_seen, id",
            Self::INTERVAL_COLS
        ))?;
        let rows = stmt.query_map([], |r| Self::interval_from_row(r, labels))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Latest interval per home.
    fn current_logins(&self) -> Result<BTreeMap<String, LoginInterval>> {
        let mut out = BTreeMap::new();
        for i in self.all_intervals()? {
            out.insert(i.home_id.clone(), i); // ascending: the last one wins
        }
        Ok(out)
    }

    /// Accounts with their current homes and the freshest limits across all
    /// observations of each (M1). A window whose reset time has passed is
    /// reported as 0 % with `reset_passed`.
    pub fn accounts(&self, now: DateTime<Utc>) -> Result<Vec<AccountView>> {
        let labels = self.labels()?;
        let names = self.names()?;
        let answers = self.org_answers()?;
        let homes: BTreeMap<String, HomeRecord> = self
            .home_records(None)?
            .into_iter()
            .map(|h| (h.id.clone(), h))
            .collect();
        let intervals = self.all_intervals_named(&names)?;
        // Latest interval per home, from the same rows (ascending: the last wins).
        let current: BTreeMap<String, LoginInterval> = intervals
            .iter()
            .map(|i| (i.home_id.clone(), i.clone()))
            .collect();

        let mut views: BTreeMap<AccountKey, AccountView> = BTreeMap::new();
        let mut seen_homes: BTreeMap<AccountKey, BTreeSet<String>> = BTreeMap::new();
        let blank = |k: &AccountKey| AccountView {
            account: k.clone(),
            label: labels.get(k).cloned(),
            name: account_name(k, &names),
            vendor: vendor_of(k).to_string(),
            agent: None,
            plan: None,
            org_name: None,
            yours: answers.get(org_of(k)).copied(),
            email: None,
            homes_now: vec![],
            homes_seen: 0,
            limits: vec![],
            last_activity: None,
        };
        for k in self.known_accounts()? {
            views.insert(k.clone(), blank(&k));
        }
        for i in &intervals {
            let Some(a) = &i.account else { continue };
            seen_homes
                .entry(a.clone())
                .or_default()
                .insert(i.home_id.clone());
            if let Some(v) = views.get_mut(a) {
                // Ascending order: later observations override earlier ones.
                v.plan = i.plan.clone().or(v.plan.take());
                v.org_name = i.org_name.clone().or(v.org_name.take());
                v.email = i.email.clone().or(v.email.take());
            }
        }
        {
            let mut stmt = self.conn.prepare(
                "SELECT account, home_id, MAX(ts) FROM requests WHERE account IS NOT NULL GROUP BY account, home_id",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            })?;
            for row in rows {
                let (a, h, t) = row?;
                seen_homes.entry(a.clone()).or_default().insert(h);
                if let (Some(v), Some(t)) = (views.get_mut(&a), t) {
                    let t = parse_ts(&t);
                    v.last_activity = v.last_activity.max(Some(t));
                }
            }
        }
        for (h, i) in &current {
            let followed = homes
                .get(h)
                .is_some_and(|r| r.status == HomeStatus::Followed);
            if let (Some(a), true) = (&i.account, followed) {
                if let (Some(v), Some(r)) = (views.get_mut(a), homes.get(h)) {
                    v.homes_now.push(HomeRef {
                        id: r.id.clone(),
                        label: r.label.clone(),
                        machine: None,
                    });
                }
            }
        }
        for (a, hs) in seen_homes {
            if let Some(v) = views.get_mut(&a) {
                v.agent = hs
                    .iter()
                    .find_map(|h| homes.get(h))
                    .map(|h| h.agent.clone());
                v.homes_seen = hs.len();
            }
        }
        for l in self.latest_limits()? {
            let Some(a) = l.account.clone() else { continue };
            let Some(v) = views.get_mut(&a) else { continue };
            let mut w = l;
            let reset_passed = w.resets_at.is_some_and(|r| r < now);
            if reset_passed {
                w.percent = Some(0.0);
            }
            let age_secs = (now - w.observed_at).num_seconds().max(0);
            v.limits.push(LimitView {
                name: w.name(),
                window: w,
                reset_passed,
                age_secs,
            });
        }
        let forgotten = self.forgotten()?;
        let mut out: Vec<AccountView> = views
            .into_values()
            .filter(|v| !forgotten.contains(&v.account) || !v.homes_now.is_empty())
            .collect();
        for v in &mut out {
            v.limits
                .sort_by_key(|l| (limit_key(&l.window), l.window.scope.clone()));
        }
        out.sort_by(|a, b| a.name.cmp(&b.name).then(a.account.cmp(&b.account)));
        Ok(out)
    }

    /// Every home with its current login, the accounts seen there and how
    /// many times its login changed.
    pub fn homes(&self) -> Result<Vec<HomeView>> {
        let labels = self.names()?;
        let intervals = self.all_intervals()?;
        let mut counts: BTreeMap<(String, String), u64> = BTreeMap::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT home_id, account, COUNT(*) FROM requests WHERE account IS NOT NULL GROUP BY home_id, account",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })?;
            for row in rows {
                let (h, a, n) = row?;
                counts.insert((h, a), n as u64);
            }
        }
        let mut out = Vec::new();
        for home in self.home_records(None)? {
            let mine: Vec<&LoginInterval> =
                intervals.iter().filter(|i| i.home_id == home.id).collect();
            let signed_in: BTreeSet<&String> =
                mine.iter().filter_map(|i| i.account.as_ref()).collect();
            let mut accounts: BTreeSet<&String> = signed_in.clone();
            accounts.extend(counts.keys().filter(|(h, _)| *h == home.id).map(|(_, a)| a));
            let accounts_seen = accounts
                .into_iter()
                .map(|a| AccountSeen {
                    account: a.clone(),
                    name: account_name(a, &labels),
                    requests: counts
                        .get(&(home.id.clone(), a.clone()))
                        .copied()
                        .unwrap_or(0),
                    signed_in: signed_in.contains(a),
                })
                .collect();
            let current = mine.last().map(|i| CurrentLogin {
                account: i.account.clone(),
                account_name: i.account.as_ref().map(|a| account_name(a, &labels)),
                auth: i.auth,
                provider: i.provider.clone(),
                plan: i.plan.clone(),
                org_name: i.org_name.clone(),
                email: i.email.clone(),
                since: i.first_seen,
                last_seen: i.last_seen,
            });
            out.push(HomeView {
                machine: None,
                login_changes: mine.len().saturating_sub(1),
                problem: self.home_problem(&home.id)?,
                home,
                current,
                accounts_seen,
            });
        }
        Ok(out)
    }

    /// Sessions of followed homes from each home's newest snapshot, with the
    /// account of the session's latest stamped request, else the home's login.
    pub fn sessions(&self, alive_only: bool, waiting_only: bool) -> Result<Vec<SessionView>> {
        let labels = self.names()?;
        let followed: BTreeSet<String> = self
            .home_records(Some(HomeStatus::Followed))?
            .into_iter()
            .map(|h| h.id)
            .collect();
        let current = self.current_logins()?;
        let home = dirs::home_dir();
        let mut looked: BTreeMap<PathBuf, Option<Project>> = BTreeMap::new();
        let mut stamped = self.conn.prepare(
            "SELECT account FROM requests WHERE agent=?1 AND session_id=?2
               AND attribution='stamped' AND account IS NOT NULL ORDER BY ts DESC LIMIT 1",
        )?;
        let mut via = self.conn.prepare(
            "SELECT CASE WHEN attribution='elsewhere' THEN COALESCE(provider,'another backend') END
             FROM requests WHERE agent=?1 AND session_id=?2 ORDER BY ts DESC LIMIT 1",
        )?;
        let mut out = Vec::new();
        let mut stmt = self.conn.prepare(
            "SELECT home_id, data FROM events WHERE id IN (SELECT MAX(id) FROM events WHERE kind=?1 GROUP BY home_id)",
        )?;
        let rows = stmt.query_map(params![SESSION_SNAPSHOT], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (home_id, data) = row?;
            if !followed.contains(&home_id) {
                continue;
            }
            let list: Vec<Session> = serde_json::from_str(&data)?;
            for s in list {
                if (alive_only && !s.alive) || (waiting_only && s.status != SessionStatus::Waiting)
                {
                    continue;
                }
                let by_stamp: Option<String> = stamped
                    .query_row(params![s.agent, s.session_id], |r| r.get(0))
                    .optional()?;
                let elsewhere: Option<String> = via
                    .query_row(params![s.agent, s.session_id], |r| r.get(0))
                    .optional()?
                    .flatten();
                let (account, source) = match by_stamp {
                    _ if elsewhere.is_some() => (None, Some("elsewhere")),
                    Some(a) => (Some(a), Some("stamped")),
                    None => match current.get(&home_id).and_then(|i| i.account.clone()) {
                        Some(a) => (Some(a), Some("login")),
                        None => (None, None),
                    },
                };
                let project = s.cwd.clone().and_then(|d| {
                    let seen = looked.entry(d.clone());
                    seen.or_insert_with(|| Some(look(&d, home.as_deref())?.0))
                        .clone()
                });
                out.push(SessionView {
                    project,
                    pane: None,
                    context_tokens: None,
                    machine: None,
                    as_of: None,
                    limit_name: s.limit_kind.as_deref().map(crate::model::window_name),
                    account_name: account
                        .as_ref()
                        .map(|a| account_name(a, &labels))
                        .or(elsewhere.map(|p| format!("via {p}"))),
                    account,
                    account_source: source.map(str::to_owned),
                    session: s,
                });
            }
        }
        out.sort_by(|a, b| {
            (&a.session.home_id, &a.session.session_id)
                .cmp(&(&b.session.home_id, &b.session.session_id))
        });
        Ok(out)
    }

    /// Token sums per group for requests at or after `since`, with the
    /// attribution grade counts of each row (M3).
    /// How much context a conversation's latest main-thread request carried
    /// (input + cache reads + cache writes): what the next request re-sends.
    pub fn session_context_tokens(&self, agent: &str, session_id: &str) -> Result<Option<i64>> {
        Ok(self
            .conn
            .query_row(
                "SELECT input_tokens + cache_read_tokens + cache_write_5m_tokens + cache_write_1h_tokens
                 FROM requests WHERE agent=?1 AND session_id=?2 AND is_subagent=0
                 ORDER BY ts DESC LIMIT 1",
                params![agent, session_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// The projects' folders on this computer that agents have worked in since
    /// `since`, and still exist; last used first.
    pub fn checkouts(&self, since: DateTime<Utc>) -> Result<Vec<Checkout>> {
        let mut stmt = self.conn.prepare(
            "SELECT project, agent, MAX(ts) t FROM requests
             WHERE ts >= ?1 AND project IS NOT NULL GROUP BY project, agent ORDER BY t DESC",
        )?;
        let since = since.to_rfc3339_opts(SecondsFormat::Millis, true);
        let rows = stmt.query_map([since], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut used: Vec<(PathBuf, String, DateTime<Utc>)> = vec![];
        for row in rows {
            let (folder, agent, ts) = row?;
            if let Ok(t) = ts.parse() {
                used.push((folder.into(), agent, t));
            }
        }
        // A session's folder counts from its start: its first reply may be to come.
        for s in self.sessions(true, false)? {
            let at = s.session.started_at.or(s.session.status_updated_at);
            if let Some(d) = s.session.cwd {
                used.push((d, s.session.agent, at.unwrap_or_else(Utc::now)));
            }
        }
        used.sort_by_key(|(_, _, t)| std::cmp::Reverse(*t));
        let home = dirs::home_dir();
        let mut out: Vec<Checkout> = vec![];
        for (folder, agent, last_used) in used {
            let Some((project, top, branch)) = look(&folder, home.as_deref()) else {
                continue;
            };
            let folder = top.to_string_lossy().into_owned();
            if out.iter().all(|c| c.folder != folder) {
                out.push(Checkout {
                    project,
                    folder,
                    branch,
                    agent,
                    last_used,
                });
            }
        }
        Ok(out)
    }

    /// Most recently active conversations (main threads only), newest first.
    pub fn conversations(
        &self,
        since: Option<DateTime<Utc>>,
        limit: usize,
    ) -> Result<Vec<Conversation>> {
        let labels = self.names()?;
        let homes: BTreeMap<String, String> = self
            .home_records(None)?
            .into_iter()
            .map(|h| (h.id, h.label))
            .collect();
        let alive: BTreeSet<(String, String)> = self
            .sessions(true, false)?
            .into_iter()
            .map(|s| (s.session.agent, s.session.session_id))
            .collect();
        let latest = |col: &str, extra: &str| {
            format!(
                "(SELECT {col} FROM requests r2 WHERE r2.agent=r.agent AND r2.session_id=r.session_id \
                 {extra} ORDER BY r2.ts DESC LIMIT 1)"
            )
        };
        let sql = format!(
            // Find the newest first: the details are looked up for those only.
            "SELECT agent, session_id, t0, t1, n, tokens, {}, {}, {}, {}, {}
             FROM (SELECT agent, session_id, MIN(ts) t0, MAX(ts) t1, COUNT(*) n,
                          COALESCE(SUM(output_tokens),0) tokens
                   FROM requests WHERE is_subagent=0 AND (?1 IS NULL OR ts >= ?1)
                   GROUP BY agent, session_id ORDER BY t1 DESC LIMIT ?2) r
             ORDER BY t1 DESC",
            latest("home_id", ""),
            latest("project", "AND r2.project IS NOT NULL"),
            latest("git_branch", "AND r2.git_branch IS NOT NULL"),
            latest("account", "AND r2.account IS NOT NULL"),
            latest(
                "CASE WHEN attribution='elsewhere' THEN COALESCE(provider,'another backend') END",
                ""
            ),
        );
        let since = since.map(|t| t.to_rfc3339_opts(SecondsFormat::Millis, true));
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![since, limit as i64], |r| {
            Ok(Conversation {
                machine: None,
                agent: r.get(0)?,
                session_id: r.get(1)?,
                first_ts: r.get(2)?,
                last_ts: r.get(3)?,
                requests: r.get(4)?,
                output_tokens: r.get(5)?,
                home_id: r.get(6)?,
                project: r.get(7)?,
                git_branch: r.get(8)?,
                account: r.get(9)?,
                home_label: String::new(),
                account_name: r.get::<_, Option<String>>(10)?.map(|p| format!("via {p}")),
                title: None,
                alive: false,
            })
        })?;
        let mut out = Vec::new();
        for c in rows {
            let mut c = c?;
            c.home_label = homes.get(&c.home_id).cloned().unwrap_or_default();
            if c.account_name.is_some() {
                c.account = None; // its latest reply came from another backend
            } else {
                c.account_name = c.account.as_deref().map(|a| account_name(a, &labels));
            }
            c.alive = alive.contains(&(c.agent.clone(), c.session_id.clone()));
            out.push(c);
        }
        Ok(out)
    }

    pub fn usage(&self, since: Option<DateTime<Utc>>, by: GroupBy) -> Result<Vec<UsageRow>> {
        self.usage_of(since, by, None)
    }

    /// Usage of one agent, or of all.
    pub fn usage_of(
        &self,
        since: Option<DateTime<Utc>>,
        by: GroupBy,
        agent: Option<&str>,
    ) -> Result<Vec<UsageRow>> {
        let key = match by {
            GroupBy::Account => {
                "CASE WHEN attribution='elsewhere' THEN 'via '||COALESCE(provider,'another backend')
                 ELSE COALESCE(account,'') END"
            }
            GroupBy::Home => "home_id",
            GroupBy::Project => "COALESCE(project,'(unknown)')",
            GroupBy::Model => "COALESCE(model,'(unknown)')",
            GroupBy::Day => "COALESCE(substr(ts,1,10),'(unknown)')",
            GroupBy::Session => "session_id",
            GroupBy::Provider => "COALESCE(provider,'(unknown)')",
            GroupBy::Agent => "agent",
        };
        let sum = |f: &str| format!("COALESCE(SUM({f}),0)");
        let sql = format!(
            "SELECT {key} AS k, COUNT(*), {}, {}, {}, {}, {}, {}, {}, {}, {}, {}
             FROM requests WHERE (?1 IS NULL OR ts >= ?1) AND (?2 IS NULL OR agent = ?2)
             GROUP BY k",
            sum("input_tokens"),
            sum("output_tokens"),
            sum("cache_read_tokens"),
            sum("cache_write_5m_tokens"),
            sum("cache_write_1h_tokens"),
            sum("thinking_tokens"),
            sum("attribution='stamped'"),
            sum("attribution='timeline'"),
            sum("attribution='unknown'"),
            sum("attribution='elsewhere'"),
        );
        let labels = self.names()?;
        let homes: BTreeMap<String, String> = self
            .home_records(None)?
            .into_iter()
            .map(|h| (h.id, h.label))
            .collect();
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![since.map(ts), agent], |r| {
            let n = |i: usize| r.get::<_, i64>(i).map(|v| v.max(0) as u64);
            let raw: String = r.get(0)?;
            let mut row = UsageRow {
                key: raw.clone(),
                requests: n(1)?,
                input_tokens: n(2)?,
                output_tokens: n(3)?,
                cache_read_tokens: n(4)?,
                cache_write_5m_tokens: n(5)?,
                cache_write_1h_tokens: n(6)?,
                thinking_tokens: n(7)?,
                stamped: n(8)?,
                timeline: n(9)?,
                unknown: n(10)?,
                elsewhere: n(11)?,
                ..Default::default()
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
        for row in &mut out {
            match by {
                GroupBy::Account if row.key.is_empty() => row.key = "unknown".into(),
                GroupBy::Account if row.key.starts_with("via ") => {}
                GroupBy::Account => {
                    row.account = Some(row.key.clone());
                    row.key = account_name(&row.key, &labels);
                }
                GroupBy::Home => {
                    if let Some(l) = homes.get(&row.key) {
                        row.key = l.clone();
                    }
                }
                _ => {}
            }
        }
        if by == GroupBy::Day {
            out.sort_by(|a, b| a.key.cmp(&b.key));
        } else {
            out.sort_by(|a, b| b.total_tokens.cmp(&a.total_tokens).then(a.key.cmp(&b.key)));
        }
        Ok(out)
    }

    /// Where sessions whose id starts with `prefix` live: the home that holds
    /// their requests (else the snapshot's home) and their latest stamped account.
    pub fn find_sessions(&self, prefix: &str) -> Result<Vec<SessionLocation>> {
        let like = format!(
            "{}%",
            prefix
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        );
        let mut found: BTreeMap<(String, String), String> = BTreeMap::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT agent, session_id, home_id FROM requests WHERE session_id LIKE ?1 ESCAPE '\\'
                 GROUP BY agent, session_id ORDER BY MIN(ts)",
            )?;
            for row in stmt.query_map(params![like], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })? {
                let (a, s, h) = row?;
                found.insert((a, s), h);
            }
        }
        for s in self.sessions(false, false)? {
            if s.session.session_id.starts_with(prefix) {
                found
                    .entry((s.session.agent.clone(), s.session.session_id.clone()))
                    .or_insert(s.session.home_id.clone());
            }
        }
        let mut out = Vec::new();
        for ((agent, session_id), home_id) in found {
            let account: Option<String> = self
                .conn
                .query_row(
                    "SELECT account FROM requests WHERE agent=?1 AND session_id=?2
                       AND attribution='stamped' AND account IS NOT NULL ORDER BY ts DESC LIMIT 1",
                    params![agent, session_id],
                    |r| r.get(0),
                )
                .optional()?;
            let account = match account {
                Some(a) => Some(a),
                None => self.current_login(&home_id)?.and_then(|l| l.account),
            };
            out.push(SessionLocation {
                agent,
                session_id,
                home_id,
                account,
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    fn home(id: &str, label: &str, auto: bool) -> Home {
        Home {
            agent: "a".into(),
            id: id.into(),
            label: label.into(),
            path: PathBuf::from(format!("/h/{label}")),
            layout: "t".into(),
            auto,
        }
    }

    fn obs(home: &str, account: Option<&str>, at: &str) -> LoginObservation {
        LoginObservation {
            agent: "a".into(),
            home_id: home.into(),
            auth: if account.is_some() {
                AuthKind::Subscription
            } else {
                AuthKind::None
            },
            account: account.map(Into::into),
            org_name: Some("Org".into()),
            email: Some("x@example.com".into()),
            plan: Some("pro".into()),
            provider: Some("anthropic".into()),
            login_expires_at: None,
            source: LoginSource::StateFile,
            observed_at: t(at),
        }
    }

    fn limit(
        home: &str,
        acct: Option<&str>,
        kind: &str,
        pct: f64,
        observed: &str,
        resets: Option<&str>,
    ) -> Event {
        Event::Limit(LimitWindow {
            agent: "a".into(),
            home_id: home.into(),
            account: acct.map(Into::into),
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

    fn req(home: &str, id: &str, out: u64, at: &str, stamped: Option<&str>) -> RequestRecord {
        RequestRecord {
            agent: "a".into(),
            home_id: home.into(),
            session_id: "s1".into(),
            request_id: id.into(),
            ts: Some(t(at)),
            account: stamped.map(Into::into),
            attribution: if stamped.is_some() {
                Attribution::Stamped
            } else {
                Attribution::Unknown
            },
            model: Some("m".into()),
            project: Some("proj".into()),
            input_tokens: 10,
            output_tokens: out,
            cache_read_tokens: 100,
            ..Default::default()
        }
    }

    const NOW: &str = "2026-03-01T12:00:00Z";

    #[test]
    fn conversations_newest_first_follow_the_latest_home() {
        let s = Store::open_in_memory().unwrap();
        let mut a = req("h1", "a1", 3, "2026-03-01T01:00:00Z", Some("v:A:"));
        a.session_id = "old".into();
        s.record_request(&a).unwrap();
        // "s1" starts in h1, then is continued in h2 as another account.
        s.record_request(&req("h1", "b1", 1, "2026-03-01T02:00:00Z", Some("v:A:")))
            .unwrap();
        s.record_request(&req("h2", "b2", 2, "2026-03-01T03:00:00Z", Some("v:B:")))
            .unwrap();
        let mut sub = req("h2", "b3", 50, "2026-03-01T04:00:00Z", Some("v:B:"));
        sub.is_subagent = true;
        s.record_request(&sub).unwrap();
        let list = s.conversations(None, 10).unwrap();
        assert_eq!(
            list.iter()
                .map(|c| c.session_id.as_str())
                .collect::<Vec<_>>(),
            ["s1", "old"]
        );
        let c = &list[0];
        assert_eq!(
            (c.home_id.as_str(), c.account.as_deref()),
            ("h2", Some("v:B:"))
        );
        // Subagent requests don't count as the conversation's own turns.
        assert_eq!((c.requests, c.output_tokens), (2, 3));
        assert!(!c.alive);
        let recent = s
            .conversations(Some(t("2026-03-01T01:30:00Z")), 10)
            .unwrap();
        assert_eq!(recent.len(), 1);
        assert_eq!(s.conversations(None, 1).unwrap().len(), 1);
    }

    #[test]
    fn login_timeline_extends_and_switches() {
        let s = Store::open_in_memory().unwrap();
        let now = t(NOW);
        assert!(s
            .observe_login(&obs("h1", Some("v:A:"), "2026-03-01T01:00:00Z"), now)
            .unwrap());
        assert!(!s
            .observe_login(&obs("h1", Some("v:A:"), "2026-03-01T02:00:00Z"), now)
            .unwrap());
        assert!(s
            .observe_login(&obs("h1", Some("v:B:"), "2026-03-01T03:00:00Z"), now)
            .unwrap());
        assert!(s
            .observe_login(&obs("h1", None, "2026-03-01T04:00:00Z"), now)
            .unwrap());
        let h = s.login_history("h1").unwrap();
        assert_eq!(h.len(), 3);
        assert_eq!(h[0].last_seen, t("2026-03-01T02:00:00Z"));
        assert_eq!(h[1].account.as_deref(), Some("v:B:"));
        assert_eq!(s.current_login("h1").unwrap().unwrap().account, None);
        assert_eq!(s.login_at("h1", t("2026-03-01T00:00:00Z")).unwrap(), None);
        assert_eq!(
            s.login_at("h1", t("2026-03-01T02:59:00Z")).unwrap(),
            Some(Some("v:A:".into()))
        );
    }

    #[test]
    fn attribution_follows_the_timeline_and_stamps_win() {
        let s = Store::open_in_memory().unwrap();
        let now = t(NOW);
        s.observe_login(&obs("h1", Some("v:A:"), "2026-03-01T01:00:00Z"), now)
            .unwrap();
        s.observe_login(&obs("h1", Some("v:B:"), "2026-03-01T05:00:00Z"), now)
            .unwrap();
        // Before the first observation: unknown, never the current login.
        s.record_request(&req("h1", "early", 1, "2026-02-28T00:00:00Z", None))
            .unwrap();
        s.record_request(&req("h1", "mid", 1, "2026-03-01T02:00:00Z", None))
            .unwrap();
        s.record_request(&req("h1", "late", 1, "2026-03-01T06:00:00Z", None))
            .unwrap();
        s.record_request(&req("h1", "stamp", 1, "2026-03-01T06:00:00Z", Some("v:C:")))
            .unwrap();
        let get = |id: &str| s.request("a", id).unwrap().unwrap();
        assert_eq!(
            (get("early").account, get("early").attribution),
            (None, Attribution::Unknown)
        );
        assert_eq!(get("mid").account.as_deref(), Some("v:A:"));
        assert_eq!(get("mid").attribution, Attribution::Timeline);
        assert_eq!(get("late").account.as_deref(), Some("v:B:"));
        assert_eq!(get("stamp").account.as_deref(), Some("v:C:"));
        assert_eq!(get("stamp").attribution, Attribution::Stamped);
    }

    #[test]
    fn copies_dedupe_across_homes() {
        let s = Store::open_in_memory().unwrap();
        s.observe_login(&obs("h1", Some("v:A:"), "2026-03-01T01:00:00Z"), t(NOW))
            .unwrap();
        assert!(s
            .record_request(&req("h1", "r1", 5, "2026-03-01T02:00:00Z", None))
            .unwrap());
        // Copy in another home with more output: counts once, first home wins.
        assert!(s
            .record_request(&req("h2", "r1", 50, "2026-03-01T02:00:00Z", None))
            .unwrap());
        assert!(!s
            .record_request(&req("h2", "r1", 20, "2026-03-01T02:00:00Z", None))
            .unwrap());
        assert_eq!(s.request_count().unwrap(), 1);
        let r = s.request("a", "r1").unwrap().unwrap();
        assert_eq!((r.home_id.as_str(), r.output_tokens), ("h1", 50));
        // A stamped copy upgrades a timeline row, but never the other way.
        assert!(s
            .record_request(&req("h2", "r1", 1, "2026-03-01T02:00:00Z", Some("v:Z:")))
            .unwrap());
        assert!(!s
            .record_request(&req("h1", "r1", 1, "2026-03-01T02:00:00Z", None))
            .unwrap());
        let r = s.request("a", "r1").unwrap().unwrap();
        assert_eq!(
            (r.account.as_deref(), r.attribution),
            (Some("v:Z:"), Attribution::Stamped)
        );
        let rows = s.usage(None, GroupBy::Account).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].requests, rows[0].stamped, rows[0].timeline),
            (1, 1, 0)
        );
    }

    #[test]
    fn another_backends_requests_are_never_put_on_the_homes_account() {
        let s = Store::open_in_memory().unwrap();
        let now = t(NOW);
        s.upsert_home(&home("h1", "one", true), now).unwrap();
        s.observe_login(&obs("h1", Some("v:A:"), "2026-03-01T01:00:00Z"), now)
            .unwrap();
        let mut r = req("h1", "r1", 1, "2026-03-01T02:00:00Z", None);
        r.attribution = Attribution::Elsewhere;
        r.provider = Some("router".into());
        s.record_request(&r).unwrap();
        let rows = s.usage(None, GroupBy::Account).unwrap();
        assert_eq!((rows[0].key.as_str(), rows[0].elsewhere), ("via router", 1));
        assert!(rows[0].account.is_none() && rows[0].unknown == 0);
        let c = s.conversations(None, 5).unwrap().remove(0);
        assert_eq!(c.account, None);
        assert_eq!(c.account_name.as_deref(), Some("via router"));
    }

    #[test]
    fn known_accounts_are_those_of_logins_requests_and_limits() {
        let s = Store::open_in_memory().unwrap();
        let now = t(NOW);
        assert!(s.known_accounts().unwrap().is_empty());
        s.observe_login(&obs("h1", Some("v:login:"), "2026-03-01T00:00:00Z"), now)
            .unwrap();
        for (id, account) in [("r1", Some("v:request:")), ("r2", None)] {
            let r = req("h1", id, 1, "2026-03-01T01:00:00Z", account);
            s.append(&Event::Request(r), now).unwrap();
        }
        for (account, at) in [
            (Some("v:limit2:"), "2026-03-01T01:00:00Z"),
            (Some("v:limit1:"), "2026-03-01T02:00:00Z"),
            (Some("v:limit1:"), "2026-03-01T03:00:00Z"),
            (Some("v:login:"), "2026-03-01T04:00:00Z"),
            (None, "2026-03-01T05:00:00Z"),
        ] {
            s.append(&limit("h1", account, "five_hour", 1.0, at, None), now)
                .unwrap();
        }
        assert_eq!(
            s.known_accounts().unwrap().into_iter().collect::<Vec<_>>(),
            ["v:limit1:", "v:limit2:", "v:login:", "v:request:"]
        );
    }

    #[test]
    fn the_newest_reading_of_each_limit_counts() {
        let s = Store::open_in_memory().unwrap();
        let now = t(NOW);
        assert!(s.latest_limits().unwrap().is_empty());
        let (a, b) = (Some("v:A:"), Some("v:B:"));
        use LimitKind::{Other, Rolling, Weekly};
        for (account, kind, native, scope, percent, at) in [
            (a, Rolling, "five_hour", None, 1.0, "2026-03-01T09:00:00Z"),
            // Newer, but recorded first: when it was observed decides, not the order.
            (a, Rolling, "session", None, 2.0, "2026-03-01T11:00:00.5Z"),
            (a, Rolling, "five_hour", None, 3.0, "2026-03-01T11:00:00Z"),
            // A model's own week is another limit than the week.
            (a, Weekly, "week", None, 4.0, "2026-03-01T08:00:00Z"),
            (a, Weekly, "week", Some("opus"), 5.0, "2026-03-01T07:00:00Z"),
            // Of two unknown kinds, each is its own.
            (a, Other, "x", None, 6.0, "2026-03-01T07:00:00Z"),
            (a, Other, "y", None, 7.0, "2026-03-01T07:00:00Z"),
            // Read twice at the same moment: the later record.
            (b, Rolling, "session", None, 8.0, "2026-03-01T10:00:00Z"),
            (b, Rolling, "session", None, 9.0, "2026-03-01T10:00:00Z"),
            (None, Rolling, "session", None, 99.0, "2026-03-01T11:30:00Z"),
        ] {
            let Event::Limit(l) = limit("h1", account, native, percent, at, None) else {
                unreachable!()
            };
            let l = LimitWindow {
                kind,
                scope: scope.map(Into::into),
                ..l
            };
            s.append(&Event::Limit(l), now).unwrap();
        }
        let mut got: Vec<f64> = s
            .latest_limits()
            .unwrap()
            .iter()
            .filter_map(|l| l.percent)
            .collect();
        got.sort_by(f64::total_cmp);
        assert_eq!(got, [2.0, 4.0, 5.0, 6.0, 7.0, 9.0]);
    }

    #[test]
    fn accounts_take_the_freshest_limit_across_homes() {
        let s = Store::open_in_memory().unwrap();
        let now = t(NOW);
        for (id, l) in [("h1", "one"), ("h2", "two"), ("h3", "solo")] {
            s.upsert_home(&home(id, l, true), now).unwrap();
        }
        s.observe_login(&obs("h1", Some("v:A:"), "2026-03-01T00:00:00Z"), now)
            .unwrap();
        s.observe_login(&obs("h2", Some("v:A:"), "2026-03-01T00:00:00Z"), now)
            .unwrap();
        s.observe_login(&obs("h3", Some("v:B:"), "2026-03-01T00:00:00Z"), now)
            .unwrap();
        let fut = Some("2026-03-01T15:00:00Z");
        for e in [
            limit(
                "h1",
                Some("v:A:"),
                "five_hour",
                10.0,
                "2026-03-01T10:00:00Z",
                fut,
            ),
            limit(
                "h2",
                Some("v:A:"),
                "session",
                30.0,
                "2026-03-01T11:00:00Z",
                fut,
            ),
            limit(
                "h1",
                Some("v:A:"),
                "five_hour",
                5.0,
                "2026-03-01T09:00:00Z",
                fut,
            ),
            limit(
                "h3",
                Some("v:B:"),
                "five_hour",
                90.0,
                "2026-03-01T01:00:00Z",
                Some("2026-03-01T05:00:00Z"),
            ),
            limit("h3", None, "five_hour", 99.0, "2026-03-01T11:30:00Z", fut),
        ] {
            s.append(&e, now).unwrap();
        }
        let accts = s.accounts(now).unwrap();
        assert_eq!(accts.len(), 2);
        let a = accts.iter().find(|a| a.account == "v:A:").unwrap();
        assert_eq!(a.homes_now.len(), 2);
        assert_eq!(a.homes_seen, 2);
        assert_eq!(a.limits.len(), 1);
        assert_eq!(a.limits[0].window.percent, Some(30.0));
        assert_eq!(a.limits[0].window.home_id, "h2");
        assert_eq!(a.limits[0].age_secs, 3600);
        assert_eq!(a.plan.as_deref(), Some("pro"));
        let b = accts.iter().find(|a| a.account == "v:B:").unwrap();
        assert!(b.limits[0].reset_passed);
        assert_eq!(b.limits[0].window.percent, Some(0.0));
        assert_eq!(
            s.newest_limit_observed("v:A:").unwrap(),
            Some(t("2026-03-01T11:00:00Z"))
        );
    }

    #[test]
    fn proposed_vs_followed_and_decisions_survive_rediscovery() {
        let s = Store::open_in_memory().unwrap();
        let now = t(NOW);
        assert_eq!(
            s.upsert_home(&home("h1", "def", true), now).unwrap(),
            HomeStatus::Followed
        );
        assert_eq!(
            s.upsert_home(&home("h2", "dash", false), now).unwrap(),
            HomeStatus::Proposed
        );
        assert_eq!(
            s.upsert_home(&home("h3", "other", false), now).unwrap(),
            HomeStatus::Proposed
        );
        s.set_home_status("h2", HomeStatus::Followed).unwrap();
        s.set_home_status("h3", HomeStatus::Ignored).unwrap();
        s.set_home_status("h1", HomeStatus::Ignored).unwrap();
        for _ in 0..2 {
            s.upsert_home(&home("h1", "def", true), now).unwrap();
            s.upsert_home(&home("h2", "dash", false), now).unwrap();
            s.upsert_home(&home("h3", "other", false), now).unwrap();
        }
        let st = |id: &str| s.home_record(id).unwrap().unwrap().status;
        assert_eq!(
            (st("h1"), st("h2"), st("h3")),
            (
                HomeStatus::Ignored,
                HomeStatus::Followed,
                HomeStatus::Ignored
            )
        );
        assert!(s.set_home_status("nope", HomeStatus::Followed).is_err());
    }

    #[test]
    fn labels_and_reference_resolution() {
        let s = Store::open_in_memory().unwrap();
        let now = t(NOW);
        s.upsert_home(&home("h1", "work", true), now).unwrap();
        s.upsert_home(&home("h2", "play", true), now).unwrap();
        s.observe_login(
            &obs("h1", Some("anthropic:1111aaaa:o1"), "2026-03-01T00:00:00Z"),
            now,
        )
        .unwrap();
        s.observe_login(
            &obs("h2", Some("anthropic:1111bbbb:o2"), "2026-03-01T00:00:00Z"),
            now,
        )
        .unwrap();
        s.set_label("anthropic:1111aaaa:o1", "Acme").unwrap();
        assert!(
            s.set_label("anthropic:1111bbbb:o2", "acme").is_err(),
            "labels are case-insensitive"
        );
        assert!(s.set_label("anthropic:1111bbbb:o2", "Acme").is_err());
        assert!(s.set_label("anthropic:1111bbbb:o2", "  ").is_err());
        s.set_label("anthropic:1111bbbb:o2", "Side").unwrap();
        // label, key prefix, id prefix, home label
        assert_eq!(s.resolve_account("acme").unwrap(), "anthropic:1111aaaa:o1");
        assert_eq!(
            s.resolve_account("anthropic:1111b").unwrap(),
            "anthropic:1111bbbb:o2"
        );
        assert_eq!(
            s.resolve_account("1111aa").unwrap(),
            "anthropic:1111aaaa:o1"
        );
        assert_eq!(s.resolve_account("play").unwrap(), "anthropic:1111bbbb:o2");
        let e = s.resolve_account("1111").unwrap_err().to_string();
        assert!(
            e.contains("more than one") && e.contains("Acme") && e.contains("Side"),
            "{e}"
        );
        assert!(!e.contains("anthropic:1111"), "names, not keys: {e}");
        // Fewer than four characters of an id match nothing by accident.
        assert!(s.resolve_account("111").is_err());
        // A vendor alone means each of its accounts.
        assert!(s
            .resolve_account("anthropic")
            .unwrap_err()
            .to_string()
            .contains("more than one"));
        assert!(s.resolve_account("zzz").is_err());
        assert_eq!(s.resolve_home("work").unwrap().id, "h1");
        assert_eq!(s.resolve_home("/h/play").unwrap().id, "h2");
        assert!(s.resolve_home("nope").is_err());
    }

    /// One home signs in to one account, then to another: both stay known, the
    /// code Fleet shows for each can be typed, and the vendor alone is a choice
    /// to make, told with where each is signed in.
    #[test]
    fn the_code_fleet_shows_is_a_reference() {
        let s = Store::open_in_memory().unwrap();
        let now = t(NOW);
        s.upsert_home(&home("h1", ".codex", true), now).unwrap();
        s.set_home_status("h1", HomeStatus::Followed).unwrap();
        let (old, new) = ("openai:user-FJOiy1Gg:o1", "openai:user-xF3zFysJ:o2");
        s.observe_login(&obs("h1", Some(old), "2026-03-01T00:00:00Z"), now)
            .unwrap();
        s.observe_login(&obs("h1", Some(new), "2026-03-02T00:00:00Z"), now)
            .unwrap();
        assert_eq!(s.resolve_account("xF3z").unwrap(), new);
        assert_eq!(s.resolve_account("fjoi").unwrap(), old);
        assert_eq!(s.resolve_account("openai:xF3z").unwrap(), new);
        assert_eq!(s.resolve_account("openai:user-FJOi").unwrap(), old);
        let e = s.resolve_account("openai").unwrap_err().to_string();
        assert!(e.contains("more than one"), "{e}");
        assert!(e.contains("xF3z  (signed in: .codex)"), "{e}");
        assert!(e.contains("FJOi  (signed in nowhere)"), "{e}");
        assert!(!e.contains("user-"), "no raw ids: {e}");
    }

    /// An old sign-in can be left out; one still signed in can't, and a
    /// forgotten account signed in again is back.
    #[test]
    fn an_account_signed_in_nowhere_can_be_forgotten() {
        let s = Store::open_in_memory().unwrap();
        let now = t(NOW);
        s.upsert_home(&home("h1", ".codex", true), now).unwrap();
        s.set_home_status("h1", HomeStatus::Followed).unwrap();
        let (old, new) = ("openai:user-FJOiy1Gg:o1", "openai:user-xF3zFysJ:o2");
        s.observe_login(&obs("h1", Some(old), "2026-03-01T00:00:00Z"), now)
            .unwrap();
        assert!(
            s.forget_account(old, now).is_err(),
            "still signed in at .codex"
        );
        s.observe_login(&obs("h1", Some(new), "2026-03-02T00:00:00Z"), now)
            .unwrap();
        s.forget_account(old, now).unwrap();
        let listed = |s: &Store| -> Vec<String> {
            s.accounts(now)
                .unwrap()
                .into_iter()
                .map(|a| a.account)
                .collect()
        };
        assert_eq!(listed(&s), [new]);
        assert_eq!(s.resolve_account("openai").unwrap(), new);
        assert_eq!(s.resolve_account("FJOi").ok(), None);
        // Signed in again: back.
        s.observe_login(&obs("h1", Some(old), "2026-03-03T00:00:00Z"), now)
            .unwrap();
        assert!(listed(&s).contains(&old.to_string()));
    }

    #[test]
    fn homes_and_sessions_projection() {
        let s = Store::open_in_memory().unwrap();
        let now = t(NOW);
        s.upsert_home(&home("h1", "one", true), now).unwrap();
        s.observe_login(&obs("h1", Some("v:A:"), "2026-03-01T01:00:00Z"), now)
            .unwrap();
        s.observe_login(&obs("h1", Some("v:B:"), "2026-03-01T05:00:00Z"), now)
            .unwrap();
        s.record_request(&req("h1", "r1", 5, "2026-03-01T02:00:00Z", None))
            .unwrap();
        s.record_request(&req("h1", "r2", 5, "2026-03-01T06:00:00Z", Some("v:A:")))
            .unwrap();
        let hv = &s.homes().unwrap()[0];
        assert_eq!(hv.login_changes, 1);
        assert_eq!(
            hv.current.as_ref().unwrap().account.as_deref(),
            Some("v:B:")
        );
        assert_eq!(hv.accounts_seen.len(), 2);
        let a = hv
            .accounts_seen
            .iter()
            .find(|a| a.account == "v:A:")
            .unwrap();
        assert_eq!(a.requests, 2);

        let mk = |id: &str, alive: bool, status| Session {
            agent: "a".into(),
            home_id: "h1".into(),
            session_id: id.into(),
            pid: Some(1),
            alive,
            cwd: None,
            name: None,
            status,
            version: None,
            started_at: None,
            status_updated_at: None,
            limit_resets_at: None,
            limit_kind: None,
        };
        let mut r3 = req("h1", "r3", 1, "2026-03-01T06:30:00Z", Some("v:A:"));
        r3.session_id = "x".into();
        s.record_request(&r3).unwrap();
        s.record_sessions(
            "a",
            "h1",
            &[
                mk("x", true, SessionStatus::Waiting),
                mk("y", true, SessionStatus::Idle),
                mk("z", false, SessionStatus::Idle),
            ],
            now,
        )
        .unwrap();
        assert!(!s
            .record_sessions(
                "a",
                "h1",
                &[
                    mk("x", true, SessionStatus::Waiting),
                    mk("y", true, SessionStatus::Idle),
                    mk("z", false, SessionStatus::Idle)
                ],
                now
            )
            .unwrap());
        let all = s.sessions(false, false).unwrap();
        assert_eq!(all.len(), 3);
        let x = all.iter().find(|v| v.session.session_id == "x").unwrap();
        assert_eq!(
            (x.account.as_deref(), x.account_source.as_deref()),
            (Some("v:A:"), Some("stamped"))
        );
        let y = all.iter().find(|v| v.session.session_id == "y").unwrap();
        assert_eq!(
            (y.account.as_deref(), y.account_source.as_deref()),
            (Some("v:B:"), Some("login"))
        );
        assert_eq!(s.sessions(true, false).unwrap().len(), 2);
        assert_eq!(s.sessions(false, true).unwrap().len(), 1);
        assert_eq!(
            s.find_sessions("x").unwrap()[0].account.as_deref(),
            Some("v:A:")
        );
        s.set_home_status("h1", HomeStatus::Ignored).unwrap();
        assert!(s.sessions(false, false).unwrap().is_empty());
    }

    #[test]
    fn usage_groups_with_unknown_row_and_labels() {
        let s = Store::open_in_memory().unwrap();
        let now = t(NOW);
        s.upsert_home(&home("h1", "one", true), now).unwrap();
        s.observe_login(&obs("h1", Some("v:A:"), "2026-03-01T01:00:00Z"), now)
            .unwrap();
        s.set_label("v:A:", "work").unwrap();
        s.record_request(&req("h1", "r1", 5, "2026-03-01T02:00:00Z", None))
            .unwrap();
        s.record_request(&req("h1", "r2", 7, "2026-02-27T02:00:00Z", None))
            .unwrap();
        let rows = s.usage(None, GroupBy::Account).unwrap();
        let keys: Vec<_> = rows
            .iter()
            .map(|r| (r.key.as_str(), r.requests, r.timeline, r.unknown))
            .collect();
        assert_eq!(keys.len(), 2);
        assert!(keys.contains(&("work", 1, 1, 0)));
        assert!(keys.contains(&("unknown", 1, 0, 1)));
        assert_eq!(s.usage(None, GroupBy::Home).unwrap()[0].key, "one");
        let days = s.usage(None, GroupBy::Day).unwrap();
        assert_eq!(
            days.iter().map(|d| d.key.as_str()).collect::<Vec<_>>(),
            ["2026-02-27", "2026-03-01"]
        );
        let recent = s
            .usage(Some(t("2026-02-28T00:00:00Z")), GroupBy::Model)
            .unwrap();
        assert_eq!((recent[0].requests, recent[0].output_tokens), (1, 5));
        assert!("bogus".parse::<GroupBy>().is_err());
    }

    #[test]
    fn cursor_round_trip_and_parse_since() {
        let s = Store::open_in_memory().unwrap();
        assert!(s.get_cursor("a", "h1").unwrap().is_none());
        s.set_cursor("a", "h1", &serde_json::json!({"f": 12}))
            .unwrap();
        s.set_cursor("a", "h1", &serde_json::json!({"f": 99}))
            .unwrap();
        assert_eq!(s.get_cursor("a", "h1").unwrap().unwrap()["f"], 99);
        assert_eq!(parse_since("7d").unwrap(), Duration::days(7));
        assert!(parse_since("7x").is_err());
        assert!(parse_since("").is_err());
    }

    #[test]
    fn old_database_is_moved_aside() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("fleet.db");
        {
            let c = Connection::open(&p).unwrap();
            c.execute_batch(
                "CREATE TABLE events(id INTEGER PRIMARY KEY, profile_id TEXT, data TEXT);",
            )
            .unwrap();
        }
        let s = Store::open(&p).unwrap();
        assert!(dir.path().join("fleet.db.v01").exists());
        assert_eq!(s.request_count().unwrap(), 0);
        drop(s);
        // A current database is left alone.
        Store::open(&p).unwrap();
        assert!(p.exists());
    }

    #[test]
    fn a_name_means_the_account_shown_under_it() {
        let s = Store::open_in_memory().unwrap();
        let now = t(NOW);
        // Two folders, each since signed in to the other's account.
        for (id, short) in [("h1", "work"), ("h2", "play")] {
            let mut h = home(id, short, true);
            h.path = PathBuf::from(format!("/h/.claude-{short}"));
            s.upsert_home(&h, now).unwrap();
        }
        let (a, b) = ("v:aaaa1111:o1", "v:bbbb2222:o1");
        for (h, acct) in [("h1", b), ("h2", a)] {
            let mut o = obs(h, Some(acct), "2026-03-01T01:00:00Z");
            o.org_name = Some("Acme".into());
            s.observe_login(&o, now).unwrap();
        }
        s.set_label(a, "work").unwrap();
        let home = |r: &str| match s.resolve_target(r).unwrap() {
            Target::Home(h) => h.id,
            other => panic!("{r}: {other:?}"),
        };
        // The name is the account's; the folder keeps its real name and path.
        assert_eq!(s.resolve_target("work").unwrap(), Target::Account(a.into()));
        assert_eq!(home(".claude-work"), "h1");
        assert_eq!(home("/h/.claude-work"), "h1");
        assert_eq!(home("play"), "h2"); // no account is called that
                                        // Every name shown is accepted, and means what it was shown for.
        let shown = s.accounts(now).unwrap();
        let names: Vec<&str> = shown.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(names, ["Acme · bbbb", "work"]);
        for v in &shown {
            let want = Target::Account(v.account.clone());
            assert_eq!(s.resolve_target(&v.name).unwrap(), want);
            assert_eq!(s.resolve_target(&v.account).unwrap(), want);
            assert_eq!(s.resolve_account(&v.name).unwrap(), v.account);
        }
        assert_eq!(shown[1].homes_now[0].label, ".claude-play");
        assert_eq!(shown[0].label, None); // a default is not the person's label
                                          // A label someone chose stays, even if it is another account's default.
        s.set_label(a, "Acme · bbbb").unwrap();
        let names = s.names().unwrap();
        assert_eq!((&*names[a], &*names[b]), ("Acme · bbbb", "v:bbbb2222/o1"));
    }

    #[test]
    fn one_answer_holds_for_the_whole_organization() {
        let s = Store::open_in_memory().unwrap();
        for (h, a) in [("h1", "v:a:o1"), ("h2", "v:b:o1"), ("h3", "v:c:o2")] {
            let seen = obs(h, Some(a), "2026-01-01T00:00:00Z");
            s.observe_login(&seen, seen.observed_at).unwrap();
        }
        s.set_yours("v:a:o1", true).unwrap();
        let yours = |s: &Store| -> Vec<Option<bool>> {
            let all = s.accounts(t("2026-01-02T00:00:00Z")).unwrap();
            all.iter().map(|a| a.yours).collect()
        };
        assert_eq!(yours(&s), [Some(true), Some(true), None]);
        s.set_yours("v:b:o1", false).unwrap();
        assert_eq!(yours(&s), [Some(false), Some(false), None]);
        // An account without an organization answers only for itself.
        assert_eq!((org_of("v:a"), org_of("v:a:o1")), ("v:a", "o1"));
    }
}
