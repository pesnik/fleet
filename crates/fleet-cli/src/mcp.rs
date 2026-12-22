//! Hand-rolled MCP server (JSON-RPC 2.0 over stdio). Read-only tools only.
//! Logs go to stderr; stdout carries protocol messages exclusively.

use anyhow::Result;
use fleet_core::store::Store;
use fleet_core::LimitMode;
use serde_json::{json, Value};
use std::io::{BufRead, Write};

const PROTOCOL_VERSION: &str = "2025-06-18";

/// What the tools run against; a fake in tests.
pub trait Backend {
    fn call(&self, tool: &str, args: &Value) -> Result<Value>;
}

struct Live;

impl Backend for Live {
    fn call(&self, tool: &str, args: &Value) -> Result<Value> {
        let store = Store::open_default()?;
        crate::run_sync(
            &store,
            LimitMode::Cached,
            matches!(tool, "fleet_usage" | "fleet_here"),
        )?;
        let v = match tool {
            "fleet_status" => crate::status_json(&store, &[])?,
            "fleet_homes" => crate::homes_json(&store)?,
            "fleet_sessions" => crate::sessions_json(
                &store,
                false,
                args.get("waiting")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            )?,
            "fleet_here" => serde_json::to_value(crate::here::look(&store, None)?)?,
            "fleet_pick" => {
                let agent = args.get("agent").and_then(Value::as_str);
                let place = match args.get("anywhere").and_then(Value::as_bool) {
                    Some(true) => crate::machines::Place::Anywhere,
                    _ => crate::machines::Place::Here,
                };
                serde_json::to_value(crate::picks_at(&store, agent, place)?)?
            }
            "fleet_where" => serde_json::to_value(crate::work::best(
                &store,
                args.get("project").and_then(Value::as_str),
                args.get("agent").and_then(Value::as_str),
            )?)?,
            "fleet_usage" => crate::usage_json(
                &store,
                args.get("since").and_then(Value::as_str).unwrap_or("7d"),
                args.get("by").and_then(Value::as_str).unwrap_or("account"),
                args.get("agent").and_then(Value::as_str),
            )?,
            other => anyhow::bail!("unknown tool {other}"),
        };
        Ok(strip_emails(v))
    }
}

/// Tool output goes to a model: never include email addresses (personal org
/// names are often an address too).
fn strip_emails(mut v: Value) -> Value {
    match &mut v {
        Value::Object(m) => {
            m.remove("email");
            if let Some(Value::String(org)) = m.get_mut("org_name") {
                *org = crate::render::mask_emails(org, false);
            }
            m.values_mut().for_each(|x| *x = strip_emails(x.take()));
        }
        Value::Array(a) => a.iter_mut().for_each(|x| *x = strip_emails(x.take())),
        _ => {}
    }
    v
}

fn tools() -> Value {
    json!([
        {
            "name": "fleet_status",
            "description": "Accounts with their plan, limits (percent used, when they reset), and the homes each is signed in at.",
            "inputSchema": {"type": "object", "properties": {}},
            "annotations": {"readOnlyHint": true}
        },
        {
            "name": "fleet_homes",
            "description": "Config homes with their current login, the accounts seen there and how often the login changed.",
            "inputSchema": {"type": "object", "properties": {}},
            "annotations": {"readOnlyHint": true}
        },
        {
            "name": "fleet_sessions",
            "description": "Running agent sessions, their state (working, idle, waiting on the user, or limited: stopped by a usage limit, with its reset time) and the account serving them.",
            "inputSchema": {"type": "object", "properties": {
                "waiting": {"type": "boolean", "description": "Only sessions waiting on the user"}}},
            "annotations": {"readOnlyHint": true}
        },
        {
            "name": "fleet_here",
            "description": "The session you are in: its context size, how often it was summarized, its account's room, other sessions at work in the same folder, and `advice` (go_on, hand_over_soon: at the next good stopping point, hand_over_now) with the reasons. `fleet handoff` in a shell hands over, once the person agrees.",
            "inputSchema": {"type": "object", "properties": {}},
            "annotations": {"readOnlyHint": true}
        },
        {
            "name": "fleet_pick",
            "description": "Accounts ranked by which to use next, each with its agent, a verdict (use, ask_first, nearly_out, unknown, blocked, not_signed_in, never) and the reason. `yours` true means the person alone runs that account's organization, so its being another one is no reason to ask. Pass your own agent to find an account that can go on with your work; another agent's account can only start new work. A recommendation: switching is up to the user.",
            "inputSchema": {"type": "object", "properties": {
                "agent": {"type": "string", "description": "Only this agent's accounts: an id from `agents` in fleet_status"},
                "anywhere": {"type": "boolean", "description": "Also accounts signed in only on another machine; `machines` says where. Work starts there with `fleet run <account> --on <machine>`."}}},
            "annotations": {"readOnlyHint": true}
        },
        {
            "name": "fleet_where",
            "description": "Where to start new work on a project: `spots` lists computers, each with the account to use, the project's folders there, `why`, and the `command` that starts it (add `-- \"the task\"`; with --on also --detach to leave it running there in the background, when `background` is true). The best is first. A recommendation: nothing is started.",
            "inputSchema": {"type": "object", "properties": {
                "project": {"type": "string", "description": "The project's name, or a folder on this computer. Without it, the current folder's."},
                "agent": {"type": "string", "description": "Only this agent: an id from `agents` in fleet_status"}}},
            "annotations": {"readOnlyHint": true}
        },
        {
            "name": "fleet_usage",
            "description": "Token usage summed per group, with how each request was attributed.",
            "inputSchema": {"type": "object", "properties": {
                "since": {"type": "string", "description": "Window such as 90m, 12h, 7d, 2w (default 7d)"},
                "by": {"type": "string", "enum": ["account", "home", "project", "model", "day", "session", "provider", "agent"]},
                "agent": {"type": "string", "description": "Only this agent's usage: an id from `agents` in fleet_status"}}},
            "annotations": {"readOnlyHint": true}
        }
    ])
}

fn ok(id: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn err(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// Handle one JSON-RPC message; `None` for notifications.
pub fn handle(msg: &Value, backend: &dyn Backend) -> Option<Value> {
    let Some(method) = msg.get("method").and_then(Value::as_str) else {
        // Not a request (e.g. a stray response): ignore, but answer malformed requests with an id.
        return msg
            .get("id")
            .filter(|_| msg.get("result").is_none() && msg.get("error").is_none())
            .map(|id| err(id, -32600, "invalid request"));
    };
    let Some(id) = msg.get("id") else {
        return None; // notification, e.g. notifications/initialized
    };
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    Some(match method {
        "initialize" => ok(
            id,
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "fleet", "version": env!("CARGO_PKG_VERSION")}
            }),
        ),
        "ping" => ok(id, json!({})),
        "tools/list" => ok(id, json!({"tools": tools()})),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(err(id, -32602, "missing tool name"));
            };
            if !tools()
                .as_array()
                .is_some_and(|t| t.iter().any(|t| t["name"] == name))
            {
                return Some(err(id, -32602, &format!("unknown tool: {name}")));
            }
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let (text, is_error) = match backend.call(name, &args) {
                Ok(v) => (serde_json::to_string_pretty(&v).unwrap_or_default(), false),
                Err(e) => (format!("{e:#}"), true),
            };
            ok(
                id,
                json!({"content": [{"type": "text", "text": text}], "isError": is_error}),
            )
        }
        _ => err(id, -32601, &format!("method not found: {method}")),
    })
}

fn serve(input: impl BufRead, mut out: impl Write, backend: &dyn Backend) -> Result<()> {
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => handle(&msg, backend),
            Err(_) => Some(err(&Value::Null, -32700, "parse error")),
        };
        if let Some(r) = reply {
            writeln!(out, "{r}")?;
            out.flush()?;
        }
    }
    Ok(())
}

pub fn run_stdio() -> Result<()> {
    eprintln!("fleet mcp: ready (stdio)");
    serve(std::io::stdin().lock(), std::io::stdout().lock(), &Live)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake;
    impl Backend for Fake {
        fn call(&self, tool: &str, args: &Value) -> Result<Value> {
            if args.get("fail").is_some() {
                anyhow::bail!("nope");
            }
            Ok(json!({"tool": tool, "args": args}))
        }
    }

    fn rpc(v: Value) -> Value {
        handle(&v, &Fake).unwrap()
    }

    #[test]
    fn initialize_and_notification() {
        let r = rpc(
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}),
        );
        assert_eq!(r["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(r["result"]["capabilities"], json!({"tools": {}}));
        assert_eq!(r["result"]["serverInfo"]["name"], "fleet");
        assert!(handle(
            &json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            &Fake
        )
        .is_none());
        assert_eq!(
            rpc(json!({"jsonrpc":"2.0","id":"x","method":"ping"}))["id"],
            "x"
        );
    }

    #[test]
    fn lists_readonly_tools() {
        let r = rpc(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}));
        let names: Vec<_> = r["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "fleet_status",
                "fleet_homes",
                "fleet_sessions",
                "fleet_here",
                "fleet_pick",
                "fleet_where",
                "fleet_usage"
            ]
        );
    }

    #[test]
    fn calls_return_one_text_block() {
        let r = rpc(
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"fleet_sessions","arguments":{"waiting":true}}}),
        );
        assert_eq!(r["result"]["isError"], false);
        let text = r["result"]["content"][0]["text"].as_str().unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(text).unwrap()["args"]["waiting"],
            true
        );
        let e = rpc(
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"fleet_usage","arguments":{"fail":1}}}),
        );
        assert_eq!(e["result"]["isError"], true);
    }

    #[test]
    fn errors_for_unknown_things() {
        assert_eq!(
            rpc(json!({"jsonrpc":"2.0","id":5,"method":"nope"}))["error"]["code"],
            -32601
        );
        assert_eq!(
            rpc(json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"rm"}}))
                ["error"]["code"],
            -32602
        );
    }

    #[test]
    fn stdio_loop_survives_garbage() {
        let input = "not json\n{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n";
        let mut out = Vec::new();
        serve(input.as_bytes(), &mut out, &Fake).unwrap();
        let lines: Vec<_> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(String::from)
            .collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("-32700"));
    }

    #[test]
    fn emails_are_stripped() {
        let v = strip_emails(
            json!({"accounts":[{"email":"a@b.c","plan":"pro","org_name":"a.b@example.com's Organization"}]}),
        );
        assert_eq!(
            v,
            json!({"accounts":[{"plan":"pro","org_name":"<email>'s Organization"}]})
        );
    }
}
