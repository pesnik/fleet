//! `fleet brain` and `fleet ask`: the model the person chose, and what it gets
//! to see. The rules for what it may say are in the `fleet-brain` crate.

use std::io::IsTerminal;

use anyhow::{bail, Result};
use chrono::{DateTime, Local, Utc};
use clap::Subcommand;
use clap_complete::engine::ArgValueCompleter;
use fleet_brain::provider::save_key;
use fleet_brain::{try_out, Act, Brains, Key, Provider, Question, Step, Turn, Wish};
use fleet_core::model::SessionStatus;
use fleet_core::pick::Verdict;
use fleet_core::store::{GroupBy, Store};
use fleet_core::stuck::{dur, title};
use fleet_core::LimitMode;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::brain_add::{self, Asked};
use crate::completions;
use crate::setup::data_dir;

#[derive(Subcommand)]
pub enum BrainCmd {
    /// Add one: say where, sign in, and Fleet finds a good model there. It shows
    /// what will be sent before anything is.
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
    /// Choose another model for one.
    Model {
        #[arg(add = ArgValueCompleter::new(completions::brains))]
        name: Option<String>,
        #[arg(long)]
        model: Option<String>,
    },
    /// For the menu bar app: one step of adding, as JSON.
    #[command(hide = true)]
    Step,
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
        let model = match p.model.as_str() {
            "" => "no model yet",
            m => m,
        };
        println!("{mark} {}  {model} at {}", p.name, p.host());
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
            let asked = Asked {
                place,
                name,
                model,
                key,
                yes,
            };
            return brain_add::add(&dir, asked);
        }
        BrainCmd::Use { name } => {
            let p = b.get(&name)?;
            if p.model.is_empty() {
                bail!("{name} has no model yet; `fleet brain model {name}` chooses one");
            }
            println!("Using {name}: {} at {}.", p.model, p.host());
            b.active = Some(name);
        }
        BrainCmd::Off => {
            b.active = None;
            println!("Off. Nothing is sent anywhere.");
        }
        BrainCmd::Model { name, model } => {
            let p = match &name {
                Some(n) => b.get(n)?,
                None => match (b.current(), b.providers.as_slice()) {
                    (Some(p), _) => p,
                    (None, [one]) => one,
                    _ => current(&b)?,
                },
            };
            return brain_add::change_model(&dir, p, model);
        }
        BrainCmd::Step => {
            crate::print_json(&brain_add::step(&dir)?);
            return Ok(0);
        }
        BrainCmd::Key { name } => {
            let p = b.get(&name)?;
            if !std::io::stdin().is_terminal() {
                bail!("a key is typed by the person, in a terminal or in Fleet's settings");
            }
            let Key::Typed(key) = brain_add::ask_key(p.host())? else {
                bail!("no key");
            };
            save_key(&dir, &name, &key)?;
            b.providers
                .iter_mut()
                .filter(|p| p.name == name)
                .for_each(|p| p.key = Key::Saved);
            println!("Saved.");
        }
        BrainCmd::Test { name } => {
            let p = match &name {
                Some(n) => b.get(n)?,
                None => current(&b)?,
            };
            let t = try_out(p, &dir)?;
            println!("{} answered in {:.1} s: {}", p.model, t.secs, t.reply.say);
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

/// What a model must not make up: what it is, where, and who can read along.
/// It only recognizes the question, by picking this; the answer is Fleet's.
const PRIVACY: &str = "privacy";

fn what_is_sent(p: &Provider) -> String {
    format!("My words come from {}. {}", p.model, what_it_sees(p))
}

pub fn what_it_sees(p: &Provider) -> String {
    if p.local() {
        return "It is on this computer: Fleet sends nothing anywhere else.".into();
    }
    format!(
        "Your question goes to {} with the last few before it, account names and limits, and \
         titles and folder names of open sessions. The pet adds its name and what it remembers of \
         you, where it sits, what it just did, and the names of your open apps; when it thinks for itself, \
         it sends that alone a few times an hour. Whoever runs it can read that. Never emails, \
         keys, code, or your conversations with agents.",
        p.host()
    )
}

// --------------------------------------------------------------------- asking

/// What the pet sends: the conversation lives with it, and ends with it.
#[derive(Deserialize)]
struct Chat {
    text: String,
    #[serde(default)]
    before: Vec<Turn>,
    /// What the pet knows of where it is and what goes on around it.
    #[serde(default)]
    around: String,
    /// Who it is: its name, temperament, and what it remembers of the person.
    #[serde(default)]
    soul: String,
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
            before: vec![],
            around: String::new(),
            soul: String::new(),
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
    let facts = without_emails(&format!("{}\n\n{facts}\n{}", chat.soul, chat.around));
    let q = Question {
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

/// What the pet sends when it may think for itself.
#[derive(Deserialize)]
struct Mind {
    /// Who it is.
    #[serde(default)]
    soul: String,
    /// What it senses.
    #[serde(default)]
    around: String,
    /// Where it can go, by name.
    #[serde(default)]
    places: Vec<String>,
}

/// Its own will: one thought and a few moves, never anything that is run.
pub fn think(show: bool) -> Result<u8> {
    let dir = data_dir();
    let brains = Brains::load(&dir)?;
    let mind: Mind = serde_json::from_reader(std::io::stdin())?;
    let facts = without_emails(&format!("{}\n\n{}", mind.soul, mind.around));
    let places: Vec<String> = mind
        .places
        .iter()
        .map(|p| without_emails(p))
        .filter(|p| !p.is_empty())
        .take(24)
        .collect();
    let w = Wish {
        facts: &facts,
        places: &places,
    };
    if show {
        for m in w.messages() {
            let part = |k: &str| m[k].as_str().unwrap_or("").to_string();
            println!("[{}]\n{}\n", part("role"), part("content"));
        }
        return Ok(0);
    }
    let p = current(&brains)?;
    match w.ask(p, &dir)? {
        Some(plan) => crate::print_json(
            &json!({"thought": plan.thought, "moves": plan.moves, "brain": p.name}),
        ),
        None => bail!("{} had no plan that its body can do", p.model),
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
    let mut overview = crate::stuck::overview(store)?;
    // What other machines call things was written there: of them only numbers.
    let all = overview.suggestions.len();
    overview.suggestions.retain(|s| s.machine.is_none());
    let elsewhere = all - overview.suggestions.len();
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
    if elsewhere > 0 {
        f.push_str(&format!("- {elsewhere} more on other machines\n"));
    } else if overview.suggestions.is_empty() {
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
            let mut name = format!("{} limit", l.window.name());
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
        let p = crate::brain_add::blank("x", "https://llm.example.com/v1");
        assert!(what_is_sent(&p).contains("llm.example.com"));
        let p = crate::brain_add::blank("x", "http://localhost:11434/v1");
        assert!(what_is_sent(&p).contains("nothing anywhere else"));
    }

    #[test]
    fn counts_as_people_say_them() {
        assert_eq!(
            [950, 12_345, 3_210_000].map(short),
            ["950", "12K", "3.2 million"]
        );
    }
}
