<p align="center"><img src="docs/brand/icon.svg" width="96" alt=""></p>

<h1 align="center">Fleet</h1>

Run many coding agents without losing track of them. Fleet is a local-first, open-source tool that shows, for all your computers in one place:

- **what needs you:** sessions that ask something, stopped at a limit, or can go on again
- **how much room each account has left,** and which one to use next
- **your work by project,** whatever agent, account or computer it runs on

It also does the carrying: start work where there is room, go on with a conversation under another account or on another computer, and hand a long one over to a fresh session. Use it from the [menu bar](#the-menu-bar-app), a [panel in the Herdr app](#the-panel-in-the-herdr-app), the command line, or let [your agents](#with-agents) use it. Status bars, dashboards and other tools can ask it through a localhost API and an MCP server.

Supported agents: **Claude Code** (everything below), **Codex** (its homes, recent sessions, token usage, account and limits), **Grok Build** (its homes, running sessions, token usage, account and monthly limit) and **OpenCode** (recent sessions and token usage by provider; it reports no plan limits). The kernel is agent-agnostic, and other agents plug in as adapters. Design and research: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), [docs/MACHINES.md](docs/MACHINES.md) and [docs/RESEARCH.md](docs/RESEARCH.md). Look and feel: [docs/design.md](docs/design.md).

> Not affiliated with or endorsed by Anthropic. Fleet never reads, stores or forwards login credentials, never proxies model traffic, and never switches accounts on its own.

## Accounts, not folders

People run several accounts in many ways: one config folder per account, signing a folder in to another account when a limit hits, tools that swap credentials, shared folders, conversations moved between accounts, Claude Code pointed at other vendors. Fleet works with all of them because it tracks **accounts**:

- Limits, usage and cost belong to an account (and its organization), never to a folder.
- Each config folder ("home") has a **login history**. When it's signed in to another account, Fleet records the change; it never rewrites the past.
- A sign-in or sign-out shows up within a minute while the menu bar app runs (unless its refresh is set to never), or at once with `fleet status --refresh`. Each agent's adapter names the file where that agent keeps its sign-in; Fleet only sees that the file appeared, changed or went away, never what's in it, and then asks the agent who is signed in. Where there is no such file (Claude Code on macOS keeps its sign-in in the Keychain), Fleet asks again every few minutes.
- Each request is credited to the account that served it, from Claude Code's own records in the transcript, then from the home's login history. If neither is known, it's shown as unknown rather than guessed.
- A conversation copied between homes is counted once.

## Install

```sh
brew install pesnik/tap/fleet                 # macOS, Linux
curl -LsSf https://github.com/pesnik/fleet/releases/latest/download/fleet-installer.sh | sh
powershell -c "irm https://github.com/pesnik/fleet/releases/latest/download/fleet-installer.ps1 | iex"
```

The menu bar app is a separate package: `brew install pesnik/tap/fleet-tray` (or `fleet-tray-installer.sh`). From source: `cargo install --path crates/fleet-cli` (and `crates/fleet-tray`).

Then:

```sh
fleet setup
```

It shows each change and asks first: follow the config homes it found, teach the agents you use about Fleet, turn on tab completion in your shell, and with `--tray` start the menu bar app at login. `fleet setup --plan` prints the changes as JSON without making them; `fleet setup --undo` reverses them. It never edits your repositories.

## The menu bar app

Start it with `fleet-tray`. On macOS and Linux, `fleet autostart on` or **Settings → Open
at login** also starts it whenever you log in, in the background and as your own user: no
sudo, no system service.

- **Work:** what needs you first, then every session by project. **Show** takes you to
  the session's own window, tab or pane; a session can continue under another account or
  on another computer.
- **Accounts:** the limits of each, when they reset, and which computers use them.
- **Machines:** this computer and the others: how busy each is and who is signed in.
- **Usage:** the tokens your agents used on this computer.
- **New work:** say what and on which project; Fleet suggests the computer, folder and
  account, with the reasons.

### The pet

A small cat that lives on your desktop and tells you, at the edge of your eye, how your
agents are doing. It is off until you turn it on in **Settings → Pet**, and it replaces
Fleet's notifications.

| When | It |
|---|---|
| a session asks you something | raises a paw, and meows if its voice is on; the bubble says which one |
| nobody answers | paws at your screen after 3, 10 and 30 minutes, then leaves you a number |
| work stops at a limit | yawns and flops over; the bubble has the way out |
| a limit is over, or work is done | hops |
| you answered | blinks slowly, which is a cat's thank you |

- **Kittens** beside it are your sessions: a green collar works, orange waits for you, red
  has stopped. Click one to see what it is about.
- **Its voice** is off until you choose *Needs you* or *Chatty*. It is silent in a quiet
  hour and, on a Mac, while a microphone is in use. The sounds are recordings of
  [real cats](crates/fleet-tray/src/pet/sounds/README.md) in the public domain.
- **Its world.** Now and then something comes onto the screen by itself and goes again: steps
  out of the wall, a cardboard box, a butterfly or a moth, a patch of sun, a wind-up mouse, a
  little bird. Nobody tells it what to do with them; it climbs, hides, pounces or basks if it
  feels like it.
- **Zoomies.** Right-click it, then *Play Zoomies*: a running game for points, where it jumps
  when you press Space, over cucumbers, boxes, a robot vacuum and birds.
- Stroke it, throw it, tease it with the pointer. It comes in calico, ginger, grey, black
  and Persian, and grows its own temperament. With a [brain](docs/ARCHITECTURE.md#12-the-brain)
  you can also talk to it.

## The panel in the Herdr app

[Fleet Accounts](https://github.com/pesnik/fleet-herdr) puts Fleet beside your terminals in the
[Herdr desktop app](https://herdr.dev): which agents need you, how much of its limits each
account has used, and how busy your machines are. Click an agent to go to its terminal. Start
work from it, or go on with a conversation: that opens a tab with the ordinary `fleet` command.

[![The panel at the right of a Herdr window: who needs you, each account's limits and sessions, and four machines](https://raw.githubusercontent.com/pesnik/fleet-herdr/main/preview.png)](https://github.com/pesnik/fleet-herdr)

The names and numbers in the picture are made up. To add the panel, give this line to an agent:

```
Read ~/.config/herdr-app/AGENTS.md, then add this mod: https://github.com/pesnik/fleet-herdr
```

It has its own repository, with the steps by hand too. So far it has been tried on macOS only.

## Use

```sh
fleet status             # each account's limits, and where it's signed in
fleet status --refresh   # ask each agent for fresh numbers (its own /usage, no model call); --max-age sets how old is too old
fleet completions        # tab completion for zsh, bash or fish: accounts with their room, folders, sessions by title
fleet status --check     # exit 0 ok, 10 ≥80 %, 11 ≥100 %, 20 no data, 30 error

fleet homes              # config homes Fleet follows or found; current login; accounts seen; why, if Fleet can't tell who is signed in
fleet homes adopt --all  # follow every home it found (it only follows your default home on its own)
fleet homes unfollow <home>  # stop reading a home (nothing in it changes); `follow` undoes it
fleet homes history <home>

fleet accounts                       # accounts, with labels
fleet accounts label <account> work  # name an account, also on your other machines where it is signed in (--here: only on this one)
fleet accounts forget <account>      # an old sign-in, signed in nowhere: leave it out of every list (back if it signs in again)
fleet account add personal           # new home + Claude Code's own login; Fleet never sees the token
fleet account add work --agent codex # a second Codex login, in its own CODEX_HOME
fleet account add work --agent grok  # the same for Grok Build
fleet homes login opencode           # OpenCode's own provider sign-in (many providers, one home)
fleet usage --agent opencode --by provider

fleet run work -- --model sonnet     # start claude signed in as "work"
fleet stuck                          # what needs you: waiting, stopped at a limit, or free to go on; with the best step
fleet brain add                      # optional: a model to talk with. Say where (your server, OpenRouter, Ollama, ...); Fleet finds a good one
fleet ask "what needs me?"           # ask in your own words; or click the pet and type
fleet ask --show "what needs me?"    # everything that would be sent, without sending it
fleet pick                           # which account to use next, and why (never switches by itself)
fleet where                          # where to start work on this project: computer, folder and account, and why
fleet projects                       # your agents' work by project, on every computer
fleet move <session> --to build      # go on with a conversation on another computer, with its project (--to here: back)
fleet accounts mine work             # you alone run its organization: no warnings about admins (--all for every account)
fleet accounts policy personal ask   # pick may suggest it only with "ask first" (or: never, ok)
fleet here                           # in a session: which one it is, how large it has grown, and whether to go on
fleet handoff                        # go on in a new session, with notes the agent writes now (says what to write)
fleet continue <session>             # open a conversation that ended again, where it was
fleet continue <session> --as personal   # resume a conversation under another account or in another home (asks first)
fleet continue <session> --as personal --fresh   # start over there with a short brief instead of re-sending the history

fleet run .claude-work               # or name a folder: start there, as whoever is signed in
fleet homes login .claude-work                # sign in or switch account in a home (the agent's own login)
fleet sessions --waiting             # sessions waiting on you
fleet sessions --recent              # recent conversations, running or ended, with titles and ids to continue
fleet sessions --recent --anywhere   # … on your other machines too (asks them now)
fleet sessions --limited             # sessions stopped by a usage limit, with when it resets
fleet usage --since 7d --by account  # or home | project | model | day | session | provider
fleet serve                          # http://127.0.0.1:7878/v1/{status,accounts,homes,sessions,usage}
fleet mcp                            # stdio MCP server (read-only)
fleet watch --json                   # a stream of changes, for orchestrators
fleet setup                          # wire Fleet into your agents (asks first; --undo)
fleet setup --renew                  # after an upgrade: update what your agents know about Fleet
fleet autostart on                   # start the menu bar app at login (off to stop)
```

Every listing accepts `--json`. The first `fleet usage` reads all transcripts and can take a while; later runs read only what was appended.

### Homes Fleet looks for

Fleet follows the agent's default home on its own and **proposes** others for you to confirm: `~/.claude-*`, cloak profiles, claudenv accounts, `~/.config/claude`, folders in `FLEET_CLAUDE_DIRS`, homes you add with `fleet homes add`, and homes created by `fleet account add`. No single naming habit is assumed.

### Names

Accounts and folders are different things: signing in again in a folder changes its account, so `~/.claude-work` may not be "work" any more.

- **A name means an account.** `work` is the account you labelled "work", wherever it is signed in. Without a label Fleet calls it by its organization and the start of its id, such as "Acme · 1f3c".
- **It is the same on your other machines.** Name an account here, in the menu bar panel or with `fleet accounts label`, and each machine where it is signed in calls it that too. Fleet says which ones took the name, and why another didn't; give the name again to try again. `--here` keeps it on this computer.
- **A folder goes by its real name** (`.claude-work`) or path. The short form (`work`) also works while no account has that name.
- Every name Fleet shows works in its commands. Scripts should use the account key in `--json` output, which never changes.

`fleet run` and `fleet continue` say so when the account is at its limit, and which one has room. When an account is signed in nowhere, `fleet run` says where it was last signed in and the one command that fixes it: `fleet homes login <home>` to sign in there again, or `fleet account add <label>` when another account holds that home now.

### Continuing on another account

`fleet continue` copies the conversation's transcript into a home signed in to the other account (never overwriting) and runs `claude --resume` there, from the conversation's own directory, with the model, effort and permission mode it last used (pass your own after `--` to change them; a mode that skips permission checks is never carried over). `--as` takes an account, or a folder (see Names). The menu bar panel offers the same as **Continue as…** on each session. Before it runs, it tells you how big the conversation is (a new account has none of it cached, so every reply re-sends all of it) and suggests `--fresh` above 150k tokens. `--fresh` opens a new conversation whose first message is a brief built from the transcript and the repository, without calling a model: the original request, the latest one, recent commits, uncommitted files, the agent's last messages, the step that was cut off, and the old transcript's path (`--print-brief` shows it). It refuses to continue a session that is still running (`--force` overrides), warns when other people run the other account's organization (it asks you once, and remembers), and `--prompt` gives the agent a first message. `--yes` skips only Fleet's question: Claude Code asks its own when it opens another account's conversation. It tells you the cost first: the new account can't reuse the old one's prompt cache, so the first reply re-reads the whole conversation. It only ever runs when you ask. Check your plan's terms before using several accounts.

## With agents

Agents use Fleet through its CLI, which costs no context until they need it. Reads take `--json`, errors go to stderr with a non-zero exit, and nothing waits for a yes when no terminal is attached.

- **Skill.** [`plugins/fleet/skills/fleet/SKILL.md`](plugins/fleet/skills/fleet/SKILL.md) follows the [Agent Skills](https://agentskills.io) format, so Claude Code, Codex, Gemini CLI, OpenCode, Cursor and others can read it. It tells an agent when to reach for Fleet and its rules: which agents and accounts there are, how to give new work to another agent; recommend, never switch accounts on its own, and ask before moving work to another organization. `fleet setup` adds it for every agent you use: once in `~/.agents/skills`, which Codex, Grok Build and OpenCode all read, and through its own plugin for Claude Code. For any other agent that reads skills: `fleet setup --print skill`, or `npx skills add pesnik/fleet -g`.
- **Claude Code plugin.** It bundles the skill and two hooks, both silent unless there is something to say. **SessionStart** adds one line of context when the session's account is at 80% or more of a limit, or a large resumed conversation's cache has gone cold, and names the account with room. It also says when the skill is from an earlier Fleet, so that the agent reads the current one and you run `fleet setup --renew`, which updates what is there and adds nothing. In the Herdr app it tells the agent which terminal it is in and how to start a worker there, again after a compaction: the `herdr` command belongs to the other Herdr and would say that nothing runs. **StopFailure** sends a desktop notification when a turn stops at a usage limit, with the command that moves the work. `fleet setup` installs it from a copy matching your `fleet`; to install from GitHub instead, run `/plugin marketplace add pesnik/fleet`, then `/plugin install fleet@fleet`.
- **AGENTS.md / CLAUDE.md.** For a manager agent that runs workers, `fleet setup --print agents-md` prints a short block to paste: pick an account, move a stopped worker, follow `fleet watch`.
- **Orchestrators.** These commands give orchestrators what they need:
  - `fleet pick --json` says which accounts have room, for every agent; `--agent <id>` narrows it to one.
  - `fleet run <account> --plan` and `fleet continue <session> --as <account> --fresh --plan` prepare a start without running it. They print `argv`, `env`, `cwd` and a `shell` line, so the orchestrator can start the agent in its own pane.
  - `fleet watch --json` streams events: a session that stopped at a limit or is waiting, a login change, an account crossing 80% or 100%.
- **MCP**, for clients without a shell: `claude mcp add fleet -- fleet mcp`. It offers 7 small read-only tools.

Fleet is the capacity layer, not the orchestrator: it says which account has room, what has stopped, and how to move it, and your tools or you decide.

### Long conversations

Every reply sends the whole conversation along, and agents miss more in long ones.
`fleet here` tells an agent (or you, in its shell) which session it is in, how large
that is, which terminal it runs in, how often it was summarized, how much room its account has, and whether to
hand over. It goes by the process that asks, so it is right when ten sessions share
a folder.

`fleet handoff` moves the work to a new session. The agent writes short notes while
it still knows: the goal, what changed, what was checked, what is uncertain, what is
next. Fleet adds the state of the repository and opens the new session in a new tab,
or prints the command where there are no tabs. Nothing is handed over by itself.

### Where new tabs open

`fleet handoff` and `fleet run <account> --detach -- "<task>"` open a tab without taking
you away from the one you are in:

| You are in | The new tab |
|---|---|
| [herdr](https://herdr.dev) in a terminal, or tmux | is there |
| the Herdr app | is there, in the same space. If its window is closed, you find it when you open it again |
| none of them | is in the Herdr app if its window is open. Otherwise `--detach` uses tmux |

So several of them can be open: what you start in one stays in that one. The menu bar app
opens its terminals in the Herdr app too while that is open, else in Terminal.

`fleet show <session>` opens any running session in the terminal you are in, also one that
runs in another of them or on another machine; both show the same screen then. Where it
runs already, it turns to its tab.

## Other machines

If you also work on a server or a second computer you reach with ssh, Fleet can show
its accounts, limits and sessions next to this computer's, and start work there.
It uses your own ssh and keeps no password or key. If Fleet isn't installed there, it
offers to put it in your home folder, without sudo.

```sh
fleet machines add build                      # a name from your ssh config, or --ssh user@host
fleet account add claude:work claude:personal codex:work-codex --on build   # one sign-in after another; needs no browser there
fleet run work --on build --in ~/shop         # start an agent there; it goes on if you disconnect
fleet run work --on build --in ~/shop --detach -- "fix the failing tests"   # in the background
fleet show <session>                          # open a running session's screen here (--print reads it)
fleet status                                  # one list; --on build narrows it
```

In the menu bar app, **Machines** lists this computer and the others, **Work** shows all
sessions by project wherever they run, and **New work** suggests a computer, folder and
account for a task, with the reasons. Fleet knows a project by its git remotes, so
worktrees and copies on other machines count as one. Work runs in tmux there; if there is
no tmux, it stops when the connection does, and Fleet tells you. An agent that isn't
installed there is offered with its maker's own installer. `fleet machines install build`
updates Fleet there. A machine is asked once a minute while the menu bar app, `fleet watch` or `fleet stuck --follow` runs;
nothing of Fleet's stays running on it. If a plain shell there doesn't find Fleet, add
`--first '<line that sets it up>'` or `--fleet <path>`. When a machine doesn't answer,
Fleet says since when, instead of telling you that nothing needs you.

To go on with a conversation on another computer, use `fleet move <session> --to build`,
or **Continue elsewhere…** on a session in the app. `--to here` brings it back. Fleet finds
the project there or clones it from where it is pushed, copies the conversation and starts
the agent, which is told where the project is now. First it shows you what would stay
behind: files that aren't committed, commits that aren't pushed. The conversation can hold
secrets the agent has read, and that computer then has a copy. Only Claude Code can take a
whole conversation along; other agents start with a brief, as does `--fresh`. Fleet never
overwrites a copy that went on by itself. Both computers need Fleet 0.6.0 or newer.

## How it works

```
adapters (one per agent) ──► Host (capability broker: refuses credential files and settings.json,
          │                        enforces each adapter's declared reads, writes and programs,
          │                        and the sign-in files it watches: seen, never opened)
          ▼
sync ──► append-only event log + login timelines (SQLite) ──► projections ──► CLI · HTTP API · MCP
```

- `crates/fleet-core`: domain model, adapter trait, Host, store, sync. Knows nothing about any specific agent.
- `crates/fleet-claude`: the Claude Code adapter. On Linux and Windows it watches `.credentials.json` for sign-ins; on macOS the sign-in is in the Keychain, and Claude Code's state file names the account.
- `crates/fleet-brain`: the optional model Fleet talks with: any server that speaks the OpenAI protocol. Off until you add one, and the only part of Fleet that talks to a model. Keys are kept in the macOS Keychain (elsewhere in a file only you can read), or read from a variable or command you name.
- `crates/fleet-codex`: the Codex adapter. It reads the session logs in `~/.codex` (or `CODEX_HOME`; more homes with `FLEET_CODEX_DIRS`), never `auth.json` or `config.toml` (it watches `auth.json`, so a sign-in is noticed at once), and on refresh asks `codex app-server` for the account and its limits. Each request is credited to the account its log names; requests Codex sent to another provider (a router, a local model) are kept apart.
- `crates/fleet-grok`: the Grok Build adapter. It reads `~/.grok` (or `GROK_HOME`; more homes with `FLEET_GROK_DIRS`), and on refresh asks `grok whoami` and `grok usage --json`, always in a pseudo-terminal: without one, Grok takes them as a prompt. It watches `auth.json` for sign-ins, never opening it.
- `crates/fleet-opencode`: the OpenCode adapter. It reads `opencode.db` in `~/.local/share/opencode` (or `$XDG_DATA_HOME/opencode`). OpenCode keeps its API keys in that same file, so SQLite is told to refuse every table but the four with sessions and messages, and only counts, ids and names are read from those. It runs nothing.
- `crates/fleet-cli`: the `fleet` binary.
- `crates/fleet-tray`: the menu bar app and the pet.
- `plugins/fleet`: the Claude Code plugin (skill and hooks); `.claude-plugin/marketplace.json` makes this repository its marketplace.

## Licence

Apache-2.0
