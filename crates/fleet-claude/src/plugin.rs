//! Fleet in Claude Code's own plugin system: a skill and two quiet hooks,
//! installed with `claude plugin` from a folder Fleet writes.

use crate::ClaudeCode;
use anyhow::{bail, Result};
use fleet_core::{AgentAdapter, Fit, Home, Host, PluginHost};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

const MARKETPLACE: &str = include_str!("../../../.claude-plugin/marketplace.json");
const PLUGIN: &str = include_str!("../../../plugins/fleet/.claude-plugin/plugin.json");
const HOOKS: &str = include_str!("../../../plugins/fleet/hooks/hooks.json");
const PLUGIN_ID: &str = "fleet@fleet";

fn version() -> String {
    let v: Option<Value> = serde_json::from_str(PLUGIN).ok();
    v.and_then(|v| v["version"].as_str().map(String::from))
        .unwrap_or_default()
}

/// What `claude plugin list --json` says about Fleet's plugin.
fn fit_of(list: &str, source: &Path) -> Fit {
    let list: Value = serde_json::from_str(list.trim()).unwrap_or(Value::Null);
    let all = list.as_array();
    let Some(p) = all.and_then(|a| a.iter().find(|p| p["id"] == PLUGIN_ID)) else {
        return Fit::Missing;
    };
    let from = p["readFromFolder"].as_str().map(PathBuf::from);
    if !from.is_some_and(|f| f.starts_with(source)) {
        return Fit::Elsewhere;
    }
    if p["version"].as_str() == Some(version().as_str()) {
        Fit::Current
    } else {
        Fit::Old
    }
}

impl ClaudeCode {
    /// `claude <args>` in a home: (it succeeded, what it said).
    fn claude(&self, host: &Host, home: &Home, args: &[&str]) -> Result<(bool, String)> {
        let spec = self.launch_command(home, &[]);
        let env: Vec<_> = spec
            .env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_deref()))
            .collect();
        let wait = Duration::from_secs(120);
        let out = host.run(self.manifest(), &spec.program, args, &env, None, wait)?;
        let mut text = String::from_utf8_lossy(&out.stdout).to_string();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        Ok((out.status.success(), text))
    }
}

impl PluginHost for ClaudeCode {
    fn about(&self) -> &'static str {
        "a plugin: the skill, a line of context when an account is near a limit, and a \
         notification when a turn stops at one"
    }

    fn folder(&self) -> &'static str {
        "claude-plugin"
    }

    fn files(&self, skill: &'static str) -> Vec<(&'static str, &'static str)> {
        vec![
            (".claude-plugin/marketplace.json", MARKETPLACE),
            ("plugins/fleet/.claude-plugin/plugin.json", PLUGIN),
            ("plugins/fleet/hooks/hooks.json", HOOKS),
            ("plugins/fleet/skills/fleet/SKILL.md", skill),
        ]
    }

    fn fit(&self, host: &Host, home: &Home, source: &Path) -> Result<Fit> {
        let (ok, out) = self.claude(host, home, &["plugin", "list", "--json"])?;
        if !ok {
            bail!("`claude plugin list` failed: {}", out.trim());
        }
        Ok(fit_of(&out, source))
    }

    fn add(&self, host: &Host, home: &Home, source: &Path, now: Fit) -> Result<()> {
        let source = source.to_string_lossy();
        let steps = if now == Fit::Missing {
            [
                vec!["plugin", "marketplace", "add", &source, "--scope", "user"],
                vec!["plugin", "install", PLUGIN_ID, "--scope", "user", "-y"],
            ]
        } else {
            [
                vec!["plugin", "marketplace", "update", "fleet"],
                vec!["plugin", "update", PLUGIN_ID, "--scope", "user", "-y"],
            ]
        };
        for args in steps {
            let (ok, out) = self.claude(host, home, &args)?;
            // Adding a marketplace that is already there is fine.
            if !ok && !out.contains("already") {
                bail!("claude {} failed: {}", args.join(" "), out.trim());
            }
        }
        Ok(())
    }

    fn remove(&self, host: &Host, home: &Home) -> Result<()> {
        let off = ["plugin", "uninstall", PLUGIN_ID, "--scope", "user", "-y"];
        for args in [&off[..], &["plugin", "marketplace", "remove", "fleet"]] {
            let (ok, out) = self.claude(host, home, args)?;
            if !ok && !out.contains("not installed") && !out.contains("not found") {
                bail!("claude {} failed: {}", args.join(" "), out.trim());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_its_own_copy_from_others() {
        let at = Path::new("/d/claude-plugin");
        let of = |folder: &str, v: &str| {
            fit_of(
                &serde_json::json!([{"id": PLUGIN_ID, "version": v, "readFromFolder": folder}])
                    .to_string(),
                at,
            )
        };
        let ours = "/d/claude-plugin/plugins/fleet";
        assert_eq!(fit_of("[]", at), Fit::Missing);
        assert_eq!(of(ours, &version()), Fit::Current);
        assert_eq!(of(ours, "0.0.1"), Fit::Old);
        assert_eq!(of("/elsewhere", &version()), Fit::Elsewhere);
    }

    #[test]
    fn the_shipped_files_belong_to_this_build() {
        assert_eq!(version(), env!("CARGO_PKG_VERSION"));
        let m: Value = serde_json::from_str(MARKETPLACE).unwrap();
        assert_eq!(m["plugins"][0]["name"], "fleet");
        assert!(HOOKS.contains("fleet hook stop-failure"));
    }
}
