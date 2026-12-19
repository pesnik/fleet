//! `fleet brain` and `fleet ask`: the model the person chose, and what it gets
//! to see. The rules for what it may say are in the `fleet-brain` crate.

use std::io::{IsTerminal, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use chrono::{DateTime, Local, Utc};
use clap::Subcommand;
use clap_complete::engine::ArgValueCompleter;
use fleet_brain::provider::{check_name, save_key, tidy_url, Form, NeedsKey, Quiet};
use fleet_brain::{models, try_out, Act, Brains, Key, Provider, Question, Step, Turn, PRESETS};
use fleet_core::model::SessionStatus;
use fleet_core::pick::Verdict;
use fleet_core::store::{GroupBy, Store};
use fleet_core::stuck::{dur, limit_name, title};
use fleet_core::LimitMode;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::completions;
use crate::setup::data_dir;

#[derive(Subcommand)]
pub enum BrainCmd {
    /// Add one and use it. Asks what it needs to know, tries it with made-up
    /// facts, and shows what will be sent before anything is.
    Add {
        /// openrouter, ollama, llamacpp, lmstudio, or the address of a server
        /// that speaks the OpenAI protocol (vLLM, SGLang, LiteLLM, ...).
        place: Option<String>,
        #[arg(long)]
        model: Option<String>,
        /// What to call it here.
        #[arg(long)]
        name: Option<String>,
        /// Read the key from this environment variable each time.
        #[arg(long, value_name = "VARIABLE")]
        key_env: Option<String>,
        /// Run this command for the key each time, as with a password manager.
        #[arg(long, value_name = "COMMAND", conflicts_with = "key_env")]
        key_cmd: Option<String>,
        /// Don't ask. Only with the person's agreement: it sends things.
        #[arg(long)]
        yes: bool,
    },
    /// Use another one you added.
    Use {
        #[arg(add = ArgValueCompleter::new(completions::brains))]
        name: String,
    },
    /// Use none. They stay on the list.
    Off,
    /// Save a new key for one.
    Key {
        #[arg(add = ArgValueCompleter::new(completions::brains))]
        name: String,
    },
    /// See whether it answers, with made-up facts.
    Test {
        #[arg(add = ArgValueCompleter::new(completions::brains))]
        name: Option<String>,
    },
    /// Forget one, and its key.
    Remove {
        #[arg(add = ArgValueCompleter::new(completions::brains))]
        name: String,
    },
}

pub fn list(as_json: bool) -> Result<u8> {
    let b = Brains::load(&data_dir())?;
    if as_json {
        crate::print_json(&b.to_json());
        return Ok(0);
    }
    if b.providers.is_empty() {
        println!("No brain yet. Fleet works without one; with one you can talk to it.");
        println!("Add one: fleet brain add");
        return Ok(0);
    }
    let now = b.current().map(|p| p.name.clone());
    for p in &b.providers {
        let mark = if now.as_ref() == Some(&p.name) {
            "●"
        } else {
            "○"
        };
        println!("{mark} {}  {} at {}", p.name, p.model, p.host());
    }
    if now.is_none() {
        println!("Off. `fleet brain use NAME` turns one on.");
    }
    Ok(0)
}

pub fn run(cmd: BrainCmd) -> Result<u8> {
    let dir = data_dir();
    let mut b = Brains::load(&dir)?;
    match cmd {
        BrainCmd::Add {
            place,
            model,
            name,
            key_env,
            key_cmd,
            yes,
        } => {
            let key = match (key_env, key_cmd) {
                (Some(v), _) => Some(Key::Env(v)),
                (_, Some(c)) => Some(Key::Command(c)),
                _ => None,
            };
            return add(&dir, b, place, model, name, key, yes);
        }
        BrainCmd::Use { name } => {
            let p = b.get(&name)?;
            println!("Using {name}: {} at {}.", p.model, p.host());
            b.active = Some(name);
        }
        BrainCmd::Off => {
            b.active = None;
            println!("Off. Nothing is sent anywhere.");
        }
        BrainCmd::Key { name } => {
            let mut p = b.get(&name)?.clone();
            let Some(key) = type_key()? else {
                println!("Nothing changed.");
                return Ok(1);
            };
            save_key(&dir, &name, &key)?;
            p.key = Key::Saved;
            let was = b.active.clone();
            b.put(p);
            b.active = was;
            println!("Saved.");
        }
        BrainCmd::Test { name } => {
            let p = match &name {
                Some(n) => b.get(n)?,
                None => current(&b)?,
            };
            test(p, &dir)?;
            return Ok(0);
        }
        BrainCmd::Remove { name } => {
            b.remove(&name, &dir)?;
            println!("Forgot {name}.");
        }
    }
    b.save(&dir)?;
    Ok(0)
}

fn current(b: &Brains) -> Result<&Provider> {
    match b.current() {
        Some(p) => Ok(p),
        None if b.providers.is_empty() => bail!("no brain yet; `fleet brain add` adds one"),
        None => bail!("the brain is off; `fleet brain use NAME` turns one on"),
    }
}

// --------------------------------------------------------------------- adding

fn line(question: &str) -> Result<String> {
    print!("{question} ");
    std::io::stdout().flush().ok();
    let mut s = String::new();
    if std::io::stdin().read_line(&mut s)? == 0 {
        bail!("stopped");
    }
    Ok(s.trim().to_string())
}

/// It doesn't show on the screen, nor in the shell's history.
fn type_key() -> Result<Option<String>> {
    if !std::io::stdin().is_terminal() {
        bail!(
            "a key is typed by the person, in a terminal. Otherwise use --key-env or --key-cmd, \
             which say where it is"
        );
    }
    let key = rpassword::prompt_password("Key (it stays hidden; Enter for none): ")?;
    let key = key.trim().to_string();
    Ok((!key.is_empty()).then_some(key))
}

fn blank(name: &str, url: &str) -> Provider {
    Provider {
        name: name.into(),
        url: url.into(),
        model: String::new(),
        key: Key::None,
        quiet: Quiet::Unset,
        form: Form::Free,
    }
}

/// Where it is, from a list: what runs on this computer is looked up.
fn choose_place(dir: &Path) -> Result<String> {
    let quick = Duration::from_millis(700);
    let found: Vec<Option<usize>> = std::thread::scope(|s| {
        let asked: Vec<_> = PRESETS
            .iter()
            .map(|p| {
                s.spawn(move || {
                    let there = p.local.then(|| models(&blank(p.id, p.url), dir, quick));
                    there.and_then(|m| m.ok()).map(|m| m.len())
                })
            })
            .collect();
        asked.into_iter().map(|t| t.join().ok().flatten()).collect()
    });
    println!("Where is the model?");
    println!("  1  My own server or gateway: vLLM, SGLang, LiteLLM, ...");
    for (i, (p, n)) in PRESETS.iter().zip(&found).enumerate() {
        let about = match (p.local, n) {
            (false, _) => "many models, with a key".into(),
            (true, Some(n)) => format!("on this computer, running, models: {n}"),
            (true, None) => "on this computer, not running now".into(),
        };
        println!("  {}  {}: {about}", i + 2, p.name);
    }
    loop {
        let a = line("Number, or an address:")?;
        match a.parse::<usize>() {
            Ok(1) => return line("Address:"),
            Ok(n) if n >= 2 && n < PRESETS.len() + 2 => return Ok(PRESETS[n - 2].id.into()),
            Err(_) if !a.is_empty() => return Ok(a),
            _ => {}
        }
    }
}

fn choose_model(all: &[String]) -> Result<String> {
    if let [only] = all {
        println!("Model: {only}");
        return Ok(only.clone());
    }
    let mut part = String::new();
    loop {
        let fits: Vec<&String> = all.iter().filter(|m| m.contains(&part)).collect();
        match fits.len() {
            0 => println!("None has that in its name."),
            1..=30 => {
                for (i, m) in fits.iter().enumerate() {
                    println!("  {}  {m}", i + 1);
                }
            }
            n => println!("{n} models."),
        }
        let a = line("Model: its number, or part of its name:")?;
        if all.contains(&a) {
            return Ok(a);
        }
        match a.parse::<usize>() {
            Ok(n) if (1..=fits.len().min(30)).contains(&n) => return Ok(fits[n - 1].clone()),
            _ => part = a,
        }
    }
}

/// What a model must not make up: what it is, where, and who can read along.
/// It only recognizes the question, by picking this; the answer is Fleet's.
const PRIVACY: &str = "privacy";

fn what_is_sent(p: &Provider) -> String {
    if p.local() {
        return format!(
            "My words come from {}, on this computer. Fleet sends nothing anywhere else.",
            p.model
        );
    }
    format!(
        "My words come from {} at {}. It gets your question and the last few, account names and \
         limits, titles and folder names of open sessions. Whoever runs it can read that. Never \
         emails, keys, code, or your conversations with agents.",
        p.model,
        p.host()
    )
}

/// What goes out with every question.
fn disclosure(p: &Provider) -> String {
    if p.local() {
        return "It is on this computer: Fleet sends nothing anywhere else.".into();
    }
    let mut s = format!(
        "When you ask something, this goes to {}:\n\
         \x20 your question and the last few before it, the names and limits of your accounts,\n\
         \x20 and the titles and folder names of running sessions.\n\
         Never: emails, keys, code, or your conversations with agents.\n\
         `fleet ask --show QUESTION` shows all of it.",
        p.host()
    );
    if p.in_the_open() {
        s.push_str("\nThis address is http, not https: others on the network could read it.");
    }
    s
}

fn test(p: &Provider, dir: &Path) -> Result<Provider> {
    let start = Instant::now();
    let (p, r) = try_out(p, dir)?;
    let t = start.elapsed().as_secs_f32();
    println!("{} answered in {t:.1} s: {}", p.model, r.say);
    Ok(p)
}

fn add(
    dir: &Path,
    mut all: Brains,
    place: Option<String>,
    model: Option<String>,
    name: Option<String>,
    key: Option<Key>,
    yes: bool,
) -> Result<u8> {
    let person = std::io::stdin().is_terminal();
    if !person && !yes {
        bail!(
            "adding a brain needs a yes from a person, and no terminal is attached. Ask them to \
             run `fleet brain add`, or pass --yes once they agreed to what is sent: {}",
            "account names and limits, and the titles of running sessions"
        );
    }
    let place = match place {
        Some(p) => p,
        None if person => choose_place(dir)?,
        None => bail!("which one? `fleet brain add --help` lists them"),
    };
    let preset = PRESETS.iter().find(|p| p.id == place);
    let url = tidy_url(preset.map_or(place.as_str(), |p| p.url))?;
    let mut p = blank("", &url);
    let usual = preset.map_or(p.host().replace([':', '[', ']'], "-"), |q| q.id.into());
    p.name = name.unwrap_or(usual);
    check_name(&p.name)?;
    if let Some(k) = key {
        p.key = k;
    } else if preset.is_some_and(|q| !q.local) {
        p.key = type_key()?.map_or(Key::None, Key::Typed);
    }

    // A server says itself whether it wants a key.
    let wait = Duration::from_secs(15);
    let list = match models(&p, dir, wait) {
        Err(e) if p.key == Key::None && e.is::<NeedsKey>() => {
            println!("{} wants a key.", p.host());
            p.key = type_key()?.map_or(Key::None, Key::Typed);
            models(&p, dir, wait)
        }
        l => l,
    };
    p.model = match (model, list) {
        (Some(m), Ok(all)) if !all.is_empty() && !all.contains(&m) => {
            bail!("{} has no model {m}. It has: {}", p.host(), all.join(", "))
        }
        (Some(m), _) => m,
        (None, Err(e)) => return Err(e),
        (None, Ok(mut all)) => {
            // These can't talk.
            all.retain(|m| {
                !["embed", "rerank"]
                    .iter()
                    .any(|w| m.to_lowercase().contains(w))
            });
            match all.as_slice() {
                [] => bail!("{} has no model to talk with", p.host()),
                [one] if !person => one.clone(),
                _ if !person => bail!("which --model? It has: {}", all.join(", ")),
                _ => choose_model(&all)?,
            }
        }
    };

    println!(
        "Trying it with made-up facts...{}",
        if p.local() {
            " It may have to load first."
        } else {
            ""
        }
    );
    let mut p = test(&p, dir)?;
    println!("\n{}", disclosure(&p));
    if !yes && !crate::confirm("Use it?")? {
        println!("Nothing changed.");
        return Ok(1);
    }
    if let Key::Typed(k) = &p.key {
        save_key(dir, &p.name, k)?;
        p.key = Key::Saved;
    }
    let name = p.name.clone();
    all.put(p);
    all.save(dir)?;
    println!("Using {name}. Click the pet to talk, or: fleet ask \"which account has room?\"");
    Ok(0)
}

// --------------------------------------------------------------------- asking

/// What the pet sends: the conversation lives with it, and ends with it.
#[derive(Deserialize)]
struct Chat {
    text: String,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    before: Vec<Turn>,
}

/// A step Fleet can offer, and how a face takes it.
struct Offer {
    step: Step,
    /// The command, for the command line.
    command: Option<String>,
    take: Value,
}

pub fn ask(question: &str, show: bool, as_json: bool, stdin: bool) -> Result<u8> {
    let dir = data_dir();
    let brains = Brains::load(&dir)?;
    let chat = if stdin {
        serde_json::from_reader(std::io::stdin())?
    } else {
        Chat {
            text: question.into(),
            kind: None,
            before: vec![],
        }
    };
    let brain = if show { None } else { Some(current(&brains)?) };
    let store = Store::open_default()?;
    // The pet's app keeps everything fresh by itself.
    if !stdin {
        crate::run_sync(&store, LimitMode::Cached, false)?;
    }
    let (facts, offers) = facts(&store, Utc::now())?;
    let mut steps = vec![Step {
        id: PRIVACY.into(),
        label: "for every question about yourself: what you send, where it goes, who can read \
                it, which model or AI you are. Fleet then answers instead of you"
            .into(),
    }];
    steps.extend(offers.iter().map(|o| Step {
        id: o.step.id.clone(),
        label: without_emails(&o.step.label),
    }));
    let facts = without_emails(&facts);
    let q = Question {
        kind: match chat.kind.as_deref() {
            Some("otter") => "otter",
            Some("duck") => "duckling",
            _ => "cat",
        },
        facts: &facts,
        steps: &steps,
        before: &chat.before,
        text: &chat.text,
    };
    let Some(p) = brain else {
        for m in q.messages() {
            let part = |k: &str| m[k].as_str().unwrap_or("").to_string();
            println!("[{}]\n{}\n", part("role"), part("content"));
        }
        return Ok(0);
    };
    let reply = q.ask(p, &dir)?;
    let sure = reply.is_some();
    let (act, say, step) = match reply {
        Some(r) if r.step.as_deref() == Some(PRIVACY) => (Act::Nod, what_is_sent(p), None),
        Some(r) => (r.act, r.say, r.step),
        // Better Fleet's own words than a made-up number.
        None => (Act::Puzzled, plainly(&store)?, None),
    };
    let offer = step.and_then(|id| offers.into_iter().find(|o| o.step.id == id));
    if as_json || stdin {
        let step = offer.map(|o| {
            let mut t = o.take;
            t["label"] = json!(o.step.label);
            t
        });
        crate::print_json(&json!({
            "act": act, "say": say, "step": step, "brain": p.name, "in_its_words": sure,
        }));
    } else {
        println!("{say}");
        if let Some(o) = offer {
            match o.command {
                Some(c) => println!("\n→ {}\n  {c}", o.step.label),
                None => println!("\n→ {}", o.step.label),
            }
        }
    }
    Ok(0)
}

/// When the model has nothing that can be used.
fn plainly(store: &Store) -> Result<String> {
    let o = crate::stuck::overview(store)?;
    let mut s = format!(
        "I lost my thread. What I do know: {} working, {} stopped, {} waiting for you",
        o.working, o.stopped, o.waiting
    );
    if let Some(r) = o.room {
        s.push_str(&format!(", and your freest account has about {r}% left"));
    }
    s.push('.');
    Ok(s)
}

/// People name accounts and sessions after addresses; those stay here.
fn without_emails(s: &str) -> String {
    let odd = |c: char| !(c.is_alphanumeric() || "@._%+-".contains(c));
    let mut out = String::with_capacity(s.len());
    for part in s.split_inclusive(odd) {
        let word = part.trim_end_matches(odd);
        match word.split_once('@') {
            Some((a, b)) if !a.is_empty() && b.contains('.') => {
                out.push_str("(an email)");
                out.push_str(&part[word.len()..]);
            }
            _ => out.push_str(part),
        }
    }
    out
}

/// Text from elsewhere, as one short quoted name. Of a path only its end.
fn quoted(s: &str) -> String {
    let end = |w: &str| match w.matches(['/', '\\']).count() {
        0 | 1 => w.to_string(),
        _ => {
            let w = w.trim_end_matches(['/', '\\']);
            w.rsplit(['/', '\\']).next().unwrap_or("").to_string()
        }
    };
    let s: String = s.split_whitespace().map(end).collect::<Vec<_>>().join(" ");
    let s: String = s
        .chars()
        .map(|c| match c {
            '"' => '\'',
            '<' | '>' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .take(60)
        .collect();
    format!("\"{}\"", s.trim())
}

/// "2d 5h (Monday 19:20)": with the day, so that nobody has to work it out.
fn until(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let local = at.with_timezone(&Local);
    let far = (at - now).num_days() >= 6;
    let day = local.format(if far { "%A %-d %B, %H:%M" } else { "%A %H:%M" });
    format!("in {} ({day})", dur((at - now).num_seconds()))
}

/// Tokens the way people say them.
fn short(n: u64) -> String {
    match n {
        0..=9_999 => n.to_string(),
        10_000..=999_999 => format!("{}K", n / 1000),
        1_000_000..=999_999_999 => format!("{:.1} million", n as f64 / 1e6),
        _ => format!("{:.1} billion", n as f64 / 1e9),
    }
}

/// Everything the model gets to know, and the steps it may point at. Leaves out
/// what names the person: emails, paths, full ids.
fn facts(store: &Store, now: DateTime<Utc>) -> Result<(String, Vec<Offer>)> {
    let names = crate::agent_names(store);
    let agent = |id: &str| names.get(id).cloned().unwrap_or_else(|| id.to_string());
    let overview = crate::stuck::overview(store)?;
    let accounts = crate::accounts(store, now)?;
    let picks = crate::picks(store, None)?;

    let mut f = format!("Now: {}\n", Local::now().format("%A %-d %B, %H:%M"));
    f.push_str(&format!(
        "Sessions: {} working, {} stopped at a limit, {} waiting for the person\n",
        overview.working, overview.stopped, overview.waiting
    ));

    // What matters, as Fleet sees it; the model doesn't have to find it.
    f.push_str("What needs the person now, most urgent first:\n");
    for s in overview.suggestions.iter().take(4) {
        f.push_str(&format!("- {}: {}\n", quoted(&s.title), s.why));
    }
    if overview.suggestions.is_empty() {
        f.push_str("- nothing\n");
    }

    f.push_str("Accounts, the best one to use next first:\n");
    let mut offers: Vec<Offer> = vec![];
    let mut first_of: Vec<&str> = vec![];
    let signed_in = picks.iter().filter(|p| p.verdict != Verdict::NotSignedIn);
    for p in signed_in.take(20) {
        let Some(id) = p.agent.as_deref() else {
            continue;
        };
        let a = accounts.iter().find(|a| a.account == p.account);
        let mut about = vec![];
        for l in a.iter().flat_map(|a| &a.limits) {
            let Some(used) = l.window.percent else {
                continue;
            };
            let used = used.round().clamp(0.0, 100.0);
            // Room in one limit is no room while another is full.
            let full = p.verdict == Verdict::Blocked && used < 100.0;
            if l.reset_passed || full {
                continue;
            }
            let mut name = format!("{} limit", limit_name(&l.window.native_kind));
            if let Some(s) = &l.window.scope {
                name = format!("{name} for {s}");
            }
            let resets = match l.window.resets_at {
                Some(t) => format!(", resets {}", until(t, now)),
                _ => String::new(),
            };
            about.push(format!(
                "{name} {used}% used, {}% left{resets}",
                100.0 - used
            ));
        }
        let verdict = match p.verdict {
            Verdict::Use if !first_of.contains(&id) => {
                first_of.push(id);
                "use this one next"
            }
            Verdict::Use => "has room",
            Verdict::AskFirst => "the person wants to be asked before it is used",
            Verdict::NearlyOut => "nearly out",
            Verdict::Unknown => "its limits aren't known right now",
            Verdict::Blocked => "no room",
            Verdict::NotSignedIn => "not signed in",
            Verdict::Never => "the person doesn't want it used",
        };
        let about = if about.is_empty() {
            String::new()
        } else {
            format!("; {}", about.join("; "))
        };
        f.push_str(&format!(
            "- {} {}: {verdict}{about}\n",
            agent(id),
            quoted(&p.name)
        ));
    }

    let state = |s: SessionStatus| match s {
        SessionStatus::Waiting => Some((0, "waiting for the person")),
        SessionStatus::Limited => Some((1, "stopped at a limit")),
        SessionStatus::Working => Some((2, "working")),
        SessionStatus::Idle => Some((3, "idle")),
        _ => None,
    };
    let mut sessions: Vec<_> = store
        .sessions(true, false)?
        .into_iter()
        .filter_map(|s| Some((state(s.session.status)?, s)))
        .collect();
    sessions.sort_by_key(|(state, _)| state.0);
    // Less to read is a faster answer, and less that leaves. Idle ones are only
    // counted.
    let idle = sessions.iter().filter(|(state, _)| state.0 == 3).count();
    sessions.truncate(sessions.len() - idle);
    f.push_str("Open sessions:\n");
    for ((_, state), s) in sessions.iter().take(20) {
        let dir = s.session.cwd.as_deref().and_then(|d| d.file_name());
        let folder = dir.map(|d| format!(", folder {}", quoted(&d.to_string_lossy())));
        let on = s
            .account_name
            .as_deref()
            .map(|a| format!(", account {}", quoted(a)));
        f.push_str(&format!(
            "- {}: {}, {state}{}{}\n",
            quoted(&title(s)),
            agent(&s.session.agent),
            on.unwrap_or_default(),
            folder.unwrap_or_default()
        ));
    }
    if sessions.len() > 20 {
        f.push_str(&format!("- and {} more\n", sessions.len() - 20));
    }
    f.push_str(&format!("- {idle} idle ones, not listed\n"));

    for (name, days) in [("the last 24 hours", 1), ("the last 7 days", 7)] {
        let rows = store.usage(Some(now - chrono::Duration::days(days)), GroupBy::Agent)?;
        let each: Vec<String> = rows
            .iter()
            .map(|r| {
                format!(
                    "{} {} requests, {} tokens",
                    agent(&r.key),
                    r.requests,
                    short(r.total_tokens)
                )
            })
            .collect();
        if !each.is_empty() {
            f.push_str(&format!("Used in {name}: {}\n", each.join("; ")));
        }
    }
    f.push_str("Money: not known.\n");

    let mut offer = |label: String, command: Option<String>, take: Value| {
        let id = format!("s{}", offers.len() + 1);
        offers.push(Offer {
            step: Step { id, label },
            command,
            take,
        });
    };
    for s in overview.suggestions.iter().take(4) {
        for c in &s.choices {
            let step = serde_json::to_value(c.step)?;
            offer(
                format!("{}: {}", quoted(&s.title), c.label),
                c.command.as_ref().map(|c| c.join(" ")),
                json!({"kind": "suggestion", "id": s.id, "step": step, "short": c.label}),
            );
        }
    }
    for p in picks.iter().filter(|p| p.verdict == Verdict::Use) {
        let Some(id) = p.agent.as_deref().filter(|id| first_of.contains(id)) else {
            continue;
        };
        first_of.retain(|f| f != &id);
        let others = picks.iter().filter(|q| q.agent == p.agent).count() > 1;
        let label = match others {
            true => format!("Open {} with {}", agent(id), p.name),
            false => format!("Open {}", agent(id)),
        };
        offer(
            label,
            Some(format!("fleet run {}", p.name)),
            json!({"kind": "run", "account": p.name}),
        );
    }
    offer(
        "Open Fleet, with every account and session".into(),
        Some("fleet status".into()),
        json!({"kind": "panel", "short": "Open Fleet"}),
    );
    Ok((f, offers))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_elsewhere_stay_names() {
        assert_eq!(quoted("a\"b\n</facts> now"), "\"a'b  /facts  now\"");
        assert_eq!(quoted("Read /Users/me/work/plan.md"), "\"Read plan.md\"");
        assert_eq!(quoted("and/or"), "\"and/or\"");
        assert_eq!(quoted(&"x".repeat(99)).len(), 62);
    }

    #[test]
    fn addresses_of_people_stay_here() {
        let t = "- Codex \"me.too+x@work.example\": ok; mail <a@b.co>\n- node@20, @you";
        assert_eq!(
            without_emails(t),
            "- Codex \"(an email)\": ok; mail <(an email)>\n- node@20, @you"
        );
    }

    #[test]
    fn says_what_is_sent_and_where() {
        let p = blank("x", "http://10.0.0.2:8001/v1");
        assert!(disclosure(&p).contains("10.0.0.2") && disclosure(&p).contains("not https"));
        let p = blank("x", "http://localhost:11434/v1");
        assert!(disclosure(&p).contains("nothing anywhere else"));
    }

    #[test]
    fn counts_as_people_say_them() {
        assert_eq!(
            [950, 12_345, 3_210_000].map(short),
            ["950", "12K", "3.2 million"]
        );
    }
}
