//! Menu bar (macOS) / tray (Windows, Linux) client for fleet.
//!
//! A thin client: it runs `fleet status --json` and draws the result. It never
//! reads agent files itself, so it sees exactly what every other client sees.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde_json::Value;
use tao::event::{Event, StartCause};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

const REFRESH: Duration = Duration::from_secs(60);

enum UserEvent {
    Status(Result<Value, String>),
    Menu(MenuEvent),
    Tick,
}

fn fleet_bin() -> PathBuf {
    if let Some(p) = std::env::var_os("FLEET_BIN") {
        return p.into();
    }
    if let Ok(exe) = std::env::current_exe() {
        let sib = exe.with_file_name(if cfg!(windows) { "fleet.exe" } else { "fleet" });
        if sib.exists() {
            return sib;
        }
    }
    "fleet".into()
}

/// Run `fleet status --json` on a worker thread; skip if one is already running.
fn fetch(proxy: &EventLoopProxy<UserEvent>, busy: &Arc<AtomicBool>, probe: bool) {
    if busy.swap(true, Ordering::SeqCst) {
        return;
    }
    let (proxy, busy) = (proxy.clone(), busy.clone());
    std::thread::spawn(move || {
        let mut cmd = Command::new(fleet_bin());
        cmd.args(["status", "--json"]);
        if probe {
            cmd.arg("--probe");
        }
        let res = match cmd.output() {
            Ok(o) => serde_json::from_slice::<Value>(&o.stdout).map_err(|e| {
                let err = String::from_utf8_lossy(&o.stderr);
                err.lines().last().map_or(e.to_string(), str::to_string)
            }),
            Err(e) => Err(format!("cannot run fleet: {e}")),
        };
        busy.store(false, Ordering::SeqCst);
        let _ = proxy.send_event(UserEvent::Status(res));
    });
}

fn fmt_secs(s: i64) -> String {
    let s = s.max(0);
    match s {
        0..=59 => format!("{s}s"),
        60..=3599 => format!("{}m", s / 60),
        3600..=86_399 => format!("{}h {}m", s / 3600, (s % 3600) / 60),
        _ => format!("{}d {}h", s / 86_400, (s % 86_400) / 3600),
    }
}

fn kind_name(l: &Value) -> String {
    let native = l["native_kind"].as_str().unwrap_or("?");
    let base = match native {
        "five_hour" => "5-hour",
        "seven_day" => "Week",
        "seven_day_opus" => "Week (Opus)",
        "seven_day_sonnet" => "Week (Sonnet)",
        other => other,
    };
    match l["scope"].as_str() {
        Some(s) if !s.is_empty() => format!("{base} · {s}"),
        _ => base.to_string(),
    }
}

/// Fresh limits only: a window whose reset has passed says nothing about now.
fn fresh(l: &Value) -> Option<f64> {
    if l["reset_passed"].as_bool().unwrap_or(false) {
        return None;
    }
    l["percent"].as_f64()
}

fn account_peak(a: &Value) -> Option<f64> {
    a["limits"]
        .as_array()?
        .iter()
        .filter_map(fresh)
        .fold(None, |m, p| Some(m.map_or(p, |m: f64| m.max(p))))
}

fn account_name(a: &Value) -> String {
    a["label"]
        .as_str()
        .or(a["name"].as_str())
        .unwrap_or("account")
        .to_string()
}

fn dot(p: Option<f64>) -> &'static str {
    match p {
        Some(p) if p >= 100.0 => "⛔",
        Some(p) if p >= 80.0 => "🟠",
        Some(_) => "🟢",
        None => "⚪",
    }
}

struct Ui {
    menu: Menu,
    title: String,
    refresh: MenuId,
    probe: MenuId,
    quit: MenuId,
}

fn item(menu: &Menu, text: impl AsRef<str>, enabled: bool) -> MenuId {
    let i = MenuItem::new(text.as_ref(), enabled, None);
    let id = i.id().clone();
    let _ = menu.append(&i);
    id
}

fn sep(menu: &Menu) {
    let _ = menu.append(&PredefinedMenuItem::separator());
}

fn build(status: &Result<Value, String>, now: DateTime<Utc>, busy: bool) -> Ui {
    let menu = Menu::new();
    let mut peak: Option<f64> = None;
    match status {
        Err(e) => {
            item(&menu, format!("fleet error: {e}"), false);
        }
        Ok(v) => {
            let mut accounts: Vec<&Value> = v["accounts"]
                .as_array()
                .map(|a| a.iter().collect())
                .unwrap_or_default();
            accounts.sort_by(|a, b| {
                account_peak(b)
                    .unwrap_or(-1.0)
                    .total_cmp(&account_peak(a).unwrap_or(-1.0))
            });
            if accounts.is_empty() {
                item(&menu, "No signed-in accounts found", false);
            }
            for (i, a) in accounts.iter().enumerate() {
                if i > 0 {
                    sep(&menu);
                }
                let p = account_peak(a);
                peak = match (peak, p) {
                    (Some(x), Some(y)) => Some(x.max(y)),
                    (x, y) => x.or(y),
                };
                let mut head = format!("{} {}", dot(p), account_name(a));
                if let Some(plan) = a["plan"].as_str() {
                    head.push_str(&format!("  ·  {plan}"));
                }
                if let Some(org) = a["org_name"].as_str() {
                    if !org.contains('@') {
                        head.push_str(&format!("  ·  {org}"));
                    }
                }
                item(&menu, head, true);
                let homes: Vec<&str> = a["homes_now"]
                    .as_array()
                    .map(|h| h.iter().filter_map(|h| h["label"].as_str()).collect())
                    .unwrap_or_default();
                item(
                    &menu,
                    if homes.is_empty() {
                        "      signed in nowhere right now".to_string()
                    } else {
                        format!("      signed in at {}", homes.join(", "))
                    },
                    false,
                );
                let limits = a["limits"].as_array().cloned().unwrap_or_default();
                if limits.is_empty() {
                    item(&menu, "      no limit data yet", false);
                }
                for l in &limits {
                    let pct = l["percent"]
                        .as_f64()
                        .map_or("–".into(), |p| format!("{p:.0}%"));
                    let when = if l["reset_passed"].as_bool().unwrap_or(false) {
                        "reset since last seen".to_string()
                    } else {
                        l["resets_at"]
                            .as_str()
                            .and_then(|r| r.parse::<DateTime<Utc>>().ok())
                            .map_or(String::new(), |r| {
                                format!("resets in {}", fmt_secs((r - now).num_seconds()))
                            })
                    };
                    let age = l["age_secs"].as_i64().unwrap_or(0);
                    let seen = if age > 3600 {
                        format!("  ·  seen {} ago", fmt_secs(age))
                    } else {
                        String::new()
                    };
                    item(
                        &menu,
                        format!("      {}  {pct}   {when}{seen}", kind_name(l)),
                        false,
                    );
                }
            }
            let out: Vec<&str> = v["not_signed_in"]
                .as_array()
                .map(|h| h.iter().filter_map(|h| h["label"].as_str()).collect())
                .unwrap_or_default();
            let proposed = v["proposed_homes"].as_u64().unwrap_or(0);
            if !out.is_empty() || proposed > 0 {
                sep(&menu);
            }
            if !out.is_empty() {
                item(&menu, format!("Not signed in: {}", out.join(", ")), false);
            }
            if proposed > 0 {
                item(
                    &menu,
                    format!("{proposed} homes found, not followed (run: fleet homes)"),
                    false,
                );
            }
            if let Some(errs) = v["errors"].as_array() {
                for e in errs.iter().filter_map(Value::as_str).take(3) {
                    item(&menu, format!("⚠ {e}"), false);
                }
            }
        }
    }
    sep(&menu);
    item(
        &menu,
        format!(
            "Updated {}",
            now.with_timezone(&chrono::Local).format("%H:%M")
        ),
        false,
    );
    let refresh = item(&menu, if busy { "Refreshing…" } else { "Refresh" }, !busy);
    let probe = item(&menu, "Check limits now (asks Claude Code)", !busy);
    sep(&menu);
    let quit = item(&menu, "Quit Fleet", true);
    let title = match peak {
        Some(p) => format!("{:.0}%", p),
        None => "Fleet".into(),
    };
    Ui {
        menu,
        title,
        refresh,
        probe,
        quit,
    }
}

/// A 32×32 ring drawn in code, used as a template image so macOS tints it.
fn icon() -> Icon {
    let n = 32u32;
    let mut px = vec![0u8; (n * n * 4) as usize];
    let c = (n as f32 - 1.0) / 2.0;
    for y in 0..n {
        for x in 0..n {
            let d = ((x as f32 - c).powi(2) + (y as f32 - c).powi(2)).sqrt();
            let on = (9.0..=14.5).contains(&d) || d <= 4.0;
            if on {
                let i = ((y * n + x) * 4) as usize;
                px[i..i + 4].copy_from_slice(&[0, 0, 0, 255]);
            }
        }
    }
    Icon::from_rgba(px, n, n).expect("icon")
}

fn main() {
    let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        event_loop.set_activation_policy(ActivationPolicy::Accessory);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = &mut event_loop;

    let proxy = event_loop.create_proxy();
    {
        let p = std::sync::Mutex::new(proxy.clone());
        MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
            if let Ok(p) = p.lock() {
                let _ = p.send_event(UserEvent::Menu(e));
            }
        })));
    }
    {
        let p = proxy.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(REFRESH);
            if p.send_event(UserEvent::Tick).is_err() {
                break;
            }
        });
    }

    let busy = Arc::new(AtomicBool::new(false));
    let mut tray: Option<TrayIcon> = None;
    let mut last: Result<Value, String> = Err("loading…".into());
    let mut ids = (MenuId::new(""), MenuId::new(""), MenuId::new(""));

    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        let mut redraw = false;
        match event {
            Event::NewEvents(StartCause::Init) => {
                let ui = build(&last, Utc::now(), true);
                ids = (ui.refresh.clone(), ui.probe.clone(), ui.quit.clone());
                tray = TrayIconBuilder::new()
                    .with_menu(Box::new(ui.menu))
                    .with_icon_templated(icon())
                    .with_title(&ui.title)
                    .with_tooltip("Fleet")
                    .build()
                    .ok();
                fetch(&proxy, &busy, false);
            }
            Event::UserEvent(UserEvent::Status(s)) => {
                last = s;
                redraw = true;
            }
            Event::UserEvent(UserEvent::Tick) => fetch(&proxy, &busy, false),
            Event::UserEvent(UserEvent::Menu(e)) => {
                if e.id == ids.2 {
                    tray.take();
                    *flow = ControlFlow::Exit;
                } else if e.id == ids.0 || e.id == ids.1 {
                    fetch(&proxy, &busy, e.id == ids.1);
                    redraw = true;
                }
            }
            _ => {}
        }
        if redraw {
            if let Some(t) = &tray {
                let ui = build(&last, Utc::now(), busy.load(Ordering::SeqCst));
                ids = (ui.refresh.clone(), ui.probe.clone(), ui.quit.clone());
                t.set_menu(Some(Box::new(ui.menu)));
                t.set_title(Some(&ui.title));
            }
        }
    });
}
