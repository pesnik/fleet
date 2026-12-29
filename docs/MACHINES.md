# Several machines

**Status: steps 1 and 2 are built (22 December 2026).** The section below says what differs from the plan; the rest of this
page is the plan and its reasons, as written before. It extends
[`ARCHITECTURE.md`](ARCHITECTURE.md) and replaces the sketch in
[`RESEARCH.md`](RESEARCH.md) §8.9.

## 0. As built

Code: `fleet-core/src/machine.rs` (reaching, reading, keeping, merging; no I/O but the
database) and `fleet-cli/src/machines.rs` (ssh, commands). The two-computer test is
`fleet-cli/tests/machines.rs`.

| Planned | Built |
|---|---|
| One path to Fleet there; a place with its own setup gets a script | `--first '<line>'`: a line of shell run there before Fleet. Nothing has to be written on the machine |
| `--via` given by hand | Also found out: an alias whose `RemoteCommand` is only `ssh next` means the next machine, through that alias |
| `fleet report` needed there | A Fleet 0.4.0 is read through its three `--json` lists; its agents sign in without a browser too |
| Tables `machines` and `reports` | One table. It keeps the last report, never older ones |
| Never retried when ssh wants a person | Retried like any failure, at most every 10 minutes: ssh never asks anything in this mode, and a key that is unlocked later just works |
| Commands never wait for ssh | Except with `--on` (when the last answer is over a minute old) and `--refresh` |
| Agents start in tmux or herdr | tmux. Without it, work starts in the terminal and Fleet says that it ends with the connection |
| | `fleet run --on X --detach -- <task>` starts work with no terminal, so an agent can hand work to another machine |
| | `fleet show <session>` opens a session's screen, or prints it with `--print`, if it runs in tmux, herdr or the Herdr app |
| `fleet pick` over every machine | `fleet pick` is about this computer, so that nothing recommends an account that can't be used here; `--anywhere` and `--on` widen it |

| Installing asks first | `fleet machines add X --install`, a question in a terminal, or **Install and add** in the app. The machine downloads this Fleet's own release; if it can't, this computer fetches the same file and sends it. Either way the checksum is compared, the program must start there once before it is put in `~/.local/bin`, and no shell profile is changed |
| Static builds for older systems and ARM | Not yet. Fleet says that the system is too old, or that there is no build for it |
| | `fleet machines install X` brings Fleet there to this version; one put there by Homebrew or an admin is left alone. `--file` sends a given one |
| | An agent that isn't there is offered with its maker's own installer, never without a yes: `fleet machines install X --agent codex`, or while adding an account |
| | `fleet account add claude:work claude:personal codex:work-codex --on X` signs several in, one after another |
| Recent conversations when you look at them | `fleet sessions --recent --anywhere` asks every machine at that moment, for at most 20 seconds, and says which ones are missing. `--on X` lists one machine's. A report has none, but says how large each running conversation is |
| | A report says whether tmux is there. Without it Fleet doesn't promise that work stays, and refuses `--detach` |

Not built: `report --follow`, and adding up token usage over machines.

A machine you add is trusted about its numbers: it could say that an account of yours
is at its limit when it isn't. It can't start, open or change anything here. When you move a conversation from it,
you take over what that conversation says, as with any file from there.

## 1. In short

**Doable, and worth doing small.** Not as "manage my machines", which many tools do,
but so that Fleet's answer stays complete when you work on a second machine: who is
signed in where, how much room is left, what is stuck, and where new work can go.

- **It won't set Fleet apart by itself.** Seeing sessions on several machines is
  common by now, and a few tools merge limits too (§2). What we didn't find is all of
  this at once: agents started in any terminal, several accounts of one provider, no
  reading of sign-ins, and nothing but your own ssh in between. Few people ask for it,
  so the first version must be cheap.
- **How:** Fleet asks each machine once a minute, over the ssh you already use. No open
  port, and nothing of Fleet's that keeps running there.
- **First:** signing in and starting work there. A combined view comes second, because
  a machine where nobody is signed in has nothing to show.
- **Now, even if the rest waits:** put the machine into Fleet's ids and JSON while they
  are being changed anyway (`ARCHITECTURE.md` §15, step 1). A folder's id is
  `agent:path` today, so the same path on two machines would be one folder.

## 2. What we found

### The need

People who run agents on several machines describe two problems:
[losing track of what runs where](https://blog.marcnuri.com/ai-coding-agent-dashboard),
and [laptops that stop work when they are closed](https://news.ycombinator.com/item?id=48701512).
These are first-hand accounts, some by people who went on to build a tool. We found
no survey, so we don't know how common it is.

Our own case adds a third: a 12-core laptop at a load of 34 with 60 agent
processes, and a 24-core server at a load of 0.4.

### What exists

| | Sessions on several machines | Accounts and limits across machines | Needs there |
|---|---|---|---|
| [T3 Code](https://github.com/pingdotgg/t3code/blob/main/docs/user/usage.md) | Its own | **Merged**, an account on two machines counts once | Its server. Reads the agents' sign-ins for some limits |
| [Token Monitor](https://github.com/Javis603/token-monitor/blob/main/docs/API.md) | Any | **Merged**, newest reading per account | Its agent, and a hub you run or iCloud |
| [ADHDev](https://github.com/vilmire/adhdev) | Yes | **A grid** of machines and agents. Sends queued tasks where there is room | Its daemon |
| [CodexBar](https://github.com/steipete/CodexBar/blob/main/docs/sessions.md) | Any, over ssh, active or idle | Between Macs through iCloud. Over ssh: not documented | CodexBar |
| [agent-deck](https://github.com/asheshgoplani/agent-deck/blob/main/CHANGELOG.md) | Its own, and who is waiting on any machine | One machine at a time | agent-deck |
| [herdr](https://herdr.dev/docs/connecting-machines/) | In its windows | Nothing in its docs or API | herdr |
| [Codex app](https://learn.chatgpt.com/docs/remote-connections) | Codex only. Can hand a chat to another host | Not mentioned | Codex |

We read what these projects say about themselves and ran none of them, herdr excepted.
Among about 35 tools we found nothing closer.
[VS Code](https://code.visualstudio.com/docs/agents/run/remote-agent-sessions) also merges
sessions from several machines; its page on that doesn't mention limits. Claude Code's
[agent view](https://code.claude.com/docs/en/agent-view) covers one machine.

### What decides the design

| Finding | So |
|---|---|
| Few people ask for this. Usage across machines in Paradev: [3 comments, no reactions](https://github.com/ParadevAI/Paradev/issues/8503). Working on another machine in Codex's app: [179 comments, 880 reactions](https://github.com/openai/codex/issues/10450) | The cheapest version first, then look |
| Limits belong to the plan, whatever machine uses it ([Codex](https://learn.chatgpt.com/docs/pricing), [Grok](https://docs.grok.com/x-subscription/usage-limits)) | One row per account. Ask the provider once, not once per machine |
| All four agents can be signed in without a browser on that machine (§7) | A sign-in never has to be copied |
| OpenAI shows how to copy one, and elsewhere says not to use one file on several machines, since each renewal can break the other copy ([CI page](https://learn.chatgpt.com/docs/auth/ci-cd-auth)) | Fleet doesn't offer it. Rule R1 stands |
| A hidden "current target" has taken live services down: [balena, 2023](https://status.balena.io/incidents/7r5xll41mrdq), [UK Ministry of Justice, 2020](https://runbooks.cloud-platform.service.justice.gov.uk/incidents/2020-09-21-some-cloud-platform-components-destroyed.html). At [GitLab, 2017](https://about.gitlab.com/blog/postmortem-of-database-outage-of-january-31/) it was the wrong one of two ssh hosts | No "current machine". Every action names its own |
| Tools for watching many places show one list; tools for working in one place make you switch | One list, with the machine as a label |
| One offline machine kept T3 Code's usage page loading forever, [until it showed each machine as it answered](https://github.com/pingdotgg/t3code/issues/6045). Codex's app has a [similar report](https://github.com/openai/codex/issues/28490) | All machines are asked at the same time, and nothing waits for them |
| Without a terminal, sshd leaves a program running when the connection drops ([source](https://raw.githubusercontent.com/openssh/openssh-portable/master/session.c)) | Fleet there prints its report and ends. No connection stays open at first (§5) |
| Data from a managed machine has run code on the one managing it ([CVE-2016-9587](https://www.cve.org/CVERecord?id=CVE-2016-9587)) | What comes back is data. It is cleaned, and never run (§10) |

### What we measured

Fleet 0.4.0 on a Linux server behind a jump host:

| | |
|---|---|
| Ask for everything over a new connection (nobody signed in there yet) | 2.0 to 2.2 s |
| All that a busy machine has to say (29 sessions, 13 accounts) | 61 KB |
| A question over a connection that stays open | 60 to 100 ms |
| Fleet waiting at the other end of it | 9 MB of memory, no measurable processor time |
| … after the connection drops, with no rule for that | still running after 2 minutes |

A busy machine takes longer, since Fleet there first reads its own agents. That is fine
once a minute in the background, and too slow for every command.
An open connection is faster, but it needs rules for ending, retrying and noticing
silence. [CodexBar](https://github.com/steipete/CodexBar/blob/main/docs/sessions.md)
also asks its ssh hosts every 60 seconds, and when its menu opens.

## 3. Where it stops

| Job | Who does it |
|---|---|
| Open, split and re-attach terminals | ssh, tmux, herdr |
| Install agents, users and packages; keep the server healthy | you, or what you use for servers |
| Bring code to a machine | git |
| Sign in | the agent's own login, in a terminal Fleet opens for you |
| **Say who is signed in where, what has room, what is stuck, and where to go next** | **Fleet** |

The new word is **machine**: a computer *and* a user on it that Fleet can reach,
with their own agents, folders and sessions. This computer is always one and needs
no setup. Two users on one server are two machines.

| Belongs to one machine | The same everywhere |
|---|---|
| Folders, who is signed in there, sessions, processes, project paths | Accounts, limits, the names you gave them, your rules |

## 4. Parts

```
 this computer                                          build
┌──────────────────────────────┐                  ┌──────────────────────────┐
│ panel · pet · commands       │                  │ agents and their folders │
│        ▲                     │                  │        │                 │
│        │ read                │   once a minute  │        ▼                 │
│ local database ◀─────────────┼── ssh ───────────┼── fleet report           │
│        │                     │                  │   (prints, then ends)    │
│        ▼                     │                  │                          │
│ merge ▶ decide ▶ do ─────────┼── ssh in a ──────┼─▶ fleet run, move, login │
│                              │   terminal       │                          │
└──────────────────────────────┘                  └──────────────────────────┘
```

**A report tells; a terminal does.** `fleet report` can't start, change or sign in to
anything. Whatever changes something opens a terminal and runs the ordinary `fleet`
command on that machine, with the same preview and checks as here.

- **Fleet runs on both ends.** The other machine reads its own agents with the same
  adapters and keeps its own history. No agent's files are read across the network,
  and after this computer slept, Fleet there can still say what finished meanwhile.
  How long something stood waiting is only known where `fleet watch` runs all the time.
- **Asking happens in the background,** by whatever is running already: the menu bar app,
  which refreshes every 60 seconds today, or `fleet watch`. Commands read the last report
  from the local database and stay as fast as they are now.
- **Deciding happens here only.** The other machine sends facts, never suggestions.
  Only this computer knows all the accounts, your names and your rules.

## 5. Asking a machine

### Reaching it

A machine is a name, the way there, and where Fleet is:

```
name   build
reach  build            # as in ~/.ssh/config; "--via gate" for ssh inside ssh
fleet  /opt/agents/bin/fleet
```

- **ssh does the connecting:** the one on your computer, with your config, keys and
  hardware tokens. Fleet stores no key and no password.
- **`--via`** is for servers whose key lives on a jump host. Where `ProxyJump` works,
  that is better: the jump host then can't read what passes through.
- **One path and nothing else.** ssh gives programs a short `PATH`. A place that also
  needs its own `HOME` or variables gets a two-line script, so that Fleet never
  stores environment settings, which may be secrets.
- **The settings `scp` always uses** ([source](https://raw.githubusercontent.com/openssh/openssh-portable/master/scp.c)):
  `RemoteCommand=none`, `RequestTTY=no`, `ClearAllForwardings=yes`,
  `PermitLocalCommand=no`, `ControlMaster=no`. Without the first, an alias that opens
  a shell somewhere refuses every command. Fleet adds `ForwardAgent=no`,
  `BatchMode=yes` (fail, don't ask) and a time limit. All of these worked through
  both hops of our test server.

Later the same idea covers anything that runs a program and shows its output:
`docker exec`, `podman exec`, WSL.

### The report

A start marker with a version number, then one JSON object:

| Part | Says |
|---|---|
| `machine` | Its id, Fleet's version, system, clock, cores, load, and the room in memory and on the disk with the home folder (`total` and `free`, in bytes; no memory or disk from Windows) |
| `accounts`, `folders`, `sessions` | What `fleet accounts` and `fleet sessions` know there |
| `usage` | Tokens by account and hour, since the last report |

- **Noise is expected.** Login scripts print things. Everything before the marker is
  skipped, up to a limit.
- **Versions may differ.** Fields are only added, and unknown ones ignored. The number
  goes up when that isn't enough; then Fleet names the machine to update.
- **Extras only when needed:** usage by project and recent conversations when you look at
  them, fresh limits for an account that isn't signed in here when they are old, and the
  brief of one session when you move it.

### When it asks

- Once a minute, and when you open the panel. All machines at the same time, each with
  its own time limit.
- After a failure less and less often, up to every 10 minutes. If ssh wants something
  from you (a password, a new host key), Fleet stops asking and says so.
- **The cost:** one login a minute in that server's log. The interval is a setting, and
  while you have a shared connection open yourself (`ControlMaster` in your ssh config),
  Fleet uses that one.

**Staying connected** is the next step, if a minute turns out to be too slow, or for keys
that need a touch each time. `fleet report --follow` then sends a new report whenever
something changes. It needs one more rule: a ping every 10 s, and an end when its input
closes or after 30 s of silence. We tried that rule with 8 s: Fleet there was gone 0.6 s
after the connection closed, and after 7.2 s when it went silent.

### What is kept here

| Table | Holds |
|---|---|
| `machines` | Name, way there, Fleet's path, machine id, last seen, last problem, paused |
| `reports` | The last report from each, as received, with the time |

Reports stay out of the tables for this computer. A machine can then be removed without
a trace, and nothing from outside is mistaken for local.

**The machine id** is a random number Fleet makes on that machine and keeps in its data
folder. Two ssh names for one place then show up as one machine, which
[others had to fix later](https://github.com/steipete/CodexBar/blob/main/CHANGELOG.md).
If one id arrives from two hosts (a home folder on a network drive), Fleet shows it once
and says why.

## 6. Putting it together

`merge` is a pure function, like `decide` and `pick`: this computer's state and the
other lists in, one state out.

| What | Rule |
|---|---|
| Account | One row wherever it is signed in. Its key (provider, account, organization) is already the same everywhere |
| Limit | The newest reading wins, whoever took it. Times are corrected for clocks that differ |
| Asking a provider | One machine asks per account: this one if it is signed in here, else one where it is |
| Name, rules, "yours" | From this computer. An account known only there keeps the name it has there. A name you give here is set on every machine where the account is signed in |
| Folder, session | Never merged. The machine id is part of the key |
| Usage | Each machine adds up its own; Fleet adds the sums |

**Two changes to deciding:**

- **A session can only move to an account that is signed in on its own machine.**
  Otherwise Fleet offers to sign in there first.
- **One cause, one item.** When an account runs full and stops four sessions on two
  machines, that is one thing to decide, not four.

**The forecast gets better.** `ARCHITECTURE.md` §9 can't explain an account that is
used on a machine Fleet doesn't see. With the reports it can.

## 7. Signing in there

A sign-in is made on the machine where it is used, by the agent itself. You open the
link it prints in the browser you have.

| Agent | There | Needs first |
|---|---|---|
| Claude Code | [`claude auth login`](https://code.claude.com/docs/en/authentication): open the link, paste the code back | Version 2.1.108 or later: before that, [pasting over ssh was broken](https://github.com/anthropics/claude-code/issues/48048) |
| Codex | [`codex login --device-auth`](https://learn.chatgpt.com/docs/auth) | Turned on in ChatGPT's security settings, or by the workspace's admin |
| Grok Build | [`grok login --device-auth`](https://docs.grok.com/build/overview) | nothing documented |
| OpenCode | [`opencode auth login <provider>`](https://opencode.ai/docs/cli/providers/), a device-code method | for ChatGPT probably the same as Codex |

- **A gap today.** Fleet starts Codex's plain `codex login`, which expects a browser on
  the same computer. On a server it can't finish unless you forward a port.
  `login_command` needs to know whether there is a browser. This is small, and useful
  without anything else here.
- **Afterwards Fleet checks who it is.** Someone with several accounts is easily signed
  in to the wrong one in the browser. If it isn't the account you named, Fleet says so.
- **"Signed in" is not proof.** By [one open report](https://github.com/openai/codex/issues/47456),
  Codex on a server went on saying so when the sign-in no longer worked, until its owner
  signed in there again. Fleet counts a sign-in as working when limits came back with it,
  and otherwise says it can't tell.
- **Whose login is it there?** Fleet asks once per machine whether other people use the
  same user name on it. If they do, they can use your sign-in, and
  [providers forbid that](https://openai.com/policies/terms-of-use/). Fleet then
  advises a user of your own before it opens the login.
- **Never:** copying a sign-in, offering to, or passing on a token.

OpenAI and xAI describe one person using one account on several computers. Anthropic's
pages don't mention a number of machines.

## 8. What people see

**With one machine, nothing changes:** no label, no picker, no new words.

### Commands

One new command, `fleet machines` (`add`, `check`, `pause`, `remove`), and `--on
<machine>` on the others.

```
$ fleet machines add build
Looking at build…
  Linux, 24 cores, 31 GB. Fleet 0.6.0 is in /opt/agents/bin
  Claude Code and Codex are installed. Nobody is signed in
Save it as "build"? [Y/n]

$ fleet accounts add work --on build
On build: Claude Code's own login opens here. Fleet never sees your password or token.
```

- **Looking covers every machine; `--on` narrows it,** and `--refresh` asks again now.
  Doing needs one machine: the session's own, or `--on`, or else this computer.
- **Work outlives the connection.** Over plain ssh, closing the laptop would stop the
  agent. So Fleet starts it inside tmux there, or herdr where that runs. If there is
  neither, it says so first.
- **No current machine, and no variable that sets one** (§2).
- **Two matches stop the command.** Fleet lists both, with their machines.
- **The first line of every preview names the machine**, once you have more than one.
- **`--plan --on`** prints the whole ssh command, so herdr or a script can start it in
  its own pane.
- **In JSON,** `machine` is left out for this computer, so scripts written for one
  machine keep working. `fleet stuck --json` also lists machines it can't tell about.

### Panel and pet

- One list, the most urgent first, never sorted by machine. The machine is on the
  row's second line, only for rows that aren't on this computer.
- This computer shows at once and the others fill in. The panel never waits for ssh.
- Machines have a tab of their own, with this computer first (built after 0.5.0; they
  were in Settings before).
- **"Show me"** can't bring forward a window on another machine. It opens a terminal
  attached to the session if that runs in tmux or herdr, and otherwise says where it is.

### When a machine doesn't answer

| State | Fleet says | What works |
|---|---|---|
| Answered lately | nothing extra | everything |
| Not reached | "Can't reach build · last seen 2 h ago" | Try again. Actions there are off, with the reason |
| ssh needs you | "build needs you to log in over ssh" | the one command that does it |
| Reached, no answer | "Can't tell who is signed in on build", and why | everything else |

- **Never "Nothing needs you" while a machine is out of reach.** Instead: "Nothing
  needs you here. Can't tell for build (last seen 2 h ago)."
- Its sessions stay in the list with their age. Its accounts' limits don't go stale if
  another machine still reads them.
- Never "off" or "asleep": Fleet can't know. A machine out of reach is no reason for a
  notification.

## 9. Moving work, and choosing a machine

**Choosing is built** (`fleet where`, and **New work** in the app). Code:
`fleet-core/src/project.rs` and `spot.rs`, `fleet-cli/src/work.rs`.

- **A project** is a git repository with its worktrees, and its copies on other machines:
  two folders are one project when the `origin` of one is a remote of the other. Sharing
  only another remote, such as a template both were made from, doesn't count. Fleet reads
  git's own files and never runs git. User names and passwords in a remote's address are
  dropped before anything is kept, shown or reported.
- **`fleet report`** also tells the project folders its agents used in the last 14 days. A
  Fleet too old for that shows only where its sessions are; if a folder there has a
  project's name, Fleet says "probably has the code" and ranks it below one it is sure of.
- **The order:** accounts at their limit last; then where the code is, how much room the
  account has, how busy the computer is, and the agent used last in that project. Each
  suggestion lists its reasons.

**Moving is built** (`fleet move <session> --to <machine>`, or `here`; **Continue
elsewhere…** in the app). Code: `fleet-cli/src/carry.rs`. It works to a machine, back, and
between two machines through this computer.

- **Each computer's own Fleet does its part** (`fleet carry`, asked over ssh): reading the
  conversation, finding or cloning the project, keeping what arrives. The rules for files
  hold on both ends, so a sign-in can't travel. A Fleet too old for it is named, with the
  command that updates it.
- **The code comes from where it is pushed.** Fleet uses the project's folder there, the
  one on the same branch first, or clones it: from `origin`, over https or ssh, whichever
  that machine can use. Each address is tried without a question first. A copy that is
  there is never switched, pulled or changed.
- **What stays behind is said** before anything happens, to the person and in the agent's
  first message: files not committed, commits not pushed, stashes, another branch there.
- **The whole conversation goes** where an agent can take it (Claude Code). The others get
  a brief, as does anyone with `--fresh`. A second computer then holds what the agent has
  read; Fleet says so first. The plan below ruled this out. People asked for exactly this,
  and it is one conversation, picked by hand, between their own computers.
- **Nothing is overwritten.** A conversation only grows, so one that comes back gets the
  part it lacks. If both copies went on, Fleet refuses and offers a brief.
- **The receiving computer reads the settings itself** (model, effort, permission mode),
  and from another computer Fleet passes on none that lift an agent's checks.
- **Not built:** taking along what isn't committed; closing the session that was left; and
  whole conversations of agents other than Claude Code.

What follows is the plan as written before.

Two later steps, once people have used the first ones. Moving is asked for more than a
combined view is: [Claude Code's request](https://github.com/anthropics/claude-code/issues/31992)
is open, with 25 comments and 28 reactions.

**Moving** a piece of work to another machine takes three things: the code, a sign-in
there, and the brief.

1. Fleet compares: is the repository there, the branch, the last commit?
2. It says what won't be there: "3 commits aren't pushed, 5 files aren't committed."
   You push, or go on without.
3. It sends the brief as text and starts the agent there. The old session stays as it
   was, and both are one thread.

Fleet copies neither code nor the conversation. A conversation file can hold any secret
the agent has read, is tied to its folder's path, and only OpenCode
[documents moving one](https://opencode.ai/docs/cli/commands/). Today's brief points to
the old conversation file for detail; for another machine that line has to go.

**Choosing.** `fleet pick` then answers "which account, and where", from facts it can
show: "build: work is signed in, the repository is there, 24 cores are idle". It sorts
and explains. It predicts nothing.

## 10. Safety

| If… | Then |
|---|---|
| A machine you added is taken over | It can lie about itself. It can't make this computer run, open or bring forward anything: a report has no place for that, and every command is built here |
| Its text carries escape codes, or marks that hide or reverse text | Cleaned in one place, after decoding, with limits on length and number |
| An agent here reads its session titles | They are marked as another program's text, with the machine's name |
| A machine's name starts with `-` | Refused, and ssh gets `--` before the host |
| This computer is taken over | Your ssh keys are the problem, as before. Fleet adds no key, port or password |
| You want to look and never touch | A second key that can only run `fleet report` (`restrict,command="…"`) |

**What leaves this computer:** which account to refresh or start, the brief when you
move work, and the name you give an account, which goes only to the machines where that
account is signed in, only when you give it, and not with `--here`. Not your rules, your
sessions here, or your other machines.

**What arrives:** folders, sign-ins, limits, session titles and states. No emails, and
no conversation, except a brief you asked for. The brain gets only counts for other
machines, unless you allow more for one of them.

**To fix first**, because it is safe only while everything comes from this computer:

- The panel runs the command it finds inside a suggestion, and brings a window forward
  by process number (`take_step` in the tray). Suggestions must stay home-made.
- `plain_text` in `host.rs` lets some control characters through (U+0080 to U+009F, and
  marks that reverse text). `fleet sessions` prints titles as they come.

## 11. Getting Fleet there

- **`fleet machines add` looks first and asks before it installs.** It says what goes
  where and how to undo it. If you say no, nothing is saved.
- The other machine downloads it. If it has no internet, this computer sends the file
  (3.6 MB, about 30 s on our slow link), checks it there, and puts it in the home folder.
- **Our Linux build is too choosy.** It needs glibc 2.34, so it doesn't start on Red Hat
  8, Ubuntu 20.04 or Debian 11, and there is none for ARM. Static builds for both would
  run anywhere. SQLite and TLS are already compiled in, so this should be simple; we
  haven't tried.

## 12. Left out, and why

| Idea | Why not |
|---|---|
| A hub that machines report to (`RESEARCH.md` §8.9) | A server to run, secure and update, and a new password per machine. Right only for machines ssh can't reach, or for watching while this computer sleeps. It could carry the same reports, so it can still come |
| A Fleet cloud service | Your work's titles on somebody's server, for something ssh does |
| Terminals in Fleet | herdr, tmux and ssh are better at it |
| Building on herdr alone | It forwards its own commands, not Fleet's, and most people don't have it |
| Syncing agents' folders | They hold the sign-ins, and two machines would write one file |
| An ssh library inside Fleet | It would miss parts of your ssh setup, and its security holes would be ours |

## 13. Order

Each step is useful alone.

| Step | Contents | Size | Done when |
|---|---|---|---|
| **0. Prepare** | Machine in ids and JSON (with `ARCHITECTURE.md` step 1), cleaned text, login without a browser, static builds | small | Codex can be signed in over ssh. Nothing looks different |
| **1. Reach** | `fleet machines`, `--on`, installing there | medium | Without typing ssh, you sign in on a server, start work and close the laptop, and the work goes on. No process of Fleet's is left there |
| **2. See** | `fleet report`, `merge`, the panel and pet | medium | A question on another machine shows here within about a minute. No command is slower than before. A machine out of reach never reads as "nothing needs you" |
| *Stop and look* | Do people have a second machine with someone signed in? Do they miss anything? | | |
| **3. Stay connected** | `fleet report --follow` | medium | A minute was too slow, and now it is seconds |
| **4. Move and choose** | A brief for another machine and the check of the code there; machines in `pick` | medium | Work stopped here goes on there, as one thread |

Steps 1 and 2 don't need the loop from `ARCHITECTURE.md` step 3. Step 3 does.

## 14. Risks

1. **Others are ahead.** T3 Code already merges limits and has far more people behind it.
   ADHDev already places work by them. Fleet only has a case where it differs (§1). If
   one of them closes that gap, step 1 may be all that is worth keeping.
2. **Few people need it.** Hence the pause after step 2.
3. **Everyone's ssh is different.** `fleet machines check` must name the exact problem and
   the fix, or this turns into support work.
4. **More accounts on more machines** makes getting around limits easier. Fleet must never
   sell it as that (R6, and `ARCHITECTURE.md` §5). T3 Code
   [leaves out automatic switching](https://github.com/pingdotgg/t3code/blob/main/docs/user/faq.md)
   for the same reason.
5. **Growing into a server manager.** Check new ideas against §3.
6. **OpenAI allows Codex's app server**, which Fleet reads limits from, in local and
   open-source programs but
   [not in commercial or hosted ones](https://learn.chatgpt.com/docs/app-server). A
   paid or hosted Fleet would need another way.

## 15. To decide

1. **The purpose in §1:** completing Fleet's answer, not managing machines.
2. **Asking over ssh once a minute.** No hub, and no open connection at first. This
   changes `RESEARCH.md` §8.9.
3. **Step 0 now**, whatever happens to the rest.
4. **Reach before See.**

## 16. Not known yet

- How many people work on two or more machines.
- Whether Grok's limits can be read on a server without a screen.
- xAI's terms: the page still refuses us.
