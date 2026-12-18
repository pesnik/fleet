# Fleet (working name)

A local-first, open-source hub for coding-agent usage. It shows the usage limits, live sessions and token use of every agent profile on your machine, and exposes them through a CLI, a localhost API and an MCP server so other tools (status bars, dashboards, agents themselves) can ask "which profile has room left?".

Claude Code is the first supported agent; the kernel is agent-agnostic and other agents plug in as adapters. Design and rationale: [docs/RESEARCH.md](docs/RESEARCH.md).

> Not affiliated with or endorsed by Anthropic. Fleet never reads, stores or forwards login credentials, never proxies model traffic and never switches accounts for you.

## Install

```sh
cargo install --path crates/fleet-cli
```

## Use

```sh
fleet status            # limits per quota group, from what's already on disk
fleet status --probe    # refresh: runs `claude -p /usage` once per group (no model call, no transcript), at most every 15 min
fleet status --check    # exit 0 ok, 10 ≥80 %, 11 ≥100 %, 20 no data, 30 error
fleet sessions          # live agent sessions (--waiting: those waiting on you)
fleet usage --since 7d --by project   # tokens by project|model|day|profile|session
fleet profiles
fleet serve             # http://127.0.0.1:7878/v1/{status,sessions,usage,profiles}, bearer token in the data dir
fleet mcp               # stdio MCP server: fleet_status, fleet_sessions, fleet_usage
```

Every command accepts `--json`. The first `fleet usage` reads all transcripts and can take a while; later runs read only what was appended.

### Profiles

The Claude Code adapter finds `~/.claude` (default) and every `~/.claude-*` directory with its own `.claude.json`, which is how people run several accounts with `CLAUDE_CONFIG_DIR`. Add other locations with `FLEET_CLAUDE_DIRS=dir1:dir2`. Profiles signed in to the same account and organization share limits, so Fleet groups them and shows each group once.

### Use from Claude Code (MCP)

```sh
claude mcp add fleet -- fleet mcp
```

## How it works

```
adapters (one per agent) ──► Host (capability broker: refuses credential files, enforces each adapter's manifest)
          │
          ▼
sync ──► append-only event log (SQLite) ──► projections ──► CLI · HTTP API · MCP
```

- `crates/fleet-core`: domain model, adapter trait, Host, event store, sync. Knows nothing about any specific agent.
- `crates/fleet-claude`: the Claude Code adapter.
- `crates/fleet-cli`: the `fleet` binary.

## Licence

Apache-2.0
