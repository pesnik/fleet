//! The pet: a small window with the top suggestion in it
//! (`docs/ARCHITECTURE.md` §10). It has no logic of its own: it shows what
//! `fleet stuck --follow` says and hands clicks back to the app.

use std::io::BufRead;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tao::event_loop::{EventLoopProxy, EventLoopWindowTarget};
use wry::{WebView, WebViewBuilder};

mod shell;
use shell::Shell;

use crate::{fleet_bin, UserEvent, HTML};

const PAGE: &str = include_str!("pet.html");
/// The row of dots under the character, and the width with a bubble.
const DOTS: f64 = 14.0;
const WIDE: f64 = 288.0;
/// Space kept to the edges of the screen where it first appears.
const EDGE: f64 = 16.0;

/// x, y, width, height, from the top left.
type Rect = (f64, f64, f64, f64);

/// The pet's page, with the panel's design tokens: one set of colours.
pub fn page() -> String {
    let from = HTML.find(":root{").expect("tokens");
    let to = HTML.find("*{box-sizing").expect("end of tokens");
    PAGE.replace("/*TOKENS*/", &HTML[from..to])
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
    /// Top left of the character, which stays put while bubbles come and go.
    at: (f64, f64),
    grabbed: (f64, f64),
    bubble: f64,
    side: f64,
    choice: String,
    _follower: Option<Follower>,
}

/// The character's side on a screen with this much usable height: 7.5% of it,
/// about a large Dock icon, in steps of 8. Screens are measured in points, so
/// pixel density is already accounted for. Below the minimum its face can't be
/// read; above the maximum it stops being something at the edge of your eye.
fn size_for(usable_height: f64, choice: &str) -> f64 {
    let step = |v: f64| (v / 8.0).round() * 8.0;
    let auto = step(usable_height * 0.075).clamp(56.0, 96.0);
    match choice {
        "small" => step(auto * 0.75).max(48.0),
        "large" => step(auto * 1.35).min(128.0),
        _ => auto,
    }
}

/// Where the window goes so that the character stays at `at`: position, size,
/// and whether the bubble is below and extends to the right.
fn place(
    at: (f64, f64),
    side: f64,
    bubble: f64,
    screen: Rect,
) -> ((f64, f64), (f64, f64), bool, bool) {
    let (sx, sy, sw, _) = screen;
    let below = at.1 - bubble < sy;
    let left = at.0 + side / 2.0 < sx + sw / 2.0;
    if bubble <= 0.0 {
        return (at, (side, side + DOTS), below, left);
    }
    let x = if left { at.0 } else { at.0 + side - WIDE };
    let y = if below { at.1 } else { at.1 - bubble };
    ((x, y), (WIDE, side + DOTS + bubble), below, left)
}

impl Pet {
    /// `demo`: a file with an overview to show instead of the real one (tests).
    pub fn new(
        target: &EventLoopWindowTarget<UserEvent>,
        proxy: &EventLoopProxy<UserEvent>,
        saved: Option<(f64, f64)>,
        size: &str,
        demo: Option<Value>,
    ) -> Option<Self> {
        let shell = Shell::new(target, (72.0, 72.0))?;
        let ipc = Mutex::new(proxy.clone());
        let webview = WebViewBuilder::new()
            .with_html(page())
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
            at: (0.0, 0.0),
            grabbed: (0.0, 0.0),
            bubble: 0.0,
            side: 72.0,
            choice: size.into(),
            _follower: follower,
        };
        // A saved place may be on a screen that is gone.
        match saved {
            Some(p) if pet.screen_at(p).is_some() => pet.at = p,
            _ => {
                let (x, y, w, h) = pet.screen();
                pet.side = size_for(h, &pet.choice);
                pet.at = (x + w - pet.side - EDGE, y + h - pet.side - DOTS - EDGE);
            }
        }
        pet.fit();
        pet.arrange();
        pet.shell.show();
        Some(pet)
    }

    pub fn at(&self) -> (f64, f64) {
        self.at
    }

    fn screen_at(&self, p: (f64, f64)) -> Option<Rect> {
        let (cx, cy) = (p.0 + self.side / 2.0, p.1 + self.side / 2.0);
        let on = |r: &&Rect| (r.0..r.0 + r.2).contains(&cx) && (r.1..r.1 + r.3).contains(&cy);
        self.screens.iter().find(on).copied()
    }

    fn screen(&self) -> Rect {
        let main = self.screens.first().copied();
        let any = (0.0, 0.0, 1280.0, 800.0);
        self.screen_at(self.at).or(main).unwrap_or(any)
    }

    fn arrange(&self) {
        let (pos, size, below, left) = place(self.at, self.side, self.bubble, self.screen());
        self.js(&format!("pet.place({below},{left},{})", self.side));
        self.shell.set_frame(pos, size);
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

    pub fn resize(&mut self, bubble: f64) {
        let bubble = bubble.clamp(0.0, 400.0);
        if bubble != self.bubble {
            self.bubble = bubble;
            self.arrange();
        }
    }

    pub fn grab(&mut self, target: &EventLoopWindowTarget<UserEvent>) {
        self.screens = shell::screens(target);
        self.grabbed = self.at;
    }

    pub fn drag(&mut self, dx: f64, dy: f64) {
        self.at = (self.grabbed.0 + dx, self.grabbed.1 + dy);
        self.arrange();
    }

    /// Dropped: size it for the screen it is on now, and keep all of it there.
    pub fn drop_here(&mut self) {
        self.fit();
        self.arrange();
    }

    /// Screens change under it: another monitor, another resolution.
    pub fn check_screens(&mut self, target: &EventLoopWindowTarget<UserEvent>) {
        let now = shell::screens(target);
        if now != self.screens {
            self.screens = now;
            self.drop_here();
        }
    }

    fn fit(&mut self) {
        let (x, y, w, h) = self.screen();
        let side = size_for(h, &self.choice);
        // It grows and shrinks around its feet.
        self.at.0 += (self.side - side) / 2.0;
        self.at.1 += self.side - side;
        self.side = side;
        self.at.0 = self.at.0.clamp(x, x + w - side);
        self.at.1 = self.at.1.clamp(y, y + h - side - DOTS);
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
    fn the_character_stays_put_when_the_bubble_opens() {
        let screen = (0.0, 0.0, 1440.0, 900.0);
        let (pos, size, below, left) = place((1300.0, 700.0), 72.0, 120.0, screen);
        assert_eq!((pos, size), ((1084.0, 580.0), (WIDE, 206.0)));
        assert!(!below && !left);
        // Near the top left, the bubble goes below and to the right.
        let (pos, _, below, left) = place((20.0, 60.0), 72.0, 120.0, screen);
        assert_eq!((pos, below, left), ((20.0, 60.0), true, true));
        let (pos, size, ..) = place((20.0, 60.0), 72.0, 0.0, screen);
        assert_eq!((pos, size), ((20.0, 60.0), (72.0, 86.0)));
    }

    #[test]
    fn its_size_follows_the_screen() {
        // Usable heights in points: a very small laptop, 13" and 16" laptops,
        // a 27" at its usual scale, and a 4K one unscaled.
        let heights = [670.0, 850.0, 1010.0, 1340.0, 2060.0];
        let sizes = heights.map(|h| size_for(h, "auto"));
        assert_eq!(sizes, [56.0, 64.0, 72.0, 96.0, 96.0]);
        assert_eq!(size_for(850.0, "small"), 48.0);
        assert_eq!(size_for(850.0, "large"), 88.0);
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
        let css = page();
        assert!(css.contains("--accent-fill:#") && !css.contains("/*TOKENS*/"));
        let own = &PAGE[PAGE.find("*{box-sizing").unwrap()..PAGE.find("</style>").unwrap()];
        for line in own.lines().filter(|l| !l.contains("shadow")) {
            assert!(!line.contains("rgb(") && !line.contains(":#"), "{line}");
        }
    }
}
