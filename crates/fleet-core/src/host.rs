//! Capability broker. Adapters do all file and process access through `Host`,
//! which enforces each adapter's manifest and refuses credential locations
//! outright (rule R1 in docs/RESEARCH.md §4).

use crate::adapter::AdapterManifest;
use anyhow::{bail, Context, Result};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;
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

    fn check_read(&self, m: &AdapterManifest, path: &Path) -> Result<()> {
        if is_forbidden(path) {
            bail!("refused: {} is a credential location (R1)", path.display());
        }
        let ok = m.reads.iter().any(|pat| {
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
        });
        if !ok {
            bail!(
                "refused: {} is outside the {} manifest",
                path.display(),
                m.id
            );
        }
        Ok(())
    }

    pub fn exists(&self, m: &AdapterManifest, path: &Path) -> bool {
        self.check_read(m, path).is_ok() && path.exists()
    }

    pub fn read_to_string(&self, m: &AdapterManifest, path: &Path) -> Result<String> {
        self.check_read(m, path)?;
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))
    }

    /// Read bytes from `offset` to EOF (for tailing append-only logs).
    pub fn read_from(&self, m: &AdapterManifest, path: &Path, offset: u64) -> Result<Vec<u8>> {
        use std::io::{Seek, SeekFrom};
        self.check_read(m, path)?;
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
        self.check_read(m, path)?;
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
        let mut cmd = Command::new(program);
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

    /// Copy `from` (readable under the manifest) to `to` (inside a `writes`
    /// pattern). Creates parent dirs; refuses to overwrite and refuses
    /// credential locations on either side.
    pub fn copy_new(&self, m: &AdapterManifest, from: &Path, to: &Path) -> Result<()> {
        self.check_read(m, from)?;
        if is_forbidden(to) {
            bail!("refused: {} is a credential location (R1)", to.display());
        }
        let ok = m.writes.iter().any(|pat| {
            glob::Pattern::new(&self.expand(pat).to_string_lossy())
                .map(|g| g.matches_path(to))
                .unwrap_or(false)
        });
        if !ok {
            bail!("refused: {} may not write {}", m.id, to.display());
        }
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

    /// Directory for scratch files (e.g. a neutral cwd for probes).
    pub fn cache_dir(&self) -> PathBuf {
        dirs::cache_dir()
            .unwrap_or_else(|| self.home.join(".cache"))
            .join("fleet")
    }
}

/// Paths no adapter may ever open, regardless of manifest.
pub fn is_forbidden(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let s = path.to_string_lossy();
    name == ".credentials.json"
        || name.ends_with(".key")
        || name == "auth.json"
        || name == "mcp_credentials.json"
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
            vendor_terms: vec![],
            min_probe_interval_secs: 0,
        }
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
}
