# Fleet (working name)

A local-first, open-source hub for coding-agent usage. It shows each of your **accounts'** usage limits, the sessions running on your machine and the tokens they use, and exposes them through a CLI, a localhost API and an MCP server, so status bars, dashboards and agents can ask "which account has room left?".

Claude Code is the first supported agent. The kernel is agent-agnostic, and other agents plug in as adapters. Design and research: [docs/RESEARCH.md](docs/RESEARCH.md).

> Not affiliated with or endorsed by Anthropic. Fleet never reads, stores or forwards login credentials, never proxies model traffic, and never switches accounts on its own.

## Accounts, not folders

People run several accounts in many ways: one config folder per account, signing a folder in to another account when a limit hits, tools that swap credentials, shared folders, conversations moved between accounts, Claude Code pointed at other vendors. Fleet works with all of them because it tracks **accounts**:

- Limits, usage and cost belong to an account (and its organization), never to a folder.
- Each config folder ("home") has a **login history**. When it's signed in to another account, Fleet records the change; it never rewrites the past.
- Each request is credited to the account that served it, from Claude Code's own records in the transcript, then from the home's login history. If neither is known, it's shown as unknown rather than guessed.
- A conversation copied between homes is counted once.

## Install

```sh
cargo install --path crates/fleet-cli
```

## Use

```sh
fleet status             # each account's limits, and where it's signed in
fleet status --probe     # refresh via `claude -p /usage` (no model call), at most every 15 min per account
fleet status --check     # exit 0 ok, 10 ≥80 %, 11 ≥100 %, 20 no data, 30 error

fleet homes              # config homes Fleet follows or found; current login; accounts seen
fleet homes adopt --all  # follow every home it found (it only follows your default home on its own)
fleet homes history <home>

fleet accounts                       # accounts, with labels
fleet accounts label <account> work  # name an account
fleet account add personal           # new home + Claude Code's own login; Fleet never sees the token

fleet run work -- --model sonnet     # start claude signed in as "work"
fleet pick                           # which account to use next, and why (never switches by itself)
fleet accounts policy personal ask   # pick may suggest it only with "ask first" (or: never, ok)
fleet continue <session> --as personal   # resume a conversation under another account or in another home (asks first)
fleet continue <session> --as personal --fresh   # start over there with a short brief instead of re-sending the history

fleet run ess                        # start Claude Code in a home (or as an account)
fleet homes login ess                # sign in or switch account in a home (the agent's own login)
fleet sessions --waiting             # sessions waiting on you
fleet sessions --recent              # recent conversations, running or ended, with titles and ids to continue
fleet sessions --limited             # sessions stopped by a usage limit, with when it resets
fleet usage --since 7d --by account  # or home | project | model | day | session | provider
fleet serve                          # http://127.0.0.1:7878/v1/{status,accounts,homes,sessions,usage}
fleet mcp                            # stdio MCP server (read-only)
```

Every listing accepts `--json`. The first `fleet usage` reads all transcripts and can take a while; later runs read only what was appended.

### Homes Fleet looks for

Fleet follows the agent's default home on its own and **proposes** others for you to confirm: `~/.claude-*`, cloak profiles, claudenv accounts, `~/.config/claude`, folders in `FLEET_CLAUDE_DIRS`, homes you add with `fleet homes add`, and homes created by `fleet account add`. No single naming habit is assumed.

### Continuing on another account

`fleet continue` copies the conversation's transcript into a home signed in to the other account (never overwriting) and runs `claude --resume` there, from the conversation's own directory, with the model, effort and permission mode it last used (pass your own after `--` to change them; a mode that skips permission checks is never carried over). `--as` takes an account or a home. The menu bar panel offers the same as **Continue as…** on each session. Before it runs, it tells you how big the conversation is (a new account has none of it cached, so every reply re-sends all of it) and suggests `--fresh` above 150k tokens. `--fresh` opens a new conversation whose first message is a brief built from the transcript and the repository, without calling a model: the original request, the latest one, recent commits, uncommitted files, the agent's last messages, the step that was cut off, and the old transcript's path (`--print-brief` shows it). It refuses to continue a session that is still running (`--force` overrides), warns when the other account is in a different organization, and `--prompt` gives the agent a first message. `--yes` skips only Fleet's question: Claude Code asks its own when it opens another account's conversation. It tells you the cost first: the new account can't reuse the old one's prompt cache, so the first reply re-reads the whole conversation. It only ever runs when you ask. Check your plan's terms before using several accounts.

### Use from Claude Code (MCP)

```sh
claude mcp add fleet -- fleet mcp
```

## How it works

```
adapters (one per agent) ──► Host (capability broker: refuses credential files and settings.json,
          │                        enforces each adapter's declared reads, writes and programs)
          ▼
sync ──► append-only event log + login timelines (SQLite) ──► projections ──► CLI · HTTP API · MCP
```

- `crates/fleet-core`: domain model, adapter trait, Host, store, sync. Knows nothing about any specific agent.
- `crates/fleet-claude`: the Claude Code adapter.
- `crates/fleet-cli`: the `fleet` binary.

## Licence

Apache-2.0
