//! Other machines (`docs/MACHINES.md`): how to reach one over the person's own
//! ssh, what it said last, and one view over all of them.
//!
//! A machine is asked for a report, which is data: it is cleaned and typed here
//! once, and can only fill rows. Accounts and their limits are the same
//! wherever they are used and are merged; folders and sessions belong to one
//! machine and never are.

use crate::project::Checkout;
use crate::store::{
    account_name, AccountView, Conversation, HomeRef, HomeStatus, HomeView, SessionView, Store,
};
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use rusqlite::{params, OptionalExtension};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// The line a report starts after. The number is its format: 1 is one document
/// from `fleet report`; 0 is what a Fleet without that command can say.
pub const MARK: &str = "fleet-report ";
/// Said when there is no Fleet where the machine looks for programs.
pub const MISSING: &str = "fleet-missing";
/// Followed by the programs that are there, of those that were asked for.
pub const HAS: &str = "fleet-has";
/// Asked every minute; silent for longer than this, what it said is old.
pub const LATE: i64 = 5 * 60;
const EVERY: i64 = 60;
const LONGEST: i64 = 10 * 60;
/// No honest report has more of anything.
const MANY: usize = 500;
const LONG: usize = 2000;

// ----------------------------------------------------------------- reaching it

/// How to get there. Everything about keys, users and ports stays in the
/// person's ssh configuration.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Way {
    /// What `ssh` is given.
    pub reach: String,
    /// A machine to pass through that has the key for the next one itself (an
    /// ssh inside ssh). A plain jump host belongs in ssh's own `ProxyJump`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    /// A line of shell to run there before Fleet, e.g. to load a setup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first: Option<String>,
    /// Where Fleet is, when a plain shell there doesn't find it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fleet: Option<String>,
}

/// One POSIX shell word.
pub fn quote(s: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_./:=@%+,".contains(c);
    if !s.is_empty() && s.chars().all(plain) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

fn host_ok(h: &str) -> Result<()> {
    let odd = |c: char| c.is_whitespace() || c.is_control() || "'\"\\`$;&|<>()".contains(c);
    if h.is_empty() || h.starts_with('-') || h.len() > 255 || h.chars().any(odd) {
        bail!("'{}' is not a name ssh could reach", clean_text(h));
    }
    Ok(())
}

impl Way {
    pub fn check(&self) -> Result<()> {
        host_ok(&self.reach)?;
        self.via.as_deref().map_or(Ok(()), host_ok)?;
        for (what, text) in [("the first line", &self.first), ("the path", &self.fleet)] {
            let Some(t) = text else { continue };
            if t.trim().is_empty() || t.chars().any(char::is_control) || t.len() > 500 {
                bail!("{what} must be one line of text");
            }
        }
        Ok(())
    }

    /// Arguments for `ssh` that run `command` there. `terminal`: for a person,
    /// who can answer ssh's questions; otherwise ssh never asks any.
    pub fn ssh(&self, terminal: bool, command: &str) -> Vec<String> {
        let hop = |host: &str, command: String| {
            let mut a: Vec<String> = vec![if terminal { "-t" } else { "-T" }.into()];
            let mut o = |s: &str| a.extend(["-o".to_string(), s.to_string()]);
            // The person's aliases may start something, forward ports or share
            // an agent; none of that is meant for Fleet's own connections.
            o("RemoteCommand=none");
            o("PermitLocalCommand=no");
            o("ClearAllForwardings=yes");
            o("ForwardAgent=no");
            o("ForwardX11=no");
            o("ControlMaster=no");
            o("ConnectTimeout=15");
            o("ServerAliveInterval=15");
            if !terminal {
                o("BatchMode=yes");
                o("RequestTTY=no");
                // Login notices are not errors.
                o("LogLevel=ERROR");
            }
            a.extend(["--".into(), host.to_string(), command]);
            a
        };
        match &self.via {
            None => hop(&self.reach, command.into()),
            Some(gate) => {
                let inner = hop(&self.reach, command.into());
                let words: Vec<String> = inner.iter().map(|w| quote(w)).collect();
                hop(gate, format!("ssh {}", words.join(" ")))
            }
        }
    }

    /// The start of every script run there: the person's own line, then the
    /// places programs are installed to, which a shell without a login leaves
    /// out. `$F` is Fleet.
    pub fn prelude(&self) -> String {
        let mut s = String::new();
        if let Some(f) = &self.first {
            s.push_str(f);
            s.push('\n');
        }
        s.push_str(
            "PATH=\"$PATH:$HOME/.local/bin:$HOME/bin:$HOME/.cargo/bin:$HOME/.grok/bin:$HOME/.opencode/bin:\
             /opt/homebrew/bin:/usr/local/bin\"; export PATH\n",
        );
        let f = match self.fleet.as_deref() {
            None => "fleet".into(),
            Some(p) => match p.strip_prefix("~/") {
                Some(rest) => format!("\"$HOME\"/{}", quote(rest)),
                None => quote(p),
            },
        };
        s.push_str(&format!("F={f}\n"));
        s
    }

    /// What is sent to `sh -s` there for a report. It ends by itself, so a
    /// lost connection leaves nothing running.
    /// `max_age`: also let the agents there read limits older than this many
    /// seconds again, with their own usage command. `programs`: say which of
    /// these are there.
    pub fn report_script(&self, max_age: Option<i64>, programs: &[&str]) -> String {
        let fresh = max_age.map_or(String::new(), |s| format!(" --refresh --max-age {s}"));
        format!(
            r#"{{
{prelude}has=
for p in {programs}; do command -v "$p" >/dev/null 2>&1 && has="$has $p"; done
echo "{HAS}$has"
command -v "$F" >/dev/null 2>&1 || {{ echo {MISSING}; exit 0; }}
"$F" report{fresh} 2>/dev/null && exit 0
cores=$(getconf _NPROCESSORS_ONLN 2>/dev/null); load=$(uptime | sed 's/.*averages*: *//; s/[, ].*//')
printf '\n{MARK}0\n{{"clock":"%s","machine":{{"fleet":"%s","system":"%s","cores":"%s","load":"%s"}}}}\n' \
  "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$("$F" --version | cut -d' ' -f2)" "$(uname -s)" "$cores" "$load"
"$F" status --json{fresh}; "$F" homes --json; "$F" sessions --json
}} </dev/null
"#,
            prelude = self.prelude(),
            programs = programs.join(" "),
        )
    }

    /// The same for its recent conversations, which take longer to read than
    /// belongs in every report. Any Fleet that lists them can answer.
    pub fn recent_script(&self, since: &str, limit: usize) -> String {
        format!(
            r#"{{
{prelude}command -v "$F" >/dev/null 2>&1 || {{ echo {MISSING}; exit 0; }}
printf '\n{MARK}0\n{{"clock":"%s"}}\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
"$F" sessions --recent --json --since {since} --limit {limit} 2>/dev/null
exit 0
}} </dev/null
"#,
            prelude = self.prelude(),
            since = quote(since),
        )
    }
}

/// `ssh -t inner` as somebody's `RemoteCommand`: their name for one machine
/// that really is a step to the next. Returns the next one, if that is all the
/// command does.
pub fn next_hop(remote_command: &str) -> Option<String> {
    let mut words = remote_command.split_whitespace();
    let program = words.next()?;
    if program.rsplit('/').next() != Some("ssh") {
        return None;
    }
    let mut host = None;
    for w in words {
        if host.is_some() {
            return None; // it runs something there
        }
        match w.strip_prefix('-') {
            Some(f) if !f.is_empty() && f.chars().all(|c| "tTqAaxXCv46".contains(c)) => {}
            Some(_) => return None,
            None => host = Some(w.to_string()),
        }
    }
    host.filter(|h| host_ok(h).is_ok())
}

// ------------------------------------------------------------------ what it says

/// Text from another machine as one line that can't steer a terminal or turn
/// around what stands next to it.
pub fn clean_text(s: &str) -> String {
    let turns = |c: char| {
        matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}' | '\u{feff}' | '\u{2028}' | '\u{2029}')
    };
    s.chars()
        .filter_map(|c| match c {
            '\n' | '\t' => Some(' '),
            c if c.is_control() || turns(c) => None,
            c => Some(c),
        })
        .take(LONG)
        .collect()
}

fn clean(v: &mut Value) {
    match v {
        Value::String(s) => *s = clean_text(s),
        Value::Array(a) => {
            a.truncate(MANY);
            a.iter_mut().for_each(clean);
        }
        Value::Object(o) => o.values_mut().for_each(clean),
        _ => {}
    }
}

/// Room in memory or on a disk, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Room {
    pub total: u64,
    /// What programs can still take of it.
    pub free: u64,
}

impl Room {
    /// Only if the numbers can be true.
    pub fn new(total: u64, free: u64) -> Option<Self> {
        (total > 0 && free <= total).then_some(Self { total, free })
    }

    /// How much is taken, in percent.
    pub fn used(&self) -> f64 {
        100.0 * (self.total - self.free) as f64 / self.total as f64
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct About {
    /// A random number Fleet keeps there, to know the machine under any name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Fleet's version there.
    #[serde(default)]
    pub fleet: String,
    #[serde(default)]
    pub system: String,
    #[serde(default)]
    pub cores: Option<u32>,
    #[serde(default)]
    pub load: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<Room>,
    /// The disk its home folder is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk: Option<Room>,
    /// The report's format: 0 means a Fleet older than this feature.
    #[serde(default)]
    pub format: u32,
    /// Whether that Fleet can give and take a conversation (`fleet move`).
    #[serde(default)]
    pub moves: bool,
    /// Which of the programs asked for are there; `None` from before it was asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has: Option<Vec<String>>,
}

/// What a machine said, cleaned, with its times moved to this computer's clock.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub machine: About,
    /// Accounts signed in there now.
    pub accounts: Vec<AccountView>,
    pub homes: Vec<HomeView>,
    pub sessions: Vec<SessionView>,
    /// The projects' folders there; `None` when that Fleet is too old to say.
    #[serde(default)]
    pub checkouts: Option<Vec<Checkout>>,
}

/// The items that make sense; a newer Fleet may send some that don't yet.
fn items<T: DeserializeOwned>(v: &Value) -> Vec<T> {
    let list = v.as_array().into_iter().flatten();
    list.filter_map(|x| serde_json::from_value(x.clone()).ok())
        .collect()
}

/// Where Fleet's own words begin, with their format and the programs that are
/// there. Anything before is a login's own output.
fn start(said: &str) -> Result<(u32, usize, Option<Vec<String>>)> {
    let mut at = None;
    let mut has = None;
    let mut from = 0;
    for line in said.split_inclusive('\n') {
        from += line.len();
        let l = line.trim_end();
        if l == MISSING {
            bail!("no fleet there");
        }
        if let (Some(p), None) = (l.strip_prefix(HAS), &has) {
            has = Some(p.split_whitespace().take(20).map(clean_text).collect());
        }
        if let Some(n) = l.strip_prefix(MARK) {
            at = n.trim().parse::<u32>().ok().map(|n| (n, from));
        }
    }
    let (format, from) = at.context("it didn't answer like Fleet does")?;
    Ok((format, from, has))
}

/// How far the clock there is behind this one.
fn behind(head: &Value, now: DateTime<Utc>) -> Duration {
    let clock = head["clock"].as_str().and_then(|c| c.parse().ok());
    let off = clock.map_or(Duration::zero(), |c: DateTime<Utc>| now - c);
    // The way here takes a few seconds; that is no difference in clocks.
    if off.num_seconds().abs() > 10 {
        off
    } else {
        Duration::zero()
    }
}

/// Read the recent conversations a machine told, received at `now`.
pub fn read_recent(said: &str, now: DateTime<Utc>) -> Result<Vec<Conversation>> {
    let (_, from, _) = start(said)?;
    let mut docs = serde_json::Deserializer::from_str(&said[from..]).into_iter::<Value>();
    let mut next = || {
        docs.next()
            .context("its answer was cut short")?
            .map_err(anyhow::Error::from)
    };
    let (head, mut list) = (next()?, next()?);
    clean(&mut list);
    let off = behind(&head, now);
    let mut list: Vec<Conversation> = items(&list);
    for c in &mut list {
        c.machine = None;
        for t in [&mut c.first_ts, &mut c.last_ts].into_iter().flatten() {
            if let Ok(at) = t.parse::<DateTime<Utc>>() {
                let at = at.checked_add_signed(off).unwrap_or(now).min(now);
                *t = at.to_rfc3339_opts(SecondsFormat::Millis, true);
            }
        }
    }
    Ok(list)
}

/// Read what came back, received at `now`.
pub fn read_report(said: &str, now: DateTime<Utc>) -> Result<Report> {
    let (format, from, has) = start(said)?;
    let mut docs = serde_json::Deserializer::from_str(&said[from..]).into_iter::<Value>();
    let mut next = || -> Result<Value> {
        let mut v = docs.next().context("its answer was cut short")??;
        clean(&mut v);
        Ok(v)
    };
    let head = next().context("its answer was cut short")?;
    let (accounts, homes, sessions) = if format == 0 {
        let status = next()?;
        (status["accounts"].clone(), next()?, next()?)
    } else {
        let part = |k: &str| head[k].clone();
        (part("accounts"), part("homes"), part("sessions"))
    };
    let about = &head["machine"];
    let text = |k: &str| about[k].as_str().unwrap_or("").to_string();
    let number = |k: &str| match &about[k] {
        Value::String(s) => s.parse::<f64>().ok(),
        v => v.as_f64(),
    };
    let room = |k: &str| Room::new(about[k]["total"].as_u64()?, about[k]["free"].as_u64()?);
    let mut r = Report {
        machine: About {
            id: Some(text("id")).filter(|i| !i.is_empty()),
            fleet: text("fleet"),
            system: text("system"),
            cores: number("cores").filter(|n| *n >= 1.0).map(|n| n as u32),
            load: number("load"),
            memory: room("memory"),
            disk: room("disk"),
            format,
            moves: about["moves"] == true,
            has,
        },
        accounts: items(&accounts),
        homes: items(&homes),
        sessions: items(&sessions),
        checkouts: head.get("checkouts").map(items),
    };
    r.settle(behind(&head, now), now);
    Ok(r)
}

impl Report {
    /// Its times on our clock, and nothing we don't want from elsewhere.
    fn settle(&mut self, off: Duration, now: DateTime<Utc>) {
        let fix = |t: &mut DateTime<Utc>| {
            *t = t.checked_add_signed(off).unwrap_or(now).min(now);
        };
        self.accounts.retain(|a| !a.homes_now.is_empty());
        for a in &mut self.accounts {
            a.email = None;
            a.yours = None;
            a.last_activity.iter_mut().for_each(fix);
            a.limits
                .iter_mut()
                .for_each(|l| fix(&mut l.window.observed_at));
        }
        for h in &mut self.homes {
            h.machine = None;
            if let Some(c) = &mut h.current {
                c.email = None;
                fix(&mut c.since);
                fix(&mut c.last_seen);
            }
        }
        for c in self.checkouts.iter_mut().flatten() {
            fix(&mut c.last_used);
        }
        for s in &mut self.sessions {
            s.machine = None;
            s.as_of = None;
            s.session.started_at.iter_mut().for_each(fix);
            s.session.status_updated_at.iter_mut().for_each(fix);
        }
    }
}

// ------------------------------------------------------------------- keeping it

/// Why a machine didn't answer, as far as it changes what the person can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trouble {
    Unreachable,
    /// ssh wants a person: a key, a password, an unknown host.
    NeedsLogin,
    /// Connected, but Fleet isn't there.
    NoFleet,
    /// Connected, and the answer made no sense.
    BadAnswer,
}

impl Trouble {
    fn as_str(self) -> &'static str {
        match self {
            Self::Unreachable => "unreachable",
            Self::NeedsLogin => "needs_login",
            Self::NoFleet => "no_fleet",
            Self::BadAnswer => "bad_answer",
        }
    }
    fn parse(s: &str) -> Self {
        match s {
            "needs_login" => Self::NeedsLogin,
            "no_fleet" => Self::NoFleet,
            "bad_answer" => Self::BadAnswer,
            _ => Self::Unreachable,
        }
    }
}

/// What ssh's own words mean.
pub fn trouble_in(ssh_said: &str) -> Trouble {
    let s = ssh_said.to_lowercase();
    let any = |words: &[&str]| words.iter().any(|w| s.contains(w));
    if any(&[
        "permission denied",
        "host key verification failed",
        "identification has changed",
        "too many authentication failures",
        "no matching host key",
    ]) {
        Trouble::NeedsLogin
    } else {
        Trouble::Unreachable
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Machine {
    pub name: String,
    pub way: Way,
    pub paused: bool,
    pub last_try: Option<DateTime<Utc>>,
    pub last_seen: Option<DateTime<Utc>>,
    pub failures: u32,
    pub trouble: Option<(Trouble, String)>,
    pub report: Option<Report>,
}

impl Machine {
    /// Whether what it said can still be taken for how things are.
    pub fn current(&self, now: DateTime<Utc>) -> bool {
        self.trouble.is_none()
            && self
                .last_seen
                .is_some_and(|t| (now - t).num_seconds() <= LATE)
    }

    /// Every minute; less often the longer it doesn't answer.
    pub fn due(&self, now: DateTime<Utc>) -> bool {
        let wait = (EVERY << self.failures.min(5)).min(LONGEST);
        // A timer that fires every minute must not miss every other one.
        !self.paused
            && self
                .last_try
                .is_none_or(|t| (now - t).num_seconds() >= wait - 5)
    }
}

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS machines(
    name TEXT PRIMARY KEY COLLATE NOCASE,
    way TEXT NOT NULL,
    paused INTEGER NOT NULL DEFAULT 0,
    last_try INTEGER,
    last_seen INTEGER,
    failures INTEGER NOT NULL DEFAULT 0,
    trouble TEXT,
    trouble_text TEXT,
    report TEXT
);
";

const COLUMNS: &str =
    "name, way, paused, last_try, last_seen, failures, trouble, trouble_text, report";

fn read_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Machine> {
    let when = |i: usize| -> rusqlite::Result<Option<DateTime<Utc>>> {
        Ok(r.get::<_, Option<i64>>(i)?
            .and_then(|t| DateTime::from_timestamp(t, 0)))
    };
    let text = |i: usize| r.get::<_, Option<String>>(i);
    Ok(Machine {
        name: r.get(0)?,
        way: serde_json::from_str(&r.get::<_, String>(1)?).unwrap_or_default(),
        paused: r.get(2)?,
        last_try: when(3)?,
        last_seen: when(4)?,
        failures: r.get(5)?,
        trouble: text(6)?
            .map(|k| Ok::<_, rusqlite::Error>((Trouble::parse(&k), text(7)?.unwrap_or_default())))
            .transpose()?,
        report: text(8)?.and_then(|j| serde_json::from_str(&j).ok()),
    })
}

impl Store {
    pub fn machines(&self) -> Result<Vec<Machine>> {
        let sql = format!("SELECT {COLUMNS} FROM machines ORDER BY name");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], read_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn machine(&self, name: &str) -> Result<Machine> {
        let sql = format!("SELECT {COLUMNS} FROM machines WHERE name=?1");
        if let Some(m) = self
            .conn
            .query_row(&sql, [name.trim()], read_row)
            .optional()?
        {
            return Ok(m);
        }
        let known: Vec<String> = self.machines()?.into_iter().map(|m| m.name).collect();
        if known.is_empty() {
            bail!("Fleet knows no other machines yet: fleet machines add <name>");
        }
        bail!(
            "no machine is called '{}' (known: {})",
            clean_text(name),
            known.join(", ")
        )
    }

    pub fn add_machine(&self, name: &str, way: &Way) -> Result<()> {
        let ok = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
        if name.is_empty() || name.len() > 40 || name.starts_with('-') || !name.chars().all(ok) {
            bail!("call it something with letters, digits, dots and dashes, like build");
        }
        way.check()?;
        let n = self.conn.execute(
            "INSERT OR IGNORE INTO machines(name, way) VALUES(?1, ?2)",
            params![name, serde_json::to_string(way)?],
        )?;
        if n == 0 {
            bail!("there already is a machine called {name}");
        }
        Ok(())
    }

    pub fn remove_machine(&self, name: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM machines WHERE name=?1", [name])?;
        Ok(())
    }

    pub fn pause_machine(&self, name: &str, paused: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE machines SET paused=?2, failures=0, last_try=NULL WHERE name=?1",
            params![name, paused],
        )?;
        Ok(())
    }

    /// Take the turn to ask it, unless something else did within `gap` seconds.
    pub fn claim_machine(&self, name: &str, gap: i64, now: DateTime<Utc>) -> Result<bool> {
        let n = self.conn.execute(
            "UPDATE machines SET last_try=?2 WHERE name=?1 AND (last_try IS NULL OR last_try<=?3 OR last_try>?2)",
            params![name, now.timestamp(), now.timestamp() - gap],
        )?;
        Ok(n > 0)
    }

    pub fn machine_answered(&self, name: &str, r: &Report, now: DateTime<Utc>) -> Result<()> {
        self.conn.execute(
            "UPDATE machines SET report=?2, last_seen=?3, failures=0, trouble=NULL, trouble_text=NULL WHERE name=?1",
            params![name, serde_json::to_string(r)?, now.timestamp()],
        )?;
        Ok(())
    }

    /// What it said last stays, as what was true then.
    pub fn machine_failed(&self, name: &str, why: Trouble, text: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE machines SET failures=failures+1, trouble=?2, trouble_text=?3 WHERE name=?1",
            params![name, why.as_str(), clean_text(text)],
        )?;
        Ok(())
    }
}

// ------------------------------------------------------------------- one view

/// The machines whose words count: those that aren't paused.
fn heard(all: &[Machine]) -> impl Iterator<Item = (&Machine, &Report)> {
    all.iter()
        .filter(|m| !m.paused)
        .filter_map(|m| Some((m, m.report.as_ref()?)))
}

/// One row per account over all machines, with its newest limits. Names and
/// what the person said about an account come from this computer.
pub fn merge_accounts(
    mut here: Vec<AccountView>,
    machines: &[Machine],
    labels: &BTreeMap<String, String>,
    now: DateTime<Utc>,
) -> Vec<AccountView> {
    for (m, r) in heard(machines) {
        for theirs in &r.accounts {
            let places = theirs.homes_now.iter().map(|h| HomeRef {
                machine: Some(m.name.clone()),
                ..h.clone()
            });
            let i = here.iter().position(|a| a.account == theirs.account);
            let i = i.unwrap_or_else(|| {
                let taken: BTreeSet<&str> = here.iter().map(|a| a.name.as_str()).collect();
                let label = labels.get(&theirs.account).cloned();
                // What it is called there, unless that means another one here.
                let name = match &label {
                    Some(l) => l.clone(),
                    None if theirs.name.is_empty() || taken.contains(theirs.name.as_str()) => {
                        account_name(&theirs.account, labels)
                    }
                    None => theirs.name.clone(),
                };
                here.push(AccountView {
                    name,
                    label,
                    homes_now: vec![],
                    limits: vec![],
                    ..theirs.clone()
                });
                here.len() - 1
            });
            let a = &mut here[i];
            a.homes_now.extend(places);
            a.agent = a.agent.take().or(theirs.agent.clone());
            a.plan = a.plan.take().or(theirs.plan.clone());
            a.org_name = a.org_name.take().or(theirs.org_name.clone());
            a.last_activity = a.last_activity.max(theirs.last_activity);
            for l in &theirs.limits {
                let same = a.limits.iter().position(|x| {
                    x.window.native_kind == l.window.native_kind && x.window.scope == l.window.scope
                });
                match same {
                    Some(k) if a.limits[k].window.observed_at >= l.window.observed_at => {}
                    Some(k) => a.limits[k] = l.clone(),
                    None => a.limits.push(l.clone()),
                }
            }
            // Read then, shown now.
            for l in &mut a.limits {
                l.age_secs = (now - l.window.observed_at).num_seconds().max(0);
                if l.window.resets_at.is_some_and(|t| t < now) {
                    l.reset_passed = true;
                    l.window.percent = Some(0.0);
                }
            }
        }
    }
    here.sort_by(|a, b| a.name.cmp(&b.name).then(a.account.cmp(&b.account)));
    here
}

/// Sessions on the other machines, each saying where it is. `names`: what the
/// accounts are called in the merged list.
pub fn sessions_there(
    machines: &[Machine],
    names: &BTreeMap<String, String>,
    now: DateTime<Utc>,
) -> Vec<SessionView> {
    let mut out = vec![];
    for (m, r) in heard(machines) {
        for s in &r.sessions {
            let mut s = s.clone();
            s.machine = Some(m.name.clone());
            s.as_of = m.last_seen.filter(|_| !m.current(now));
            if let Some(n) = s.account.as_ref().and_then(|a| names.get(a)) {
                s.account_name = Some(n.clone());
            }
            out.push(s);
        }
    }
    out
}

/// Folders on the other machines, each saying where it is.
pub fn homes_there(machines: &[Machine], names: &BTreeMap<String, String>) -> Vec<HomeView> {
    let mut out = vec![];
    for (m, r) in heard(machines) {
        for h in r
            .homes
            .iter()
            .filter(|h| h.home.status != HomeStatus::Ignored)
        {
            let mut h = h.clone();
            h.machine = Some(m.name.clone());
            if let Some(c) = &mut h.current {
                if let Some(n) = c.account.as_ref().and_then(|a| names.get(a)) {
                    c.account_name = Some(n.clone());
                }
            }
            out.push(h);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn now() -> DateTime<Utc> {
        "2026-03-01T12:00:00Z".parse().unwrap()
    }

    fn account(key: &str, pct: f64, read: &str) -> Value {
        json!({"account": key, "label": null, "name": key, "vendor": "v", "agent": "a",
            "plan": "max", "org_name": null, "yours": true, "email": "me@example.com",
            "homes_now": [{"id": "a:/h/.a", "label": ".a"}], "homes_seen": 1,
            "last_activity": null,
            "limits": [{"agent": "a", "home_id": "a:/h/.a", "account": key, "kind": "weekly",
                "native_kind": "seven_day", "scope": null, "unit": "percent", "percent": pct,
                "used": null, "limit": null, "resets_at": "2026-03-04T00:00:00Z",
                "severity": null, "source": "cache", "observed_at": read,
                "name": "weekly", "reset_passed": false, "age_secs": 0}]})
    }

    fn session(name: &str) -> Value {
        json!({"agent": "a", "home_id": "a:/h/.a", "session_id": "s1", "pid": 7, "alive": true,
            "cwd": "/w/shop", "name": name, "status": "working", "version": null,
            "started_at": null, "status_updated_at": "2026-03-01T11:00:00Z",
            "account": "v:a:o", "account_name": "there", "account_source": "login"})
    }

    fn said(clock: &str, accounts: Value, sessions: Value) -> String {
        let doc = json!({"clock": clock, "machine": {"id": "m1", "fleet": "9.0", "cores": 24, "load": 0.5},
            "accounts": accounts, "homes": [], "sessions": sessions, "later": {"new": 1}});
        format!("Welcome!\nlast login: today\n{MARK}1\n{doc}\n")
    }

    fn machine(name: &str, r: Report) -> Machine {
        Machine {
            name: name.into(),
            way: Way::default(),
            paused: false,
            last_try: None,
            last_seen: Some(now()),
            failures: 0,
            trouble: None,
            report: Some(r),
        }
    }

    #[test]
    fn a_machine_says_how_much_room_it_has_if_that_can_be_true() {
        let said = |m: Value| {
            let head = json!({"clock": "2026-03-01T12:00:00Z", "machine": m,
                "accounts": [], "homes": [], "sessions": []});
            let said = format!("{MARK}1\n{head}\n");
            read_report(&said, now()).unwrap().machine
        };
        let m =
            said(json!({"memory": {"total": 200, "free": 50}, "disk": {"total": 5, "free": 9}}));
        assert_eq!(m.memory.unwrap().used(), 75.0);
        assert_eq!(m.disk, None);
        // From a Fleet that doesn't say.
        assert_eq!(said(json!({"cores": 4})).memory, None);
    }

    #[test]
    fn recent_conversations_come_cleaned_and_on_our_clock() {
        let c = json!({"agent": "a", "session_id": "s1", "home_id": "a:/h", "home_label": ".a",
            "account": null, "account_name": null, "project": "/w/shop", "git_branch": null,
            "first_ts": null, "last_ts": "2026-03-01T12:30:00.000Z", "requests": 1,
            "output_tokens": 2, "title": "Fix\u{1b}[31m it", "alive": false,
            "machine": "somewhere", "newer": 1});
        let said = |list: &str| {
            let said = format!("hello\n{MARK}0\n{{\"clock\":\"2026-03-01T13:00:00Z\"}}\n{list}");
            read_recent(&said, now())
        };
        let got = said(&json!([c, {"odd": true}]).to_string()).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].title.as_deref(), Some("Fix[31m it"));
        assert_eq!(got[0].last_ts.as_deref(), Some("2026-03-01T11:30:00.000Z"));
        assert_eq!(got[0].machine, None);
        assert!(said("").is_err() && read_recent(MISSING, now()).is_err());
    }

    #[test]
    fn a_report_is_read_after_the_noise_and_cleaned() {
        let nasty = "\u{1b}]0;x\u{7}Fix\u{202e} it\u{9b}31m\nnow";
        let odd = json!([session(nasty), {"status": "from the future"}]);
        let r = said(
            "2026-03-01T12:00:03Z",
            json!([account("v:a:o", 40.0, "2026-03-01T11:59:00Z")]),
            odd,
        );
        let r = read_report(&r, now()).unwrap();
        assert_eq!(r.sessions.len(), 1, "what makes no sense is left out");
        assert_eq!(
            r.sessions[0].session.name.as_deref(),
            Some("]0;xFix it31m now")
        );
        assert_eq!(
            (r.accounts[0].email.as_ref(), r.accounts[0].yours),
            (None, None)
        );
        assert_eq!((r.machine.cores, r.machine.format), (Some(24), 1));
        assert!(read_report("Welcome!\n", now()).is_err());
        assert!(read_report(&format!("{MARK}1\n{{\"acc"), now()).is_err());
        assert_eq!(
            read_report("hi\nfleet-missing\n", now())
                .unwrap_err()
                .to_string(),
            "no fleet there"
        );
    }

    #[test]
    fn an_older_fleet_is_read_from_its_three_lists() {
        let said = format!(
            "{MARK}0\n{}\n{}\n{}\n{}\n",
            json!({"clock": "2026-03-01T12:00:00Z", "machine": {"fleet": "0.4.0", "cores": "8", "load": "0.25"}}),
            json!({"accounts": [account("v:a:o", 40.0, "2026-03-01T11:59:00Z")], "errors": []}),
            json!([]),
            json!([session("Upload")]),
        );
        let r = read_report(&said, now()).unwrap();
        assert_eq!((r.accounts.len(), r.sessions.len()), (1, 1));
        assert_eq!(
            (r.machine.format, r.machine.cores, r.machine.load),
            (0, Some(8), Some(0.25))
        );
    }

    #[test]
    fn a_clock_that_is_off_is_put_right() {
        // An hour ahead: what it calls 12:59 was 11:59 here.
        let list = json!([account("v:a:o", 40.0, "2026-03-01T12:59:00Z")]);
        let r = read_report(&said("2026-03-01T13:00:00Z", list, json!([])), now()).unwrap();
        let read = r.accounts[0].limits[0].window.observed_at;
        assert_eq!(read, now() - Duration::minutes(1));
    }

    #[test]
    fn one_row_per_account_with_the_newest_limit() {
        let read = |pct, at| {
            let l = json!([account("v:a:o", pct, at), account("v:b:o", 5.0, at)]);
            read_report(
                &said("2026-03-01T12:00:00Z", l, json!([session("Upload")])),
                now(),
            )
            .unwrap()
        };
        let mut here: AccountView =
            serde_json::from_value(account("v:a:o", 40.0, "2026-03-01T11:00:00Z")).unwrap();
        here.name = "work".into();
        let names = BTreeMap::from([("v:a:o".to_string(), "work".to_string())]);
        let newer = [machine("build", read(70.0, "2026-03-01T11:30:00Z"))];
        let all = merge_accounts(vec![here.clone()], &newer, &names, now());
        assert_eq!(all.len(), 2);
        let work = all.iter().find(|a| a.name == "work").unwrap();
        assert_eq!(work.limits[0].window.percent, Some(70.0));
        assert_eq!(work.limits[0].age_secs, 1800);
        assert_eq!(work.yours, Some(true), "the person's own answer stays");
        let at: Vec<_> = work
            .homes_now
            .iter()
            .map(|h| h.machine.as_deref())
            .collect();
        assert_eq!(at, [None, Some("build")]);
        // An older reading there changes nothing.
        let older = [machine("build", read(30.0, "2026-03-01T10:00:00Z"))];
        let all = merge_accounts(vec![here.clone()], &older, &names, now());
        assert_eq!(
            all.iter().find(|a| a.name == "work").unwrap().limits[0]
                .window
                .percent,
            Some(40.0)
        );
        // Sessions keep their machine, and our name for the account.
        let s = &sessions_there(&newer, &names, now())[0];
        assert_eq!(
            (s.machine.as_deref(), s.account_name.as_deref()),
            (Some("build"), Some("work"))
        );
        assert!(s.as_of.is_none());
        let s = &sessions_there(&newer, &names, now() + Duration::hours(2))[0];
        assert_eq!(s.as_of, Some(now()), "said two hours ago");
        // A paused machine counts for nothing.
        let mut paused = newer;
        paused[0].paused = true;
        assert_eq!(merge_accounts(vec![here], &paused, &names, now()).len(), 1);
    }

    #[test]
    fn ssh_gets_no_flags_from_names_and_quotes_each_hop() {
        for bad in ["-oProxyCommand=x", "a b", "", "a;b", "$(x)"] {
            let way = Way {
                reach: bad.into(),
                ..Way::default()
            };
            assert!(way.check().is_err(), "{bad}");
            let way = Way {
                reach: "ok".into(),
                via: Some(bad.into()),
                ..Way::default()
            };
            assert!(way.check().is_err(), "{bad}");
        }
        let mut way = Way {
            reach: "me@build".into(),
            ..Way::default()
        };
        way.check().unwrap();
        let a = way.ssh(false, "sh -c 'echo hi'");
        assert_eq!(a[a.len() - 3..], ["--", "me@build", "sh -c 'echo hi'"]);
        assert!(a.contains(&"BatchMode=yes".to_string()));
        assert!(a.contains(&"RemoteCommand=none".to_string()));
        assert!(!way.ssh(true, "x").contains(&"BatchMode=yes".to_string()));
        way.via = Some("gate".into());
        let a = way.ssh(false, "sh -c 'echo hi'");
        assert_eq!(a[a.len() - 2], "gate");
        let inner = &a[a.len() - 1];
        assert!(inner.starts_with("ssh -T -o RemoteCommand=none"), "{inner}");
        assert!(
            inner.ends_with("-- me@build 'sh -c '\\''echo hi'\\'''"),
            "{inner}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_scripts_are_shell_and_an_old_fleet_answers() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("old fleet");
        let script = "#!/bin/sh\ncase \"$1\" in report) echo no >&2; exit 2;; --version) echo fleet 0.4.0;; status) echo '{\"accounts\":[]}';; *) echo '[]';; esac\n";
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let ask = |fleet: String| {
            let way = Way {
                reach: "x".into(),
                first: Some("echo hello from the login".into()),
                fleet: Some(fleet),
                ..Way::default()
            };
            let mut c = std::process::Command::new("sh")
                .args(["-s"])
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            use std::io::Write;
            c.stdin
                .take()
                .unwrap()
                .write_all(way.report_script(Some(60), &["sh", "no-such"]).as_bytes())
                .unwrap();
            String::from_utf8(c.wait_with_output().unwrap().stdout).unwrap()
        };
        let r = read_report(&ask(bin.display().to_string()), Utc::now()).unwrap();
        assert_eq!((r.machine.fleet.as_str(), r.machine.format), ("0.4.0", 0));
        assert_eq!(r.machine.has, Some(vec!["sh".to_string()]));
        assert!(
            r.machine.cores.is_some() && r.machine.load.is_some(),
            "{:?}",
            r.machine
        );
        assert!(read_report(&ask("/not/there".into()), Utc::now()).is_err());
    }

    #[test]
    fn an_alias_that_is_a_step_to_the_next_machine() {
        assert_eq!(next_hop("ssh -t DEV03").as_deref(), Some("DEV03"));
        assert_eq!(
            next_hop("/usr/bin/ssh -tA me@dev").as_deref(),
            Some("me@dev")
        );
        for no in [
            "none",
            "tmux attach",
            "ssh -t dev htop",
            "ssh -p 22 dev",
            "ssh",
            "ssh -t $(x)",
        ] {
            assert_eq!(next_hop(no), None, "{no}");
        }
    }

    #[test]
    fn machines_are_kept_asked_in_turn_and_left_alone_when_silent() {
        let s = Store::open_in_memory().unwrap();
        let way = Way {
            reach: "build".into(),
            ..Way::default()
        };
        s.add_machine("Build", &way).unwrap();
        assert!(s.add_machine("build", &way).is_err(), "one of a name");
        for bad in ["-x", "a b", ""] {
            assert!(s.add_machine(bad, &way).is_err());
        }
        assert!(s.machine("BUILD").unwrap().due(now()));
        assert!(s.claim_machine("Build", 20, now()).unwrap());
        assert!(
            !s.claim_machine("Build", 20, now()).unwrap(),
            "one asks at a time"
        );
        s.machine_answered("Build", &Report::default(), now())
            .unwrap();
        let m = s.machine("Build").unwrap();
        assert!(m.current(now()) && !m.due(now()) && m.due(now() + Duration::seconds(60)));
        assert!(!m.current(now() + Duration::minutes(6)));
        for _ in 0..8 {
            s.machine_failed("Build", Trouble::Unreachable, "Connection timed out")
                .unwrap();
        }
        let m = s.machine("Build").unwrap();
        assert!(
            !m.current(now()) && m.report.is_some(),
            "what it said last stays"
        );
        assert!(!m.due(now() + Duration::minutes(9)) && m.due(now() + Duration::minutes(10)));
        s.pause_machine("Build", true).unwrap();
        assert!(!s.machine("Build").unwrap().due(now() + Duration::days(1)));
        s.remove_machine("build").unwrap();
        assert!(s.machine("Build").is_err());
    }

    #[test]
    fn what_ssh_says_decides_who_can_help() {
        assert_eq!(
            trouble_in("me@x: Permission denied (publickey)."),
            Trouble::NeedsLogin
        );
        assert_eq!(
            trouble_in("Host key verification failed."),
            Trouble::NeedsLogin
        );
        assert_eq!(
            trouble_in("ssh: connect to host x port 22: Operation timed out"),
            Trouble::Unreachable
        );
    }
}
