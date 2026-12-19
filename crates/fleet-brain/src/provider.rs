//! Where a model is, and the key for it. Servers, gateways, marketplaces and
//! programs on this computer all speak the same protocol (chat completions), so
//! a provider is an address, a model and a key: nothing here is made for one.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// A well-known place to start from: an address, so that nobody has to look it up.
pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    pub url: &'static str,
    /// On this computer, so it needs no key and can be looked for.
    pub local: bool,
    /// What its documentation says about asking for a short answer. One that
    /// ignores the wrong switch thinks for minutes, so it isn't left to trying.
    pub quiet: Quiet,
    /// Asks for the list of models most used first, and only those that can hold
    /// a reply to a form.
    pub list: &'static str,
    /// Answers only to a good key; where the list of models is open to all.
    pub check: Option<&'static str>,
    /// Signing in in the browser gives a key, so that nobody has to copy one.
    pub sign_in: Option<SignIn>,
}

/// OAuth with PKCE: the page to open, and where its code is turned into a key.
pub struct SignIn {
    pub page: &'static str,
    pub keys: &'static str,
}

pub const PRESETS: &[Preset] = &[
    Preset {
        id: "openrouter",
        name: "OpenRouter",
        url: "https://openrouter.ai/api/v1",
        local: false,
        quiet: Quiet::Reasoning,
        list: "?sort=most-popular&supported_parameters=structured_outputs",
        check: Some("/key"),
        sign_in: Some(SignIn {
            page: "https://openrouter.ai/auth",
            keys: "https://openrouter.ai/api/v1/auth/keys",
        }),
    },
    Preset {
        id: "ollama",
        name: "Ollama",
        url: "http://localhost:11434/v1",
        local: true,
        quiet: Quiet::Effort,
        list: "",
        check: None,
        sign_in: None,
    },
    Preset {
        id: "llamacpp",
        name: "llama.cpp",
        url: "http://localhost:8080/v1",
        local: true,
        quiet: Quiet::Template,
        list: "",
        check: None,
        sign_in: None,
    },
    Preset {
        id: "lmstudio",
        name: "LM Studio",
        url: "http://localhost:1234/v1",
        local: true,
        quiet: Quiet::Effort,
        list: "",
        check: None,
        sign_in: None,
    },
];

/// Where the key is. The key itself is never in Fleet's own files where the
/// system has a place for it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Key {
    #[default]
    None,
    /// In the macOS Keychain; elsewhere in a file only the person can read.
    Saved,
    /// In this environment variable.
    Env(String),
    /// This command prints it, as with a password manager.
    Command(String),
    /// Just typed, while it is tried out. Never written anywhere.
    #[serde(skip)]
    Typed(String),
}

/// The server wants a key, or another one.
#[derive(Debug)]
pub struct NeedsKey(pub(crate) String);

impl std::fmt::Display for NeedsKey {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NeedsKey {}

/// How to ask for a short answer without long thinking first. Servers differ,
/// and refuse what they don't know; [`crate::try_out`] finds what works.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Quiet {
    /// vLLM, SGLang, llama.cpp: a switch in the model's chat template.
    Template,
    /// Ollama and others.
    Effort,
    /// OpenRouter.
    Reasoning,
    #[default]
    Unset,
}

/// How strictly the server can hold a reply to a form.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Form {
    Schema,
    Json,
    #[default]
    Free,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Provider {
    pub name: String,
    /// Up to and including the version, as in `https://host/v1`.
    pub url: String,
    pub model: String,
    #[serde(default)]
    pub key: Key,
    #[serde(default)]
    pub quiet: Quiet,
    #[serde(default)]
    pub form: Form,
}

/// The address as people paste it, made into the one to call.
pub fn tidy_url(url: &str) -> Result<String> {
    let url = url.trim().trim_end_matches('/');
    let url = url.trim_end_matches("/chat/completions");
    let full = if url.contains("://") {
        url.to_string()
    } else if is_local(url) {
        format!("http://{url}")
    } else {
        format!("https://{url}")
    };
    let (scheme, rest) = full.split_once("://").expect("just made sure");
    if !matches!(scheme, "http" | "https") {
        bail!("the address has to start with https:// or http://");
    }
    if rest.contains('@') {
        bail!("leave the user name and password out of the address; Fleet asks for a key");
    }
    if rest.is_empty() || rest.contains(|c: char| c.is_whitespace() || c.is_control()) {
        bail!("that isn't an address: {url}");
    }
    Ok(if rest.contains('/') {
        full
    } else {
        format!("{full}/v1")
    })
}

fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split('/').next().unwrap_or(rest)
}

fn is_local(url: &str) -> bool {
    let h = host_of(url);
    let name = match h.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(v6),
        None => h.split(':').next().unwrap_or(h),
    };
    name == "localhost" || name == "::1" || name.starts_with("127.")
}

impl Provider {
    pub fn preset(&self) -> Option<&'static Preset> {
        PRESETS.iter().find(|q| q.url == self.url)
    }

    pub fn host(&self) -> &str {
        host_of(&self.url)
    }

    /// Asked on this computer, and as far as its name tells, run on it too:
    /// Ollama passes models called "...cloud" on to its own servers.
    pub fn local(&self) -> bool {
        is_local(&self.url) && !self.model.ends_with("cloud")
    }

    /// Anyone on the way could read what is sent.
    pub fn in_the_open(&self) -> bool {
        self.url.starts_with("http://") && !is_local(&self.url)
    }

    /// A marketplace passes requests on to others, so it is told to use only
    /// those that don't keep them.
    pub(crate) fn passes_on(&self) -> bool {
        let h = self.host();
        h == "openrouter.ai" || h.ends_with(".openrouter.ai")
    }

    /// The key, fetched when it is needed and not kept.
    pub(crate) fn secret(&self, dir: &Path) -> Result<Option<String>> {
        let key = match &self.key {
            Key::None => return Ok(None),
            Key::Env(v) => std::env::var(v).map_err(|_| {
                anyhow!(
                    "${v} isn't set here. The menu bar app doesn't see variables set in a shell \
                     profile; `fleet brain key {}` saves the key instead",
                    self.name
                )
            })?,
            Key::Command(c) => {
                let (sh, flag) = if cfg!(windows) {
                    ("cmd", "/C")
                } else {
                    ("sh", "-c")
                };
                let out = Command::new(sh)
                    .args([flag, c])
                    .stdin(Stdio::null())
                    .output()
                    .context("running the key command")?;
                if !out.status.success() {
                    bail!("the key command failed: {c}");
                }
                String::from_utf8_lossy(&out.stdout).into_owned()
            }
            Key::Saved => vault::get(dir, &self.name)?,
            Key::Typed(k) => k.clone(),
        };
        let key = key.trim().to_string();
        check_key(&key)?;
        Ok(Some(key))
    }
}

fn check_key(key: &str) -> Result<()> {
    // It goes into a header and, on macOS, through a quoted command line.
    if key.is_empty() || !key.chars().all(|c| c.is_ascii_graphic()) || key.contains(['"', '\\']) {
        bail!("that doesn't look like a key");
    }
    Ok(())
}

/// Every provider the person added, and the one in use. Kept as `brain.json`
/// next to Fleet's database.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Brains {
    #[serde(rename = "use", default)]
    pub active: Option<String>,
    #[serde(default)]
    pub providers: Vec<Provider>,
}

fn file(dir: &Path) -> PathBuf {
    dir.join("brain.json")
}

impl Brains {
    pub fn load(dir: &Path) -> Result<Self> {
        match std::fs::read_to_string(file(dir)) {
            Ok(t) => {
                serde_json::from_str(&t).with_context(|| format!("reading {}", file(dir).display()))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        std::fs::create_dir_all(dir)?;
        std::fs::write(file(dir), serde_json::to_string_pretty(self)?)?;
        Ok(())
    }

    pub fn get(&self, name: &str) -> Result<&Provider> {
        let found = self.providers.iter().find(|p| p.name == name);
        found.ok_or_else(|| anyhow!("no brain called {name}; `fleet brain` lists them"))
    }

    /// The one in use. None when it is off.
    pub fn current(&self) -> Option<&Provider> {
        let p = self.get(self.active.as_deref()?).ok()?;
        (!p.model.is_empty()).then_some(p)
    }

    /// Add it, or replace the one with its name, and use it.
    pub fn put(&mut self, p: Provider) {
        self.active = Some(p.name.clone());
        self.keep(p);
    }

    /// The same without using it: signed in, and no model chosen yet.
    pub fn keep(&mut self, p: Provider) {
        match self.providers.iter_mut().find(|q| q.name == p.name) {
            Some(q) => *q = p,
            None => self.providers.push(p),
        }
    }

    pub fn remove(&mut self, name: &str, dir: &Path) -> Result<()> {
        let saved = self.get(name)?.key == Key::Saved;
        self.providers.retain(|p| p.name != name);
        if self.active.as_deref() == Some(name) {
            self.active = None;
        }
        if saved {
            vault::forget(dir, name)?;
        }
        Ok(())
    }

    /// What the faces show: no key, nor where it is.
    pub fn to_json(&self) -> Value {
        let one = |p: &Provider| json!({"name": p.name, "model": p.model, "host": p.host(), "local": p.local(), "place": p.preset().map(|q| q.name)});
        json!({
            "use": self.current().map(|p| &p.name),
            "providers": self.providers.iter().map(one).collect::<Vec<_>>(),
        })
    }
}

/// Save a key the person typed.
pub fn save_key(dir: &Path, name: &str, key: &str) -> Result<()> {
    let key = key.trim();
    check_key(key)?;
    vault::put(dir, name, key)
}

pub fn check_name(name: &str) -> Result<()> {
    let ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    if name.is_empty() || name.len() > 40 || name.starts_with('-') || !name.chars().all(ok) {
        bail!("a name is made of letters, digits, '-', '_' and '.'");
    }
    Ok(())
}

/// The macOS Keychain, through the system's own tool: an item made by Fleet
/// itself would ask for the person's password again after every update. Only
/// items Fleet made, under this one name, are ever looked at.
#[cfg(target_os = "macos")]
mod vault {
    use super::*;

    const SERVICE: &str = "fleet-brain";

    /// One per data folder, so that trying things out elsewhere leaves the
    /// person's own alone.
    fn account(dir: &Path, name: &str) -> String {
        let dir = dir.to_string_lossy().replace(['"', '\\'], "_");
        format!("{name} ({dir})")
    }

    fn run(args: &[&str]) -> Result<std::process::Output> {
        let c = Command::new("/usr/bin/security")
            .args(args)
            .stdin(Stdio::null())
            .output();
        c.context("the Keychain isn't available")
    }

    pub fn get(dir: &Path, name: &str) -> Result<String> {
        let who = account(dir, name);
        let out = run(&["find-generic-password", "-s", SERVICE, "-a", &who, "-w"])?;
        if !out.status.success() {
            bail!(
                "its key isn't in the Keychain any more; `fleet brain key {name}` saves it again"
            );
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// Over standard input: arguments can be seen by other programs.
    pub fn put(dir: &Path, name: &str, key: &str) -> Result<()> {
        let who = account(dir, name);
        let mut c = Command::new("/usr/bin/security")
            .arg("-i")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("the Keychain isn't available")?;
        let line = format!("add-generic-password -U -s {SERVICE} -a \"{who}\" -w \"{key}\"\n");
        c.stdin.take().expect("piped").write_all(line.as_bytes())?;
        c.wait()?;
        // It reports no failure of its own.
        if get(dir, name)?.trim() != key {
            bail!("the Keychain didn't take the key");
        }
        Ok(())
    }

    pub fn forget(dir: &Path, name: &str) -> Result<()> {
        let who = account(dir, name);
        run(&["delete-generic-password", "-s", SERVICE, "-a", &who]).map(|_| ())
    }
}

#[cfg(not(target_os = "macos"))]
mod vault {
    use super::*;
    use std::collections::BTreeMap;

    type Keys = BTreeMap<String, String>;

    fn path(dir: &Path) -> PathBuf {
        dir.join("brain-keys.json")
    }

    fn all(dir: &Path) -> Keys {
        let text = std::fs::read_to_string(path(dir)).unwrap_or_default();
        serde_json::from_str(&text).unwrap_or_default()
    }

    fn write(dir: &Path, keys: &Keys) -> Result<()> {
        std::fs::create_dir_all(dir)?;
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        let mut f = o.open(path(dir))?;
        #[cfg(unix)]
        f.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        f.write_all(serde_json::to_string_pretty(keys)?.as_bytes())?;
        Ok(())
    }

    pub fn get(dir: &Path, name: &str) -> Result<String> {
        let key = all(dir).remove(name);
        key.ok_or_else(|| anyhow!("its key is gone; `fleet brain key {name}` saves it again"))
    }

    pub fn put(dir: &Path, name: &str, key: &str) -> Result<()> {
        let mut keys = all(dir);
        keys.insert(name.into(), key.into());
        write(dir, &keys)
    }

    pub fn forget(dir: &Path, name: &str) -> Result<()> {
        let mut keys = all(dir);
        keys.remove(name);
        write(dir, &keys)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(url: &str) -> Provider {
        Provider {
            name: "x".into(),
            url: tidy_url(url).unwrap(),
            model: "m".into(),
            key: Key::None,
            quiet: Quiet::Unset,
            form: Form::Free,
        }
    }

    #[test]
    fn addresses_as_people_paste_them() {
        let t = |u: &str| tidy_url(u).unwrap();
        assert_eq!(t("llm.example.com"), "https://llm.example.com/v1");
        assert_eq!(t("https://llm.example.com/"), "https://llm.example.com/v1");
        assert_eq!(
            t("https://host/api/v1/chat/completions"),
            "https://host/api/v1"
        );
        assert_eq!(t("localhost:8080"), "http://localhost:8080/v1");
        assert_eq!(t("http://10.0.0.2:8001/v1"), "http://10.0.0.2:8001/v1");
        for bad in ["", "ftp://x", "https://me:pw@host", "two words"] {
            assert!(tidy_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn knows_what_stays_here_and_what_is_readable_on_the_way() {
        assert!(at("localhost:1").local() && at("http://[::1]:1/v1").local());
        assert!(!at("localhost.example.com").local());
        let mut cloud = at("localhost:11434");
        cloud.model = "big:cloud".into();
        assert!(!cloud.local() && !cloud.in_the_open());
        assert!(at("http://10.0.0.2:1").in_the_open());
        assert!(!at("http://127.0.0.1:1").in_the_open() && !at("host").in_the_open());
        assert!(at("openrouter.ai/api/v1").passes_on());
        assert!(!at("notopenrouter.ai").passes_on());
    }

    #[test]
    fn adding_uses_it_and_removing_turns_it_off() {
        let dir = tempfile::tempdir().unwrap();
        let mut b = Brains::load(dir.path()).unwrap();
        assert!(b.current().is_none());
        b.put(at("one.example"));
        b.save(dir.path()).unwrap();
        let mut b = Brains::load(dir.path()).unwrap();
        assert_eq!(b.current().unwrap().host(), "one.example");
        b.put(at("two.example"));
        assert_eq!(b.providers.len(), 1);
        assert!(!b.to_json().to_string().contains("key"));
        b.remove("x", dir.path()).unwrap();
        assert!(b.current().is_none() && b.providers.is_empty());
    }

    #[test]
    fn keys_and_names_that_could_break_out_are_refused() {
        for bad in ["", "a b", "a\"b", "a\\b", "a\nb"] {
            assert!(check_key(bad).is_err(), "{bad:?}");
        }
        assert!(check_key("sk-abc_123.x/y+z=").is_ok());
        assert!(check_name("my-server.2").is_ok());
        for bad in ["", "-x", "a b", "a\"b", "../x"] {
            assert!(check_name(bad).is_err(), "{bad:?}");
        }
    }
}
