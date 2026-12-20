//! The one place Fleet itself uses the network, and only to the address of the
//! provider in use.

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use ureq::tls::{RootCerts, TlsConfig};
use ureq::Agent;

use crate::catalog::Trial;
use crate::provider::{Form, Key, NeedsKey, Provider, Quiet};
use crate::talk::{Question, Reply, Step};
use crate::will::{Plan, Wish};

/// Someone is waiting for an answer.
const PATIENCE: Duration = Duration::from_secs(45);
/// A model on this computer may have to be read from disk first.
const LOADING: Duration = Duration::from_secs(240);

fn agent(wait: Duration) -> Agent {
    // The system's certificates: companies have servers of their own.
    let tls = TlsConfig::builder().root_certs(RootCerts::PlatformVerifier);
    Agent::config_builder()
        .tls_config(tls.build())
        .timeout_global(Some(wait))
        // Shorter than the whole wait, so a server that never answers the
        // knock is told apart from one that is slow to reply. Windows keeps
        // knocking on a closed port instead of being refused at once.
        .timeout_connect(Some((wait / 2).min(Duration::from_secs(10))))
        .http_status_as_error(false)
        // A key goes to the address the person gave, nowhere else.
        .max_redirects(0)
        .max_redirects_will_error(false)
        .user_agent("fleet")
        .build()
        .into()
}

/// What went wrong, in words for the person.
enum Trouble {
    /// The server didn't like the form of the request.
    Form(String),
    Other(anyhow::Error),
}

fn said(v: &Value) -> String {
    let e = &v["error"];
    let m = e["message"]
        .as_str()
        .or(e.as_str())
        .or(v["message"].as_str());
    let line = m.unwrap_or("").lines().next().unwrap_or("").trim();
    line.chars().take(160).collect()
}

fn understood(
    p: &Provider,
    r: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<Value, Trouble> {
    let other = |m: String| Err(Trouble::Other(anyhow!(m)));
    let host = p.host();
    let mut r = match r {
        Ok(r) => r,
        Err(ureq::Error::Timeout(ureq::Timeout::Connect)) if p.local() => {
            return other(format!("nothing answers at {host}; is it running?"))
        }
        Err(ureq::Error::Timeout(_)) => return other(format!("{host} took too long to answer")),
        Err(e) if p.local() => {
            return other(format!("nothing answers at {host}; is it running? ({e})"))
        }
        Err(e) if e.to_string().contains("InvalidContentType") => {
            return other(format!(
                "{host} speaks http, not https; put http:// in front"
            ))
        }
        Err(e) => return other(format!("{host} can't be reached: {e}")),
    };
    let status = r.status().as_u16();
    let body: Value = r.body_mut().read_json().unwrap_or(Value::Null);
    let why = match said(&body) {
        s if s.is_empty() => String::new(),
        s => format!(": {s}"),
    };
    match status {
        200..=299 if !body.is_null() => Ok(body),
        200..=299 => other(format!(
            "{host} didn't answer as a model server does; check the address"
        )),
        300..=399 => other(format!(
            "{host} sends requests on to another address; use that one"
        )),
        400 | 422 => Err(Trouble::Form(format!("{host} refused the request{why}"))),
        401 | 403 => {
            let m = match p.key {
                Key::None => format!("{host} wants a key{why}"),
                _ => format!("{host} didn't accept the key{why}"),
            };
            Err(Trouble::Other(NeedsKey(m).into()))
        }
        402 => other(format!("{host} says there is no credit left{why}")),
        404 => other(format!("{host} doesn't know this address or model{why}")),
        429 => other(format!(
            "{} is busy or at its limit right now{why}",
            if p.model.is_empty() { host } else { &p.model }
        )),
        _ => other(format!("{host} has a problem ({status}){why}")),
    }
}

impl From<Trouble> for anyhow::Error {
    fn from(t: Trouble) -> Self {
        match t {
            Trouble::Form(m) => anyhow!(m),
            Trouble::Other(e) => e,
        }
    }
}

/// Read something from the provider. `patience`: how long to wait.
pub(crate) fn get(p: &Provider, path: &str, dir: &Path, patience: Duration) -> Result<Value> {
    let mut req = agent(patience).get(format!("{}{path}", p.url));
    if let Some(k) = p.secret(dir)? {
        req = req.header("Authorization", format!("Bearer {k}"));
    }
    Ok(understood(p, req.call())?)
}

/// Turn the code of a sign-in into a key.
pub(crate) fn key_for(url: &str, code: &Value) -> Result<String> {
    let mut r = agent(PATIENCE)
        .post(url)
        .send_json(code)
        .map_err(|e| anyhow!("the sign-in can't be finished: {e}"))?;
    let v: Value = r.body_mut().read_json().unwrap_or(Value::Null);
    match v["key"].as_str() {
        Some(k) if r.status().is_success() => Ok(k.to_string()),
        _ => bail!("the sign-in wasn't accepted: {}", said(&v)),
    }
}

fn body(
    p: &Provider,
    ask: (Vec<Value>, Value),
    quiet: Quiet,
    form: Form,
    again: &[Value],
) -> Value {
    let (mut messages, schema) = ask;
    messages.extend_from_slice(again);
    let mut b = json!({
        "model": p.model, "messages": messages, "stream": false,
        // Room for a model that can't be kept from thinking first.
        "max_tokens": if quiet == Quiet::Unset { 4000 } else { 1000 },
    });
    match quiet {
        Quiet::Template => b["chat_template_kwargs"] = json!({"enable_thinking": false}),
        Quiet::Effort => b["reasoning_effort"] = json!("none"),
        Quiet::Reasoning => b["reasoning"] = json!({"enabled": false}),
        Quiet::Unset => {}
    }
    match form {
        Form::Schema => {
            let schema = json!({"name": "reply", "strict": true, "schema": schema});
            b["response_format"] = json!({"type": "json_schema", "json_schema": schema});
        }
        Form::Json => b["response_format"] = json!({"type": "json_object"}),
        Form::Free => {}
    }
    if p.passes_on() {
        b["provider"] = json!({"data_collection": "deny"});
    }
    b
}

fn post(p: &Provider, key: Option<&str>, b: &Value) -> Result<String, Trouble> {
    let wait = if p.local() { LOADING } else { PATIENCE };
    let mut req = agent(wait).post(format!("{}/chat/completions", p.url));
    if let Some(k) = key {
        req = req.header("Authorization", format!("Bearer {k}"));
    }
    let v = understood(p, req.send_json(b))?;
    let text = v["choices"][0]["message"]["content"].as_str();
    Ok(text.unwrap_or("").to_string())
}

/// Ask, and give one second chance: a reply that can't be read, or that `wrong`
/// finds fault with, goes back once with what is wrong; after that it is not used.
/// `None`: the model answered, but nothing that can be used.
fn exchange<T>(
    p: &Provider,
    dir: &Path,
    ask: (Vec<Value>, Value),
    read: impl Fn(&str) -> Option<T>,
    wrong: impl Fn(&T) -> Option<String>,
) -> Result<Option<T>> {
    let key = p.secret(dir)?;
    let mut again = vec![];
    for _ in 0..2 {
        let b = body(p, ask.clone(), p.quiet, p.form, &again);
        let text = post(p, key.as_deref(), &b)?;
        let complaint = match read(&text) {
            None => "That wasn't the JSON asked for. Reply with it and nothing else.".into(),
            Some(r) => match wrong(&r) {
                None => return Ok(Some(r)),
                Some(m) => m,
            },
        };
        let of = |role: &str, text: &str| json!({"role": role, "content": text});
        again = vec![of("assistant", &text), of("user", &complaint)];
    }
    Ok(None)
}

impl Question<'_> {
    /// Ask. A reply with a number nobody told it goes back once.
    pub fn ask(&self, p: &Provider, dir: &Path) -> Result<Option<Reply>> {
        let wrong = |r: &Reply| match self.made_up(r) {
            n if n.is_empty() => None,
            n => Some(format!(
                "{} isn't in the facts. Say it again, using only numbers that are there, or none.",
                n.join(", ")
            )),
        };
        exchange(
            p,
            dir,
            (self.messages(), self.schema()),
            |t| self.read(t),
            wrong,
        )
    }
}

impl Wish<'_> {
    /// What it wants to do next, in moves its body knows.
    pub fn ask(&self, p: &Provider, dir: &Path) -> Result<Option<Plan>> {
        exchange(
            p,
            dir,
            (self.messages(), self.schema()),
            |t| self.read(t),
            |_| None,
        )
    }
}

/// Find how this server wants to be asked, with made-up facts: nothing of the
/// person's is sent. The strictest form that works, and the shortest thinking.
pub fn try_out(p: &Provider, dir: &Path) -> Result<Trial> {
    let steps = [Step {
        id: "s1".into(),
        label: "Move \"Example\" to spare".into(),
    }];
    let q = Question {
        facts: "Accounts:\n- main: 100% used, no room\n- spare: 20% used, 80% left\nSessions:\n- \"Example\": stopped at a limit, account main\n",
        steps: &steps,
        before: &[],
        text: "Hello! My example is stuck. What now?",
    };
    let key = p.secret(dir)?;
    let known = p.preset().map(|q| q.quiet);
    let mut order = vec![known.unwrap_or(Quiet::Template)];
    for q in [Quiet::Template, Quiet::Effort, Quiet::Unset] {
        if !order.contains(&q) {
            order.push(q);
        }
    }
    let mut last = None;
    for quiet in order {
        for form in [Form::Schema, Form::Json, Form::Free] {
            let start = Instant::now();
            match post(
                p,
                key.as_deref(),
                &body(p, (q.messages(), q.schema()), quiet, form, &[]),
            ) {
                // It spent all its room on thinking: the switch did nothing.
                Ok(text) if text.trim().is_empty() => break,
                Ok(text) => {
                    if let Some(reply) = q.read(&text) {
                        return Ok(Trial {
                            secs: start.elapsed().as_secs_f32(),
                            right: reply.step.as_deref() == Some("s1")
                                && q.made_up(&reply).is_empty(),
                            provider: Provider {
                                quiet,
                                form,
                                ..p.clone()
                            },
                            reply,
                        });
                    }
                }
                Err(Trouble::Form(m)) => last = Some(m),
                Err(Trouble::Other(e)) => return Err(e),
            }
        }
    }
    match last {
        Some(m) => bail!(m),
        None => bail!(
            "{} answers, but not in a form Fleet can use; try another model",
            p.model
        ),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    pub type Seen = Arc<Mutex<Vec<(String, Value)>>>;

    /// A model server that answers each request with what `f` says.
    pub fn server(f: impl Fn(usize, &Value) -> (u16, Value) + Send + 'static) -> (Provider, Seen) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", l.local_addr().unwrap());
        let seen = Seen::default();
        let log = seen.clone();
        std::thread::spawn(move || {
            for (i, c) in l.incoming().enumerate() {
                let mut c = c.unwrap();
                let mut r = BufReader::new(c.try_clone().unwrap());
                let (mut head, mut n) = (String::new(), 0);
                loop {
                    let mut line = String::new();
                    r.read_line(&mut line).unwrap();
                    if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
                        n = v.trim().parse().unwrap();
                    }
                    if line.trim().is_empty() {
                        break;
                    }
                    head.push_str(&line);
                }
                let mut b = vec![0; n];
                r.read_exact(&mut b).unwrap();
                let v = serde_json::from_slice(&b).unwrap_or(Value::Null);
                let (status, out) = f(i, &v);
                log.lock().unwrap().push((head, v));
                let out = out.to_string();
                let _ = write!(c, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{out}", out.len());
            }
        });
        let p = Provider {
            name: "t".into(),
            url,
            model: "m".into(),
            key: Key::Command("echo secret-key".into()),
            quiet: Quiet::Template,
            form: Form::Schema,
        };
        (p, seen)
    }

    pub fn says(text: &str) -> Value {
        let content = json!({"act": "nod", "say": text, "step": "s1"}).to_string();
        json!({"choices": [{"message": {"content": content}}]})
    }

    fn question(steps: &[Step]) -> Question<'_> {
        Question {
            facts: "spare: 80% left",
            steps,
            before: &[],
            text: "room?",
        }
    }

    #[test]
    fn a_made_up_number_goes_back_once() {
        let dir = Path::new("/nowhere");
        let (p, seen) = server(|i, _| (200, says(if i == 0 { "93% left" } else { "80% left" })));
        let r = question(&[]).ask(&p, dir).unwrap().unwrap();
        assert_eq!((r.say.as_str(), r.step), ("80% left", None));
        let seen = seen.lock().unwrap();
        assert!(seen[0]
            .0
            .to_lowercase()
            .contains("authorization: bearer secret-key"));
        assert!(seen[1].1.to_string().contains("93 isn't in the facts"));
        // Twice: nothing it says is used.
        let (p, _) = server(|_, _| (200, says("93% left")));
        assert_eq!(question(&[]).ask(&p, dir).unwrap(), None);
    }

    #[test]
    fn finds_out_what_a_plain_server_takes() {
        // It knows neither of the switches, nor forms.
        let (p, _) = server(|_, b| {
            let odd = [
                "chat_template_kwargs",
                "reasoning_effort",
                "response_format",
            ];
            match odd.iter().find(|k| !b[**k].is_null()) {
                Some(k) => (400, json!({"error": {"message": format!("unknown: {k}")}})),
                None => (200, says("Hello")),
            }
        });
        let t = try_out(&p, Path::new("/nowhere")).unwrap();
        assert_eq!(
            (t.provider.quiet, t.provider.form),
            (Quiet::Unset, Form::Free)
        );
        assert!(t.right);
    }

    #[test]
    fn a_switch_that_does_nothing_is_passed_over_at_once() {
        let (p, seen) = server(|_, b| match b["reasoning_effort"].as_str() {
            Some("none") => (200, says("Hello")),
            _ => (200, json!({"choices": [{"message": {"content": ""}}]})),
        });
        let p = try_out(&p, Path::new("/nowhere")).unwrap().provider;
        assert_eq!((p.quiet, p.form), (Quiet::Effort, Form::Schema));
        assert_eq!(seen.lock().unwrap().len(), 2);
    }

    #[test]
    fn troubles_are_told_in_words() {
        let no = |status: u16| {
            let (p, seen) = server(move |_, _| (status, json!({"error": {"message": "nope"}})));
            let e = question(&[]).ask(&p, Path::new("/nowhere")).unwrap_err();
            assert_eq!(seen.lock().unwrap().len(), 1, "asked again after {status}");
            e.to_string()
        };
        assert!(no(401).contains("didn't accept the key: nope"));
        assert!(no(429).contains("m is busy"));
        assert!(no(302).contains("another address"));
        let gone = Provider {
            url: "http://127.0.0.1:9/v1".into(),
            key: Key::None,
            ..server(|_, _| (200, Value::Null)).0
        };
        let e = get(
            &gone,
            "/models",
            Path::new("/nowhere"),
            Duration::from_secs(2),
        )
        .unwrap_err();
        assert!(e.to_string().contains("is it running?"));
    }
}
