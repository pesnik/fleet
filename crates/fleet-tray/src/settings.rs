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
/// The pet's size: fitted to the screen, or a step smaller or larger.
pub const PET_SIZE: &[&str] = &["small", "auto", "large"];
/// When it can be heard.
pub const PET_VOICE: &[&str] = &["off", "needs", "all"];
/// Which character it is.
pub const PET_KIND: &[&str] = &["calico", "ginger", "grey", "black", "persian"];
/// The accent colour: Fleet's own violet, or the system's.
pub const ACCENT: &[&str] = &["fleet", "system"];

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub menubar: String,
    pub refresh_min: u64,
    pub notify: bool,
    pub accent: String,
    /// The pet on the desktop, and where the person put it.
    pub pet: bool,
    pub pet_kind: String,
    /// A small one beside it for every session; free to walk the whole screen.
    pub pet_crew: bool,
    pub pet_roam: bool,
    /// It wears a captain's cap.
    pub pet_cap: bool,
    /// With a brain, it decides what to do next itself, now and then.
    pub pet_think: bool,
    /// When it can be heard: never, when work needs the person, or always.
    pub pet_voice: String,
    pub pet_size: String,
    pub pet_at: Option<(f64, f64)>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            menubar: "none".into(),
            refresh_min: 5,
            notify: true,
            accent: "fleet".into(),
            pet: false,
            pet_kind: "calico".into(),
            pet_crew: true,
            pet_roam: true,
            pet_cap: false,
            pet_think: false,
            pet_voice: "off".into(),
            pet_size: "auto".into(),
            pet_at: None,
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
            "pet": self.pet,
            "pet_kind": self.pet_kind,
            "pet_crew": self.pet_crew,
            "pet_roam": self.pet_roam,
            "pet_cap": self.pet_cap,
            "pet_think": self.pet_think,
            "pet_voice": self.pet_voice,
            "pet_size": self.pet_size,
            "pet_at": self.pet_at,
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
            "pet" => self.pet = v.as_bool().ok_or_else(bad)?,
            "pet_crew" => self.pet_crew = v.as_bool().ok_or_else(bad)?,
            "pet_roam" => self.pet_roam = v.as_bool().ok_or_else(bad)?,
            "pet_cap" => self.pet_cap = v.as_bool().ok_or_else(bad)?,
            "pet_think" => self.pet_think = v.as_bool().ok_or_else(bad)?,
            "pet_kind" => {
                let s = v
                    .as_str()
                    .filter(|s| PET_KIND.contains(s))
                    .ok_or_else(bad)?;
                self.pet_kind = s.into();
            }
            "pet_voice" => {
                let s = v
                    .as_str()
                    .filter(|s| PET_VOICE.contains(s))
                    .ok_or_else(bad)?;
                self.pet_voice = s.into();
            }
            "pet_size" => {
                let s = v
                    .as_str()
                    .filter(|s| PET_SIZE.contains(s))
                    .ok_or_else(bad)?;
                self.pet_size = s.into();
            }
            "pet_at" => {
                self.pet_at = match (v[0].as_f64(), v[1].as_f64()) {
                    (Some(x), Some(y)) => Some((x, y)),
                    _ => None,
                }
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

/// Which alert each limit window last raised: 0, 80 or 100. Windows are
/// told apart by account, kind and scope: an account can have a weekly limit
/// at 100% and a scoped weekly limit (one model) at 0% at the same time.
#[derive(Default)]
pub struct Alerted {
    level: HashMap<(String, String, String), f64>,
    started: bool,
}

/// Alerts for limit windows that reached 80% or 100%. Each crossing alerts
/// once; a window alerts again only after its usage falls 10 points below
/// the level it alerted at (after a reset, say), so readings that wobble
/// around a threshold stay quiet. The first status only records.
pub fn alerts(seen: &mut Alerted, status: &Value) -> Vec<String> {
    let first = !seen.started;
    seen.started = true;
    let mut out = vec![];
    for a in status["accounts"].as_array().into_iter().flatten() {
        let account = a["account"].as_str().unwrap_or_default().to_string();
        let name = a["label"]
            .as_str()
            .or(a["name"].as_str())
            .unwrap_or(&account)
            .to_string();
        for l in a["limits"].as_array().into_iter().flatten() {
            let Some(now) = live(l) else { continue };
            let kind = l["native_kind"].as_str().unwrap_or("limit").to_string();
            let scope = l["scope"].as_str().unwrap_or_default().to_string();
            let level = [100.0, 80.0].into_iter().find(|t| now >= *t).unwrap_or(0.0);
            let key = (account.clone(), kind.clone(), scope.clone());
            let before = seen.level.get(&key).copied();
            let raise = !first && level > before.unwrap_or(0.0);
            let rearm = before.is_some_and(|b| now < b - 10.0);
            if first || raise || rearm || before.is_none() {
                seen.level.insert(key, level);
            }
            if !raise {
                continue;
            }
            // The words Fleet uses everywhere; an older fleet gives none.
            let what = match l["name"].as_str() {
                Some(n) if !n.is_empty() => n.to_string(),
                _ if scope.is_empty() => kind.replace('_', " "),
                _ => format!("{} ({scope})", kind.replace('_', " ")),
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
            out.push(if level >= 100.0 {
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
                {"native_kind": "five_hour", "name": "5-hour", "percent": p5},
                {"native_kind": "seven_day", "name": "weekly", "percent": pw},
            ]},
            {"account": "b", "name": "b", "homes_now": [], "limits": [
                {"native_kind": "seven_day", "name": "weekly", "percent": 100.0},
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
        let mut seen = Alerted::default();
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
        assert!(
            alerts(&mut seen, &status(79.0, 50.0)).is_empty(),
            "a wobble"
        );
        assert!(
            alerts(&mut seen, &status(81.0, 50.0)).is_empty(),
            "stays quiet"
        );
        let a = alerts(&mut seen, &status(100.0, 50.0));
        assert_eq!(a, ["Work is out of its 5-hour limit"]);
        // After a reset the window can alert again.
        assert!(alerts(&mut seen, &status(5.0, 50.0)).is_empty());
        assert_eq!(alerts(&mut seen, &status(82.0, 50.0)).len(), 1);
    }

    #[test]
    fn a_scoped_window_is_not_the_same_window() {
        // One account: weekly at 100%, weekly for one model at 0%. Every
        // status used to look like 0 → 100 and alert each minute.
        let s = json!({"accounts": [{"account": "a", "name": "a", "homes_now": [], "limits": [
            {"native_kind": "seven_day", "name": "weekly", "percent": 100.0},
            {"native_kind": "seven_day", "scope": "fable", "percent": 0.0},
        ]}]});
        let mut seen = Alerted::default();
        for _ in 0..5 {
            assert!(alerts(&mut seen, &s).is_empty());
        }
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
