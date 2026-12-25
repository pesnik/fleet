//! Menu bar (macOS) / tray (Windows, Linux) client for fleet.
//!
//! A thin client: clicking the icon opens a panel (a web view) that asks the
//! `fleet` CLI for JSON and draws it. It never reads agent files itself, so it
//! sees exactly what every other client sees. The panel can only run the
//! commands listed in [`command_for`].

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tao::dpi::{LogicalSize, PhysicalPosition};
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Window, WindowBuilder};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use wry::{WebView, WebViewBuilder};

mod front;
mod pet;
mod settings;

const REFRESH: Duration = Duration::from_secs(60);
/// Request id of the pet's own requests.
const PET: u64 = u64::MAX;
/// What the pet's brain said.
const BRAIN: u64 = u64::MAX - 1;
/// What the pet decided to do by itself.
const THINK: u64 = u64::MAX - 2;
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
    /// What `fleet stuck --follow` says now.
    Overview(Value),
    /// The other machines were asked.
    Machines(Value),
    PetIpc(String),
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

/// `--on=<machine>` for a request about another machine.
fn on(args: &Value) -> Option<String> {
    arg(args, "machine").map(|m| format!("--on={m}"))
}

/// The accounts to sign in, each as `agent:name`, from `{"names": [[agent, name], …]}`.
fn accounts_asked(args: &Value) -> Option<Vec<String>> {
    let all = args["names"].as_array()?;
    let one = |x: &Value| {
        let (agent, name) = (x[0].as_str()?, x[1].as_str()?.trim());
        let known = |c: char| c.is_ascii_alphanumeric() || c == '-';
        let ok = !agent.is_empty() && !agent.starts_with('-') && agent.chars().all(known);
        (ok && name.len() < 200).then(|| format!("{agent}:{name}"))
    };
    let names: Option<Vec<String>> = all.iter().take(20).map(one).collect();
    names.filter(|n| !n.is_empty())
}

/// The fleet commands the panel may run.
/// `fleet move` with what the panel's page says. No machine is this computer.
fn move_args(args: &Value, how: &str) -> Result<Vec<String>, String> {
    let to = arg(args, "to").unwrap_or_else(|| "here".into());
    let session = arg(args, "session").ok_or("missing session")?;
    let mut a = vec![
        "move".to_string(),
        session,
        format!("--to={to}"),
        how.into(),
    ];
    a.extend(on(args));
    a.extend(arg(args, "folder").map(|f| format!("--in={f}")));
    a.extend(arg(args, "account").map(|x| format!("--as={x}")));
    if args["fresh"] == true {
        a.push("--fresh".into());
    }
    Ok(a)
}

fn command_for(cmd: &str, args: &Value) -> Result<Vec<String>, String> {
    let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let need = |k: &str| arg(args, k).ok_or_else(|| format!("missing {k}"));
    Ok(match cmd {
        "status" => v(&["status", "--json"]),
        "probe" => v(&["status", "--json", "--refresh", "--max-age", "60"]),
        "sessions" => v(&["sessions", "--json"]),
        "recent" => v(&["sessions", "--recent", "--json", "--limit", "40"]),
        "pick" => v(&["pick", "--json", "--anywhere"]),
        "machines" => v(&["machines", "--all", "--json"]),
        "projects" => v(&["projects", "--json"]),
        "where" => {
            // An empty name asks about work that is in no project.
            let p = args["project"].as_str().ok_or("missing project")?;
            if p.starts_with('-') || p.len() > 1000 {
                return Err("bad project".into());
            }
            v(&["where", "--json", p])
        }
        "found" => v(&["machines", "found", "--json"]),
        "machineadd" => {
            let mut a = v(&["machines", "add", "--json", "--offer"]);
            if args["install"] == true {
                a.push("--install".into());
            }
            for k in ["ssh", "via", "first", "fleet"] {
                if let Some(x) = arg(args, k) {
                    a.push(format!("--{k}={x}"));
                }
            }
            if args["anyway"] == true {
                a.push("--anyway".into());
            }
            a.push(need("name")?);
            a
        }
        "machinecheck" => vec![
            "machines".into(),
            "check".into(),
            "--json".into(),
            need("machine")?,
        ],
        // The person pressed the button that says so.
        "machineupdate" => vec![
            "machines".into(),
            "install".into(),
            "--yes".into(),
            "--json".into(),
            need("machine")?,
        ],
        "machinepause" | "machineresume" | "machineremove" => vec![
            "machines".into(),
            cmd.trim_start_matches("machine").into(),
            need("machine")?,
        ],
        "startthere" => {
            // In the background there; the panel shows it once it runs.
            let mut a = v(&["run", "--detach"]);
            a.push(format!("--on={}", need("machine")?));
            if let Some(f) = arg(args, "folder") {
                a.push(format!("--in={f}"));
            }
            a.push(need("account")?);
            if let Some(t) = args["task"]
                .as_str()
                .map(str::trim)
                .filter(|t| !t.is_empty())
            {
                a.extend(["--".into(), t.chars().take(8000).collect()]);
            }
            a
        }
        "moveplan" => move_args(args, "--plan")?,
        // The person saw the plan; their click is the yes.
        "movestart" => {
            let mut a = move_args(args, "--yes")?;
            a.push("--detach".into());
            let t = task(args).ok_or("say what it should do first")?;
            a.push(format!("--prompt={t}"));
            a
        }
        "stuck" => v(&["stuck", "--json"]),
        "policy" => vec![
            "accounts".into(),
            "policy".into(),
            need("account")?,
            pick(args, "policy", &["ok", "ask", "never"], "ok"),
        ],
        "mine" => {
            // The person's own click is the yes.
            let mut a = v(&["accounts", "mine", "--yes"]);
            if pick(args, "who", &["me", "others"], "others") == "others" {
                a.push("--no".into());
            }
            a.push(need("account")?);
            a
        }
        "homes" => v(&["homes", "--json"]),
        // What `fleet setup` would change (what each agent still needs).
        "setupplan" => v(&["setup", "--plan"]),
        "usage" => {
            let since = pick(args, "since", &["1d", "7d", "30d", "90d"], "7d");
            let by = pick(
                args,
                "by",
                &[
                    "account", "day", "model", "home", "project", "provider", "agent",
                ],
                "account",
            );
            let mut a = v(&["usage", "--json", "--since", &since, "--by", &by]);
            if let Some(g) = arg(args, "agent") {
                if !g.chars().all(|c| c.is_ascii_lowercase() || c == '-') || g.starts_with('-') {
                    return Err("bad agent".into());
                }
                a.extend(["--agent".into(), g]);
            }
            a
        }
        "adopt" | "ignore" => {
            let mut a = vec!["homes".into(), cmd.into(), need("home")?];
            a.extend(on(args));
            a
        }
        "brain" => match arg(args, "name") {
            Some(n) => vec!["brain".into(), "use".into(), n],
            None => v(&["brain", "off"]),
        },
        "adoptall" => v(&["homes", "adopt", "--all"]),
        "history" => vec![
            "homes".into(),
            "history".into(),
            need("home")?,
            "--json".into(),
        ],
        // `--json` in this place, where an older Fleet takes it too.
        "label" => vec![
            "accounts".into(),
            "--json".into(),
            "label".into(),
            need("account")?,
            need("label")?,
        ],
        "forget" => vec!["accounts".into(), "forget".into(), need("account")?],
        other => return Err(format!("unknown command {other}")),
    })
}

fn run_fleet(argv: &[String]) -> Value {
    tell_fleet(argv, None)
}

/// The same, with `said` on its standard input: arguments can be seen by other
/// programs, and this is what the person typed.
fn tell_fleet(argv: &[String], said: Option<String>) -> Value {
    let run = || {
        let mut c = Command::new(fleet_bin());
        c.args(argv);
        let Some(said) = said else {
            return c.output();
        };
        let mut c = c
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        if let Some(mut to) = c.stdin.take() {
            std::io::Write::write_all(&mut to, said.as_bytes())?;
        }
        c.wait_with_output()
    };
    match run() {
        Err(e) => json!({"ok": false, "error": format!("cannot run fleet: {e}")}),
        Ok(o) => {
            let err = String::from_utf8_lossy(&o.stderr);
            let err = err
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("");
            if !o.status.success() {
                let err = err.strip_prefix("fleet: ").unwrap_or(err);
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
    open_there(args, None)
}

/// The same, with `there` as its first argument: `--on=<machine>` from [`on`].
fn open_there(args: &[&str], there: Option<String>) -> Value {
    // Values come from the panel: no flags (only the fixed ones), no control
    // characters; each is single-quoted for the shell, so paths with spaces work.
    let safe = |a: &str| {
        a == "--as"
            || a == "--agent"
            || a == "--fresh"
            || a == "--on"
            || a == "--"
            || a == "--yes"
            || ["--in=", "--to=", "--on=", "--as=", "--prompt="]
                .iter()
                .any(|f| a.starts_with(f) && !a.chars().any(char::is_control))
            || (!a.is_empty() && !a.starts_with('-') && !a.chars().any(char::is_control))
    };
    if !args.iter().all(|a| safe(a)) || there.iter().any(|m| m.chars().any(char::is_control)) {
        return json!({"ok": false, "error": "unexpected name"});
    }
    let bin = fleet_bin().display().to_string();
    let words = std::iter::once(bin.as_str()).chain(there.as_deref());
    let words: Vec<String> = words
        .chain(args.iter().copied())
        .map(str::to_string)
        .collect();
    in_terminal(&words)
}

/// Run a command where the person can see and answer it: in a tab of Herdr's app
/// while that is open, else in a new terminal window, each word quoted for the
/// shell.
fn in_terminal(words: &[String]) -> Value {
    if front::tab(words) {
        return json!({"ok": true});
    }
    let quote = |a: &String| format!("'{}'", a.replace('\'', "'\\''"));
    let mut line = words.iter().map(quote).collect::<Vec<_>>().join(" ");
    if line.len() > 900 {
        match as_script(&line) {
            Ok(l) => line = l,
            Err(e) => return json!({"ok": false, "error": e.to_string()}),
        }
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

/// What the person typed as the task, as one line that is no flag: it goes
/// through a terminal, where a line break would press Enter.
fn task(args: &Value) -> Option<String> {
    let t = args["task"].as_str()?;
    let words: Vec<&str> = t
        .split(|c: char| c.is_whitespace() || c.is_control())
        .collect();
    let line = words
        .into_iter()
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let line = line.trim_start_matches(['-', ' ']);
    (!line.is_empty()).then(|| line.chars().take(8000).collect())
}

/// Go to the window of a session on this computer. Its process comes from
/// Fleet's own list, never from the panel.
fn show_here(session: &str) -> Value {
    let all = run_fleet(&["sessions".into(), "--json".into()]);
    let pid = all["data"].as_array().and_then(|l| {
        l.iter()
            .find(|s| s["session_id"] == session && s["machine"].is_null())
            .and_then(|s| u32::try_from(s["pid"].as_u64()?).ok())
    });
    bring_forward(pid)
}

/// Turn to a session on this computer: its pane or tab, and its window.
fn bring_forward(pid: Option<u32>) -> Value {
    match pid.map(front::show) {
        Some(Ok(front::Shown::Yes)) => json!({"ok": true}),
        Some(Ok(front::Shown::Attach(command))) => in_terminal(&command),
        Some(Err(e)) => json!({"ok": false, "error": e}),
        None => json!({"ok": false, "error": "It isn't running any more."}),
    }
}

/// A line too long to type into a terminal safely, as a script that is gone
/// once it has started.
fn as_script(line: &str) -> std::io::Result<String> {
    use std::io::Write;
    let mut f = tempfile::Builder::new()
        .prefix("fleet-")
        .suffix(".sh")
        .tempfile()?;
    write!(f, "rm -f -- \"$0\"\n{line}\n")?;
    let (_, path) = f.keep().map_err(|e| e.error)?;
    Ok(format!(
        "sh '{}'",
        path.display().to_string().replace('\'', "'\\''")
    ))
}

/// Do what a suggestion offers. The step is looked up in what Fleet itself
/// suggested, so a page can only choose among those.
fn take_step(overview: &Value, id: &str, step: &str) -> Value {
    let all = overview["suggestions"].as_array();
    let Some(s) = all.and_then(|a| a.iter().find(|s| s["id"] == id)) else {
        return json!({"ok": false, "error": "That has changed since."});
    };
    // On another machine a process number means nothing here: Fleet opens it.
    let elsewhere = s["machine"].is_string();
    match step {
        "move" | "show" if step == "move" || elsewhere => {
            let choices = s["choices"].as_array().cloned().unwrap_or_default();
            let cmd: Vec<&str> = choices
                .iter()
                .find(|c| c["step"] == step)
                .and_then(|c| c["command"].as_array())
                .map(|c| c.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            match cmd.as_slice() {
                ["fleet", "continue" | "show", ..] => open_in_terminal(&cmd[1..]),
                _ => json!({"ok": false, "error": "unexpected command"}),
            }
        }
        "show" => bring_forward(s["pid"].as_u64().and_then(|p| u32::try_from(p).ok())),
        "wait" => run_fleet(&["stuck".into(), "--dismiss".into(), id.into()]),
        _ => json!({"ok": false, "error": "unknown step"}),
    }
}

/// Take the step the pet's brain pointed at: one of those Fleet had listed.
fn take_offer(overview: &Value, offer: &Value) -> Value {
    let text = |k: &str| offer[k].as_str().unwrap_or("");
    match text("kind") {
        "suggestion" => take_step(overview, text("id"), text("step")),
        "run" => open_in_terminal(&["run", text("account")]),
        _ => json!({"ok": false, "error": "unknown step"}),
    }
}

/// Show a followed home's folder in the file manager. The path comes from
/// fleet's own list of homes, never from the panel.
fn reveal(home_id: &str) -> Value {
    let homes = run_fleet(&["homes".into(), "--json".into()]);
    let path = homes["data"].as_array().and_then(|hs| {
        hs.iter()
            .find(|h| h["id"].as_str() == Some(home_id) && h["machine"].is_null())
            .and_then(|h| h["path"].as_str().map(str::to_string))
    });
    let Some(path) = path else {
        return json!({"ok": false, "error": "unknown home"});
    };
    open_thing(&path)
}

fn spawn(proxy: &EventLoopProxy<UserEvent>, id: u64, job: impl FnOnce() -> Value + Send + 'static) {
    let proxy = proxy.clone();
    std::thread::spawn(move || {
        let _ = proxy.send_event(UserEvent::Reply(id, job()));
    });
}

/// The Fleet mark as a menu bar template image (macOS tints it for light,
/// dark and tinted menu bars). It stays the same whatever the usage: the
/// number next to it carries the state.
fn icon() -> Icon {
    Icon::from_rgba(mark(), MARK, MARK).expect("icon")
}

const MARK: u32 = 36; // 18 pt at 2x

/// The pixels of [`icon`]: an F whose middle arm is a meter, half full.
/// Drawn on the 24-unit grid of docs/brand/mark.svg, black with the shape in
/// the alpha channel.
fn mark() -> Vec<u8> {
    const N: u32 = MARK;
    const SS: u32 = 4; // supersampling per axis
                       // The glyph fills about 60% of the 18 pt image, like the system's own
                       // menu bar icons; the strokes are a little lighter than in mark.svg.
    let k = N as f32 / 24.0 * 0.78;
    let o = N as f32 / 2.0 - 12.0 * k;
    // Capsules: (from, to, opacity), stroke 4 units wide.
    type Pt = (f32, f32);
    let caps: [(Pt, Pt, f32); 4] = [
        ((6.0, 5.0), (6.0, 19.0), 1.0),    // stem
        ((6.0, 5.0), (18.0, 5.0), 1.0),    // top arm
        ((6.0, 12.0), (11.0, 12.0), 1.0),  // meter, filled part
        ((6.0, 12.0), (16.0, 12.0), 0.32), // meter, track
    ];
    let dist = |(x, y): Pt, (ax, ay): Pt, (bx, by): Pt| {
        let (dx, dy) = (bx - ax, by - ay);
        let t = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        (x - ax - t * dx).hypot(y - ay - t * dy)
    };
    let mut px = vec![0u8; (N * N * 4) as usize];
    for y in 0..N {
        for x in 0..N {
            let mut a = 0.0f32;
            for sy in 0..SS {
                for sx in 0..SS {
                    let p = (
                        (x as f32 + (sx as f32 + 0.5) / SS as f32 - o) / k,
                        (y as f32 + (sy as f32 + 0.5) / SS as f32 - o) / k,
                    );
                    a += caps
                        .iter()
                        .filter(|(f, t, _)| dist(p, *f, *t) <= 1.8)
                        .map(|c| c.2)
                        .fold(0.0, f32::max);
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
#[cfg(target_os = "macos")]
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

/// The background poll, every minute: re-read limits older than the
/// person's interval (the agent's own `/usage`, no model call), or with
/// "never" only what Fleet already has.
fn background_status(every_min: u64) -> Value {
    let mut argv = vec!["status".to_string(), "--json".into()];
    if every_min > 0 {
        argv.extend([
            "--refresh".into(),
            "--max-age".into(),
            (every_min * 60).to_string(),
        ]);
    }
    run_fleet(&argv)
}

/// Ask the other machines whose turn it is, on the same timer. What they say
/// goes into Fleet's database; the panel then reads it like everything else.
fn ask_machines(proxy: &EventLoopProxy<UserEvent>, every_min: u64) {
    let proxy = proxy.clone();
    std::thread::spawn(move || {
        let mut argv: Vec<String> = ["machines", "check", "--due", "--json"]
            .map(String::from)
            .to_vec();
        if every_min > 0 {
            argv.push(format!("--max-age={}", every_min * 60));
        }
        let r = run_fleet(&argv);
        if r["data"].as_array().is_some_and(|a| !a.is_empty()) {
            let _ = proxy.send_event(UserEvent::Machines(r));
        }
    });
}

/// Open a web page or folder with the system's opener.
fn open_thing(target: &str) -> Value {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    match Command::new(opener).arg(target).status() {
        Ok(_) => json!({"ok": true}),
        Err(e) => json!({"ok": false, "error": e.to_string()}),
    }
}

const REPO: &str = "https://github.com/pesnik/fleet";

/// What the Settings page shows: the preferences, launch at login, version.
fn settings_json(s: &settings::Settings) -> Value {
    let auto = run_fleet(&["autostart".into(), "--json".into()]);
    json!({"ok": true, "data": {
        "settings": s.to_json(),
        "autostart": if auto["ok"] == true { auto["data"].clone() } else { json!({"supported": false, "error": auto["error"]}) },
        "brain": run_fleet(&["brain".into(), "--json".into()])["data"],
        "version": env!("CARGO_PKG_VERSION"),
        "data_dir": settings::data_dir(),
        "repo": REPO,
    }})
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
    // Test mode also takes `FLEET_TRAY_THEME=light|dark`.
    let builder = match std::env::var("FLEET_TRAY_THEME").as_deref() {
        Ok("light") => builder.with_theme(Some(tao::window::Theme::Light)),
        Ok("dark") => builder.with_theme(Some(tao::window::Theme::Dark)),
        _ => builder,
    };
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
        .filter(|t| {
            [
                "work", "accounts", "machines", "usage", "recent", "new", "settings",
            ]
            .contains(t)
        })
        .unwrap_or("work");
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
    let prefs = MenuItem::new("Settings…", true, None);
    let quit = MenuItem::new("Quit Fleet", true, None);
    let show_pet = CheckMenuItem::new("Show Pet", true, false, None);
    let crew = CheckMenuItem::new("Show Sessions", false, true, None);
    let roam = CheckMenuItem::new("Free to Roam", false, true, None);
    let quiet = CheckMenuItem::new("Quiet for an Hour", false, false, None);
    // A game with the pet. What comes onto the screen for it comes by itself.
    let play = MenuItem::new("Play Zoomies", false, None);
    let _ = menu.append_items(&[
        &open,
        &prefs,
        &PredefinedMenuItem::separator(),
        &show_pet,
        &crew,
        &roam,
        &quiet,
        &play,
        &PredefinedMenuItem::separator(),
        &quit,
    ]);
    let mut prefs_now = settings::Settings::load();
    let mut last_status: Option<Value> = None;
    let mut seen = settings::Alerted::default();
    let mut tray: Option<TrayIcon> = None;
    let mut last_rect: Option<tray_icon::Rect> = None;

    // The pet. `FLEET_PET_DEMO=<file>` shows an overview from a file (tests).
    let demo = std::env::var("FLEET_PET_DEMO")
        .ok()
        .and_then(|f| serde_json::from_str::<Value>(&std::fs::read_to_string(f).ok()?).ok());
    let mut the_pet: Option<pet::Pet> = None;
    let mut overview = Value::Null;
    let mut offer = Value::Null;
    let mut quiet_until: Option<std::time::Instant> = None;

    event_loop.run(move |event, target, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::NewEvents(StartCause::Init) => {
                let builder = TrayIconBuilder::new()
                    .with_menu(Box::new(menu.clone()))
                    .with_menu_on_left_click(false);
                // macOS recolours a template icon to suit the menu bar.
                #[cfg(target_os = "macos")]
                let builder = builder.with_icon_templated(icon());
                #[cfg(not(target_os = "macos"))]
                let builder = builder.with_icon(icon());
                tray = builder
                    .with_title("Fleet")
                    .with_tooltip("Fleet")
                    .build()
                    .ok();
                let every = prefs_now.refresh_min;
                spawn(&proxy, 0, move || background_status(every));
                ask_machines(&proxy, every);
                if prefs_now.pet || demo.is_some() {
                    the_pet = pet::Pet::new(target, &proxy, &prefs_now, demo.clone());
                }
                let on = the_pet.is_some();
                show_pet.set_checked(on);
                [&crew, &roam, &quiet]
                    .iter()
                    .for_each(|i| i.set_enabled(on));
                play.set_enabled(on);
                crew.set_checked(prefs_now.pet_crew);
                roam.set_checked(prefs_now.pet_roam);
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
                let every = prefs_now.refresh_min;
                spawn(&proxy, 0, move || background_status(every));
                ask_machines(&proxy, every);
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
                    the_pet.take();
                    *flow = ControlFlow::Exit;
                } else if let Some((key, on)) = [
                    (&show_pet, "pet", the_pet.is_none()),
                    (&crew, "pet_crew", !prefs_now.pet_crew),
                    (&roam, "pet_roam", !prefs_now.pet_roam),
                ]
                .iter()
                .find_map(|(item, key, on)| (e.id == item.id()).then_some((key, on)))
                {
                    let set = json!({"id": PET, "cmd": "set", "args": {"key": key, "value": on}});
                    let _ = proxy.send_event(UserEvent::Ipc(set.to_string()));
                } else if e.id == play.id() {
                    if let Some(p) = &the_pet {
                        p.play("zoomies");
                    }
                } else if e.id == quiet.id() {
                    quiet_until = quiet
                        .is_checked()
                        .then(|| std::time::Instant::now() + Duration::from_secs(3600));
                } else if e.id == open.id() || e.id == prefs.id() {
                    if let Some(r) = last_rect.or_else(|| tray.as_ref().and_then(|t| t.rect())) {
                        show_at(&window, &webview, r);
                        if e.id == prefs.id() {
                            let _ =
                                webview.evaluate_script("window.fleet && fleet.tab('settings')");
                        }
                    }
                }
            }
            Event::UserEvent(UserEvent::Overview(v)) => {
                if quiet_until.is_some_and(|t| std::time::Instant::now() >= t) {
                    quiet_until = None;
                    quiet.set_checked(false);
                }
                if let Some(p) = &mut the_pet {
                    p.check_screens(target);
                    p.show(&v, quiet_until.is_some());
                }
                let r = json!({"ok": true, "data": v});
                let _ =
                    webview.evaluate_script(&format!("window.fleet && fleet.push('stuck', {r})"));
                overview = v;
            }
            Event::UserEvent(UserEvent::Machines(r)) => {
                let _ =
                    webview.evaluate_script(&format!("window.fleet && fleet.push('machines', {r})"));
            }
            Event::UserEvent(UserEvent::PetIpc(body)) => {
                let Some(p) = &mut the_pet else { return };
                let m: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                let n = |k: &str| m[k].as_f64().unwrap_or(0.0);
                match m["cmd"].as_str().unwrap_or("") {
                    "ready" => {
                        p.ready();
                        p.prefer(&prefs_now);
                        p.mind();
                        if !overview.is_null() {
                            p.show(&overview, quiet_until.is_some());
                        }
                    }
                    "cursor" => p.look_for_mouse(target),
                    "hot" => p.take_mouse_at(&m["r"]),
                    "grab" => {
                        p.grab(target);
                        p.mind();
                    }
                    "listen" => p.listen(m["on"] == true),
                    "game" => p.keys(m["on"] == true),
                    "ask" => {
                        let said = json!({
                            "text": m["text"], "before": m["before"], "around": m["around"], "soul": m["soul"],
                        });
                        let argv = ["ask".to_string(), "--stdin".into()];
                        spawn(&proxy, BRAIN, move || {
                            tell_fleet(&argv, Some(said.to_string()))
                        });
                    }
                    "think" => {
                        // Only if the person lets it, and a few times an hour at most.
                        if prefs_now.pet_think && p.may_think() {
                            let said = json!({
                                "soul": m["soul"], "around": m["around"], "places": m["places"],
                            });
                            spawn(&proxy, THINK, move || {
                                tell_fleet(&["think".to_string()], Some(said.to_string()))
                            });
                        } else {
                            p.plan(&json!({"ok": false, "error": "not now"}));
                        }
                    }
                    "offer" => {
                        let (o, f) = (overview.clone(), offer.clone());
                        spawn(&proxy, PET, move || take_offer(&o, &f));
                    }
                    "release" => p.release(),
                    "settle" => p.settle(),
                    "soul" => {
                        if let Err(e) = pet::soul::keep(&settings::data_dir(), &m["v"]) {
                            eprintln!("pet: its soul was not kept: {e}");
                        }
                    }
                    "windows" => p.look_for_windows(),
                    "move" => p.go(n("x"), n("y")),
                    "drop" => {
                        p.settle();
                        prefs_now.pet_at = Some(p.at());
                        let _ = prefs_now.save();
                    }
                    "menu" => p.menu(&menu),
                    "fault" => eprintln!("pet: {}", m["m"].as_str().unwrap_or("")),
                    "panel" => {
                        if let Some(r) = last_rect.or_else(|| tray.as_ref().and_then(|t| t.rect()))
                        {
                            show_at(&window, &webview, r);
                            let _ =
                                webview.evaluate_script("window.fleet && fleet.tab('work')");
                        }
                    }
                    "step" => {
                        let (o, id, step) = (
                            overview.clone(),
                            m["id"].as_str().unwrap_or("").to_string(),
                            m["step"].as_str().unwrap_or("").to_string(),
                        );
                        spawn(&proxy, PET, move || take_step(&o, &id, &step));
                    }
                    _ => {}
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
                        the_pet.take();
                        *flow = ControlFlow::Exit;
                    }
                    "hide" => window.set_visible(false),
                    "material" => spawn(&proxy, id, move || json!({"ok": true, "data": material})),
                    "settings" => {
                        let s = prefs_now.clone();
                        spawn(&proxy, id, move || settings_json(&s));
                    }
                    "set" => {
                        let key = args["key"].as_str().unwrap_or("").to_string();
                        let mut next = prefs_now.clone();
                        let r = next.set(&key, &args["value"]).and_then(|_| next.save());
                        match r {
                            Ok(()) => {
                                prefs_now = next;
                                if ["pet", "pet_kind", "pet_size"].contains(&key.as_str()) {
                                    the_pet = None; // one at a time
                                    if prefs_now.pet {
                                        the_pet =
                                            pet::Pet::new(target, &proxy, &prefs_now, demo.clone());
                                    }
                                    let on = the_pet.is_some();
                                    show_pet.set_checked(on);
                                    [&crew, &roam, &quiet]
                                        .iter()
                                        .for_each(|i| i.set_enabled(on));
                                    play.set_enabled(on);
                                }
                                crew.set_checked(prefs_now.pet_crew);
                                roam.set_checked(prefs_now.pet_roam);
                                if let Some(p) = &the_pet {
                                    p.prefer(&prefs_now);
                                    if key == "pet_voice" && prefs_now.pet_voice != "off" {
                                        p.meow();
                                    }
                                    if key == "pet_roam" && !prefs_now.pet_roam {
                                        // From now on, here is its place.
                                        prefs_now.pet_at = Some(p.at());
                                        let _ = prefs_now.save();
                                    }
                                }
                                if let (Some(t), Some(st)) = (&tray, &last_status) {
                                    t.set_title(settings::title(st, &prefs_now.menubar));
                                }
                                let s = prefs_now.clone();
                                spawn(&proxy, id, move || settings_json(&s));
                            }
                            Err(e) => spawn(&proxy, id, move || json!({"ok": false, "error": e})),
                        }
                    }
                    "step" => match (arg(&args, "id"), arg(&args, "step")) {
                        (Some(sid), Some(step)) => {
                            let o = overview.clone();
                            if step != "wait" {
                                window.set_visible(false);
                            }
                            spawn(&proxy, id, move || take_step(&o, &sid, &step));
                        }
                        _ => spawn(&proxy, id, || json!({"ok": false, "error": "missing step"})),
                    },
                    "autostart" => {
                        let on = if args["on"].as_bool() == Some(true) {
                            "on"
                        } else {
                            "off"
                        };
                        spawn(&proxy, id, move || {
                            run_fleet(&["autostart".into(), on.into(), "--json".into()])
                        });
                    }
                    // A key may be in it, so it goes over standard input.
                    "brainstep" => {
                        let argv = ["brain".to_string(), "step".into()];
                        spawn(&proxy, id, move || {
                            tell_fleet(&argv, Some(args.to_string()))
                        });
                    }
                    // Back from the browser.
                    "front" => {
                        if let Some(r) = last_rect.or_else(|| tray.as_ref().and_then(|t| t.rect()))
                        {
                            show_at(&window, &webview, r);
                        }
                    }
                    "setup" => {
                        window.set_visible(false);
                        spawn(&proxy, id, || open_in_terminal(&["setup"]));
                    }
                    "datadir" => spawn(&proxy, id, || {
                        open_thing(&settings::data_dir().display().to_string())
                    }),
                    "repo" => spawn(&proxy, id, || open_thing(REPO)),
                    "run" => match arg(&args, "account") {
                        Some(a) => {
                            window.set_visible(false);
                            let there = on(&args);
                            let folder = arg(&args, "folder").map(|f| format!("--in={f}"));
                            let task = task(&args);
                            spawn(&proxy, id, move || {
                                let mut argv = vec!["run", a.as_str()];
                                argv.extend(folder.as_deref());
                                if let Some(t) = &task {
                                    argv.extend(["--", t.as_str()]);
                                }
                                open_there(&argv, there)
                            });
                        }
                        None => spawn(
                            &proxy,
                            id,
                            || json!({"ok": false, "error": "missing account"}),
                        ),
                    },
                    "addaccounts" => match accounts_asked(&args) {
                        Some(names) => {
                            window.set_visible(false);
                            let there = on(&args);
                            spawn(&proxy, id, move || {
                                let mut a = vec!["account", "add"];
                                a.extend(names.iter().map(String::as_str));
                                open_there(&a, there)
                            });
                        }
                        None => spawn(
                            &proxy,
                            id,
                            || json!({"ok": false, "error": "name the accounts first"}),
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
                            let there = on(&args);
                            spawn(&proxy, id, move || {
                                let mut a = argv;
                                a.push(&h);
                                open_there(&a, there)
                            });
                        }
                        None => spawn(&proxy, id, || json!({"ok": false, "error": "missing home"})),
                    },
                    "moveopen" => match move_args(&args, "--yes") {
                        Ok(mut a) => {
                            window.set_visible(false);
                            a.extend(task(&args).map(|t| format!("--prompt={t}")));
                            spawn(&proxy, id, move || {
                                let a: Vec<&str> = a.iter().map(String::as_str).collect();
                                open_there(&a, None)
                            });
                        }
                        Err(e) => spawn(&proxy, id, move || json!({"ok": false, "error": e})),
                    },
                    "showhere" => match arg(&args, "session") {
                        Some(s) => spawn(&proxy, id, move || show_here(&s)),
                        None => spawn(&proxy, id, || json!({"ok": false, "error": "missing session"})),
                    },
                    "showthere" => match (arg(&args, "session"), on(&args)) {
                        (Some(s), Some(m)) => {
                            window.set_visible(false);
                            spawn(&proxy, id, move || open_there(&["show", &s], Some(m)));
                        }
                        _ => spawn(
                            &proxy,
                            id,
                            || json!({"ok": false, "error": "missing session"}),
                        ),
                    },
                    "machineshell" => match arg(&args, "machine") {
                        Some(m) => {
                            window.set_visible(false);
                            spawn(&proxy, id, move || {
                                open_in_terminal(&["machines", "shell", &m])
                            });
                        }
                        None => spawn(
                            &proxy,
                            id,
                            || json!({"ok": false, "error": "missing machine"}),
                        ),
                    },
                    "reveal" => match arg(&args, "home") {
                        Some(h) => spawn(&proxy, id, move || reveal(&h)),
                        None => spawn(&proxy, id, || json!({"ok": false, "error": "missing home"})),
                    },
                    "continue" => match (arg(&args, "session"), arg(&args, "home")) {
                        (Some(sid), Some(h)) => {
                            window.set_visible(false);
                            let fresh = args["fresh"].as_bool() == Some(true);
                            let there = on(&args);
                            spawn(&proxy, id, move || {
                                let mut a = vec!["continue", sid.as_str(), "--as", h.as_str()];
                                if fresh {
                                    a.push("--fresh");
                                }
                                open_there(&a, there)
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
            Event::UserEvent(UserEvent::Reply(PET, reply)) => {
                if let (Some(p), false) = (&the_pet, reply["ok"] == true) {
                    let e = reply["error"].as_str().unwrap_or("Something went wrong.");
                    p.say("That didn't work", e);
                }
            }
            Event::UserEvent(UserEvent::Reply(THINK, reply)) => {
                if reply["ok"] != true {
                    eprintln!("pet: no plan: {}", reply["error"].as_str().unwrap_or("?"));
                }
                if let Some(p) = &the_pet {
                    p.plan(&reply);
                }
            }
            Event::UserEvent(UserEvent::Reply(BRAIN, reply)) => {
                offer = reply["data"]["step"].clone();
                if let Some(p) = &the_pet {
                    p.answer(&reply);
                }
            }
            Event::UserEvent(UserEvent::Reply(id, reply)) => {
                if reply["ok"] == true && reply["data"]["suggestions"].is_array() && demo.is_none()
                {
                    overview = reply["data"].clone();
                }
                // Any status reply also refreshes the menu bar title and
                // may raise an alert.
                if reply["ok"].as_bool() == Some(true) && reply["data"]["accounts"].is_array() {
                    let st = reply["data"].clone();
                    if let Some(t) = &tray {
                        t.set_title(settings::title(&st, &prefs_now.menubar));
                    }
                    let alerts = settings::alerts(&mut seen, &st);
                    if prefs_now.notify && the_pet.is_none() && !alerts.is_empty() {
                        std::thread::spawn(move || alerts.iter().for_each(|a| settings::notify(a)));
                    }
                    last_status = Some(st);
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
                window_id,
                ..
            } if test_tab.is_none() && window_id == window.id() => window.set_visible(false),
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
        let label = command_for("label", &json!({"account": "a", "label": "my job"})).unwrap();
        assert_eq!(label, ["accounts", "--json", "label", "a", "my job"]);
        let u = command_for("usage", &json!({"since": "; rm", "by": "x"})).unwrap();
        assert_eq!(u, ["usage", "--json", "--since", "7d", "--by", "account"]);
        let add = json!({"name": "build", "via": "gate", "first": ". /x; y", "fleet": "-x"});
        let a = command_for("machineadd", &add).unwrap();
        let want = [
            "machines",
            "add",
            "--json",
            "--offer",
            "--via=gate",
            "--first=. /x; y",
            "build",
        ];
        assert_eq!(a, want);
        let go = json!({"machine": "build", "account": "v:a:o", "task": "--help me"});
        let a = command_for("startthere", &go).unwrap();
        assert_eq!(
            a,
            ["run", "--detach", "--on=build", "v:a:o", "--", "--help me"]
        );
        assert!(command_for("startthere", &json!({"account": "a"})).is_err());
        let put = json!({"name": "build", "install": true});
        assert!(command_for("machineadd", &put)
            .unwrap()
            .contains(&"--install".to_string()));
        assert_eq!(
            accounts_asked(&json!({"names": [["codex", " work "], ["opencode", ""]]})),
            Some(vec!["codex:work".to_string(), "opencode:".into()])
        );
        assert_eq!(accounts_asked(&json!({"names": []})), None);
        assert_eq!(accounts_asked(&json!({"names": [["--x", "a"]]})), None);
    }

    #[test]
    fn a_process_elsewhere_is_never_looked_for_here() {
        // Without its own command there is nothing to open, whatever the number.
        let o = json!({"suggestions": [{"id": "x", "machine": "build", "pid": 1,
            "choices": [{"step": "show"}]}]});
        assert_eq!(take_step(&o, "x", "show")["error"], "unexpected command");
    }

    #[test]
    fn a_move_says_only_what_the_page_says() {
        let page = json!({"session": "s1", "machine": "", "to": "build", "folder": "~/my shop",
            "account": "/h/.agent", "fresh": true, "task": "go\non"});
        assert_eq!(
            command_for("moveplan", &page).unwrap(),
            [
                "move",
                "s1",
                "--to=build",
                "--plan",
                "--in=~/my shop",
                "--as=/h/.agent",
                "--fresh"
            ]
        );
        let start = command_for("movestart", &page).unwrap();
        assert_eq!(start[7..], ["--detach", "--prompt=go on"]);
        let back = json!({"session": "s1", "machine": "build", "to": ""});
        assert_eq!(
            command_for("moveplan", &back).unwrap(),
            ["move", "s1", "--to=here", "--plan", "--on=build"]
        );
        assert!(command_for("movestart", &back).is_err());
        assert!(command_for("moveplan", &json!({"session": "--yes"})).is_err());
    }

    #[test]
    fn a_task_is_one_line_and_no_flag() {
        let t = |s: &str| task(&json!({ "task": s }));
        assert_eq!(
            t(" fix\n the\u{1b} tests ").as_deref(),
            Some("fix the tests")
        );
        assert_eq!(t("--yes do it").as_deref(), Some("yes do it"));
        assert_eq!((t(" -- "), t("")), (None, None));
        assert!(command_for("where", &json!({"project": "--x"})).is_err());
        let w = command_for("where", &json!({"project": ""})).unwrap();
        assert_eq!(w, ["where", "--json", ""]);
    }

    #[cfg(unix)]
    #[test]
    fn a_long_line_runs_from_a_script_that_removes_itself() {
        let l = as_script("printf %s 'it'\\''s fine'").unwrap();
        let o = Command::new("sh").args(["-c", &l]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), "it's fine");
        assert!(!std::path::Path::new(l[4..].trim_matches('\'')).exists());
    }

    #[test]
    fn terminal_refuses_odd_names() {
        assert_eq!(open_in_terminal(&["run", "a\nb"])["ok"], false);
        assert_eq!(open_in_terminal(&["run", "--danger"])["ok"], false);
    }

    #[test]
    fn the_mark_is_an_f_with_a_meter() {
        let alpha = |x: u32, y: u32| mark()[((y * MARK + x) * 4 + 3) as usize];
        // Pixel = 3.96 + grid unit × 1.17.
        assert_eq!(alpha(10, 17), 255, "stem");
        assert_eq!(alpha(17, 9), 255, "top arm");
        assert_eq!(alpha(14, 17), 255, "meter, filled");
        assert_eq!(alpha(1, 17), 0, "room around the glyph");
        let track = alpha(20, 17);
        assert!(track > 60 && track < 110, "meter, track: {track}");
        assert_eq!(alpha(20, 22), 0, "open under the meter");
    }

    type Rgba = [f64; 4];
    type Tokens = std::collections::HashMap<String, String>;

    /// Add the custom properties of the first rule after `marker`.
    fn read_tokens(css: &str, marker: &str, into: &mut Tokens) {
        let rule = &css[css.find(marker).expect(marker) + marker.len()..];
        let mut rule = rule[..rule.find('}').unwrap()].to_string();
        while let Some(a) = rule.find("/*") {
            let b = rule[a..].find("*/").unwrap() + a + 2;
            rule.replace_range(a..b, "");
        }
        for d in rule.split(';') {
            if let Some((k, v)) = d.trim().split_once(':') {
                into.insert(k.into(), v.into());
            }
        }
    }

    fn color(t: &Tokens, name: &str) -> Rgba {
        let v = &t[name];
        if let Some(hex) = v.strip_prefix('#') {
            let n = u32::from_str_radix(hex, 16).unwrap();
            let c = |s: u32| f64::from(n >> s & 255);
            return [c(16), c(8), c(0), 1.0];
        }
        if let Some(other) = v.strip_prefix("var(") {
            return color(t, other.trim_end_matches(')'));
        }
        let v = v.strip_prefix("rgb(").unwrap().trim_end_matches(')');
        let n: Vec<f64> = v.split([' ', '/']).map(|x| x.parse().unwrap()).collect();
        [n[0], n[1], n[2], n[3]]
    }

    fn over(top: Rgba, under: Rgba) -> Rgba {
        let c = |i: usize| top[i] * top[3] + under[i] * (1.0 - top[3]);
        [c(0), c(1), c(2), 1.0]
    }

    fn luminance(c: Rgba) -> f64 {
        let f = |v: f64| match v / 255.0 {
            v if v <= 0.04045 => v / 12.92,
            v => ((v + 0.055) / 1.055).powf(2.4),
        };
        0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2])
    }

    fn contrast(text: Rgba, on: Rgba) -> f64 {
        let (a, b) = (luminance(over(text, on)), luminance(on));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// Every text colour reads at 4.5:1 or better on everything it sits on, in
    /// light, dark and Increase Contrast, whatever window is behind the panel.
    #[test]
    fn text_is_legible_in_every_environment() {
        // What macOS 27 materials (Liquid Glass regular and clear, vibrancy)
        // come out as over a black and over a white window, measured.
        let behind = [("light", [89.0, 246.0]), ("dark", [26.0, 216.0])];
        let mut bad = vec![];
        for (mode, greys) in behind {
            for more in [false, true] {
                let mut t = Tokens::new();
                read_tokens(HTML, ":root{", &mut t);
                if mode == "dark" {
                    read_tokens(HTML, "(prefers-color-scheme:dark){:root{", &mut t);
                }
                if more {
                    read_tokens(HTML, "(prefers-contrast:more){:root{", &mut t);
                }
                let c = |n: &str| color(&t, n);
                let tint = |n: &str, part: f64| {
                    let [r, g, b, _] = c(n);
                    over([r, g, b, part], c("--card"))
                };
                let mut grounds = vec![
                    ("card".to_string(), c("--card")),
                    ("accent callout".into(), tint("--accent", 0.12)),
                    ("ok callout".into(), tint("--ok", 0.14)),
                    ("note".into(), tint("--warn", 0.14)),
                ];
                for g in greys {
                    let panel = over(c("--surface-glass"), [g, g, g, 1.0]);
                    grounds.push((format!("panel over {g}"), panel));
                    if luminance(panel) > luminance(c("--card")) {
                        bad.push(format!("{mode}: the panel over {g} is lighter than a card"));
                    }
                }
                let mut pairs = vec![
                    ("--on-accent", "accent-fill".to_string(), c("--accent-fill")),
                    ("--on-warn", "warn".into(), c("--warn")),
                    ("--label", "thumb".into(), c("--thumb")),
                ];
                for (name, ground) in grounds {
                    for text in ["--label", "--label-2", "--bad-text"] {
                        // Red text is for cards and the panel, not callouts.
                        let callout = name.ends_with("callout") || name == "note";
                        if text == "--bad-text" && callout {
                            continue;
                        }
                        pairs.push((text, name.clone(), ground));
                        let control = over(c("--fill"), ground);
                        pairs.push((text, format!("control on {name}"), control));
                    }
                }
                for (text, name, on) in pairs {
                    let r = contrast(c(text), on);
                    if r < 4.5 {
                        bad.push(format!("{mode}, more={more}: {text} on {name} is {r:.2}"));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    /// Colours live in the token block; the rest of the sheet uses them by name.
    #[test]
    fn components_use_tokens_not_colours() {
        let start = HTML.find("*{box-sizing").unwrap();
        let css = &HTML[start..HTML.find("</style>").unwrap()];
        for line in css.lines().filter(|l| !l.contains("shadow")) {
            assert!(!line.contains("rgb(") && !line.contains(":#"), "{line}");
        }
    }
}
