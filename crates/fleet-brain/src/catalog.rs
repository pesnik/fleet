//! Which model. A marketplace has hundreds, so Fleet picks: it tries a few with
//! made-up facts and takes the one that answers right and fast. The person can
//! still choose any.

use std::path::Path;
use std::time::Duration;

use anyhow::{anyhow, Result};
use serde_json::Value;

use crate::provider::Provider;
use crate::talk::Reply;
use crate::wire::{get, try_out};

/// About what one question takes: tokens in and out.
const QUESTION: (f64, f64) = (2000.0, 80.0);
/// Dollars for a thousand questions. A sentence needs no more than this buys.
const CHEAP: f64 = 0.50;
/// Tried side by side.
const TRIED: usize = 4;

#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    pub id: String,
    /// What people call it.
    pub name: String,
    /// Dollars for a thousand questions, where prices are listed.
    pub cost: Option<f64>,
    /// It can't be kept from thinking at length first.
    pub slow: bool,
}

impl Model {
    fn read(m: &Value) -> Option<Self> {
        let id = m["id"].as_str().or(m["name"].as_str())?.to_string();
        // These don't talk: answers hours later, search, sound, pictures, moderation.
        const OTHERS: &[&str] = &[
            ":batch",
            "embed",
            "rerank",
            "whisper",
            "tts",
            "guard",
            "ocr",
            "image",
            "diffusion",
        ];
        let low = id.to_lowercase();
        if OTHERS.iter().any(|w| low.contains(w)) {
            return None;
        }
        let price = |k: &str| -> Option<f64> {
            let v = &m["pricing"][k];
            v.as_f64().or_else(|| v.as_str()?.parse().ok())
        };
        // A negative price means "depends".
        let cost = match (price("prompt"), price("completion")) {
            (Some(i), Some(o)) if i >= 0.0 && o >= 0.0 => {
                Some((QUESTION.0 * i + QUESTION.1 * o) * 1000.0)
            }
            _ => None,
        };
        Some(Model {
            name: m["name"].as_str().unwrap_or(&id).to_string(),
            slow: m["reasoning"]["mandatory"] == true,
            cost,
            id,
        })
    }

    /// "about $0.06 per 1,000 questions"
    pub fn price(&self) -> Option<String> {
        Some(match self.cost? {
            0.0 => "free, but shared and often busy".into(),
            c if c < 0.01 => "under $0.01 per 1,000 questions".into(),
            c => format!("about ${c:.2} per 1,000 questions"),
        })
    }
}

/// The models that can talk: the most used first where the provider says so.
/// Also finds out whether the key is good.
pub fn models(p: &Provider, dir: &Path, patience: Duration) -> Result<Vec<Model>> {
    let preset = p.preset();
    if let Some(check) = preset.and_then(|q| q.check) {
        get(p, check, dir, patience)?;
    }
    let path = format!("/models{}", preset.map_or("", |q| q.list));
    let v = get(p, &path, dir, patience)?;
    let all = v["data"].as_array().or(v["models"].as_array());
    let mut all: Vec<Model> = all.into_iter().flatten().filter_map(Model::read).collect();
    if preset.is_none_or(|q| q.list.is_empty()) {
        all.sort_by(|a, b| a.id.cmp(&b.id));
    }
    all.dedup_by(|a, b| a.id == b.id);
    Ok(all)
}

/// The ones worth trying.
pub fn worth_trying<'a>(p: &Provider, all: &'a [Model]) -> Vec<&'a Model> {
    // On this computer each has to be loaded, and several at once may not fit.
    if p.local() {
        return match all {
            [one] => vec![one],
            _ => vec![],
        };
    }
    let priced = all.iter().any(|m| m.cost.is_some());
    let fits = |m: &&Model| match m.cost {
        // Free ones share a small allowance; variants (":fast") cost more.
        Some(c) => c > 0.0 && c <= CHEAP && !m.slow && !m.id.contains([':', '~']),
        None => !priced,
    };
    // One of each maker: when a maker has a bad day, all of its models do.
    let maker = |m: &Model| m.id.split_once('/').map(|(a, _)| a.to_string());
    let mut seen: Vec<String> = vec![];
    let new = |m: &&Model| match maker(m) {
        Some(a) if seen.contains(&a) => false,
        Some(a) => {
            seen.push(a);
            true
        }
        None => true,
    };
    all.iter().filter(fits).filter(new).take(TRIED).collect()
}

/// How a model did with the made-up facts.
#[derive(Debug, Clone)]
pub struct Trial {
    pub provider: Provider,
    pub reply: Reply,
    pub secs: f32,
    /// It pointed at the right step and made nothing up.
    pub right: bool,
}

/// Try the ones worth trying, side by side. `None`: the person has to choose.
pub fn choose(p: &Provider, all: &[Model], dir: &Path) -> Result<Option<Trial>> {
    let list = worth_trying(p, all);
    if list.is_empty() {
        return Ok(None);
    }
    let done: Vec<Result<Trial>> = std::thread::scope(|s| {
        let runs: Vec<_> = list
            .iter()
            .map(|m| {
                let p = Provider {
                    model: m.id.clone(),
                    ..p.clone()
                };
                s.spawn(move || try_out(&p, dir))
            })
            .collect();
        let end = |r: std::thread::ScopedJoinHandle<Result<Trial>>| {
            r.join()
                .unwrap_or_else(|_| Err(anyhow!("the try-out broke")))
        };
        runs.into_iter().map(end).collect()
    });
    let mut good = vec![];
    let mut bad = None;
    for d in done {
        match d {
            Ok(t) => good.push(t),
            Err(e) => bad = Some(e),
        }
    }
    good.sort_by(|a, b| b.right.cmp(&a.right).then(a.secs.total_cmp(&b.secs)));
    match (good.into_iter().next(), bad) {
        (Some(t), _) => Ok(Some(t)),
        (None, Some(e)) if list.len() > 1 => Err(anyhow!(
            "none of the {} models Fleet tried gave an answer; the last one: {e}",
            list.len()
        )),
        (None, Some(e)) => Err(e),
        (None, None) => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::Key;
    use crate::wire::tests::{says, server};
    use serde_json::json;

    fn priced(id: &str, per_token: &str) -> Value {
        json!({"id": id, "name": id, "pricing": {"prompt": per_token, "completion": per_token}})
    }

    fn far() -> Provider {
        Provider {
            url: "https://far.example/v1".into(),
            ..server(|_, _| (200, Value::Null)).0
        }
    }

    #[test]
    fn a_marketplace_is_narrowed_to_a_few_cheap_ones() {
        let all = [
            priced("a/flash", "0.00000003"),
            priced("a/flash:batch", "0.00000001"),
            priced("a/flash-old", "0.00000001"),
            priced("b/grand", "0.00002"),
            priced("c/gift:free", "0"),
            priced("openrouter/auto", "-1"),
            json!({"id": "d/ponders", "pricing": {"prompt": "0.0000001", "completion": "0.0000001"},
                   "reasoning": {"mandatory": true}}),
            priced("e/small", "0.0000001"),
            priced("f/embedding", "0.0000001"),
        ];
        let all: Vec<Model> = all.iter().filter_map(Model::read).collect();
        let ids = |l: Vec<&Model>| l.iter().map(|m| m.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(worth_trying(&far(), &all)), ["a/flash", "e/small"]);
        assert_eq!(all[0].price().unwrap(), "about $0.06 per 1,000 questions");
        assert!(all[3].price().unwrap().starts_with("free"));
        assert_eq!(all[4].price(), None);
    }

    #[test]
    fn a_server_of_ones_own_has_no_prices() {
        let all = ["chat", "code", "my-reranker", "text-embedding"];
        let all: Vec<Model> = all
            .iter()
            .filter_map(|m| Model::read(&json!({"id": m})))
            .collect();
        assert_eq!(worth_trying(&far(), &all).len(), 2);
        // Loading two on this computer to compare them could fill its memory.
        let here = server(|_, _| (200, Value::Null)).0;
        assert!(worth_trying(&here, &all).is_empty());
        assert_eq!(worth_trying(&here, &all[..1]).len(), 1);
    }

    #[test]
    fn takes_the_one_that_is_right_over_the_one_that_is_fast() {
        let (p, _) = server(|_, b| match b["model"].as_str() {
            Some("wrong") => (200, says("93% left")),
            Some("gone") => (
                429,
                json!({"error": {"message": "Provider returned error"}}),
            ),
            _ => {
                std::thread::sleep(Duration::from_millis(60));
                (200, says("80% left"))
            }
        });
        let m = |id: &str| Model::read(&json!({"id": id})).unwrap();
        // As a server elsewhere: the test's own address counts as this computer.
        let all = [m("wrong"), m("gone"), m("good")];
        let runs = |ids: &[Model]| {
            let mut best: Vec<Trial> = ids
                .iter()
                .filter_map(|m| {
                    let p = Provider {
                        model: m.id.clone(),
                        ..p.clone()
                    };
                    try_out(&p, Path::new("/nowhere")).ok()
                })
                .collect();
            best.sort_by(|a, b| b.right.cmp(&a.right).then(a.secs.total_cmp(&b.secs)));
            best[0].provider.model.clone()
        };
        assert_eq!(runs(&all), "good");
        assert!(matches!(p.key, Key::Command(_)));
    }
}
