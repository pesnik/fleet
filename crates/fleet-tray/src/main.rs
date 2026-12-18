//! Menu bar (macOS) / tray (Windows, Linux) client for fleet.
//!
//! A thin client: clicking the icon opens a panel (a web view) that asks the
//! `fleet` CLI for JSON and draws it. It never reads agent files itself, so it
//! sees exactly what every other client sees. The panel can only run the
//! commands listed in [`command_for`].

use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tao::dpi::{LogicalSize, PhysicalPosition};
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Window, WindowBuilder};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use wry::{WebView, WebViewBuilder};

const REFRESH: Duration = Duration::from_secs(60);
const WIDTH: f64 = 400.0;
const HEIGHT: f64 = 600.0;
const HTML: &str = include_str!("ui.html");

enum UserEvent {
    Tray(TrayIconEvent),
    Menu(MenuEvent),
    Ipc(String),
    /// A finished request: (request id, reply). Id 0 is the background poll.
    Reply(u64, Value),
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

/// An argument from the panel: plain text that can't be read as a flag.
fn arg(args: &Value, key: &str) -> Option<String> {
    let s = args[key].as_str()?.trim();
    (!s.is_empty() && !s.starts_with('-') && s.len() < 512).then(|| s.to_string())
}

fn pick(args: &Value, key: &str, allowed: &[&str], default: &str) -> String {
    let s = args[key].as_str().unwrap_or(default);
    if allowed.contains(&s) { s } else { default }.to_string()
}

/// The fleet commands the panel may run.
fn command_for(cmd: &str, args: &Value) -> Result<Vec<String>, String> {
    let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let need = |k: &str| arg(args, k).ok_or_else(|| format!("missing {k}"));
    Ok(match cmd {
        "status" => v(&["status", "--json"]),
        "probe" => v(&["status", "--json", "--refresh", "--max-age", "60"]),
        "sessions" => v(&["sessions", "--json"]),
        "recent" => v(&["sessions", "--recent", "--json", "--limit", "40"]),
        "pick" => v(&["pick", "--json"]),
        "policy" => vec![
            "accounts".into(),
            "policy".into(),
            need("account")?,
            pick(args, "policy", &["ok", "ask", "never"], "ok"),
        ],
        "homes" => v(&["homes", "--json"]),
        "usage" => {
            let since = pick(args, "since", &["1d", "7d", "30d", "90d"], "7d");
            let by = pick(
                args,
                "by",
                &["account", "day", "model", "home", "project"],
                "account",
            );
            v(&["usage", "--json", "--since", &since, "--by", &by])
        }
        "adopt" => vec!["homes".into(), "adopt".into(), need("home")?],
        "ignore" => vec!["homes".into(), "ignore".into(), need("home")?],
        "adoptall" => v(&["homes", "adopt", "--all"]),
        "history" => vec![
            "homes".into(),
            "history".into(),
            need("home")?,
            "--json".into(),
        ],
        "label" => vec![
            "accounts".into(),
            "label".into(),
            need("account")?,
            need("label")?,
        ],
        other => return Err(format!("unknown command {other}")),
    })
}

fn run_fleet(argv: &[String]) -> Value {
    match Command::new(fleet_bin()).args(argv).output() {
        Err(e) => json!({"ok": false, "error": format!("cannot run fleet: {e}")}),
        Ok(o) => {
            let err = String::from_utf8_lossy(&o.stderr);
            let err = err
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("");
            if !o.status.success() {
                return json!({"ok": false, "error": if err.is_empty() { "fleet failed" } else { err }});
            }
            let data = serde_json::from_slice::<Value>(&o.stdout)
                .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&o.stdout).into()));
            json!({"ok": true, "data": data})
        }
    }
}

/// Open a terminal running `fleet <args>`, for commands that need one: `run`,
/// and `continue`, which shows its plan and asks before it starts.
fn open_in_terminal(args: &[&str]) -> Value {
    // Values come from the panel: no flags (only the fixed `--as`), no control
    // characters; each is single-quoted for the shell, so paths with spaces work.
    let safe = |a: &str| {
        a == "--as"
            || a == "--fresh"
            || (!a.is_empty() && !a.starts_with('-') && !a.chars().any(char::is_control))
    };
    if !args.iter().all(|a| safe(a)) {
        return json!({"ok": false, "error": "unexpected name"});
    }
    let quote = |a: &str| format!("'{}'", a.replace('\'', "'\\''"));
    let mut line = quote(&fleet_bin().display().to_string());
    for a in args {
        line.push(' ');
        line.push_str(&quote(a));
    }
    #[cfg(target_os = "macos")]
    let r = Command::new("osascript")
        .args([
            "-e",
            &format!(
                "tell application \"Terminal\" to do script \"{}\"",
                line.replace('\\', "\\\\").replace('"', "\\\"")
            ),
            "-e",
            "tell application \"Terminal\" to activate",
        ])
        .status();
    #[cfg(not(target_os = "macos"))]
    let r = Command::new("x-terminal-emulator")
        .args(["-e", "sh", "-c", &line])
        .status();
    match r {
        Ok(s) if s.success() => json!({"ok": true}),
        Ok(_) => json!({"ok": false, "error": "could not open a terminal"}),
        Err(e) => json!({"ok": false, "error": e.to_string()}),
    }
}

/// Show a followed home's folder in the file manager. The path comes from
/// fleet's own list of homes, never from the panel.
fn reveal(home_id: &str) -> Value {
    let homes = run_fleet(&["homes".into(), "--json".into()]);
    let path = homes["data"].as_array().and_then(|hs| {
        hs.iter()
            .find(|h| h["id"].as_str() == Some(home_id))
            .and_then(|h| h["path"].as_str().map(str::to_string))
    });
    let Some(path) = path else {
        return json!({"ok": false, "error": "unknown home"});
    };
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    match Command::new(opener).arg(&path).status() {
        Ok(_) => json!({"ok": true}),
        Err(e) => json!({"ok": false, "error": e.to_string()}),
    }
}

fn spawn(proxy: &EventLoopProxy<UserEvent>, id: u64, job: impl FnOnce() -> Value + Send + 'static) {
    let proxy = proxy.clone();
    std::thread::spawn(move || {
        let _ = proxy.send_event(UserEvent::Reply(id, job()));
    });
}

/// Highest current percentage across all accounts, for the menu bar title.
fn peak(status: &Value) -> Option<f64> {
    status["accounts"]
        .as_array()?
        .iter()
        .flat_map(|a| a["limits"].as_array().into_iter().flatten())
        .filter(|l| !l["reset_passed"].as_bool().unwrap_or(false))
        .filter_map(|l| l["percent"].as_f64())
        .reduce(f64::max)
}

/// The Fleet mark as a menu bar template image: a dial (a ring opened at the
/// bottom) around a dot. The solid part of the dial is the highest usage now,
/// the faint part the room left, so the icon reads like a battery gauge.
/// macOS tints template images for light, dark and tinted menu bars.
fn icon(peak: Option<f64>) -> Icon {
    Icon::from_rgba(dial(peak), DIAL, DIAL).expect("icon")
}

const DIAL: u32 = 36; // 18 pt at 2x

/// The pixels of [`icon`]: black, with the shape in the alpha channel.
fn dial(peak: Option<f64>) -> Vec<u8> {
    const N: u32 = DIAL;
    const SS: u32 = 4; // supersampling per axis
    let (c, r, hw, dot) = (17.5f32, 12.5f32, 2.6f32, 3.6f32);
    let sweep = 270.0f32;
    let fill = peak.map(|p| (p.clamp(0.0, 100.0) as f32) / 100.0 * sweep);
    let cap = |deg: f32| {
        let a = (135.0 + deg).to_radians();
        (c + r * a.cos(), c + r * a.sin())
    };
    // Inside the arc from the start up to `to` degrees, with round caps.
    let on_arc = |x: f32, y: f32, to: f32| {
        let (dx, dy) = (x - c, y - c);
        let t = (dy.atan2(dx).to_degrees() - 135.0).rem_euclid(360.0);
        let near = |(px, py): (f32, f32)| (x - px).hypot(y - py) <= hw;
        ((dx.hypot(dy) - r).abs() <= hw && t <= to) || near(cap(0.0)) || near(cap(to))
    };
    let mut px = vec![0u8; (N * N * 4) as usize];
    for y in 0..N {
        for x in 0..N {
            let mut a = 0.0f32;
            for sy in 0..SS {
                for sx in 0..SS {
                    let fx = x as f32 + (sx as f32 + 0.5) / SS as f32;
                    let fy = y as f32 + (sy as f32 + 0.5) / SS as f32;
                    let solid = (fx - c).hypot(fy - c) <= dot
                        || fill.is_some_and(|f| f > 0.0 && on_arc(fx, fy, f));
                    a += if solid {
                        1.0
                    } else if on_arc(fx, fy, sweep) {
                        0.32
                    } else {
                        0.0
                    };
                }
            }
            let i = ((y * N + x) * 4) as usize;
            let a = (a / (SS * SS) as f32 * 255.0).round() as u8;
            px[i..i + 4].copy_from_slice(&[0, 0, 0, a]);
        }
    }
    px
}

/// Corner radius of the panel, matching macOS 26/27 popover panels.
#[cfg(any(target_os = "macos", target_os = "windows"))]
const RADIUS: f64 = 20.0;

/// The content view wry made, as a window handle for window-vibrancy: the
/// material has to sit behind the web view, not behind tao's own view.
#[cfg(target_os = "macos")]
struct ContentView(std::ptr::NonNull<std::ffi::c_void>);

#[cfg(target_os = "macos")]
impl raw_window_handle::HasWindowHandle for ContentView {
    fn window_handle(
        &self,
    ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        let raw = raw_window_handle::AppKitWindowHandle::new(self.0);
        // The view lives as long as the window, which outlives this call.
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(raw.into()) })
    }
}

/// Put the platform's own material behind the panel and say which one, so
/// the page knows whether to paint a background itself.
fn apply_material(window: &Window, webview: &WebView) -> &'static str {
    #[cfg(target_os = "macos")]
    {
        use window_vibrancy::{
            apply_liquid_glass, apply_vibrancy, LiquidGlassOptions, NSGlassEffectViewStyle,
            NSVisualEffectMaterial, NSVisualEffectState,
        };
        use wry::WebViewExtMacOS;
        let _ = window;
        let ns_window = webview.ns_window();
        let Some(content) = ns_window.contentView() else {
            return "none";
        };
        let host = ContentView(std::ptr::NonNull::from(&*content).cast());
        let wk = webview.webview();
        // Liquid Glass (macOS 26+). It follows the person's Clear/Tinted
        // setting and Reduce Transparency on its own.
        let glass = LiquidGlassOptions::new(NSGlassEffectViewStyle::Regular)
            .radius(RADIUS)
            .content_view(&wk);
        let kind = if apply_liquid_glass(&host, glass).is_ok() {
            "glass"
        } else if apply_vibrancy(
            &host,
            NSVisualEffectMaterial::Popover,
            Some(NSVisualEffectState::Active),
            Some(RADIUS),
        )
        .is_ok()
        {
            "vibrancy"
        } else {
            "none"
        };
        ns_window.invalidateShadow();
        kind
    }
    #[cfg(target_os = "windows")]
    {
        let _ = webview;
        if window_vibrancy::apply_mica(window, None).is_ok() {
            "mica"
        } else if window_vibrancy::apply_acrylic(window, None).is_ok() {
            "acrylic"
        } else {
            "none"
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = (window, webview);
        "none"
    }
}

/// The background poll: refresh readings older than 5 minutes (the agent's own
/// `/usage`, no model call), so the menu bar title is never far behind.
fn background_status() -> Value {
    run_fleet(&[
        "status".into(),
        "--json".into(),
        "--refresh".into(),
        "--max-age".into(),
        "300".into(),
    ])
}

fn show_at(window: &Window, webview: &WebView, rect: tray_icon::Rect) {
    let scale = window.scale_factor();
    let w = WIDTH * scale;
    let mut x = rect.position.x + rect.size.width as f64 / 2.0 - w / 2.0;
    let mut y = rect.position.y + rect.size.height as f64 + 4.0 * scale;
    if let Some(m) = window.current_monitor() {
        // Trays at the bottom of the screen (Windows, some Linux panels) open upwards.
        let bottom = m.position().y as f64 + m.size().height as f64;
        if y + HEIGHT * scale > bottom {
            y = rect.position.y - HEIGHT * scale - 4.0 * scale;
        }
        let right = m.position().x as f64 + m.size().width as f64 - w - 8.0 * scale;
        x = x.min(right).max(m.position().x as f64);
    }
    window.set_outer_position(PhysicalPosition::new(x, y));
    window.set_visible(true);
    window.set_focus();
    let _ = webview.evaluate_script("window.fleet && fleet.shown()");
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
        let p = Mutex::new(proxy.clone());
        MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
            if let Ok(p) = p.lock() {
                let _ = p.send_event(UserEvent::Menu(e));
            }
        })));
        let p = Mutex::new(proxy.clone());
        TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
            if let Ok(p) = p.lock() {
                let _ = p.send_event(UserEvent::Tray(e));
            }
        }));
        let p = proxy.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(REFRESH);
            if p.send_event(UserEvent::Tick).is_err() {
                break;
            }
        });
    }

    // A material shows through only where the window and page are clear.
    let clear = cfg!(any(target_os = "macos", target_os = "windows"));
    let builder = WindowBuilder::new()
        .with_title("Fleet")
        .with_inner_size(LogicalSize::new(WIDTH, HEIGHT))
        .with_decorations(false)
        .with_resizable(false)
        .with_always_on_top(true)
        .with_visible(false)
        .with_transparent(clear);
    #[cfg(target_os = "macos")]
    let builder = {
        use tao::platform::macos::WindowBuilderExtMacOS;
        builder.with_has_shadow(true)
    };
    let window = builder.build(&event_loop).expect("window");
    let ipc_proxy = Mutex::new(proxy.clone());
    // Test mode (`FLEET_TRAY_OPEN=<tab>`): open on that tab and stay open without focus.
    let test_tab = std::env::var("FLEET_TRAY_OPEN").ok();
    let start_tab = test_tab
        .as_deref()
        .filter(|t| ["accounts", "sessions", "recent", "usage", "homes"].contains(t))
        .unwrap_or("accounts");
    let webview = WebViewBuilder::new()
        .with_initialization_script(format!("window.__fleetStartTab='{start_tab}';"))
        .with_html(HTML)
        .with_transparent(clear)
        .with_ipc_handler(move |req| {
            if let Ok(p) = ipc_proxy.lock() {
                let _ = p.send_event(UserEvent::Ipc(req.into_body()));
            }
        })
        .build(&window)
        .expect("webview");
    let material = apply_material(&window, &webview);
    if test_tab.is_some() {
        eprintln!("fleet-tray: material {material}");
    }

    // Right-click menu; a left click opens the panel.
    let menu = Menu::new();
    let open = MenuItem::new("Open Fleet", true, None);
    let quit = MenuItem::new("Quit Fleet", true, None);
    let _ = menu.append_items(&[&open, &PredefinedMenuItem::separator(), &quit]);
    let mut tray: Option<TrayIcon> = None;
    let mut last_rect: Option<tray_icon::Rect> = None;

    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::NewEvents(StartCause::Init) => {
                tray = TrayIconBuilder::new()
                    .with_menu(Box::new(menu.clone()))
                    .with_menu_on_left_click(false)
                    .with_icon_templated(icon(None))
                    .with_title("Fleet")
                    .with_tooltip("Fleet")
                    .build()
                    .ok();
                spawn(&proxy, 0, background_status);
                // Test mode opens the panel at start (for screenshots and testing).
                if std::env::var_os("FLEET_TRAY_OPEN").is_some() {
                    let r = tray
                        .as_ref()
                        .and_then(|t| t.rect())
                        .unwrap_or(tray_icon::Rect {
                            position: PhysicalPosition::new(800.0, 0.0),
                            size: tao::dpi::PhysicalSize::new(40, 48),
                        });
                    show_at(&window, &webview, r);
                }
            }
            Event::UserEvent(UserEvent::Tick) => {
                spawn(&proxy, 0, background_status);
            }
            Event::UserEvent(UserEvent::Tray(TrayIconEvent::Click {
                rect,
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            })) => {
                last_rect = Some(rect);
                if window.is_visible() {
                    window.set_visible(false);
                } else {
                    show_at(&window, &webview, rect);
                }
            }
            Event::UserEvent(UserEvent::Menu(e)) => {
                if e.id == quit.id() {
                    tray.take();
                    *flow = ControlFlow::Exit;
                } else if e.id == open.id() {
                    if let Some(r) = last_rect.or_else(|| tray.as_ref().and_then(|t| t.rect())) {
                        show_at(&window, &webview, r);
                    }
                }
            }
            Event::UserEvent(UserEvent::Ipc(body)) => {
                let msg: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                let id = msg["id"].as_u64().unwrap_or(0);
                let cmd = msg["cmd"].as_str().unwrap_or("").to_string();
                let args = msg["args"].clone();
                match cmd.as_str() {
                    "quit" => {
                        tray.take();
                        *flow = ControlFlow::Exit;
                    }
                    "hide" => window.set_visible(false),
                    "material" => spawn(&proxy, id, move || json!({"ok": true, "data": material})),
                    "run" => match arg(&args, "account") {
                        Some(a) => {
                            window.set_visible(false);
                            spawn(&proxy, id, move || open_in_terminal(&["run", &a]));
                        }
                        None => spawn(
                            &proxy,
                            id,
                            || json!({"ok": false, "error": "missing account"}),
                        ),
                    },
                    "openhome" | "login" => match arg(&args, "home") {
                        Some(h) => {
                            window.set_visible(false);
                            let argv: Vec<&str> = if cmd == "login" {
                                vec!["homes", "login"]
                            } else {
                                vec!["run"]
                            };
                            spawn(&proxy, id, move || {
                                let mut a = argv;
                                a.push(&h);
                                open_in_terminal(&a)
                            });
                        }
                        None => spawn(&proxy, id, || json!({"ok": false, "error": "missing home"})),
                    },
                    "reveal" => match arg(&args, "home") {
                        Some(h) => spawn(&proxy, id, move || reveal(&h)),
                        None => spawn(&proxy, id, || json!({"ok": false, "error": "missing home"})),
                    },
                    "continue" => match (arg(&args, "session"), arg(&args, "home")) {
                        (Some(sid), Some(h)) => {
                            window.set_visible(false);
                            let fresh = args["fresh"].as_bool() == Some(true);
                            spawn(&proxy, id, move || {
                                let mut a = vec!["continue", sid.as_str(), "--as", h.as_str()];
                                if fresh {
                                    a.push("--fresh");
                                }
                                open_in_terminal(&a)
                            });
                        }
                        _ => spawn(
                            &proxy,
                            id,
                            || json!({"ok": false, "error": "missing session or home"}),
                        ),
                    },
                    _ => match command_for(&cmd, &args) {
                        Ok(argv) => spawn(&proxy, id, move || run_fleet(&argv)),
                        Err(e) => spawn(&proxy, id, move || json!({"ok": false, "error": e})),
                    },
                }
            }
            Event::UserEvent(UserEvent::Reply(id, reply)) => {
                // Any status reply also refreshes the menu bar title.
                if let Some(t) = &tray {
                    if reply["ok"].as_bool() == Some(true) && reply["data"]["accounts"].is_array() {
                        let p = peak(&reply["data"]);
                        t.set_title(Some(p.map_or("Fleet".into(), |p| format!("{p:.0}%"))));
                        let _ = t.set_icon_templated(Some(icon(p)));
                    }
                }
                let js = if id == 0 {
                    format!("window.fleet && fleet.push('status', {reply})")
                } else {
                    format!("window.fleet && fleet.recv({id}, {reply})")
                };
                let _ = webview.evaluate_script(&js);
            }
            Event::WindowEvent {
                event: WindowEvent::Focused(false),
                ..
            } if test_tab.is_none() => window.set_visible(false),
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_cannot_pass_flags_or_unknown_commands() {
        assert!(command_for("rm", &json!({})).is_err());
        assert!(command_for("adopt", &json!({"home": "--all"})).is_err());
        assert!(command_for("label", &json!({"account": "a", "label": "-x"})).is_err());
        let u = command_for("usage", &json!({"since": "; rm", "by": "x"})).unwrap();
        assert_eq!(u, ["usage", "--json", "--since", "7d", "--by", "account"]);
    }

    #[test]
    fn terminal_refuses_odd_names() {
        assert_eq!(open_in_terminal(&["run", "a\nb"])["ok"], false);
        assert_eq!(open_in_terminal(&["run", "--danger"])["ok"], false);
    }

    #[test]
    fn peak_ignores_windows_that_already_reset() {
        let s = json!({"accounts": [{"limits": [
            {"percent": 97.0, "reset_passed": true},
            {"percent": 40.0, "reset_passed": false},
        ]}]});
        assert_eq!(peak(&s), Some(40.0));
        assert_eq!(peak(&json!({"accounts": []})), None);
    }

    #[test]
    fn the_dial_fills_with_usage() {
        // Alpha on the ring at the top (half way round) and at the right
        // (three quarters round, at 5.5 px from the centre row).
        let alpha = |p, x: u32, y: u32| dial(p)[((y * DIAL + x) * 4 + 3) as usize];
        let (top, right) = ((17, 5), (30, 17));
        assert!(alpha(None, top.0, top.1) < 120, "faint when unknown");
        assert!(alpha(Some(60.0), top.0, top.1) > 200, "solid past half");
        assert!(
            alpha(Some(60.0), right.0, right.1) < 120,
            "faint beyond 60%"
        );
        assert!(alpha(Some(100.0), right.0, right.1) > 200);
        assert_eq!(alpha(Some(50.0), 17, 34), 0, "open at the bottom");
        assert_eq!(alpha(Some(50.0), 17, 17), 255, "the dot");
    }
}
