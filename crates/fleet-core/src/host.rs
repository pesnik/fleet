//! Capability broker. Adapters do all file and process access through `Host`,
//! which enforces each adapter's manifest and refuses credential locations
//! outright (rule R1 in docs/RESEARCH.md §4).

use crate::adapter::AdapterManifest;
use anyhow::{bail, Context, Result};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;
#[cfg(unix)]
use std::time::Instant;
use wait_timeout::ChildExt;

#[derive(Debug, Clone)]
pub struct Host {
    home: PathBuf,
}

impl Default for Host {
    fn default() -> Self {
        Self::new()
    }
}

impl Host {
    pub fn new() -> Self {
        Self {
            home: dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")),
        }
    }

    /// For tests: pretend `home` is the user's home directory.
    pub fn with_home(home: impl Into<PathBuf>) -> Self {
        Self { home: home.into() }
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    /// Expand a leading `~/`.
    pub fn expand(&self, p: &str) -> PathBuf {
        match p.strip_prefix("~/") {
            Some(rest) => self.home.join(rest),
            None if p == "~" => self.home.clone(),
            None => PathBuf::from(p),
        }
    }

    /// Whether `path` matches one of the manifest's patterns.
    fn listed(&self, patterns: &[String], path: &Path) -> bool {
        patterns.iter().any(|pat| {
            glob::Pattern::new(&self.expand(pat).to_string_lossy())
                .map(|g| {
                    g.matches_path_with(
                        path,
                        glob::MatchOptions {
                            require_literal_separator: false,
                            ..Default::default()
                        },
                    )
                })
                .unwrap_or(false)
        })
    }

    fn check_read(&self, m: &AdapterManifest, path: &Path) -> Result<()> {
        if is_forbidden(path) {
            bail!("refused: {} is a credential location (R1)", path.display());
        }
        let ok = self.listed(&m.reads, path);
        if !ok {
            bail!(
                "refused: {} is outside the {} manifest",
                path.display(),
                m.id
            );
        }
        Ok(())
    }

    /// For reading a file's bytes. Databases are excluded: they can hold
    /// credentials, so they are only read by table, through [`Host::query`].
    fn check_read_whole(&self, m: &AdapterManifest, path: &Path) -> Result<()> {
        self.check_read(m, path)?;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if [".db", ".db-wal", ".sqlite", ".sqlite-wal"]
            .iter()
            .any(|e| name.ends_with(e))
        {
            bail!(
                "refused: {} is a database; query its tables",
                path.display()
            );
        }
        Ok(())
    }

    pub fn exists(&self, m: &AdapterManifest, path: &Path) -> bool {
        self.check_read(m, path).is_ok() && path.exists()
    }

    pub fn read_to_string(&self, m: &AdapterManifest, path: &Path) -> Result<String> {
        self.check_read_whole(m, path)?;
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))
    }

    /// Read bytes from `offset` to EOF (for tailing append-only logs).
    pub fn read_from(&self, m: &AdapterManifest, path: &Path, offset: u64) -> Result<Vec<u8>> {
        use std::io::{Seek, SeekFrom};
        self.check_read_whole(m, path)?;
        let mut f = std::fs::File::open(path)?;
        f.seek(SeekFrom::Start(offset))?;
        let mut buf = Vec::new();
        f.read_to_end(&mut buf)?;
        Ok(buf)
    }

    /// Open a file for streaming, positioned at `offset` (for tailing large append-only logs).
    pub fn open_at(
        &self,
        m: &AdapterManifest,
        path: &Path,
        offset: u64,
    ) -> Result<std::io::BufReader<std::fs::File>> {
        use std::io::{Seek, SeekFrom};
        self.check_read_whole(m, path)?;
        let mut f = std::fs::File::open(path)?;
        f.seek(SeekFrom::Start(offset))?;
        Ok(std::io::BufReader::with_capacity(1 << 20, f))
    }

    /// Paths matching `pattern` (may start with `~/`) that the manifest allows; forbidden ones are omitted.
    pub fn glob(&self, m: &AdapterManifest, pattern: &str) -> Result<Vec<PathBuf>> {
        let pat = self.expand(pattern);
        let mut out: Vec<PathBuf> = glob::glob(&pat.to_string_lossy())?
            .flatten()
            .filter(|p| self.check_read(m, p).is_ok())
            .collect();
        out.sort();
        Ok(out)
    }

    /// Whether a watched file is there and, if so, when it last changed: its
    /// change time, size and (on Unix) file id, as one string to compare. The
    /// file is never opened, so this is allowed for credential files, which is
    /// the point: Fleet learns that a sign-in happened, not what it holds.
    pub fn stamp(&self, m: &AdapterManifest, path: &Path) -> Result<Option<String>> {
        if !self.listed(&m.watches, path) {
            bail!(
                "refused: {} is not watched by the {} manifest",
                path.display(),
                m.id
            );
        }
        let md = match std::fs::metadata(path) {
            Ok(md) => md,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e).with_context(|| format!("looking at {}", path.display())),
        };
        let changed = md
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        #[cfg(unix)]
        let id = std::os::unix::fs::MetadataExt::ino(&md);
        #[cfg(not(unix))]
        let id = 0u64;
        Ok(Some(format!("{changed}:{}:{id}", md.len())))
    }

    pub fn metadata(&self, m: &AdapterManifest, path: &Path) -> Result<std::fs::Metadata> {
        self.check_read(m, path)?;
        Ok(std::fs::metadata(path)?)
    }

    /// Entries of a directory. Listing is allowed when the directory itself
    /// matches the manifest; forbidden entries are omitted.
    pub fn read_dir(&self, m: &AdapterManifest, dir: &Path) -> Result<Vec<PathBuf>> {
        self.check_read(m, dir)?;
        let mut out = Vec::new();
        for e in std::fs::read_dir(dir)? {
            let p = e?.path();
            if !is_forbidden(&p) {
                out.push(p);
            }
        }
        out.sort();
        Ok(out)
    }

    /// Run an allowed program with a timeout. stdin is closed.
    /// `env`: `(name, Some(value))` sets a variable, `(name, None)` removes it.
    pub fn run(
        &self,
        m: &AdapterManifest,
        program: &str,
        args: &[&str],
        env: &[(&str, Option<&str>)],
        cwd: Option<&Path>,
        timeout: Duration,
    ) -> Result<Output> {
        if !m.runs.iter().any(|r| r == program) {
            bail!("refused: {} may not run {program}", m.id);
        }
        let mut cmd = Command::new(self.find_program(program));
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in env {
            match v {
                Some(v) => cmd.env(k, v),
                None => cmd.env_remove(k),
            };
        }
        if let Some(d) = cwd {
            std::fs::create_dir_all(d).ok();
            cmd.current_dir(d);
        }
        let mut child = cmd.spawn().with_context(|| format!("spawning {program}"))?;
        // Drain pipes on threads so a chatty child can't deadlock.
        let mut so = child.stdout.take().unwrap();
        let mut se = child.stderr.take().unwrap();
        let t_out = std::thread::spawn(move || {
            let mut b = Vec::new();
            so.read_to_end(&mut b).ok();
            b
        });
        let t_err = std::thread::spawn(move || {
            let mut b = Vec::new();
            se.read_to_end(&mut b).ok();
            b
        });
        let status = match child.wait_timeout(timeout)? {
            Some(s) => s,
            None => {
                child.kill().ok();
                child.wait().ok();
                bail!("{program} timed out after {}s", timeout.as_secs());
            }
        };
        Ok(Output {
            status,
            stdout: t_out.join().unwrap_or_default(),
            stderr: t_err.join().unwrap_or_default(),
        })
    }

    /// Run one SELECT on an SQLite file the adapter may read, opened read-only.
    /// SQLite itself refuses every table not in the manifest's `db_tables`
    /// (checked while compiling the statement, so joins, subqueries and views
    /// count too) and every statement that isn't a read. `None` when a listed
    /// table or column isn't there, as in another version of the agent.
    pub fn query(
        &self,
        m: &AdapterManifest,
        path: &Path,
        sql: &str,
        params: &[i64],
    ) -> Result<Option<Vec<Vec<serde_json::Value>>>> {
        use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
        use rusqlite::{types::ValueRef, Connection, OpenFlags};
        self.check_read(m, path)?;
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .with_context(|| format!("opening {}", path.display()))?;
        conn.busy_timeout(Duration::from_secs(5))?;
        let tables = m.db_tables.clone();
        conn.authorizer(Some(move |c: AuthContext<'_>| match c.action {
            AuthAction::Select | AuthAction::Recursive => Authorization::Allow,
            AuthAction::Function { function_name } if function_name != "load_extension" => {
                Authorization::Allow
            }
            AuthAction::Read { table_name, .. } if tables.contains(&table_name) => {
                Authorization::Allow
            }
            _ => Authorization::Deny,
        }));
        let mut stmt = match conn.prepare(sql) {
            Ok(s) => s,
            Err(e) => {
                let t = e.to_string();
                if t.contains("no such table") || t.contains("no such column") {
                    return Ok(None);
                }
                return Err(e).with_context(|| format!("reading {}", path.display()));
            }
        };
        let n = stmt.column_count();
        let rows = stmt.query_map(rusqlite::params_from_iter(params), |r| {
            (0..n)
                .map(|i| {
                    Ok(match r.get_ref(i)? {
                        ValueRef::Null | ValueRef::Blob(_) => serde_json::Value::Null,
                        ValueRef::Integer(v) => v.into(),
                        ValueRef::Real(v) => v.into(),
                        ValueRef::Text(t) => String::from_utf8_lossy(t).into(),
                    })
                })
                .collect()
        })?;
        Ok(Some(rows.collect::<rusqlite::Result<_>>()?))
    }

    /// Like [`Host::run`], but the program gets a pseudo-terminal, for agent
    /// CLIs that act differently without one (some take a command's words
    /// as a prompt and start a model turn). Nothing is ever typed into
    /// it. Output has terminal escapes and carriage returns removed; stderr is
    /// merged into stdout. Unix only.
    #[cfg(unix)]
    pub fn run_tty(
        &self,
        m: &AdapterManifest,
        program: &str,
        args: &[&str],
        env: &[(&str, Option<&str>)],
        cwd: Option<&Path>,
        timeout: Duration,
    ) -> Result<Output> {
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        if !m.runs.iter().any(|r| r == program) {
            bail!("refused: {} may not run {program}", m.id);
        }
        let (mut master, mut slave) = (0, 0);
        let mut size = libc::winsize {
            ws_row: 50,
            ws_col: 200,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let rc = unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::addr_of_mut!(size),
            )
        };
        if rc != 0 {
            bail!(
                "opening a pseudo-terminal: {}",
                std::io::Error::last_os_error()
            );
        }
        let (master, slave) =
            unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
        // The child must not inherit the master, or the end of output never comes.
        unsafe { libc::fcntl(master.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };

        let mut cmd = Command::new(self.find_program(program));
        cmd.args(args)
            .stdin(Stdio::from(slave.try_clone()?))
            .stdout(Stdio::from(slave.try_clone()?))
            .stderr(Stdio::from(slave))
            .env("TERM", "xterm-256color")
            .env("NO_COLOR", "1");
        for (k, v) in env {
            match v {
                Some(v) => cmd.env(k, v),
                None => cmd.env_remove(k),
            };
        }
        if let Some(d) = cwd {
            std::fs::create_dir_all(d).ok();
            cmd.current_dir(d);
        }
        let mut child = cmd.spawn().with_context(|| format!("spawning {program}"))?;
        drop(cmd); // closes our copies of the slave

        // Read until the program ends. A background helper it leaves behind
        // can hold the terminal open, so stop shortly after it exits.
        let start = Instant::now();
        let mut out = Vec::new();
        let mut exited: Option<(std::process::ExitStatus, Instant)> = None;
        loop {
            let mut pfd = libc::pollfd {
                fd: master.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let ready = unsafe { libc::poll(&mut pfd, 1, 50) };
            let mut eof = false;
            if ready > 0 {
                let mut b = [0u8; 8192];
                let n = unsafe { libc::read(master.as_raw_fd(), b.as_mut_ptr().cast(), b.len()) };
                match n {
                    n if n > 0 => out.extend_from_slice(&b[..n as usize]),
                    // 0 (macOS) or EIO (Linux): every copy of the slave is closed.
                    _ => eof = true,
                }
            }
            if exited.is_none() {
                if let Some(s) = child.try_wait()? {
                    exited = Some((s, Instant::now()));
                }
            }
            if let Some((_, t)) = exited {
                if eof || t.elapsed() > Duration::from_millis(300) {
                    break;
                }
            }
            if start.elapsed() > timeout {
                child.kill().ok();
                child.wait().ok();
                bail!("{program} timed out after {}s", timeout.as_secs());
            }
            if eof {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        Ok(Output {
            status: exited.expect("the loop ends after the exit").0,
            stdout: plain_text(&out),
            stderr: Vec::new(),
        })
    }

    /// Talk to a program that speaks line-delimited JSON-RPC on stdin/stdout.
    /// Messages go in order; one with an `id` waits for its answer before the
    /// next is sent. Returns the answers. The program is stopped afterwards.
    #[allow(clippy::too_many_arguments)] // run's, plus the messages
    pub fn rpc(
        &self,
        m: &AdapterManifest,
        program: &str,
        args: &[&str],
        env: &[(&str, Option<&str>)],
        cwd: Option<&Path>,
        messages: &[serde_json::Value],
        timeout: Duration,
    ) -> Result<Vec<serde_json::Value>> {
        use std::io::{BufRead, Write};
        if !m.runs.iter().any(|r| r == program) {
            bail!("refused: {} may not run {program}", m.id);
        }
        let mut cmd = Command::new(self.find_program(program));
        cmd.args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for (k, v) in env {
            match v {
                Some(v) => cmd.env(k, v),
                None => cmd.env_remove(k),
            };
        }
        if let Some(d) = cwd {
            std::fs::create_dir_all(d).ok();
            cmd.current_dir(d);
        }
        let mut child = cmd.spawn().with_context(|| format!("spawning {program}"))?;
        let mut to = child.stdin.take().unwrap();
        let from = std::io::BufReader::new(child.stdout.take().unwrap());
        let (tx, rx) = std::sync::mpsc::channel::<serde_json::Value>();
        std::thread::spawn(move || {
            for line in from.lines().map_while(|l| l.ok()) {
                if let Ok(v) = serde_json::from_str(&line) {
                    if tx.send(v).is_err() {
                        break;
                    }
                }
            }
        });
        let end = std::time::Instant::now() + timeout;
        let mut talk = || -> Result<Vec<serde_json::Value>> {
            let mut answers = Vec::new();
            for msg in messages {
                writeln!(to, "{msg}").with_context(|| format!("writing to {program}"))?;
                to.flush()?;
                let Some(id) = msg.get("id") else { continue };
                loop {
                    let left = end.saturating_duration_since(std::time::Instant::now());
                    let v = rx.recv_timeout(left).map_err(|e| match e {
                        std::sync::mpsc::RecvTimeoutError::Timeout => {
                            anyhow::anyhow!("{program} timed out after {}s", timeout.as_secs())
                        }
                        _ => anyhow::anyhow!("{program} ended without an answer"),
                    })?;
                    // Its own requests carry ids too, but also a method.
                    if v.get("id") == Some(id) && v.get("method").is_none() {
                        answers.push(v);
                        break;
                    }
                }
            }
            Ok(answers)
        };
        let result = talk();
        drop(to); // the end of input asks it to stop
        if !matches!(child.wait_timeout(Duration::from_secs(2)), Ok(Some(_))) {
            child.kill().ok();
            child.wait().ok();
        }
        result
    }

    /// Not available without Unix pseudo-terminals.
    #[cfg(not(unix))]
    pub fn run_tty(
        &self,
        m: &AdapterManifest,
        program: &str,
        _args: &[&str],
        _env: &[(&str, Option<&str>)],
        _cwd: Option<&Path>,
        _timeout: Duration,
    ) -> Result<Output> {
        if !m.runs.iter().any(|r| r == program) {
            bail!("refused: {} may not run {program}", m.id);
        }
        bail!("reading {program} needs a pseudo-terminal, which Fleet doesn't have on this system yet")
    }

    /// Where `program` is: the PATH, else the usual install folders. Apps
    /// started at login get a short PATH without ~/.local/bin or Homebrew.
    fn find_program(&self, program: &str) -> PathBuf {
        let on_path = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file()))
            .unwrap_or(false);
        if on_path || program.contains('/') {
            return program.into();
        }
        [
            self.home.join(".local/bin"),
            "/opt/homebrew/bin".into(),
            "/usr/local/bin".into(),
            self.home.join(".bun/bin"),
            self.home.join(".npm-global/bin"),
            self.home.join(".volta/bin"),
            self.home.join(".cargo/bin"),
        ]
        .iter()
        .map(|d: &PathBuf| d.join(program))
        .find(|p| p.is_file())
        .unwrap_or_else(|| program.into())
    }

    /// Copy `from` (readable under the manifest) to `to` (inside a `writes`
    /// pattern). Creates parent dirs; refuses to overwrite and refuses
    /// credential locations on either side.
    pub fn copy_new(&self, m: &AdapterManifest, from: &Path, to: &Path) -> Result<()> {
        self.check_read_whole(m, from)?;
        self.check_write(m, to)?;
        if let Some(dir) = to.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut src = std::fs::File::open(from)?;
        let mut dst = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(to)
            .with_context(|| format!("creating {}", to.display()))?;
        std::io::copy(&mut src, &mut dst)?;
        Ok(())
    }

    fn check_write(&self, m: &AdapterManifest, to: &Path) -> Result<()> {
        if is_forbidden(to) {
            bail!("refused: {} is a credential location (R1)", to.display());
        }
        let up = |c| matches!(c, std::path::Component::ParentDir);
        let ok = !to.components().any(up)
            && m.writes.iter().any(|pat| {
                glob::Pattern::new(&self.expand(pat).to_string_lossy())
                    .map(|g| g.matches_path(to))
                    .unwrap_or(false)
            });
        if !ok {
            bail!("refused: {} may not write {}", m.id, to.display());
        }
        Ok(())
    }

    /// How a log that only ever grows compares with the copy at `to`. An error
    /// if each has something the other lacks.
    pub fn compare(&self, m: &AdapterManifest, log: &[u8], to: &Path) -> Result<Brought> {
        self.check_write(m, to)?;
        if !to.exists() {
            return Ok(Brought::New);
        }
        let there = self.read_from(m, to, 0)?;
        Ok(if there == log {
            Brought::Same
        } else if log.starts_with(&there) {
            Brought::Longer
        } else if there.starts_with(log) {
            Brought::Newer
        } else {
            bail!("{} went on separately", to.display())
        })
    }

    /// Put a log that only ever grows at `to` (inside a `writes` pattern). A
    /// copy that is there only gets what it lacks: nothing is overwritten.
    pub fn bring(&self, m: &AdapterManifest, log: &[u8], to: &Path) -> Result<Brought> {
        use std::io::Write;
        let how = self.compare(m, log, to)?;
        let mut open = std::fs::OpenOptions::new();
        let from = match how {
            Brought::Same | Brought::Newer => return Ok(how),
            Brought::New => {
                if let Some(dir) = to.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                open.write(true).create_new(true);
                #[cfg(unix)]
                std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
                0
            }
            Brought::Longer => {
                open.append(true);
                usize::try_from(std::fs::metadata(to)?.len())?
            }
        };
        let mut f = open
            .open(to)
            .with_context(|| format!("writing {}", to.display()))?;
        if let Err(e) = f.write_all(&log[from.min(log.len())..]) {
            // Half a line would spoil it: back to how it was.
            if how == Brought::New {
                std::fs::remove_file(to).ok();
            } else {
                f.set_len(from as u64).ok();
            }
            return Err(e).with_context(|| format!("writing {}", to.display()));
        }
        Ok(how)
    }

    /// Directory for scratch files (e.g. a neutral cwd for probes).
    pub fn cache_dir(&self) -> PathBuf {
        dirs::cache_dir()
            .unwrap_or_else(|| self.home.join(".cache"))
            .join("fleet")
    }
}

/// What [`Host::bring`] found and did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Brought {
    New,
    /// The copy there lacked the end and got it.
    Longer,
    Same,
    /// The copy there has gone on further: left alone.
    Newer,
}

/// Whether a process with this id is running.
pub fn process_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        match i32::try_from(pid) {
            // pid 0 would signal our own process group.
            Ok(p) if p > 0 => unsafe { libc::kill(p, 0) == 0 },
            _ => false,
        }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ACCESS_DENIED};
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        // What GetExitCodeProcess reports while a process runs.
        const STILL_ACTIVE: u32 = 259;
        if pid == 0 {
            return false;
        }
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                // Another user's process exists but may not be opened.
                return GetLastError() == ERROR_ACCESS_DENIED;
            }
            let mut code = 0u32;
            let ok = GetExitCodeProcess(h, &mut code) != 0;
            CloseHandle(h);
            ok && code == STILL_ACTIVE
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
        true
    }
}

/// Terminal output as plain text: no CSI/OSC escapes, no carriage returns,
/// no other control bytes but newline and tab.
#[cfg(unix)]
fn plain_text(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match (b[i], b.get(i + 1)) {
            (0x1b, Some(b'[')) => {
                i += 2;
                while i < b.len() && !(0x40..=0x7e).contains(&b[i]) {
                    i += 1;
                }
            }
            (0x1b, Some(b']')) => {
                // Ends with BEL or ESC \.
                i += 2;
                while i < b.len() && b[i] != 0x07 {
                    if b[i] == 0x1b && b.get(i + 1) == Some(&b'\\') {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
            }
            (0x1b, Some(_)) => i += 1,
            (c, _) if c == b'\n' || c == b'\t' || c >= 0x20 && c != 0x7f => out.push(c),
            _ => {}
        }
        i += 1;
    }
    out
}

/// Paths no adapter may ever open, regardless of manifest.
pub fn is_forbidden(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let s = path.to_string_lossy();
    name == ".credentials.json"
        || name.ends_with(".key")
        || name == "auth.json"
        || name == "mcp_credentials.json"
        || name == "mcp-auth.json"
        || name == "account.json"
        || name == "unified-install-secret"
        || name.starts_with(".env")
        || s.contains("/Library/Keychains")
        || s.contains("/.config/anthropic/credentials")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest() -> AdapterManifest {
        AdapterManifest {
            id: "t",
            name: "t",
            reads: vec!["~/.agent*/**".into(), "~/.agent*".into()],
            writes: vec!["~/.agent-b/**".into()],
            runs: vec!["echo".into()],
            db_tables: vec![],
            watches: vec!["~/.agent*/auth.json".into()],
            vendor_terms: vec![],
            min_probe_interval_secs: 0,
        }
    }

    #[test]
    fn a_watched_file_is_stamped_never_read() {
        let dir = std::env::temp_dir().join(format!("fleet-stamp-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".agent")).unwrap();
        let h = Host::with_home(&dir);
        let m = manifest();
        let auth = dir.join(".agent/auth.json");
        assert_eq!(h.stamp(&m, &auth).unwrap(), None, "not there yet");
        std::fs::write(&auth, "secret").unwrap();
        let first = h.stamp(&m, &auth).unwrap().expect("there now");
        std::fs::write(&auth, "another secret").unwrap();
        let second = h.stamp(&m, &auth).unwrap().expect("still there");
        assert_ne!(first, second, "a rewrite shows");
        assert!(!second.contains("secret"));
        // Watching gives no read, and the stamp is only for what is watched.
        assert!(h.read_to_string(&m, &auth).is_err());
        assert!(h.stamp(&m, &dir.join(".agent/state.json")).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn refuses_credentials_even_inside_manifest() {
        let dir = std::env::temp_dir().join(format!("fleet-host-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".agent")).unwrap();
        std::fs::write(dir.join(".agent/.credentials.json"), "secret").unwrap();
        std::fs::write(dir.join(".agent/state.json"), "{}").unwrap();
        let h = Host::with_home(&dir);
        let m = manifest();
        assert!(h
            .read_to_string(&m, &dir.join(".agent/.credentials.json"))
            .is_err());
        assert_eq!(
            h.read_to_string(&m, &dir.join(".agent/state.json"))
                .unwrap(),
            "{}"
        );
        let listed = h.read_dir(&m, &dir.join(".agent")).unwrap();
        assert!(listed.iter().all(|p| !p.ends_with(".credentials.json")));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_log_that_comes_back_is_only_ever_extended() {
        let dir = tempfile::tempdir().unwrap();
        let (h, m) = (Host::with_home(dir.path()), manifest());
        let to = dir.path().join(".agent-b/p/s.jsonl");
        let is = || std::fs::read_to_string(&to).unwrap();
        assert_eq!(h.bring(&m, b"1\n", &to).unwrap(), Brought::New);
        assert_eq!(h.bring(&m, b"1\n2\n", &to).unwrap(), Brought::Longer);
        assert_eq!(is(), "1\n2\n");
        assert_eq!(h.bring(&m, b"1\n2\n", &to).unwrap(), Brought::Same);
        assert_eq!(h.bring(&m, b"1\n", &to).unwrap(), Brought::Newer);
        assert!(h.bring(&m, b"1\n3\n", &to).is_err());
        assert_eq!(is(), "1\n2\n");
        for bad in [
            ".agent-b/../x.jsonl",
            ".agent-a/t.jsonl",
            ".agent-b/auth.json",
        ] {
            assert!(h.bring(&m, b"x", &dir.path().join(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn copy_new_never_overwrites_and_stays_in_writes() {
        let dir = std::env::temp_dir().join(format!("fleet-copy-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".agent-a")).unwrap();
        std::fs::write(dir.join(".agent-a/s.jsonl"), "x").unwrap();
        let h = Host::with_home(&dir);
        let m = manifest();
        let to = dir.join(".agent-b/p/s.jsonl");
        h.copy_new(&m, &dir.join(".agent-a/s.jsonl"), &to).unwrap();
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "x");
        assert!(h.copy_new(&m, &dir.join(".agent-a/s.jsonl"), &to).is_err());
        assert!(h
            .copy_new(
                &m,
                &dir.join(".agent-a/s.jsonl"),
                &dir.join(".agent-a/t.jsonl")
            )
            .is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn refuses_outside_manifest_and_unlisted_programs() {
        let h = Host::with_home("/nonexistent-home");
        let m = manifest();
        assert!(h.read_to_string(&m, Path::new("/etc/hosts")).is_err());
        assert!(h
            .run(&m, "ls", &[], &[], None, Duration::from_secs(1))
            .is_err());
        let out = h
            .run(&m, "echo", &["hi"], &[], None, Duration::from_secs(5))
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "hi");
    }

    #[cfg(unix)]
    #[test]
    fn a_pseudo_terminal_looks_like_a_terminal_and_gives_plain_output() {
        let h = Host::with_home("/nonexistent-home");
        let mut m = manifest();
        m.runs = vec!["sh".into()];
        let script = "test -t 0 && test -t 1 && test -t 2 && printf '\\033[32m{\"ok\":1}\\033[0m\\n'; exit 3";
        let out = h
            .run_tty(
                &m,
                "sh",
                &["-c", script],
                &[],
                None,
                Duration::from_secs(10),
            )
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "{\"ok\":1}\n");
        assert_eq!(out.status.code(), Some(3));
        // A helper left running with the terminal open doesn't hang the read.
        let t = Instant::now();
        h.run_tty(
            &m,
            "sh",
            &["-c", "sleep 5 & echo hi"],
            &[],
            None,
            Duration::from_secs(4),
        )
        .unwrap();
        assert!(t.elapsed() < Duration::from_secs(3));
        assert!(h
            .run_tty(
                &m,
                "sh",
                &["-c", "sleep 9"],
                &[],
                None,
                Duration::from_millis(300)
            )
            .is_err());
        assert!(h
            .run_tty(&m, "ls", &[], &[], None, Duration::from_secs(1))
            .is_err());
    }

    #[cfg(unix)]
    #[test]
    fn escapes_are_removed() {
        assert_eq!(
            plain_text(b"\x1b]0;title\x07a\x1b[1;2mb\r\n\x1b[?25hc"),
            b"ab\nc"
        );
    }

    #[test]
    fn a_query_sees_only_the_tables_in_the_manifest() {
        let dir = std::env::temp_dir().join(format!("fleet-host-db-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".agent")).unwrap();
        let db = dir.join(".agent/a.db");
        std::fs::remove_file(&db).ok();
        let c = rusqlite::Connection::open(&db).unwrap();
        c.execute_batch(
            "CREATE TABLE msg(id INTEGER, data TEXT);
             INSERT INTO msg VALUES (1, '{\"n\":7}'), (2, '{}');
             CREATE TABLE credential(value TEXT);
             INSERT INTO credential VALUES ('secret');
             CREATE VIEW sly AS SELECT value FROM credential;",
        )
        .unwrap();
        drop(c);
        let h = Host::with_home(&dir);
        let mut m = manifest();
        m.db_tables = vec!["msg", "sly", "later"];
        let q = |sql: &str, p: &[i64]| h.query(&m, &db, sql, p);
        let rows = q(
            "SELECT id, json_extract(data,'$.n') FROM msg WHERE id<?1",
            &[2],
        );
        assert_eq!(
            rows.unwrap().unwrap(),
            [[serde_json::json!(1), serde_json::json!(7)]]
        );
        for refused in [
            "SELECT value FROM credential",
            "SELECT count(*) FROM credential",
            "SELECT id, (SELECT value FROM credential) FROM msg",
            "SELECT m.id FROM msg m JOIN credential c",
            "SELECT * FROM sly",
            "SELECT sql FROM sqlite_master",
            "DELETE FROM msg",
            "PRAGMA table_info(msg)",
            "ATTACH 'x.db' AS x",
        ] {
            assert!(q(refused, &[]).is_err(), "{refused}");
        }
        assert!(h.read_to_string(&m, &db).is_err() && h.read_from(&m, &db, 0).is_err());
        assert!(q("SELECT id FROM later", &[]).unwrap().is_none());
        assert!(q("SELECT nope FROM msg", &[]).unwrap().is_none());
        assert!(h.query(&m, &dir.join("b.db"), "SELECT 1", &[]).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn rpc_matches_answers_to_questions() {
        let h = Host::with_home("/nonexistent-home");
        let mut m = manifest();
        m.runs = vec!["sh".into()];
        // Answers each question, with noise and a request of its own in between.
        let server = r#"while read -r l; do case "$l" in
            *'"id":1'*) echo 'log line'; echo '{"method":"note"}'; echo '{"id":2,"method":"ask"}'; echo '{"id":1,"result":"a"}';;
            *'"id":2'*) echo '{"id":2,"result":"b"}';;
            *'"id":3'*) sleep 9;; esac; done"#;
        let go = |msgs: &[serde_json::Value], ms| {
            h.rpc(
                &m,
                "sh",
                &["-c", server],
                &[],
                None,
                msgs,
                Duration::from_millis(ms),
            )
        };
        let q = |i: i32| serde_json::json!({ "id": i });
        let r = go(&[q(1), serde_json::json!({"method": "ready"}), q(2)], 5000).unwrap();
        assert_eq!(
            (&r[0]["result"], &r[1]["result"]),
            (&"a".into(), &"b".into())
        );
        assert!(go(&[q(3)], 300).is_err());
        assert!(h
            .rpc(&m, "ls", &[], &[], None, &[], Duration::from_secs(1))
            .is_err());
    }
}
