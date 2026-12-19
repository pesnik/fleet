//! The pet: a small window with a character that acts out what the agents are
//! doing (`docs/ARCHITECTURE.md` §10). It decides nothing about the work: it
//! shows what `fleet stuck --follow` says and hands clicks back to the app.
//! Its page moves the character; this file owns the window, the screens and
//! where the mouse is.

use std::borrow::Cow;
use std::io::BufRead;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tao::event_loop::{EventLoopProxy, EventLoopWindowTarget};
use wry::http::Response;
use wry::{WebView, WebViewBuilder};

mod shell;
use shell::Shell;

use crate::settings::Settings;
use crate::{fleet_bin, UserEvent, HTML};

const PAGE: &str = include_str!("pet.html");
const CLIPS: &str = include_str!("../pets/clips.json");
/// The drawing around the character, in character heights: room for what it
/// holds and for its arms.
const FRAME: f64 = 1.5;
/// Room for the bubble, which is 272 points wide, with a long answer in it.
const BUBBLE: (f64, f64) = (288.0, 256.0);
/// Space kept to the edges of the screen where it first appears.
const EDGE: f64 = 16.0;

/// x, y, width, height, from the top left.
type Rect = (f64, f64, f64, f64);

/// The pet's page, with the panel's design tokens: one set of colours.
fn page(kind: &str) -> String {
    let from = HTML.find(":root{").expect("tokens");
    let to = HTML.find("*{box-sizing").expect("end of tokens");
    PAGE.replace("/*TOKENS*/", &HTML[from..to])
        .replace("/*CLIPS*/", CLIPS.trim())
        .replace("/*KIND*/", kind)
}

macro_rules! drawings {
    ($path:expr, $($kind:literal)*) => { $(drawings!(@ $path, $kind,
        "gaze" "type" "groove" "juggle" "ask" "hop" "look" "held" "land" "poke" "huff" "flop"
        "purr" "dizzy" "right" "left" "doze" "sleep" "wake" "pup-working" "pup-asks"
        "pup-stopped" "wash" "stretch" "chase" "hello" "crouch" "leapright" "leapleft");)* };
    (@ $path:expr, $kind:literal, $($clip:literal)*) => { $(
        if $path == concat!($kind, "/", $clip, ".webp") {
            return Some(include_bytes!(concat!("../pets/", $kind, "/", $clip, ".webp")));
        }
    )* };
}

/// A character's drawings, by path: they ship inside the app.
fn drawing(path: &str) -> Option<&'static [u8]> {
    drawings!(path, "cat" "otter" "duck");
    None
}

/// Reads `fleet stuck --follow` for as long as it lives.
struct Follower {
    child: Arc<Mutex<Option<Child>>>,
    on: Arc<AtomicBool>,
}

impl Follower {
    fn start(proxy: &EventLoopProxy<UserEvent>) -> Self {
        let on = Arc::new(AtomicBool::new(true));
        let child = Arc::new(Mutex::new(None));
        let (proxy, go, slot) = (proxy.clone(), on.clone(), child.clone());
        std::thread::spawn(move || {
            while go.load(Ordering::SeqCst) {
                let run = Command::new(fleet_bin())
                    .args(["stuck", "--follow", "--json"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn();
                if let Ok(mut c) = run {
                    let out = c.stdout.take();
                    if let Ok(mut s) = slot.lock() {
                        *s = Some(c);
                    }
                    for line in std::io::BufReader::new(out.expect("piped")).lines() {
                        let Some(v) = line.ok().and_then(|l| serde_json::from_str(&l).ok()) else {
                            break;
                        };
                        if proxy.send_event(UserEvent::Overview(v)).is_err() {
                            return;
                        }
                    }
                }
                // It ended, or never started: try again in a while.
                std::thread::sleep(Duration::from_secs(10));
            }
        });
        Follower { child, on }
    }
}

impl Drop for Follower {
    fn drop(&mut self) {
        self.on.store(false, Ordering::SeqCst);
        if let Some(mut c) = self.child.lock().ok().and_then(|mut s| s.take()) {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

pub struct Pet {
    // Before its window: it has to go first.
    webview: WebView,
    shell: Shell,
    /// The first is the main one.
    screens: Vec<Rect>,
    /// The one it is on, or was last: it can hang over an edge.
    on: Option<Rect>,
    /// Top left of its drawing on the screen.
    at: (f64, f64),
    /// Side of its drawing.
    frame: f64,
    look: Layout,
    size: String,
    /// Places in the window that take the mouse.
    hot: Vec<Rect>,
    grabbed: bool,
    cursor: (f64, f64),
    _follower: Option<Follower>,
}

/// The character's height on a screen with this much usable height: 10% of it,
/// in steps of 8. Screens are measured in points, so
/// pixel density is already accounted for. Below the minimum its face and
/// what it holds can't be read; above the maximum it stops being something at the edge of your eye.
fn size_for(usable_height: f64, choice: &str) -> f64 {
    let step = |v: f64| (v / 8.0).round() * 8.0;
    let auto = step(usable_height * 0.10).clamp(72.0, 120.0);
    match choice {
        "small" => step(auto * 0.75).max(56.0),
        "large" => step(auto * 1.35).min(152.0),
        _ => auto,
    }
}

fn bounds((x, y, w, h): Rect) -> Value {
    json!({"x": x, "y": y, "w": w, "h": h})
}

/// Where things are in the window.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
struct Layout {
    size: (f64, f64),
    /// The drawing's place in the window.
    inside: (f64, f64),
    /// The bubble is below it, not above.
    below: bool,
}

/// The window is larger than the character, so that it never has to change size
/// while something moves: room on both sides for the sessions and the bubble
/// (it walks from one side of the screen to the other), above or below for the
/// bubble, all around to swing. Half a frame more at the sides, for the bubble of
/// a pet that is tucked behind an edge.
fn layout(at: (f64, f64), frame: f64, screen: Rect) -> Layout {
    let below = at.1 + frame * 0.1 - BUBBLE.1 < screen.1;
    let side = (frame * 1.35).max(BUBBLE.0 - frame * 0.5);
    let (over, under) = (frame * 0.3, frame * 0.15);
    Layout {
        size: (
            side + frame + side,
            frame + BUBBLE.1 + if below { over } else { under },
        ),
        inside: (side, if below { over } else { BUBBLE.1 }),
        below,
    }
}

impl Pet {
    /// `demo`: a file with an overview to show instead of the real one (tests).
    pub fn new(
        target: &EventLoopWindowTarget<UserEvent>,
        proxy: &EventLoopProxy<UserEvent>,
        prefs: &Settings,
        demo: Option<Value>,
    ) -> Option<Self> {
        let shell = Shell::new(target, (72.0, 72.0))?;
        let ipc = Mutex::new(proxy.clone());
        let page = page(&prefs.pet_kind);
        let webview = WebViewBuilder::new()
            .with_custom_protocol("fleet-pet".into(), move |_, req| {
                let path = req.uri().path().trim_start_matches('/');
                let (kind, body) = match drawing(path) {
                    Some(b) => ("image/webp", Cow::Borrowed(b)),
                    None => ("text/html", Cow::Owned(page.clone().into_bytes())),
                };
                Response::builder()
                    .header("Content-Type", kind)
                    .body(body)
                    .expect("a valid response")
            })
            .with_url("fleet-pet://localhost/")
            .with_transparent(true)
            .with_accept_first_mouse(true)
            .with_ipc_handler(move |req| {
                if let Ok(p) = ipc.lock() {
                    let _ = p.send_event(UserEvent::PetIpc(req.into_body()));
                }
            })
            .build(&shell)
            .ok()?;
        let follower = match demo {
            Some(v) => {
                let _ = proxy.send_event(UserEvent::Overview(v));
                None
            }
            None => Some(Follower::start(proxy)),
        };
        let mut pet = Pet {
            webview,
            shell,
            screens: shell::screens(target),
            on: None,
            at: (0.0, 0.0),
            frame: 0.0,
            look: Layout::default(),
            size: prefs.pet_size.clone(),
            hot: vec![],
            grabbed: false,
            cursor: (f64::NAN, 0.0),
            _follower: follower,
        };
        // A saved place may be on a screen that is gone.
        match prefs.pet_at {
            Some(p) if pet.screen_at(p).is_some() => pet.at = p,
            _ => {
                let (x, y, w, h) = pet.screen();
                let side = size_for(h, &pet.size) * FRAME;
                pet.at = (x + w - side - EDGE, y + h - side);
            }
        }
        pet.settle(false);
        pet.shell.show();
        Some(pet)
    }

    pub fn at(&self) -> (f64, f64) {
        self.at
    }

    fn screen_at(&self, p: (f64, f64)) -> Option<Rect> {
        let (cx, cy) = (p.0 + self.frame / 2.0, p.1 + self.frame / 2.0);
        let on = |r: &&Rect| (r.0..r.0 + r.2).contains(&cx) && (r.1..r.1 + r.3).contains(&cy);
        self.screens.iter().find(on).copied()
    }

    fn screen(&self) -> Rect {
        let last = self.on.filter(|r| self.screens.contains(r));
        let main = self.screens.first().copied();
        let any = (0.0, 0.0, 1280.0, 800.0);
        let here = self.screen_at(self.at);
        here.or(last).or(main).unwrap_or(any)
    }

    /// What the person chose about how it lives.
    pub fn prefer(&self, s: &Settings) {
        self.js(&format!(
            "pet.prefs({})",
            json!({"crew": s.pet_crew, "roam": s.pet_roam})
        ));
    }

    fn set_frame(&self) {
        let (x, y) = self.look.inside;
        let origin = (self.at.0 - x, self.at.1 - y);
        self.shell.set_frame(origin, self.look.size);
    }

    /// Tell the page where everything is. It asks for this once it has loaded.
    pub fn ready(&self) {
        let l = self.look;
        self.js(&format!(
            "pet.place({})",
            json!({
                "x": self.at.0, "y": self.at.1, "f": self.frame,
                "ox": l.inside.0, "oy": l.inside.1, "below": l.below,
                "screen": bounds(self.screen()),
            })
        ));
    }

    fn js(&self, code: &str) {
        let _ = self.webview.evaluate_script(&format!("window.pet&&{code}"));
    }

    pub fn show(&self, overview: &Value, quiet: bool) {
        self.js(&format!("pet.update({overview},{quiet})"));
    }

    pub fn say(&self, title: &str, text: &str) {
        self.js(&format!("pet.say({},{})", json!(title), json!(text)));
    }

    /// Whether it can be talked to. The person may have just added a brain.
    pub fn mind(&self) {
        let text = std::fs::read_to_string(crate::settings::data_dir().join("brain.json"));
        let v: Value = serde_json::from_str(&text.unwrap_or_default()).unwrap_or(Value::Null);
        self.js(&format!("pet.mind({})", v["use"].is_string()));
    }

    pub fn answer(&self, reply: &Value) {
        self.js(&format!("pet.answer({reply})"));
    }

    /// The person types to it, or stopped.
    pub fn listen(&self, yes: bool) {
        self.shell.take_keyboard(yes);
        if yes {
            let _ = self.webview.focus();
            self.js("pet.type()");
        }
    }

    pub fn grab(&mut self, target: &EventLoopWindowTarget<UserEvent>) {
        self.screens = shell::screens(target);
        self.grabbed = true;
    }

    /// It travels: the window goes with it.
    pub fn go(&mut self, x: f64, y: f64) {
        if x.is_finite() && y.is_finite() {
            self.at = (x, y);
            self.set_frame();
            // Carried to another screen: it lands and tucks in there.
            let now = self.screen();
            if self.on != Some(now) {
                self.on = Some(now);
                self.js(&format!("pet.bounds({})", bounds(now)));
            }
        }
    }

    /// A click, not a drag.
    pub fn release(&mut self) {
        self.grabbed = false;
    }

    /// It came to rest. `tuck`: half behind the edge of the screen, on purpose.
    pub fn settle(&mut self, tuck: bool) {
        self.grabbed = false;
        let on = self.screen();
        self.on = Some(on);
        let (x, y, w, h) = on;
        let frame = size_for(h, &self.size) * FRAME;
        if self.frame > 0.0 {
            // It grows and shrinks around its feet.
            self.at.0 += (self.frame - frame) / 2.0;
            self.at.1 += self.frame - frame;
        }
        self.frame = frame;
        if !tuck {
            // The drawing has empty margins; they may hang over the edge.
            let (a, b) = (x - frame * 0.18, x + w - frame * 0.82);
            self.at.0 = self.at.0.clamp(a, b);
        }
        self.at.1 = self.at.1.clamp(y - frame * 0.1, y + h - frame * 0.93);
        self.look = layout(self.at, frame, (x, y, w, h));
        self.set_frame();
        self.ready();
    }

    /// Screens change under it: another monitor, another resolution.
    pub fn check_screens(&mut self, target: &EventLoopWindowTarget<UserEvent>) {
        let now = shell::screens(target);
        if now != self.screens && !self.grabbed {
            self.screens = now;
            self.settle(false);
        }
    }

    pub fn take_mouse_at(&mut self, places: &Value) {
        let n = |v: &Value, i: usize| v[i].as_f64().unwrap_or(0.0);
        let all = places.as_array().into_iter().flatten();
        self.hot = all.map(|v| (n(v, 0), n(v, 1), n(v, 2), n(v, 3))).collect();
    }

    /// The page asks where the mouse is: its eyes follow it, and the empty parts
    /// of the window must let clicks through to whatever is behind them.
    pub fn look_for_mouse(&mut self, target: &EventLoopWindowTarget<UserEvent>) {
        let Some(c) = shell::cursor(target) else {
            return;
        };
        if c == self.cursor {
            return;
        }
        self.cursor = c;
        let (x, y) = self.look.inside;
        let (cx, cy) = (c.0 - self.at.0 + x, c.1 - self.at.1 + y);
        let on = |r: &Rect| (r.0..r.0 + r.2).contains(&cx) && (r.1..r.1 + r.3).contains(&cy);
        let wanted = self.grabbed || self.hot.iter().any(on);
        self.shell.let_clicks_through(!wanted);
        self.js(&format!("pet.cursor({},{})", c.0, c.1));
    }

    pub fn menu(&self, menu: &tray_icon::menu::Menu) {
        self.shell.menu(menu);
    }
}

/// Bring the window an agent runs in to the front: the nearest app among the
/// processes that started it. It works through shells and multiplexers.
pub fn bring_forward(pid: u32) -> Result<(), String> {
    let lost = "Its window couldn't be found.".to_string();
    if !cfg!(target_os = "macos") {
        return Err(lost);
    }
    let mut pid = pid;
    for _ in 0..24 {
        let out = Command::new("ps")
            .args(["-o", "ppid=,comm=", "-p", &pid.to_string()])
            .output()
            .map_err(|e| e.to_string())?;
        let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let Some((parent, program)) = line.split_once(' ') else {
            break;
        };
        if let Some(app) = app_of(program.trim()) {
            let ok = Command::new("open").arg(app).status();
            return match ok {
                Ok(s) if s.success() => Ok(()),
                _ => Err(lost),
            };
        }
        match parent.parse() {
            Ok(p) if p > 1 => pid = p,
            _ => break,
        }
    }
    Err(lost)
}

/// The outermost app bundle a program is in.
fn app_of(program: &str) -> Option<&str> {
    if !program.contains(".app/Contents/MacOS/") {
        return None; // a helper tool shipped inside some app
    }
    let end = program.find(".app/")? + 4;
    Some(&program[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_has_room_for_the_bubble() {
        let screen = (0.0, 0.0, 1440.0, 900.0);
        let l = layout((1250.0, 700.0), 132.0, screen);
        assert!(!l.below && l.inside.1 >= BUBBLE.1);
        assert!(l.inside.0 + 132.0 >= BUBBLE.0);
        assert!(l.size.0 - l.inside.0 >= BUBBLE.0);
        // Near the top, the bubble goes below.
        let l = layout((20.0, 60.0), 132.0, screen);
        assert!(l.below && l.size.1 - l.inside.1 >= 132.0 + BUBBLE.1);
    }

    #[test]
    fn its_size_follows_the_screen() {
        // Usable heights in points: a very small laptop, 13" and 16" laptops,
        // a 27" at its usual scale, and a 4K one unscaled.
        let heights = [670.0, 850.0, 1010.0, 1340.0, 2060.0];
        let sizes = heights.map(|h| size_for(h, "auto"));
        assert_eq!(sizes, [72.0, 88.0, 104.0, 120.0, 120.0]);
        assert_eq!(size_for(850.0, "small"), 64.0);
        assert_eq!(size_for(850.0, "large"), 120.0);
    }

    #[test]
    fn every_character_has_every_clip() {
        let clips: serde_json::Map<String, Value> = serde_json::from_str(CLIPS).unwrap();
        for kind in crate::settings::PET_KIND {
            for (clip, frames) in &clips {
                let d = drawing(&format!("{kind}/{clip}.webp"));
                assert!(d.is_some_and(|b| b.starts_with(b"RIFF")), "{kind}/{clip}");
                assert!(frames.as_u64() > Some(0));
            }
        }
        assert_eq!(drawing("../Cargo.toml"), None);
    }

    #[test]
    fn finds_the_app_around_a_terminal() {
        let ghostty = "/Applications/Ghostty.app/Contents/MacOS/ghostty";
        assert_eq!(app_of(ghostty), Some("/Applications/Ghostty.app"));
        assert_eq!(app_of("-/bin/zsh"), None);
        assert_eq!(app_of("/Applications/X.app/Contents/Resources/bin/x"), None);
    }

    #[test]
    fn the_pet_uses_the_panels_tokens() {
        let css = page("cat");
        assert!(css.contains("--accent-fill:#") && !css.contains("/*TOKENS*/"));
        let own = &PAGE[PAGE.find("*{box-sizing").unwrap()..PAGE.find("</style>").unwrap()];
        for line in own.lines().filter(|l| !l.contains("shadow")) {
            assert!(!line.contains("rgb(") && !line.contains(":#"), "{line}");
        }
    }
}
