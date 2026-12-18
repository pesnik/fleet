//! `fleet`: command-line tool, local API server and MCP server.

mod mcp;
mod render;
mod serve;

use anyhow::Result;
use chrono::Utc;
use clap::{Parser, Subcommand};
use fleet_core::store::{parse_since, GroupBy, Store};
use fleet_core::sync::{sync, SyncReport};
use fleet_core::{Host, LimitMode, Registry};
use serde_json::{json, Value};
use std::process::ExitCode;
use std::sync::Arc;

#[derive(Parser)]
#[command(
    name = "fleet",
    version,
    about = "Limits, sessions and usage across your coding-agent profiles"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Quota groups with their limits.
    Status {
        /// Refresh through the agent's official CLI (rate-limited per group).
        #[arg(long)]
        probe: bool,
        /// Exit 0 ok, 10 any limit >= 80%, 11 any >= 100%, 20 no data, 30 error.
        #[arg(long)]
        check: bool,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        show_email: bool,
    },
    /// Running sessions.
    Sessions {
        /// Include sessions whose process is gone.
        #[arg(long)]
        all: bool,
        /// Only sessions waiting on you.
        #[arg(long)]
        waiting: bool,
        #[arg(long)]
        json: bool,
    },
    /// Token usage.
    Usage {
        #[arg(long, default_value = "7d")]
        since: String,
        #[arg(long, default_value = "project")]
        by: String,
        #[arg(long)]
        json: bool,
    },
    /// Known profiles and their sign-in.
    Profiles {
        #[arg(long)]
        json: bool,
        #[arg(long)]
        show_email: bool,
    },
    /// Read everything once and update the local database.
    Sync {
        #[arg(long)]
        probe: bool,
        #[arg(long)]
        json: bool,
    },
    /// Local HTTP API on 127.0.0.1 (bearer token required).
    Serve {
        #[arg(long, default_value_t = 7878)]
        port: u16,
    },
    /// MCP server on stdio (read-only tools).
    Mcp,
}

pub fn registry() -> Registry {
    let mut r = Registry::new();
    r.register(Arc::new(fleet_claude::ClaudeCode::new()));
    r
}

/// Run a sync and return its report.
/// `activity`: also ingest transcripts (needed for usage; slow on big histories).
pub fn run_sync(store: &Store, mode: LimitMode, activity: bool) -> Result<SyncReport> {
    sync(&registry(), &Host::new(), store, mode, activity)
}

/// The status payload shared by CLI, API and MCP.
pub fn status_json(store: &Store, errors: &[String]) -> Result<Value> {
    Ok(json!({ "groups": store.quota_groups(Utc::now())?, "errors": errors }))
}

pub fn usage_json(store: &Store, since: &str, by: &str) -> Result<Value> {
    let since = Utc::now() - parse_since(since)?;
    let by: GroupBy = by.parse()?;
    Ok(serde_json::to_value(store.usage(Some(since), by)?)?)
}

pub fn sessions_json(store: &Store, all: bool, waiting: bool) -> Result<Value> {
    let mut s = store.sessions(!all)?;
    if waiting {
        s.retain(|s| s.status == fleet_core::SessionStatus::Waiting);
    }
    Ok(serde_json::to_value(s)?)
}

fn print_json(v: &Value) {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
}

fn run(cmd: Cmd) -> Result<u8> {
    let store = || Store::open_default();
    match cmd {
        Cmd::Status {
            probe,
            check,
            json,
            show_email,
        } => {
            let st = store()?;
            let report = run_sync(
                &st,
                if probe {
                    LimitMode::Probe
                } else {
                    LimitMode::Cached
                },
                false,
            )?;
            let groups = st.quota_groups(Utc::now())?;
            if json {
                print_json(&json!({ "groups": groups, "errors": report.errors }));
            } else {
                print!("{}", render::status(&groups, show_email));
            }
            Ok(if check {
                render::check_code(&groups)
            } else {
                0
            })
        }
        Cmd::Sessions { all, waiting, json } => {
            let st = store()?;
            run_sync(&st, LimitMode::Cached, false)?;
            let v = sessions_json(&st, all, waiting)?;
            if json {
                print_json(&v);
            } else {
                print!(
                    "{}",
                    render::sessions(
                        &serde_json::from_value::<Vec<fleet_core::Session>>(v)?,
                        Utc::now()
                    )
                );
            }
            Ok(0)
        }
        Cmd::Usage { since, by, json } => {
            let st = store()?;
            run_sync(&st, LimitMode::Cached, true)?;
            let v = usage_json(&st, &since, &by)?;
            if json {
                print_json(&v);
            } else {
                print!(
                    "{}",
                    render::usage(
                        &serde_json::from_value::<Vec<fleet_core::store::UsageRow>>(v)?,
                        &by
                    )
                );
            }
            Ok(0)
        }
        Cmd::Profiles { json, show_email } => {
            let st = store()?;
            run_sync(&st, LimitMode::Cached, false)?;
            let p = st.profiles()?;
            if json {
                print_json(&serde_json::to_value(&p)?);
            } else {
                print!("{}", render::profiles(&p, show_email));
            }
            Ok(0)
        }
        Cmd::Sync { probe, json } => {
            let r = run_sync(
                &store()?,
                if probe {
                    LimitMode::Probe
                } else {
                    LimitMode::Cached
                },
                true,
            )?;
            if json {
                print_json(&serde_json::to_value(&r)?);
            } else {
                println!(
                    "synced {} profiles, {} new events, {} probed, {} errors",
                    r.profiles,
                    r.new_events,
                    r.probed.len(),
                    r.errors.len()
                );
            }
            Ok(0)
        }
        Cmd::Serve { port } => {
            let rt = tokio::runtime::Runtime::new()?;
            rt.block_on(serve::run(port))?;
            Ok(0)
        }
        Cmd::Mcp => {
            mcp::run_stdio()?;
            Ok(0)
        }
    }
}

fn main() -> ExitCode {
    match run(Cli::parse().cmd) {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("fleet: {e:#}");
            ExitCode::from(30)
        }
    }
}
