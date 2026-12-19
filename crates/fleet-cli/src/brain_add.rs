//! Adding a brain: where, sign in, Fleet picks a model, use it. The terminal and
//! the menu bar app go through the same steps ([`step`] is the app's way in).
//! What works is kept at once, so a busy model never means signing in again.

use std::io::{IsTerminal, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use fleet_brain::provider::{check_name, save_key, tidy_url, Form, NeedsKey, Quiet};
use fleet_brain::{
    choose, models, sign_in, try_out, Brains, Key, Model, Preset, Provider, Trial, PRESETS,
};
use serde_json::{json, Value};

use crate::brain::what_it_sees;

const PATIENCE: Duration = Duration::from_secs(20);

// ---------------------------------------------------------------- the steps

fn preset(place: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.id == place)
}

/// How many models each of this computer's programs has; `None`: not running.
fn running(dir: &Path) -> Vec<(&'static Preset, Option<usize>)> {
    std::thread::scope(|s| {
        let asked: Vec<_> = PRESETS
            .iter()
            .filter(|p| p.local)
            .map(|p| {
                let look = move || {
                    let p = blank(p.id, p.url);
                    models(&p, dir, Duration::from_millis(700)).ok()
                };
                (p, s.spawn(look))
            })
            .collect();
        asked
            .into_iter()
            .map(|(p, t)| (p, t.join().ok().flatten().map(|m| m.len())))
            .collect()
    })
}

pub fn blank(name: &str, url: &str) -> Provider {
    Provider {
        name: name.into(),
        url: url.into(),
        model: String::new(),
        key: Key::None,
        quiet: Quiet::Unset,
        form: Form::Free,
    }
}

/// Reach it and list its models. Once that works it is on the list, signed in,
/// with no model yet. Fails with [`NeedsKey`] when it wants one.
fn connect(
    dir: &Path,
    place: &str,
    name: Option<String>,
    key: Option<Key>,
) -> Result<(Provider, Vec<Model>)> {
    let mut all = Brains::load(dir)?;
    let known = all.providers.iter().find(|p| p.name == place);
    let url = match (preset(place), known) {
        (Some(p), _) => p.url.to_string(),
        (None, Some(p)) => p.url.clone(),
        (None, None) => tidy_url(place)?,
    };
    let had = all.providers.iter().find(|p| p.url == url).cloned();
    let mut p = had.unwrap_or_else(|| {
        let p = blank("", &url);
        let host = p.host().replace([':', '[', ']'], "-");
        blank(preset(place).map_or(&host, |q| q.id), &url)
    });
    if let Some(n) = name {
        p.name = n;
    }
    check_name(&p.name)?;
    if let Some(k) = key {
        p.key = k;
    }
    let list = models(&p, dir, PATIENCE)?;
    if list.is_empty() {
        bail!("{} has no model to talk with", p.host());
    }
    if let Key::Typed(k) = &p.key {
        save_key(dir, &p.name, k)?;
        p.key = Key::Saved;
    }
    all.keep(p.clone());
    all.save(dir)?;
    Ok((p, list))
}

/// Sign in in the browser; the key comes back by itself.
fn browser_key(place: &str) -> Result<Key> {
    let at = preset(place).and_then(|p| p.sign_in.as_ref());
    let at = at.ok_or_else(|| anyhow!("{place} has no sign-in; it takes a key"))?;
    Ok(Key::Typed(sign_in(at, open_page)?))
}

fn open_page(url: &str) -> Result<()> {
    let (program, first): (&str, &[&str]) = if cfg!(target_os = "macos") {
        ("open", &[])
    } else if cfg!(windows) {
        ("rundll32", &["url.dll,FileProtocolHandler"])
    } else {
        ("xdg-open", &[])
    };
    let done = Command::new(program)
        .args(first)
        .arg(url)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    match done {
        Ok(s) if s.success() => Ok(()),
        _ => bail!("the browser can't be opened"),
    }
}

/// Try one model, or let Fleet pick. `None`: the person has to choose.
fn trial(dir: &Path, p: &Provider, list: &[Model], model: Option<&str>) -> Result<Option<Trial>> {
    let Some(m) = model else {
        return choose(p, list, dir);
    };
    let p = Provider {
        model: m.into(),
        ..p.clone()
    };
    try_out(&p, dir).map(Some)
}

fn start_using(dir: &Path, p: Provider) -> Result<()> {
    let mut all = Brains::load(dir)?;
    all.put(p);
    all.save(dir)
}

// ------------------------------------------------------------- for the app

/// One step, asked and answered as JSON on standard input and output.
pub fn step(dir: &Path) -> Result<Value> {
    let q: Value = serde_json::from_reader(std::io::stdin())?;
    let text = |k: &str| q[k].as_str().map(str::trim).filter(|s| !s.is_empty());
    let need = |k: &str| text(k).ok_or_else(|| anyhow!("missing {k}"));
    let connected = |r: Result<(Provider, Vec<Model>)>| match r {
        Ok((p, list)) => {
            let models: Vec<Value> = list
                .iter()
                .map(|m| json!({"id": m.id, "name": m.name, "price": m.price()}))
                .collect();
            Ok(json!({"name": p.name, "host": p.host(), "model": p.model, "models": models}))
        }
        Err(e) if e.is::<NeedsKey>() => Ok(json!({"needs_key": e.to_string()})),
        Err(e) => Err(e),
    };
    match need("op")? {
        "places" => {
            let here: Vec<Value> = running(dir)
                .into_iter()
                .map(|(p, n)| json!({"id": p.id, "name": p.name, "models": n}))
                .collect();
            Ok(json!({"here": here}))
        }
        "connect" => {
            let key = text("key").map(|k| Key::Typed(k.into()));
            connected(connect(dir, need("place")?, None, key))
        }
        "signin" => {
            let place = need("place")?;
            connected(connect(dir, place, None, Some(browser_key(place)?)))
        }
        "try" => {
            let (p, list) = connect(dir, need("name")?, None, None)?;
            let Some(t) = trial(dir, &p, &list, text("model"))? else {
                return Ok(json!({"choose": true}));
            };
            let m = list.iter().find(|m| m.id == t.provider.model);
            Ok(json!({
                "model": t.provider.model,
                "title": m.map_or(&t.provider.model, |m| &m.name),
                "price": m.and_then(Model::price),
                "secs": format!("{:.1}", t.secs),
                "right": t.right, "say": t.reply.say,
                "sees": what_it_sees(&t.provider),
                "open": t.provider.in_the_open(),
                "quiet": t.provider.quiet, "form": t.provider.form,
            }))
        }
        "use" => {
            let all = Brains::load(dir)?;
            let p = Provider {
                model: need("model")?.into(),
                quiet: serde_json::from_value(q["quiet"].clone())?,
                form: serde_json::from_value(q["form"].clone())?,
                ..all.get(need("name")?)?.clone()
            };
            start_using(dir, p)?;
            Ok(Brains::load(dir)?.to_json())
        }
        other => bail!("unknown step {other}"),
    }
}

// --------------------------------------------------------- in the terminal

pub struct Asked {
    pub place: Option<String>,
    pub name: Option<String>,
    pub model: Option<String>,
    pub key: Option<Key>,
    pub yes: bool,
}

pub fn add(dir: &Path, a: Asked) -> Result<u8> {
    if !std::io::stdin().is_terminal() || a.yes {
        return add_without_asking(dir, a);
    }
    match add_asking(dir, a) {
        // Esc or Ctrl-C.
        Err(e) if interrupted(&e) => Ok(1),
        r => r,
    }
}

fn interrupted(e: &anyhow::Error) -> bool {
    let io = e.downcast_ref::<std::io::Error>();
    io.is_some_and(|e| e.kind() == std::io::ErrorKind::Interrupted)
}

fn add_without_asking(dir: &Path, a: Asked) -> Result<u8> {
    if !a.yes {
        bail!(
            "adding a brain needs a yes from a person, and no terminal is attached. Ask them to \
             run `fleet brain add`, or pass --yes once they agreed to what is sent: account names \
             and limits, and the titles of open sessions"
        );
    }
    let place = a
        .place
        .ok_or_else(|| anyhow!("which one? `fleet brain add --help` lists them"))?;
    let (p, list) = connect(dir, &place, a.name, a.key).map_err(|e| match e.is::<NeedsKey>() {
        true => anyhow!("{e}. Say where it is with --key-env or --key-cmd"),
        false => e,
    })?;
    let Some(t) = trial(dir, &p, &list, a.model.as_deref())? else {
        let names: Vec<&str> = list.iter().map(|m| m.id.as_str()).collect();
        bail!("which --model? It has: {}", names.join(", "));
    };
    println!("{}", result(&t, &list));
    println!("{}", what_it_sees(&t.provider));
    start_using(dir, t.provider)?;
    println!("In use as {}.", p.name);
    Ok(0)
}

/// "Qwen4 35B: 1.1 s, about $0.06 per 1,000 questions"
fn result(t: &Trial, list: &[Model]) -> String {
    let m = list.iter().find(|m| m.id == t.provider.model);
    let name = m.map_or(&t.provider.model, |m| &m.name);
    let price = m.and_then(Model::price).map(|p| format!(", {p}"));
    let doubt = match t.right {
        true => "",
        false => ". It missed the point of the test question; another may do better",
    };
    format!(
        "{name}: {:.1} s{}{doubt}",
        t.secs,
        price.unwrap_or_default()
    )
}

/// Not cliclack's own: that one lets the terminal show a pasted key in the
/// moments between two characters.
pub fn ask_key(host: &str) -> Result<Key> {
    loop {
        let name = host.rsplit("://").next().unwrap_or(host);
        print!("◆  Key for {name} (paste it; it stays hidden)\n│  ");
        std::io::stdout().flush()?;
        let key = rpassword::read_password()?;
        println!("│");
        if !key.trim().is_empty() {
            return Ok(Key::Typed(key.trim().into()));
        }
    }
}

fn ask_place(dir: &Path) -> Result<String> {
    let here = running(dir);
    let mut s = cliclack::select("Where should it think?");
    for p in PRESETS.iter().filter(|p| !p.local) {
        s = s.item(
            p.id,
            format!("{}: sign in, and Fleet finds a model", p.name),
            "",
        );
    }
    s = s.item(
        "own",
        "My own server or gateway: vLLM, SGLang, LiteLLM, ...",
        "",
    );
    for (p, n) in &here {
        let state = match n {
            Some(n) => format!("{}: running here, models: {n}", p.name),
            None => format!("{}: not running here", p.name),
        };
        s = s.item(p.id, state, "");
    }
    match s.interact()? {
        "own" => Ok(cliclack::input("Its address")
            .placeholder("https://llm.example.com")
            .validate(|s: &String| tidy_url(s).map(|_| ()).map_err(|e| e.to_string()))
            .interact()?),
        id => Ok(id.to_string()),
    }
}

fn ask_model(list: &[Model]) -> Result<String> {
    let many = list.len() > 10;
    let ask = if many {
        "Which model? Type to search"
    } else {
        "Which model?"
    };
    let mut s = cliclack::select(ask).max_rows(10);
    if many {
        s = s.filter_mode();
    }
    for m in list {
        let price = m.price().map(|p| format!("  ({p})")).unwrap_or_default();
        s = s.item(m.id.clone(), format!("{}{price}", m.name), "");
    }
    Ok(s.interact()?)
}

fn add_asking(dir: &Path, a: Asked) -> Result<u8> {
    cliclack::intro("Fleet · a brain to talk with")?;
    let place = match a.place {
        Some(p) => p,
        None => ask_place(dir)?,
    };
    let (p, list) = reach(dir, &place, a.name, a.key)?;
    pick(dir, &p, &list, a.model)
}

/// Connect, asking for what is missing until it works.
fn reach(
    dir: &Path,
    place: &str,
    name: Option<String>,
    mut key: Option<Key>,
) -> Result<(Provider, Vec<Model>)> {
    let can_sign_in = preset(place).is_some_and(|p| p.sign_in.is_some());
    loop {
        let s = cliclack::spinner();
        s.start("Connecting");
        match connect(dir, place, name.clone(), key.take()) {
            Ok((p, list)) => {
                s.stop(format!("Connected to {}. Models: {}", p.host(), list.len()));
                return Ok((p, list));
            }
            Err(e) if e.is::<NeedsKey>() => s.stop(e.to_string()),
            Err(e) => {
                s.error(e.to_string());
                return Err(std::io::Error::from(std::io::ErrorKind::Interrupted).into());
            }
        }
        let browser = can_sign_in
            && cliclack::select("How do you want to sign in?")
                .item(true, "In the browser", "nothing to copy")
                .item(false, "With a key I have", "")
                .interact()?;
        key = Some(if browser {
            let s = cliclack::spinner();
            s.start("Waiting for you in the browser");
            match browser_key(place) {
                Ok(k) => {
                    s.stop("Signed in");
                    k
                }
                Err(e) => {
                    s.error(e.to_string());
                    continue;
                }
            }
        } else {
            ask_key(place)?
        });
    }
}

/// Fleet picks; the person has the last word.
fn pick(dir: &Path, p: &Provider, list: &[Model], mut model: Option<String>) -> Result<u8> {
    loop {
        let s = cliclack::spinner();
        s.start(match &model {
            Some(m) => format!("Trying {m} with made-up facts"),
            None => "Finding a model that answers right and fast".into(),
        });
        let found = trial(dir, p, list, model.as_deref());
        match &found {
            Ok(Some(t)) => s.stop(result(t, list)),
            Ok(None) => s.clear(),
            Err(e) => s.error(e.to_string()),
        }
        let Ok(Some(t)) = found else {
            model = Some(ask_model(list)?);
            continue;
        };
        cliclack::note("It said", &t.reply.say)?;
        let mut sees = what_it_sees(&t.provider);
        if t.provider.in_the_open() {
            sees.push_str(" This address is http: others on the network could read it too.");
        }
        cliclack::note("What it gets to see", wrap(&sees))?;
        let mut s = cliclack::select("Use it?").item('y', "Use it", "");
        if list.len() > 1 {
            s = s.item('o', "Choose another model", "");
        }
        match s.item('n', "Not now", "you stay signed in").interact()? {
            'y' => {
                start_using(dir, t.provider)?;
                cliclack::outro("Click the pet to talk, or: fleet ask \"what needs me?\"")?;
                return Ok(0);
            }
            'o' => model = Some(ask_model(list)?),
            _ => {
                cliclack::outro("Nothing changed. `fleet brain model` goes on from here.")?;
                return Ok(1);
            }
        }
    }
}

/// Another model for one that is already signed in.
pub fn change_model(dir: &Path, p: &Provider, model: Option<String>) -> Result<u8> {
    if !std::io::stdin().is_terminal() {
        bail!("choosing a model is done by the person, in a terminal or in Fleet's settings");
    }
    let go = || {
        cliclack::intro(format!("Fleet · a model at {}", p.host()))?;
        let (p, list) = reach(dir, &p.name, None, None)?;
        let model = match model {
            Some(m) => m,
            None => ask_model(&list)?,
        };
        pick(dir, &p, &list, Some(model))
    };
    match go() {
        Err(e) if interrupted(&e) => Ok(1),
        r => r,
    }
}

/// Notes don't wrap by themselves.
fn wrap(s: &str) -> String {
    let mut out = String::new();
    let mut n = 0;
    for w in s.split(' ') {
        if n > 0 && n + w.len() > 66 {
            out.push('\n');
            n = 0;
        } else if n > 0 {
            out.push(' ');
        }
        out.push_str(w);
        n += w.len() + 1;
    }
    out
}
