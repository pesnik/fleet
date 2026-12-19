//! The menu bar app's own preferences, kept next to Fleet's database as
//! `tray.json`, and the pure functions they drive: the menu bar title and
//! limit alerts.

use std::collections::HashMap;
use std::path::PathBuf;

use serde_json::{json, Value};

/// What the menu bar shows next to the icon: nothing (the default, like the
/// battery percentage), a number only when even the account with the most
/// room is running low, or always that account's usage.
pub const MENUBAR: &[&str] = &["none", "low", "best"];
/// "Running low": the account with the most room has used this much.
pub const LOW: f64 = 80.0;
/// Minutes between background limit checks; 0 is never.
pub const REFRESH: &[u64] = &[5, 15, 30, 0];
/// The accent colour: Fleet's own violet, or the system's.
pub const ACCENT: &[&str] = &["fleet", "system"];

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub menubar: String,
    pub refresh_min: u64,
    pub notify: bool,
    pub accent: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            menubar: "none".into(),
            refresh_min: 5,
            notify: true,
            accent: "fleet".into(),
        }
    }
}

/// Fleet's data folder: where its database lives (`$FLEET_DB`'s folder if set).
pub fn data_dir() -> PathBuf {
    if let Some(db) = std::env::var_os("FLEET_DB") {
        if let Some(p) = PathBuf::from(db).parent() {
            return p.to_path_buf();
        }
    }
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("fleet")
}

fn path() -> PathBuf {
    data_dir().join("tray.json")
}

impl Settings {
    pub fn load() -> Self {
        let mut s = Settings::default();
        let v: Value = std::fs::read_to_string(path())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(Value::Null);
        if let Value::Object(m) = v {
            for (k, v) in m {
                // A bad or old value keeps the default rather than failing.
                let _ = s.set(&k, &v);
            }
        }
        s
    }

    pub fn save(&self) -> Result<(), String> {
        std::fs::create_dir_all(data_dir()).map_err(|e| e.to_string())?;
        let text = serde_json::to_string_pretty(&self.to_json()).map_err(|e| e.to_string())?;
        std::fs::write(path(), text).map_err(|e| e.to_string())
    }

    pub fn to_json(&self) -> Value {
        json!({
            "menubar": self.menubar,
            "refresh_min": self.refresh_min,
            "notify": self.notify,
            "accent": self.accent,
        })
    }

    /// Change one setting from the panel; unknown keys and values are refused.
    pub fn set(&mut self, key: &str, v: &Value) -> Result<(), String> {
        let bad = || format!("unexpected value for {key}");
        match key {
            "menubar" => {
                let s = v.as_str().filter(|s| MENUBAR.contains(s)).ok_or_else(bad)?;
                self.menubar = s.into();
            }
            "refresh_min" => {
                let n = v.as_u64().filter(|n| REFRESH.contains(n)).ok_or_else(bad)?;
                self.refresh_min = n;
            }
            "notify" => self.notify = v.as_bool().ok_or_else(bad)?,
            "accent" => {
                let s = v.as_str().filter(|s| ACCENT.contains(s)).ok_or_else(bad)?;
                self.accent = s.into();
            }
            _ => return Err(format!("unknown setting {key}")),
        }
        Ok(())
    }
}

/// Usage of a limit window that hasn't reset since it was read.
fn live(l: &Value) -> Option<f64> {
    if l["reset_passed"].as_bool().unwrap_or(false) {
        return None;
    }
    l["percent"].as_f64()
}

/// An account's highest current usage across its windows.
fn account_peak(a: &Value) -> Option<f64> {
    a["limits"]
        .as_array()?
        .iter()
        .filter_map(live)
        .reduce(f64::max)
}

/// The menu bar title for `mode`. The number is the usage of the signed-in
/// account with the most room (its tightest limit): what you'd get if you
/// switched now. "low" shows it only from [`LOW`] up, "best" always.
pub fn title(status: &Value, mode: &str) -> Option<String> {
    let best = status["accounts"]
        .as_array()?
        .iter()
        .filter(|a| a["homes_now"].as_array().is_some_and(|h| !h.is_empty()))
        .filter_map(account_peak)
        .reduce(f64::min)?;
    match mode {
        "best" => Some(format!("{best:.0}%")),
        "low" if best >= LOW => Some(format!("{best:.0}%")),
        _ => None,
    }
}

/// Alerts for limit windows that crossed 80% or 100% since the last status.
/// `seen` holds the last reading of each (account, window); on the first
/// status (empty `seen`) it only records.
pub fn alerts(seen: &mut HashMap<(String, String), f64>, status: &Value) -> Vec<String> {
    let first = seen.is_empty();
    let mut out = vec![];
    for a in status["accounts"].as_array().into_iter().flatten() {
        let key = a["account"].as_str().unwrap_or_default().to_string();
        let name = a["label"]
            .as_str()
            .or(a["name"].as_str())
            .unwrap_or(&key)
            .to_string();
        for l in a["limits"].as_array().into_iter().flatten() {
            let Some(now) = live(l) else { continue };
            let kind = l["native_kind"].as_str().unwrap_or("limit").to_string();
            let before = seen.insert((key.clone(), kind.clone()), now);
            if first {
                continue;
            }
            let before = before.unwrap_or(0.0);
            let Some(t) = [100.0, 80.0].into_iter().find(|t| before < *t && now >= *t) else {
                continue;
            };
            let what = match kind.as_str() {
                "five_hour" => "5-hour".to_string(),
                "seven_day" => "weekly".to_string(),
                k => k.replace('_', " "),
            };
            let reset = l["resets_at"]
                .as_str()
                .and_then(|r| chrono::DateTime::parse_from_rfc3339(r).ok())
                .map(|r| {
                    let m = (r.timestamp() - chrono::Utc::now().timestamp()).max(0) / 60;
                    if m >= 1440 {
                        format!(" · resets in {}d {}h", m / 1440, m % 1440 / 60)
                    } else {
                        format!(" · resets in {}h {}m", m / 60, m % 60)
                    }
                })
                .unwrap_or_default();
            out.push(if t >= 100.0 {
                format!("{name} is out of its {what} limit{reset}")
            } else {
                format!("{name} has used {now:.0}% of its {what} limit{reset}")
            });
        }
    }
    out
}

/// Show a desktop notification. Best effort: nothing happens where there is
/// no notifier.
pub fn notify(text: &str) {
    let text: String = text.chars().filter(|c| !c.is_control()).collect();
    #[cfg(target_os = "macos")]
    {
        let q = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let _ = std::process::Command::new("osascript")
            .args([
                "-e",
                &format!("display notification \"{}\" with title \"Fleet\"", q(&text)),
            ])
            .status();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("notify-send")
            .args(["Fleet", &text])
            .status();
    }
    #[cfg(windows)]
    let _ = text;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(p5: f64, pw: f64) -> Value {
        json!({"accounts": [
            {"account": "a", "label": "Work", "homes_now": [{"label": "w"}], "limits": [
                {"native_kind": "five_hour", "percent": p5},
                {"native_kind": "seven_day", "percent": pw},
            ]},
            {"account": "b", "name": "b", "homes_now": [], "limits": [
                {"native_kind": "seven_day", "percent": 100.0},
            ]},
        ]})
    }

    #[test]
    fn menu_bar_title_modes() {
        let s = status(10.0, 40.0);
        assert_eq!(title(&s, "best").as_deref(), Some("40%"));
        assert_eq!(title(&s, "low"), None, "plenty of room");
        assert_eq!(title(&s, "none"), None);
        let s = status(10.0, 85.0);
        assert_eq!(title(&s, "low").as_deref(), Some("85%"));
        assert_eq!(Settings::default().menubar, "none");
    }

    #[test]
    fn alerts_fire_once_when_a_window_crosses_a_threshold() {
        let mut seen = HashMap::new();
        assert!(
            alerts(&mut seen, &status(70.0, 50.0)).is_empty(),
            "first status records"
        );
        let a = alerts(&mut seen, &status(85.0, 50.0));
        assert_eq!(a, ["Work has used 85% of its 5-hour limit"]);
        assert!(
            alerts(&mut seen, &status(90.0, 50.0)).is_empty(),
            "no repeat"
        );
        let a = alerts(&mut seen, &status(100.0, 50.0));
        assert_eq!(a, ["Work is out of its 5-hour limit"]);
    }

    #[test]
    fn settings_refuse_odd_values() {
        let mut s = Settings::default();
        assert!(s.set("menubar", &json!("rm -rf")).is_err());
        assert!(s.set("refresh_min", &json!(7)).is_err());
        assert!(s.set("nope", &json!(true)).is_err());
        s.set("refresh_min", &json!(15)).unwrap();
        s.set("accent", &json!("system")).unwrap();
        assert_eq!(s.refresh_min, 15);
        assert_eq!(s.accent, "system");
    }
}
