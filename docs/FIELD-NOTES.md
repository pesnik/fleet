# How agents use Fleet

Notes from watching real use. Each entry says what was read, what agents did with Fleet,
where it hurt, and what Fleet can do about it. Names of people, projects, accounts and
machines are left out.

## 21 to 23 December 2026: one person, two days

**What was read.** Every Claude Code transcript that changed in the 48 hours before
23 December, 14:20 UTC, in the 15 homes Fleet follows on one Mac: 454 files, 1.4 GB, 191
sessions. Codex's, Grok Build's and OpenCode's stores on the same Mac were read too. A script
kept only commands, the first 500 characters of each result, and Fleet's hook runs. It
masked secrets, and nothing left the computer. The three servers Fleet knows were out of
reach, so sessions that ran there are seen only through the session that drove them.

**Whose use.** The person is Fleet's author, running agents on Fleet 0.6 and 0.7 for their
own projects. That shows what a heavy user does, not what most people do.

### In short

- **Fleet is used to choose an account and start a worker; everything else goes around
  it.** 244 Fleet calls came from 40 sessions. In the same 48 hours those sessions sent
  about 1,500 commands to herdr to brief, watch and close their workers, and drove the
  workers on a server with ssh, tmux and a script of their own.
- **The pattern is a manager with workers.** A lead session chooses an account, starts a
  worker in a new terminal pane, names it, gives it a brief, reads its screen until it is
  done, and writes all of it down in a Markdown file. When its own context grows, it hands
  over to a new manager. One project's managers were numbered past 50.
- **Fleet's hook is slow, and its message rarely reaches the person.** It took 3.7 s at the
  median, timed out twice in 20 runs, and in 14 of 18 sessions the agent didn't pass the
  warning on.
- **Only Claude Code used Fleet,** through the command line. The MCP server was never
  called, and the skill once. Agents learned Fleet from `--help` (19 reads).
- **The use most asked for is spreading work over accounts.** The person told agents to
  "use all the agents" to go faster, and to continue with Fleet where a worker hit its
  limit. ARCHITECTURE.md §5 is tested hardest here.

### What agents ran

| Command | Calls | Notes |
|---|---|---|
| `fleet pick` | 86 | In 38 sessions, about every 35 minutes in a busy manager. Plain text; 4 with `--json` |
| `fleet status` | 71 | 11 together with `pick` or `sessions` in one command |
| `fleet run` | 41 | 18 typed into a new herdr pane, 6 on a server with `--on --detach`, 3 with `--plan` to take the launch command and run it elsewhere, 7 reading its help |
| `fleet sessions` | 8 | |
| `fleet machines`, `show`, `usage`, `where`, `continue` | 1 to 3 each | `show` hardly at all: the manager read remote screens with its own script |
| `fleet here`, `handoff`, `move`, `stuck` | 0 | `here` and `handoff` came out during these two days |
| MCP tools | 0 | |
| The skill | 1 | |

- 11 of 165 calls to `pick`, `status` and `sessions` asked for JSON. Agents read the text,
  and acted on the command that `pick` prints after its choice.
- Fleet itself failed rarely. Three answers said that a server couldn't be reached. Every
  other refusal came from the person's own hooks or from Claude Code's auto mode.
- Codex had three sessions in the window, OpenCode none, and Grok Build's sessions none
  that called Fleet.

### Where it hurt

**1. The session-start hook is slow and mostly unseen.** It ran 20 times: median 3.7 s,
9 s at the 90th percentile, and twice it was cancelled at its 10 s limit. The cause is
in `hooks.rs`: the hook runs a full sync of all homes before it answers. It spoke in 18
sessions, and in 14 of those the agent didn't mention it to the person in its next six
messages. The warning goes into the agent's context, and the agent keeps it.

**2. Starting a worker takes five or six calls, and the bookkeeping is by hand.** In
order: create a herdr tab, run `fleet run <account> -- --model … --permission-mode …` in
its pane, rename the agent, prompt it with a brief, read its state. `fleet run
--detach` works only with `--on`, so on the same computer the manager has to bring its
own terminal. What it started, in which pane, on which account, and which manager took
over from which, lives in a Markdown file.

**3. Watching is polling.** 345 `herdr agent get`, 289 `herdr pane read` and 90 `herdr
agent list` calls: managers ask again and again whether a worker is done or asks
something.

**4. Workers on a server: a script, an address book, and screens.** The case of
BROKER.md §0. The manager kept its own map of workers to tmux sessions on the server and
panes on the Mac, in a file like `BOX="A:1f2e B:3d4c" MAC="C:<pane> D:<pane>"`. It read
and typed through its own ssh script (46 `capture-pane`, 18 `send-keys`). All its workers
stopped at Claude Code's first-run notes and trust question. When Fleet said a server
couldn't be reached, the agent wrote its own port probe, which Claude Code's auto mode
refused.

**5. Which session runs in that pane?** A project's own hook refused to prompt a worker
because it couldn't tell which session ran in the pane: two workers shared a folder, and
the hook matched by folder. Fleet knows each session's process, but doesn't say which
pane it is in.

**6. Context, for sessions other than one's own.** The same project gates prompts to
workers above about 150k tokens ("send `/clear` first"), and managers hand over to fresh
managers. Fleet knows how large every conversation is, but `fleet here` tells only the
session that asks, and `fleet sessions --json` doesn't say.

**7. The part people want most is where Fleet's rules are strictest.** "Use all the
agents" means many workers over several accounts at once. Fleet chooses an account for
new work, which ARCHITECTURE.md §5 allows. It must not turn into spreading one piece of
work over accounts to get past their limits.

### What Fleet can do

Small, and useful without the broker:

| | Change | Answers | Built |
|---|---|---|---|
| a | The hook reads what the last sync stored, and starts a sync in the background when that is over two minutes old. It also sets `systemMessage`, so the person sees the warning, not only the agent | 1 | Yes: about 0.7 s, down from 3.7 s. Two store queries got cheaper for every command |
| b | `fleet run --detach` on this computer too: a new herdr tab inside herdr, else tmux, with the task as its first message. `--json` returns `pane` and `session_id` | 2 | Yes |
| c | `fleet sessions --json` gains `pane` (herdr or tmux) and `context_tokens`; `fleet sessions --pane <id>` finds one | 5, 6 | Yes |
| d | `fleet wait <session>`, which returns once the session stops working, with the reason: idle, waiting, limited or ended | 3 | Yes |
| e | "Can't reach" says whether the network, ssh's login or Fleet was the trouble, and names the command to run next | 4 | Yes |
| f | A manager's recipe in `fleet --help` and the skill: pick, start, wait, find by pane | all | Yes |

In the broker ([`BROKER.md`](BROKER.md)):

- **herdr is a door.** Most local driving already goes through herdr's own commands, which
  wait for a person's unfinished line and won't type into a blocked program. Where a
  session runs in herdr, Fleet uses them before tmux keys.
- **Addresses and threads** replace the hand-made map of workers, and `parent` and
  `children` the list of managers in the Markdown file.
- **First screens and trust** come to the person as one card (BROKER.md §8 and §9).
- **`fleet send --wait`** makes (d) one step with the message.

### Not seen

- The sessions that ran on the servers, which were out of reach.
- Whether people other than Fleet's author work this way.
- What agents said to the person about Fleet, beyond the hook's warning.
