# The broker

**Status: a proposal (23 December 2026). Nothing here is built.** It extends
[`ARCHITECTURE.md`](ARCHITECTURE.md) and [`MACHINES.md`](MACHINES.md). Its link replaces
step 3 of MACHINES.md (`fleet report --follow`): the connection that brings news also
carries messages.

## 0. Why agents type ssh

A lead Claude Code session on a laptop ran three workers on a server behind a jump host,
each in a worktree of one repository. To reach them it wrote its own script and piped it
through two hops of ssh. The script typed into their tmux panes and printed their screens.
All three sat at Claude Code's first-run notes, then at "Trust this repository?". The lead
left that question alone, rightly, because it is the owner's. Nobody told the owner, so
the work waited.

Fleet's skill says "Fleet does the ssh: don't open connections yourself". The agent broke
that rule because Fleet left it no other way:

| The agent needed | Fleet had | So the agent |
|---|---|---|
| To put a message into a running session | `fleet show --print`, which only reads | typed with `tmux send-keys` |
| To know that a session is stuck before it has started | nothing: Fleet sees a session once it runs | read the screens |
| Many small steps on three sessions | a new ssh connection per command, 2 s each through the jump host | sent one script for all three |
| A handle for what it started | a tmux name, chosen by whoever starts it | named the panes itself |
| To hear when a worker is done or asks something | nothing but asking again | asked again |
| To bring the owner a question that is theirs | "tell the person", in a chat the owner may not be reading | waited |

Every agent that drives others writes this script again, a little differently, and every
version can type into the wrong dialog.

Two days of real use show the same at a larger scale ([`FIELD-NOTES.md`](FIELD-NOTES.md)).
Manager sessions used Fleet to choose an account and start a worker: 244 calls. They sent
about 1,500 commands to herdr to brief and watch workers on the Mac, kept their own map of
workers in a file, and drove the ones on a server with ssh and tmux.

## 1. In short

**Yes: Fleet can be the go-between, and it should be more than a pipe for keystrokes.**
An agent says whom it wants to reach and what it wants to say. Fleet finds the session,
its machine and the best way in. Questions that only you may answer come to you.

1. **Talk to the work, not to a process.** An address is a session, a thread, "whoever
   started me", or you. Fleet resolves it, also after the work moved to another account
   or machine.
2. **Use the agent's own door.** Codex and OpenCode now run every session through a
   shared server on the machine, so Fleet can join a session you use as one more client.
   Claude Code has hooks, background sessions and its own messaging. Fleet types into a
   screen only where there is no door, through one tested part of Fleet and never through
   a script an agent wrote.
3. **What is yours comes to you, once.** Trusting a folder, allowing a command, signing
   in, moving to another account: each is a question with an owner. Fleet brings it to the
   pet, the menu bar or your terminal, one card per cause. Your "always" becomes the
   agent's own rule, so it doesn't ask again.
4. **One connection per machine, open while Fleet here runs.** News within a second instead
   of once a minute. Messages wait while a machine is out of reach. An action takes 0.1 s
   instead of 2.
5. **Safe because it sees the whole conversation.** Every message says who sent it and on
   whose behalf. No message carries more rights than its sender has. Conversations between
   agents get a budget, since Fleet knows what they cost.

**Where it stops:** Fleet carries, addresses, records and guards. It doesn't plan, split
or hand out work. The lead agent or an orchestrator does that, through Fleet
(ARCHITECTURE.md §1).

## 2. What we found

We read the agents' current documentation, Codex's source, and the projects listed below
in December 2026. We ran Claude Code 2.1.357 and none of the other programs.

### What the agents let another program do

| | Claude Code 2.1 | Codex 0.180 | OpenCode 2.6 | Grok Build 2.0 |
|---|---|---|---|---|
| Know what a session waits for | `claude agents --json`: `status`, and `waitingFor` (permission prompt, input needed, dialog open…). Hooks: `PermissionRequest` with the tool and its input, `Notification` with its type | App server: a thread's status says `waitingOnApproval` or `waitingOnUserInput`, and every step is an event | Server: `permission.asked`, `form.created`, `session.idle`, and a log per session that can be read from a cursor | Hooks: `Notification`, `Stop` |
| Put a message in | Its own messaging, between its sessions on one machine; a channel (preview); the `Stop` hook at the end of a turn | App server: `turn/start`, or `turn/steer` into a running turn; `codex queue` | Server: `POST …/prompt`, queued, with an id that makes a retry harmless; `opencode api` from the shell | Only the screen |
| Answer a permission | A channel's permission relay; the `PermissionRequest` hook | App server: an approval goes to every client, and the first answer wins | Server: `…/permission/{id}/reply` with once, always or reject | Only the screen |
| End a turn | Only the screen | `turn/interrupt` | `…/interrupt` | Only the screen |
| Join a session a person uses | No. Background sessions: `claude attach` | Yes. Since 0.157 its terminal is a client of a shared app server on the machine, and `thread/resume` subscribes another | Yes. Its terminal, desktop and web apps are clients of one shared server per user | No. Its remote control goes through xAI to its phone app |
| Start without a screen | `claude --bg`; `claude -p` | `codex exec --remote`; ACP through `codex-acp` | its server; `opencode acp` (a server of its own) | `grok -p`; ACP: `grok agent stdio` |

Sources: [Claude Code](https://code.claude.com/docs/en/cross-session-messaging),
[Codex app server](https://learn.chatgpt.com/docs/app-server) and
[hooks](https://learn.chatgpt.com/docs/hooks),
[OpenCode server](https://opencode.ai/docs/server/),
[Grok Build hooks](https://docs.grok.com/build/features/hooks) and
[remote control](https://docs.grok.com/build/features/remote-control). For Codex we also
read its source: approvals going to every client, and `thread/resume` joining a running
thread, are in the code, not in the documentation.

Claude Code, in more detail:

- **[Cross-session messaging](https://code.claude.com/docs/en/cross-session-messaging)**
  (2.1.224 and later). Sessions on one machine message each other over a Unix socket of
  each session, never through Anthropic. A busy session reads a message between two tool
  calls; an idle one starts a turn. Between machines they go through Anthropic's servers
  over Remote Control, which needs a claude.ai sign-in and works within one account. The
  receiver sees the text marked as another session's, not its user's. A message can't
  approve a permission prompt. `crossSessionInbound` (accept, hold, refuse) lets the
  person decide what arrives.
- **[Channels](https://code.claude.com/docs/en/channels)** are MCP servers that push
  messages into a running session, and may relay permission prompts: the first answer
  wins, on the screen or through the channel. That covers tool approvals only, not trust.
  It is a research preview. A channel that is not on Anthropic's list needs
  `--dangerously-load-development-channels` and a confirmation when the session starts,
  or an admin's `allowedChannelPlugins`.
- **[Hooks](https://code.claude.com/docs/en/hooks)**: more than thirty events. A
  `PermissionRequest` answer can allow or deny, and can add a rule to the session's, the
  project's or the user's settings (`updatedPermissions`). A `Stop` hook can keep a turn
  going with a reason, or add context at its end. `asyncRewake` runs a hook in the
  background and wakes Claude with its output when it exits with 2.
- **[Background sessions](https://code.claude.com/docs/en/agent-view)**: `claude --bg`,
  `claude attach`, `claude logs`, `claude stop`, under a supervisor process. They need no
  terminal and survive sleep. A session in a folder nobody trusted needs one interactive
  start first.
- **[Headless](https://code.claude.com/docs/en/headless)**: `claude -p` runs a folder's
  hooks and `.mcp.json` servers without a trust question, even where nobody trusted it.

### What others built

Ten projects that reach agents, or programs on other machines, and what happened to them:

| Project | How it reaches agents | What happened | So |
|---|---|---|---|
| [Coder AgentAPI](https://github.com/coder/agentapi) | A terminal emulator around the agent. A screen that hasn't changed for 2 s counts as ready | No longer maintained. Its maker now runs the agent loop itself | A quiet screen isn't a state |
| [Omnara](https://pypi.org/project/omnara/1.7.0/), first version | Read the terminal for idle states and typed answers back | Gave up: "unfeasible to maintain with Claude Code's constant updates" | Screens change with every version |
| [Claude Squad](https://github.com/smtg-ai/claude-squad) | `--autoyes` presses Enter on prompts it recognizes | Also on "Do you trust the files in this folder?" | Never answer trust for the person |
| [Gas Town](https://github.com/steveyegge/gastown) | Mail in a database, read in by Claude Code's hooks. `gt nudge`: a careful `send-keys` (a lock, control characters removed, short pieces, Esc first, the pane compared afterwards) | Typing into a person's unfinished line and into running work are still open issues. It moved from reading screens to structured signals. Its author [said it](https://simonwillison.net/2026/Aug/4/steve-yegge/) "fell apart at the seams" with a newer model | Keep mail apart from waking an agent, and type only into an idle one |
| [MCP Agent Mail](https://github.com/Dicklesworthstone/mcp_agent_mail_rust) | Inboxes and threads over MCP; leases on files, with an expiry and a pre-commit check. Agents fetch their own mail | One machine, "not a distributed system". Waking an idle agent is left to tmux loops. Its first version broke on lock contention | A mailbox still needs a way to wake the agent; a lease needs an expiry |
| [agent-deck](https://github.com/asheshgoplani/agent-deck) | Hooks, else the screen. A guarded send that won't type into menus, dialogs or drafts, with keys and a result of `confirmed`, `unknown` or `failed`. It can post to Claude Code's socket instead of typing | Other machines over ssh, but a link from a worker to its parent can't cross machines | Say what happened to a send, honestly |
| [herdr](https://github.com/herdrdev/herdr-core) | A program that owns the terminals and serves an API, also over ssh's stdio. State only from an escape code that agents print: "no screen scraping" | Waits up to 60 s for a person's unfinished line, and won't type into a blocked program without `--force` | State from the agent, never from the look of the screen |
| [Happy](https://github.com/slopus/happy) | A program per machine connects out to a relay you can host yourself, encrypted end to end, paired by QR code. Approvals go through the Agent SDK's `canUseTool` and Codex's app server | To take a message from the phone, it ends the terminal session and resumes it through the SDK | One controller per session; approvals through a protocol |
| [VS Code Remote-SSH](https://code.visualstudio.com/docs/remote/ssh) | A server behind the tunnel. It acknowledges every 2 s, replays after a reconnect, and keeps the server for 3 h | A Claude Code question waiting there [vanished after a longer sleep](https://dev.to/jeromefromhk/the-question-that-disappeared-remote-claude-code-and-the-3-hour-trap-1d8c) | A question must outlive the connection |
| [Zed](https://zed.dev/docs/remote-development) remote development | One ssh master per project carries everything. The server must be the client's version | Zed dropped its earlier relay through its own servers | One connection, and versions compared at hello |

### What decides the design

| Finding | So |
|---|---|
| Claude Code carries messages between its own sessions on one machine, and between machines through Anthropic for one account | Fleet doesn't stand between two Claude Code sessions on one machine. It carries what that leaves out: other machines over your own ssh, other agents, other accounts. It reads Claude Code's own messages from the transcripts, so the record of a thread stays whole |
| A peer's message can't approve a prompt in Claude Code, and the person can hold or refuse peer messages | A message is never a way to approve anything. Fleet never types in, through the screen, what the agent's own setting held or refused |
| `claude -p` runs an untrusted folder's hooks without asking | Fleet never starts an agent headless in a folder nobody trusted |
| The permission relay of channels covers tool approvals only | Trust stays a screen answer, and it is yours |
| Keys sent to a pane answer whatever dialog is on top | Fleet types only into a screen it recognizes, reads it right before and after, and never takes raw keys from anyone |
| To the agent, text typed at its prompt is its user speaking | By default only you, and the session that started it, may be typed in |
| Tools that read screens for state gave up or moved to structured signals (AgentAPI, Omnara, Gas Town) | Doors first. The screen only for screens Fleet knows, tested against each version |
| A mailbox doesn't wake an agent, and typing into running work or a person's unfinished line is unsolved (Agent Mail, Gas Town) | Mail and waking are separate parts. Messages go in at the end of a turn, and never while you type |
| A question that lived in a connection vanished when the laptop slept (VS Code) | Questions and messages live in the database of the machine they are on; the link only carries them |
| A tool answers the trust question by itself (Claude Squad) | Fleet never does |
| Codex's and OpenCode's terminals are clients of a shared server on the machine; another client can join a session, and the first answer to an approval wins | For them Fleet is one more client, on that machine, through the agent's own socket or command. No screen, and no port of Fleet's |
| Codex's own desktop app reaches other machines by starting its app server over ssh | The link follows the agents' own pattern |
| Claude Code offers no way to join an interactive session, and Grok Build no way in for another program | For them Fleet learns from hooks, and types at the screen where it must |
| ACP gives one protocol for agents that a program starts itself, but defines only stdio, and doesn't join a person's session | ACP is the door for work Fleet starts without a screen, on any machine, over the link |
| Asking over a new ssh connection took 2 s through a jump host, over an open one 60 to 100 ms (MACHINES.md §2) | One link per machine, and commands ride on it |

## 3. Where it stops

| Job | Who does it |
|---|---|
| Plan the work, split it, decide who does what | the lead agent, an orchestrator, you |
| Carry a message to a session or a person, find where it is, say whether it arrived | **Fleet** |
| Bring a question to its owner and the answer back | **Fleet** |
| Say what a conversation between agents costs, and hold a runaway one | **Fleet** |
| Keep one writer per worktree | **Fleet**, with leases |
| Messages between Claude Code sessions on one machine | Claude Code; Fleet reads them into the record |
| Move code | git |
| Show a terminal and keep it running | tmux, herdr, the agent's own background mode |

## 4. Words

| Word | Meaning |
|---|---|
| **Message** | Text for a session or a person, with who sent it, on whose behalf, and in which thread |
| **Question** | A message that waits for one answer, from given choices. It has an **owner**: you, or the session that started the one asking |
| **Address** | Whom a message is for (§6) |
| **Door** | A way the agent itself offers to learn what a session does, or to put something into it: hooks, its messaging, a channel, an app server |
| **Screen** | The last way in: reading and typing into the agent's terminal in tmux |
| **Link** | One ssh connection from this computer to a machine, kept open while Fleet here runs |
| **Inbox, outbox** | Where messages wait: for a busy session, or for a machine out of reach |
| **Wire** | The record of a thread's messages and questions, across agents and machines |
| **Lease** | A session's claim to be the one that writes in a folder |
| **Budget** | What a conversation between agents may use: tokens, turns, time |

## 5. Parts

```
 this computer                                       build
┌─────────────────────────────────────────┐        ┌─────────────────────────────────────┐
│ you: pet · menu bar · terminal          │        │ Claude Code    Codex     OpenCode   │
│     ▲ questions          │ answers      │        │   ▲ hooks,     ▲ app     ▲ its      │
│     │                    ▼              │        │   │ screen     │ server  │ server   │
│ ┌───┴────────────────────────────────┐  │  link  │ ┌─┴────────────┴─────────┴───────┐  │
│ │ Fleet: addresses · rules · wire ·  │◀═╪════════╪═▶ Fleet there: doors · screens · │  │
│ │ outbox · budgets · leases          │  │ (ssh)  │ │ inbox · its own events         │  │
│ └───┬────────────────────────────────┘  │        │ └────────────────────────────────┘  │
│     │ CLI · MCP · hooks                 │        └─────────────────────────────────────┘
│     ▼                                   │
│ agents on this computer                 │
└─────────────────────────────────────────┘
```

**Nothing new stays running.** A message goes in through whoever is there when it can go
in:

- the sender's own `fleet send`, when the receiver is on the same machine and a door
  takes it now;
- the receiving session's own hook, at the end of its turn, if it was busy;
- Fleet at the other end of the link, while Fleet runs on this computer.

On this computer the loop runs already: the menu bar app, or `fleet watch`
(ARCHITECTURE.md §6). On another machine Fleet runs only while the link is open, and the
agents' hooks write into its database meanwhile.

### The link

Today Fleet opens a new ssh connection for each report and each command. The link is
one connection per machine, opened by the loop here, with `fleet link --serve` at the
other end. Both speak lines of JSON:

```
→ hello   {"proto": 1, "since": 4812}
← hello   {"machine": "7f3a…", "fleet": "0.9.0", "doors": {…}}
← event   {"seq": 4813, "kind": "waiting", "session": "a3f2", "for": "permission",
           "tool": "Bash", "input": "cargo test"}
→ answer  {"question": "q-19", "choice": "allow", "by": "you", "from": "menu bar"}
→ send    {"id": "m-82", "key": "…", "to": "a3f2", "from": "lead@this", "thread": "sandbox",
           "text": "…"}
← ack     {"id": "m-82", "state": "delivered", "door": "stop-hook"}
↔ ping    every 10 s; either end closes after 30 s of silence
```

- **It resumes.** Each machine numbers its own events. After sleep or a dropped
  connection the link asks for everything after the last number it has. Nothing has to
  be merged, since each machine is the only writer of its own events.
- **Commands ride on it.** Reading a screen, sending, answering and starting go through
  the link as requests, through a jump host too. What needs a terminal of its own, such as
  attaching to a session or signing in, opens its own connection as today; where Fleet
  keeps the ssh master (`ControlPath` in a folder of its own, mode 0700), that takes 60 to
  100 ms instead of 2 s.
- **It is the report too.** While a link is up, news comes as events instead of once a
  minute. A Fleet there too old for links is asked as today.
- **Same rules as today:** your own ssh and keys, no open port, `BatchMode`, and the
  options of MACHINES.md §5. The end there stops 0.6 s after its input closes (measured,
  MACHINES.md §5).

### Doors

Each adapter says which doors its agent's sessions have, best first. Fleet uses the
first one that works and records which. This is the `abilities()` that ARCHITECTURE.md §6
planned, and the interface shows a missing door as a gap.

```rust
/// How Fleet talks with this agent's sessions, best door first.
pub struct Doors {
    pub know: Vec<Know>,     // what a session does, and what it waits for
    pub tell: Vec<Tell>,     // put a message in
    pub answer: Vec<Answer>, // answer what it waits for
    pub stop: Vec<Stop>,     // end the turn it is in
}

pub trait AgentAdapter {
    // … as today, and:
    fn doors(&self, session: &Session) -> Doors;
    /// The screens of its terminal that Fleet may act on (below).
    fn screens(&self) -> &'static [Screen];
    /// What the session said at the end of its first turn after `since`.
    fn reply(&self, host: &Host, home: &Home, session: &str, since: DateTime<Utc>)
        -> Option<String>;
}
```

What Fleet would use, best first:

| | Know | Tell | Answer | End a turn |
|---|---|---|---|---|
| Claude Code | `claude agents --json`, hooks | the `Stop` hook at the end of a turn; a channel; the screen | the `PermissionRequest` hook (below); a channel's relay; the screen | the screen |
| Codex | the app server | the app server | the app server | the app server |
| OpenCode | its server's log | its server | its server | its server |
| Grok Build | hooks | the screen | the screen | the screen |
| Any agent Fleet starts without a screen | ACP | ACP | ACP | ACP |
| Any agent in a herdr pane, where nothing above fits | herdr's agent state | herdr's prompt | herdr, for the screens Fleet knows | herdr |

- **Claude Code's `PermissionRequest` hook can wait for you.** A hook may run for 10
  minutes by default. In a session nobody is attached to, Fleet's hook holds the question
  until you answer the card, then returns your answer, and your "always" as a rule. If
  someone is attached, it returns at once and the dialog shows as usual.
- **A door is checked at hello.** Codex calls its app server experimental, and it may
  change without notice. Fleet compares the schema that `codex app-server
  generate-json-schema` prints with the one it was built for, and uses the screen when a
  part it needs differs.
- **The manifest names the doors.** Next to `reads` and `runs`, an adapter's manifest
  gains `talks`: the agent's own sockets it may connect to, such as Codex's control
  socket in its home. The host enforces it like the rest (`adapter.rs`).

### The screen, where there is no door

Some things have no door. Claude Code's first-run notes and its trust question come
before any hook runs, and an agent without hooks has only its terminal. There Fleet reads
and types, but never blindly:

- **Known screens only.** Each adapter lists the screens of its agent that Fleet may act
  on, by version, what identifies each, and the answers each takes: first-run notes
  (continue), trust (yes, no), a permission (once, always, no), the prompt (a message).
  Each is tested against screens recorded from real sessions, so a new version that
  changes one is caught before a release.
- **Read, type, read again.** Right before typing, Fleet reads the pane and needs exactly
  one known screen there. Afterwards it reads again and says whether the screen changed
  as it should. An unknown screen is shown to you, never typed into.
- **No raw keys from anyone.** Agents and people ask for an answer by name, and the keys
  are the adapter's. A message is cleaned of escape codes and other control characters,
  line breaks aside, and goes in as a bracketed paste, so a line break can't send half of
  it or pick an option.
- **Typed text is the user speaking.** At its prompt, an agent can't tell typed text from
  its user's. So the screen takes messages only from you and from the session that started
  this one, unless you allowed more (§11).
- **Never while you type.** If you are attached to the pane and typed there in the last
  minute, Fleet doesn't type into it. The message waits, and its sender is told why.
- **herdr before tmux.** Where a session runs in herdr, Fleet reads and types through
  herdr's own commands. They already wait for a person's unfinished line and won't type
  into a blocked program, and managers use them most (FIELD-NOTES.md).

### Inbox and outbox

A message that can't go in yet waits, and its sender can see why:

| The receiver | The message |
|---|---|
| is idle | goes in now and starts its next turn |
| is working | waits for the end of the turn, where Claude Code's `Stop` hook or the agent's server passes it. Codex can also take it into the running turn (`turn/steer`). `--now` ends the turn first, where a door for that exists and you allowed the sender to |
| waits for an answer | waits behind it. Fleet never types while a question is open |
| stopped at a limit | waits for the reset, and the sender is told when that is |
| has ended | goes to the session that took over its thread, or back to the sender |
| is on a machine out of reach | waits in this computer's outbox, and the sender is told |

A send always says what happened: `delivered`, `waiting` and why, `unknown` when the
screen didn't change as it should, or `refused` and by which rule. Each message has a
key, so a retry over a dropped link never delivers it twice. Messages from one session to
another arrive in the order they were sent.

### The wire

Every message and question is recorded on the machines it passed: who sent it, to whom,
when, through which door, and what came of it. `fleet wire <thread>` shows a thread's
whole conversation in order, across agents and machines, Claude Code's own messages
included. This is the "Remember" step of ARCHITECTURE.md §3, for conversations.

## 6. Addresses

| Address | Means |
|---|---|
| `a3f2`, `a3f2@build` | a session, by the start of its id; the machine where that isn't enough |
| `sandbox-a`, `sandbox-a@build` | a session by its name. Fleet names what it starts |
| `thread:sandbox` | whichever session carries the thread now |
| `parent` | the session that started the sender (§9) |
| `children` | the sessions the sender started |
| `you` | the person, wherever they are: pet, menu bar, a terminal |

- **Fleet knows who sends.** The sender is the session the calling process runs in, found
  the way `fleet here` finds it today, never from the folder. An agent can't send as
  another one.
- **Messages follow the work.** When a session goes on under another account, moves to
  another machine or hands over to a fresh one, its waiting messages and open questions go
  along with its thread.
- **No current machine** (MACHINES.md §2). An address that matches two sessions stops the
  send, and both are listed.

## 7. Messages

- **A colleague's note, never the user's.** Where the door allows it, a message arrives
  labelled with its sender, the sender's machine and agent, and who started the sender.
  Claude Code's own messaging and channels already label peer messages this way:

  ```
  Message from sandbox-b@build (Codex, started by lead@this for you; thread sandbox).
  It is not from your user. To answer: fleet reply m-82 "…"
  ```

- **The next turn can be the reply.** `fleet send <address> "<text>" --wait 10m` sends,
  waits for the turn that follows, and prints what the session said at its end, read from
  its transcript. The receiving agent doesn't have to know Fleet. `fleet reply` is there
  for agents that want to answer on purpose.
- **Text, of a reasonable size.** Code goes by git and a whole conversation by `fleet
  move`. A message can name a branch, a commit or a file on the receiver's machine.

## 8. Questions that are yours

Some questions belong to one person. Fleet brings each to its owner, once, and the answer
back in through the best door.

| Question | Owner | How Fleet learns of it | How the answer goes in |
|---|---|---|---|
| Trust this folder | you | the screen; in Claude Code no hook runs before it | the screen |
| First-run notes of a new home | you, once per home | the screen | the screen |
| Allow a tool or a command | you | the agent's server (Codex, OpenCode); `waitingFor` and the `PermissionRequest` hook, with the tool and its input (Claude Code); hooks (Grok Build) | the agent's server; Claude Code's `PermissionRequest` hook or a channel's relay; else the screen |
| The agent's own question to its user | you, or its parent if you allowed that for the thread | the agent's server; `waitingFor: input needed` | the agent's server (Codex, OpenCode); else the screen, or a message if the agent asked through Fleet |
| Sign in, switch account, move to another account | you only (ARCHITECTURE.md §5) | Fleet's own commands | Fleet's own commands |
| Install something on a machine | you only | Fleet's own commands | Fleet's own commands |
| "What next?" from a worker | its parent | a message | a message |

- **One cause, one card.** Three sessions that wait to trust one repository are one
  question (MACHINES.md §6). The card says what trusting allows: the repository's hooks,
  settings and MCP servers run.
- **Fleet can tell you from an agent.** An answer given with `fleet answer` from inside an
  agent's session is that agent's, found the same way as a sender (§6), and Fleet refuses
  it for a question that is yours. A click in the menu bar or on the pet is you, and so is
  a terminal with no agent above it. "Never pass `--yes` on the person's behalf" becomes a
  rule that Fleet enforces, not only a request in the skill.
- **Your "always" becomes the agent's rule.** "Always allow `cargo test` in this project"
  is written into Claude Code's own settings, through `updatedPermissions`, where you can
  see and remove it. Fleet keeps no permission system of its own.
- **Agents ask you through Fleet.** `fleet send you "Drop the old table?" --choices yes,no
  --wait` reaches you from any agent on any machine. The skill tells agents that run in the
  background or on another machine to ask this way, since nobody watches their screen.
- **When you are away** (the pet's quiet hours), a question waits. An agent that asked
  through Fleet is told until when, so it can go on with what doesn't need you.

## 9. Starting work, from nothing to ready

Today `fleet run --on <machine> --detach` says "started" while the agent may sit at a
first-run screen. It becomes a sequence that Fleet walks, saying where it stopped:

| Step | Fleet | If it can't go on |
|---|---|---|
| Reach | the link | "can't reach build", as today |
| Agent there | `fleet machines` knows | offers to install it, after your yes |
| Signed in | knows who is signed in | signing in is yours (MACHINES.md §7) |
| Folder | is its lease free? | offers a new worktree: the agent's own (`claude --worktree`) where it has one, else `git worktree add` |
| Start | the agent's own server (Codex, OpenCode) or background mode (`claude --bg`); a herdr tab or tmux window where there is neither | |
| First screens | recognizes first-run notes and trust | a question for you: one card for every session that waits on it |
| Ready | sees the prompt | |
| Task | delivers it as the first message, through the same doors and record | |

- It returns a handle, not a pane: `{"session": "a3f2", "machine": "build", "name":
  "sandbox-a", "thread": "sandbox", "parent": "lead@this", "state": "waiting", "question":
  "q-19"}`. `--count 3`, or a list, starts several over one link, the way the agent's
  script did.
- Fleet records the parent of each session it starts. That gives `parent` and `children`
  their meaning, and the pet can seat workers beside the session that started them.
- **First runs happen while you are there.** `fleet account add --on <machine>` ends by
  opening the agent once in your terminal, so you read its first-run notes then, not later
  in a session nobody watches.

## 10. Budgets, loops and leases

Fleet sees every request's tokens and every account's limits. That makes it the place to
keep agents from talking each other into a wall.

- **A budget per thread,** set by whoever starts the work, or by you: tokens, turns, time.
  When a thread has used it, its messages wait and you get one question: more, or stop.
- **Loops.** Two sessions that send each other more than, say, 20 messages in an hour
  with no new commit in between are held, and you are asked.
- **Limits.** Before a message starts long work, Fleet says whether the receiver's account
  is near its limit, and when it resets. It never moves the work to another account by
  itself (ARCHITECTURE.md §5).
- **Leases.** A session that Fleet starts in a folder holds it until it ends. A second
  writer there is refused, and a new worktree is offered instead. Two agents in one
  checkout is the first conflict people run into.

## 11. Who may say what

This extends ARCHITECTURE.md §5. "Off" means off until you turn it on.

| Who | May | Default |
|---|---|---|
| A session | message its parent and its children | on |
| A session | message any other session of yours, on any machine | asks you once per pair, or follows a rule ("sessions of this project may talk") |
| A session | answer its children's ordinary questions | on |
| A session | answer a question that is yours | never |
| A session | end another's turn | its children only, and off |
| Fleet | write your "always" into the agent's settings | each time you choose it |
| Fleet | hold a thread that is over its budget | on |
| Fleet | end the turn of a thread over its budget | off |
| Anyone | message a session that runs without permission checks | only senders you named for it |
| A machine | message sessions on other machines | as its sessions above; you can mute a machine |

## 12. Safety

This extends MACHINES.md §10.

| If… | Then |
|---|---|
| An agent read a poisoned page and asks another agent, one with more rights, to do harm | A message carries its chain: who sent it, who started the sender, and whether the sender read the web since its last word from you, where its transcript shows that. A session without permission checks takes messages only from senders you named. No message may ask for what its sender's own session would refuse: Claude Code forbids this "permission laundering" between its sessions, and Fleet applies it across agents and machines |
| An agent tries to answer a question that is yours | Refused (§8) |
| Keys would land in the wrong dialog | Known screens only, read before and after (§5) |
| A message carries escape codes for the terminal | Cleaned before it is typed; a paste can't end early |
| A machine is taken over | It can send messages to your agents, cleaned and labelled with its name, as data. It still can't make this computer run anything. You can mute it |
| The agent's own setting holds or refuses messages from peers | Fleet never types them in through the screen instead |
| A headless start would skip trust | Never in a folder nobody trusted (§2) |
| Floods | Limits per sender and on size. Claude Code's own limits apply as well |
| Secrets in messages | Kept on the machines they passed, for 30 days. Never in reports to other machines, and never sent to the brain, which gets counts only |

## 13. What people and agents see

```sh
fleet send <address> "<text>"              # put a message in; --now ends a turn first, if allowed
fleet send <address> "<text>" --wait 10m   # and wait for the turn that follows; print its end
fleet send you "<question>" --choices a,b  # reach the person, wherever they are
fleet inbox [--wait] [--from <address>]    # messages for the session you are in
fleet reply <message> "<text>"
fleet answer <question> <choice>           # from a terminal; refused from inside an agent for yours
fleet wire <thread>                        # the whole conversation, every agent, every machine
fleet who [--project <project>]            # sessions, what they work on, and where
```

The case from §0, with the broker:

```
$ fleet run work --on build --in ~/src/app --worktree --name sandbox-a --detach -- "Measure …"
sandbox-a started on build (Claude Code, work), thread sandbox.
It waits for you: build asks whether to trust ~/src/app, for sandbox-b and sandbox-e too.
Answer in the menu bar, or here: fleet answer q-19 trust

$ fleet send sandbox-a "Did the isolation test pass? One line." --wait 10m
sandbox-a@build: Yes. Each run opened its own process and closed it.
```

- **MCP** offers the same as tools: `fleet_send`, `fleet_inbox`, `fleet_reply`, `fleet_who`.
  They change things, so `fleet setup` asks before it turns them on. Without them `fleet
  mcp` stays read-only.
- **The pet and the menu bar** show questions from every machine as cards with their
  choices, and how many messages wait. Workers' kittens sit beside their parent's.
- **`fleet watch --json`** gains `message` and `question` events for orchestrators.
- **The skill** tells Claude Code to use its own `SendMessage` for Claude Code sessions on
  the same machine, and `fleet send` for everything else.

## 14. Standards

- **MCP** is how agents reach Fleet, as today. Its newest version
  ([2026-07-28](https://modelcontextprotocol.io/specification/2026-07-28/changelog)) has
  no sessions, and long work moved to a tasks extension with an id that lasts. A
  `fleet_send` that waits fits it: the wait becomes a task the agent can ask about later,
  not a call held open.
- **ACP** ([Agent Client Protocol](https://agentclientprotocol.com/protocol/v1/overview):
  version 1 stable, version 2 in preview since November 2026, run by Zed and JetBrains for
  now) is how editors drive agents they start. Gemini CLI, OpenCode and Grok Build speak it
  themselves; Claude Code and Codex through adapters built on the Agent SDK and on Codex's
  app server. It is the door for work that Fleet starts without a screen: one protocol for
  all of them, with every step and every permission request as data. It doesn't join a
  session a person already uses (OpenCode's ACP runs a server of its own), so it doesn't
  replace the agents' own servers.
- **A2A** ([1.0, March 2026](https://a2a-protocol.org/latest/specification/), now with the
  Linux Foundation) is for agents of different makers that hand each other tasks. Fleet's
  states map onto its task states, so an A2A face later needs no new model:

  | Fleet | A2A |
  |---|---|
  | working | `WORKING` |
  | waits for an answer | `INPUT_REQUIRED` |
  | waits for a sign-in | `AUTH_REQUIRED` |
  | stopped at a limit | `INPUT_REQUIRED`, with the reset: what happens next is your choice |
  | answered, turn over | `COMPLETED` |
  | failed; ended by you or its parent; refused by a rule or a budget | `FAILED`; `CANCELED`; `REJECTED` |

  Fleet runs no A2A server now. A2A pushes are web requests to a port.
- **The agents' own protocols** stay inside the adapters. Fleet's lines on the link are
  not a public protocol: they change with a version number at hello, like reports.

## 15. Later

Each of these reuses the link and the record, and none is needed for the rest.

- **ACP to another machine.** ACP defines only stdio, and its
  [remote transport](https://agentclientprotocol.com/rfds/streamable-http-websocket-transport)
  is a draft. An editor could start `fleet acp --on build -- codex-acp` as its agent, and
  Fleet would carry the session over the link, with your questions, budgets and record on
  the way.
- **Machines that relay for each other** while this computer sleeps, where one can reach
  the other over ssh.
- **A face on the phone,** through a relay you run, the way Happy does it: only question
  cards, encrypted end to end, and answers signed by the phone's own key, so that Fleet can
  tell them from an agent's.
- **Other carriers** for machines ssh can't reach: the same lines over
  [iroh](https://github.com/n0-computer/iroh) (dialing by public key; 1.0 since June
  2026) or a Tailscale node.
- **A server that keeps working:** `fleet watch` in tmux there, for budgets, deadlines and
  retries while this computer sleeps.
- **Agents of different makers that check each other:** a Codex session reviews the branch
  of a Claude Code session, through `fleet send --wait`. This needs nothing new; it is
  here because people will ask.

## 16. Left out, and why

| Idea | Why not |
|---|---|
| Fleet deciding who does what | That is an orchestrator's job (ARCHITECTURE.md §1) |
| A hub or a cloud relay by default | MACHINES.md §12 still holds; §15 keeps one as an option |
| Raw keys for agents (`fleet keys`) | Every script typing into dialogs, again |
| Writing an agent's settings to skip its trust or first-run screens | They are your answers, and Fleet doesn't change the agents' files |
| Standing between two Claude Code sessions on one machine | Claude Code does it, under the person's own inbound setting |
| Posting to Claude Code's session sockets from outside | agent-deck does it, but the message format isn't documented, and the token is for the session's own hooks and commands |
| An HTTP or A2A server | One more open port to defend; ARCHITECTURE.md §7 drops `fleet serve` for the same reason |
| Messages between different people's agents | Fleet serves one person. The team server of RESEARCH.md §8.10 only adds up usage, and it never shares capacity |

## 17. Order

Each step is useful alone.

| Step | Contents | Size | Done when |
|---|---|---|---|
| **0. Field fixes** (built) | From FIELD-NOTES.md: a hook that only reads the database and tells the person; `fleet run --detach` on this computer; `pane` and `context_tokens` in `fleet sessions --json`; `fleet wait` | small | A manager starts a worker in one call, and the hook answers in under 0.3 s |
| **1. Say and read** | `fleet send` (with `--wait`) and `fleet answer` over today's ssh; Claude Code's known screens; questions in `fleet stuck` and the menu bar | small | An agent drives a worker on another machine without writing ssh, and a trust question reaches the menu bar |
| **2. Know why it waits** | `claude agents --json` and hooks for state and reason; reports carry them | small | The card says "Bash: `cargo test`", not only "waiting" |
| **3. The link** | One connection per machine, events since a number, outbox, keys | medium | News within a second, actions in 0.1 s, nothing lost over sleep |
| **4. Doors** | Codex's app server and OpenCode's server, joining the person's sessions; Claude Code's `PermissionRequest` and `Stop` hooks, then a channel; ACP for work started without a screen | medium each | Only Claude Code's trust and first-run screens, and Grok Build, still need the screen |
| **5. Threads** | `parent` and `children`, messages that follow moves, budgets, loops, leases | medium | A worker continued under another account still gets its lead's messages |
| *Stop and look* | Do people drive agents on other machines? Do they answer from the menu bar? | | |
| **6. Later** | §15 | | |

## 18. Risks

1. **Growing into an orchestrator.** Check every idea against §3.
2. **Screens change with each version** of each agent. Recorded screens in the tests catch
   it before a release, and an unknown screen goes to you, never to the keyboard.
3. **A go-between multiplies prompt injection.** One poisoned page can travel to every
   agent. Hence §11 and §12, and the defaults are narrow.
4. **The agents close the gap.** Claude Code already messages between its sessions, and
   between machines through Anthropic. If the agents learn to reach each other across
   makers and over plain ssh, Fleet's part shrinks to you, accounts and the record.
5. **More agents across more accounts** can look like a way around limits. Budgets and
   ARCHITECTURE.md §5 stay, and Fleet never moves work to another account by itself.
6. **The best doors are the least settled.** Codex's app server is experimental, Claude
   Code's channels are a research preview, and ACP's version 2 is a preview. Each door is
   checked at hello, and the screen stays as the way that always works.

## 19. To decide

1. **Whether the screen may answer trust and first-run notes at all,** or only show them
   to you so that you attach and answer (`fleet show`). Proposed: it may, after your click,
   since the answer is yours either way.
2. **The defaults in §11.**
3. **Whether to ask Anthropic to list Fleet's plugin as a channel,** so that people don't
   need `--dangerously-load-development-channels`.
4. **Whether to start Claude Code workers with `claude --bg`** instead of tmux, once it is
   known that they outlive the ssh connection.
5. **How long to keep messages.** Proposed: 30 days.

## 20. Not known yet

- Whether `asyncRewake` starts a turn in a session that is idle. If it does, it is a door
  into idle Claude Code sessions without a channel.
- Whether Claude Code's messaging works between homes, and so between accounts, on one
  machine. The session files list `reply_across_default_dirs`; the documentation doesn't
  say.
- Whether Claude Code trusts per repository, so that one answer covers all its
  worktrees. The dialog suggests so.
- Whether background sessions (`claude --bg`) outlive the ssh connection that started
  them, and whether their supervisor needs a desktop.
- How Claude Code treats a `PermissionRequest` hook that is still running: whether its
  dialog waits for the hook, and what happens if someone answers the dialog first. The
  hook waits for you only if both are safe.
- Whether Codex's shared app server outlives the ssh connection that started it. Its
  source calls `codex app-server daemon bootstrap` "for SSH-driven use".
- What Codex, OpenCode and Grok Build show on a first run and for trust. We checked only
  Claude Code's screens.
- Whether Grok Build 2's background service has a way in for other programs.
