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
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tao::event_loop::{EventLoopProxy, EventLoopWindowTarget};
use wry::http::Response;
use wry::{WebView, WebViewBuilder};

mod shell;
use shell::Shell;

use crate::settings::Settings;
use crate::{fleet_bin, UserEvent, HTML};

const PAGE: &str = include_str!("pet.html");
/// The animal: its body, its fur, its soul, and what it does. In this order.
const ANIMAL: [(&str, &str); 5] = [
    ("/*BODY*/", include_str!("pet/body.js")),
    ("/*FUR*/", include_str!("pet/fur.js")),
    ("/*SOUL*/", include_str!("pet/soul.js")),
    ("/*VOICE*/", include_str!("pet/voice.js")),
    ("/*ALIVE*/", include_str!("pet/alive.js")),
];
/// What it can be heard with (`pet/sounds/README.md`).
const SOUNDS: [(&str, &[u8]); 9] = [
    ("meow1", include_bytes!("pet/sounds/meow1.mp3")),
    ("meow2", include_bytes!("pet/sounds/meow2.mp3")),
    ("meow3", include_bytes!("pet/sounds/meow3.mp3")),
    ("low", include_bytes!("pet/sounds/low.mp3")),
    ("trill", include_bytes!("pet/sounds/trill.mp3")),
    ("mew1", include_bytes!("pet/sounds/mew1.mp3")),
    ("mew2", include_bytes!("pet/sounds/mew2.mp3")),
    ("hiss", include_bytes!("pet/sounds/hiss.mp3")),
    ("purr", include_bytes!("pet/sounds/purr.mp3")),
];
/// The square around the character, in character heights: room for its tail and
/// for what it plays with.
const FRAME: f64 = 1.5;
/// Space kept to the edges of the screen where it first appears.
const EDGE: f64 = 16.0;

/// x, y, width, height, from the top left.
type Rect = (f64, f64, f64, f64);

/// The pet's page, with the panel's design tokens: one set of colours.
fn page(kind: &str) -> String {
    let from = HTML.find(":root{").expect("tokens");
    let to = HTML.find("*{box-sizing").expect("end of tokens");
    let page = PAGE
        .replace("/*TOKENS*/", &HTML[from..to])
        .replace("/*KIND*/", kind);
    let page = ANIMAL
        .iter()
        .fold(page, |p, (slot, code)| p.replace(slot, code));
    let sounds: serde_json::Map<String, Value> = SOUNDS
        .iter()
        .map(|(name, mp3)| (name.to_string(), json!(base64(mp3))))
        .collect();
    page.replace("/*SOUNDS*/{}", &Value::Object(sounds).to_string())
}

fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = c.iter().fold(0u32, |n, b| n << 8 | *b as u32) << (8 * (3 - c.len()));
        for i in 0..4 {
            let at = (n >> (18 - 6 * i) & 63) as usize;
            s.push(if i <= c.len() { ABC[at] as char } else { '=' });
        }
    }
    s
}

/// Its soul (`pet/soul.js`): a small file in Fleet's data folder that only the
/// pet writes. Whatever is in it, the page gets an object or nothing.
pub mod soul {
    use serde_json::Value;
    use std::path::Path;

    const FILE: &str = "pet-soul.json";
    /// A soul is a few kilobytes; anything much larger is not one.
    const MOST: usize = 64 * 1024;

    pub fn load(dir: &Path) -> Value {
        std::fs::read_to_string(dir.join(FILE))
            .ok()
            .filter(|t| t.len() <= MOST)
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .filter(Value::is_object)
            .unwrap_or(Value::Null)
    }

    /// Written whole or not at all, so that a crash never leaves half a soul.
    pub fn keep(dir: &Path, v: &Value) -> Result<(), String> {
        if !v.is_object() {
            return Err("not a soul".into());
        }
        let text = serde_json::to_string(v).map_err(|e| e.to_string())?;
        if text.len() > MOST {
            return Err("too large".into());
        }
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let part = dir.join(format!("{FILE}.part"));
        std::fs::write(&part, text).map_err(|e| e.to_string())?;
        std::fs::rename(&part, dir.join(FILE)).map_err(|e| e.to_string())
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use serde_json::json;

        #[test]
        fn a_soul_is_kept_and_found_again() {
            let dir = std::env::temp_dir().join(format!("fleet-soul-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            assert_eq!(load(&dir), Value::Null, "none yet: it is born");
            let s = json!({"v": 1, "name": "Miso", "bond": 0.3});
            keep(&dir, &s).unwrap();
            assert_eq!(load(&dir), s);
            assert!(keep(&dir, &json!("x".repeat(10))).is_err());
            assert!(keep(&dir, &json!({"x": "y".repeat(MOST)})).is_err());
            assert_eq!(load(&dir), s, "a refused soul leaves the old one");
            std::fs::write(dir.join(FILE), "{half").unwrap();
            assert_eq!(load(&dir), Value::Null);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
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
    /// Its window, from `room`.
    room: Rect,
    size: String,
    /// Places in the window that take the mouse.
    hot: Vec<Rect>,
    grabbed: bool,
    cursor: (f64, f64),
    /// The windows it was last told about.
    windows: Vec<shell::Place>,
    /// Whether somebody was using the microphone when it last looked.
    mic: bool,
    /// The person's last key press it heard of, in seconds before now.
    key: f64,
    /// When it last asked its brain what to do: a few times an hour at most.
    thoughts: Vec<Instant>,
    _follower: Option<Follower>,
}

/// At most this many thoughts an hour, and this long between two.
pub const THOUGHTS_AN_HOUR: usize = 24;
pub const BETWEEN_THOUGHTS: Duration = Duration::from_secs(45);

fn may_think(past: &mut Vec<Instant>, now: Instant) -> bool {
    past.retain(|t| now.duration_since(*t) < Duration::from_secs(3600));
    let soon = past
        .last()
        .is_some_and(|t| now.duration_since(*t) < BETWEEN_THOUGHTS);
    if soon || past.len() >= THOUGHTS_AN_HOUR {
        return false;
    }
    past.push(now);
    true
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

/// Its window: the free part of the screen it is on, and below that room for
/// what it holds out towards you. The window never moves while it lives there:
/// the page moves the animal inside it, in the same frame as it draws it, so
/// nothing lags behind and nothing shakes. A moving window always arrives a
/// moment after the picture.
fn room((x, y, w, h): Rect, frame: f64) -> Rect {
    (x, y, w, h + frame * 0.45)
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
            .with_custom_protocol("fleet-pet".into(), move |_, _| {
                Response::builder()
                    .header("Content-Type", "text/html")
                    .body(Cow::Owned(page.clone().into_bytes()))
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
            room: (0.0, 0.0, 0.0, 0.0),
            size: prefs.pet_size.clone(),
            hot: vec![],
            grabbed: false,
            thoughts: vec![],
            cursor: (f64::NAN, 0.0),
            windows: vec![],
            mic: false,
            key: f64::INFINITY,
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
        pet.settle();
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
            json!({"crew": s.pet_crew, "roam": s.pet_roam, "cap": s.pet_cap, "think": s.pet_think, "voice": s.pet_voice})
        ));
    }

    /// Let the person hear what they chose.
    pub fn meow(&self) {
        self.js("pet.meow()");
    }

    /// Its window covers the screen it is on.
    fn fit_window(&mut self) {
        let r = room(self.screen(), self.frame);
        if r != self.room {
            self.room = r;
            self.shell.set_frame((r.0, r.1), (r.2, r.3));
        }
    }

    /// Tell the page where everything is. It asks for this once it has loaded.
    pub fn ready(&self) {
        // Who it is first: the one it was, or none, and it is born.
        let soul = soul::load(&crate::settings::data_dir());
        self.js(&format!("pet.soul({soul})"));
        self.js(&format!(
            "pet.place({})",
            json!({
                "x": self.at.0, "y": self.at.1, "f": self.frame,
                "window": bounds(self.room), "screen": bounds(self.screen()),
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

    /// Whether it may ask its brain what to do now. The page asks only when it
    /// should; this holds it to a few times an hour whatever the page does, so a
    /// brain that costs money never costs much.
    pub fn may_think(&mut self) -> bool {
        may_think(&mut self.thoughts, Instant::now())
    }

    /// What it decided to do, or why it could not.
    pub fn plan(&self, reply: &Value) {
        self.js(&format!("pet.plan({reply})"));
    }

    pub fn answer(&self, reply: &Value) {
        self.js(&format!("pet.answer({reply})"));
    }

    /// A game, from the menu: Zoomies, or stairs to climb.
    pub fn play(&self, what: &str) {
        self.js(&format!("pet.play({})", Value::from(what)));
    }

    /// A game has the keyboard while it is on: its keys go to the pet, not to
    /// the app in front. Over, they go back.
    pub fn keys(&self, yes: bool) {
        self.shell.take_keyboard(yes);
        if yes {
            let _ = self.webview.focus();
        }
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

    /// Where it is now. Carried to another screen, its window goes there too.
    pub fn go(&mut self, x: f64, y: f64) {
        if x.is_finite() && y.is_finite() {
            self.at = (x, y);
            let now = self.screen();
            if self.on != Some(now) {
                self.on = Some(now);
                self.fit_window();
                self.ready();
            }
        }
    }

    /// A click, not a drag.
    pub fn release(&mut self) {
        self.grabbed = false;
    }

    /// It came to rest.
    pub fn settle(&mut self) {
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
        // The square has empty margins; they may hang over the edge.
        let (a, b) = (x - frame * 0.40, x + w - frame * 0.60);
        self.at.0 = self.at.0.clamp(a, b);
        self.at.1 = self.at.1.clamp(y - frame * 0.1, y + h - frame * 0.93);
        self.fit_window();
        self.ready();
    }

    /// Screens change under it: another monitor, another resolution.
    pub fn check_screens(&mut self, target: &EventLoopWindowTarget<UserEvent>) {
        let now = shell::screens(target);
        if now != self.screens && !self.grabbed {
            self.screens = now;
            self.settle();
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
        // It hears you type: that a key went down, never which.
        if let Some(ago) = shell::since_key() {
            if ago < self.key && ago < 1.0 {
                self.js("pet.key()");
            }
            self.key = ago;
        }
        let Some(c) = shell::cursor(target) else {
            return;
        };
        if c == self.cursor {
            return;
        }
        self.cursor = c;
        let (cx, cy) = (c.0 - self.room.0, c.1 - self.room.1);
        let on = |r: &Rect| (r.0..r.0 + r.2).contains(&cx) && (r.1..r.1 + r.3).contains(&cy);
        let wanted = self.grabbed || self.hot.iter().any(on);
        self.shell.let_clicks_through(!wanted);
        self.js(&format!("pet.cursor({},{})", c.0, c.1));
    }

    /// The page asks what there is to stand on: the windows on the screen, the
    /// front one first.
    pub fn look_for_windows(&mut self) {
        let (now, mic) = (shell::windows(), shell::mic_in_use());
        if now != self.windows || mic != self.mic {
            let all: Vec<Value> = now
                .iter()
                .map(|p| {
                    let mut v = bounds(p.at);
                    v["id"] = json!(p.id);
                    v["app"] = json!(p.app);
                    v
                })
                .collect();
            let around = json!({"windows": all, "saving": shell::saving_power(), "mic": mic});
            self.js(&format!("pet.around({around})"));
            self.windows = now;
            self.mic = mic;
        }
    }

    pub fn menu(&self, menu: &tray_icon::menu::Menu) {
        self.shell.menu(menu);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_thinks_a_few_times_an_hour_at_most() {
        let (mut past, t) = (vec![], Instant::now());
        assert!(may_think(&mut past, t));
        assert!(!may_think(&mut past, t + Duration::from_secs(10)));
        let mut n = 1;
        for k in 1..200 {
            n += may_think(&mut past, t + Duration::from_secs(k * 46)) as usize;
        }
        // 200 tries over two and a half hours: never more than the hour allows.
        assert!(n <= THOUGHTS_AN_HOUR * 3, "{n}");
        let in_an_hour = past
            .iter()
            .filter(|p| p.duration_since(t) < Duration::from_secs(3600))
            .count();
        assert!(in_an_hour <= THOUGHTS_AN_HOUR);
    }

    #[test]
    fn the_animal_fits_in_its_window() {
        // pet.html: the picture is 1.6 frames tall, its middle .45 above the feet at .93.
        assert!(PAGE.contains("FEET=.93,TALL=1.6,RISE=.45"));
        let (screen, frame) = ((0.0, 25.0, 1440.0, 850.0), 132.0);
        let r = room(screen, frame);
        // Standing at the bottom, all it holds towards you is inside.
        let feet = screen.1 + screen.3;
        assert!(feet + frame * (-0.45 + 0.8) <= r.1 + r.3);
        // Put at the very top, its ears are.
        let top = screen.1 - frame * 0.1;
        assert!(top + frame * (0.93 - 1.0 / 1.5) >= r.1);
        assert_eq!((r.0, r.2), (screen.0, screen.2));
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
    fn the_page_has_the_whole_animal() {
        let fur = ANIMAL[1].1;
        assert_eq!(
            ANIMAL[2].0, "/*SOUL*/",
            "the soul comes before what uses it"
        );
        for kind in crate::settings::PET_KIND {
            assert!(fur.contains(&format!("{kind}:")), "{kind} has no coat");
            assert!(fur.contains(&format!("'{kind}'")), "{kind} isn't offered");
        }
        let page = page("grey");
        for (slot, code) in ANIMAL {
            assert!(!page.contains(slot) && page.contains(code));
            assert!(!code.contains("</script"));
        }
        assert!(page.contains("KIND='grey'"));
        assert!(!page.contains("/*SOUNDS*/"));
        for (name, mp3) in SOUNDS {
            assert!(
                ANIMAL[3].1.contains(&format!("'{name}'")),
                "{name} is never heard"
            );
            assert!(page.contains(&format!("\"{name}\":\"")) && mp3.len() < 24 * 1024);
        }
        assert_eq!(
            ["", "f", "fo", "foo", "foob"].map(|s| base64(s.as_bytes())),
            ["", "Zg==", "Zm8=", "Zm9v", "Zm9vYg=="]
        );
        for how in crate::settings::PET_VOICE {
            assert!(ANIMAL[3].1.contains(&format!("'{how}'")), "{how}");
        }
    }

    #[test]
    fn the_pet_uses_the_panels_tokens() {
        let css = page("calico");
        assert!(css.contains("--accent-fill:#") && !css.contains("/*TOKENS*/"));
        let own = &PAGE[PAGE.find("*{box-sizing").unwrap()..PAGE.find("</style>").unwrap()];
        for line in own.lines().filter(|l| !l.contains("shadow")) {
            assert!(!line.contains("rgb(") && !line.contains(":#"), "{line}");
        }
    }
}
