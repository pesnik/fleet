---
name: fleet
description: See every coding agent and account on this machine and on others the person added, their usage limits and their sessions, and start workers, with the fleet CLI. Use when asked to start a worker, a helper or another agent, also "in Herdr" or in the Herdr app, when a session hit or is near a usage limit, when choosing which account or which agent should do new work, when a conversation must continue under another account, when asked which agents are available or which sessions are waiting, stuck or running, when work should run on another machine or server, when your own conversation has grown long or its account is running out and the work should be handed to a new session, or when reporting token usage per account, agent, project or model.
---

# Fleet

`fleet` knows the coding agents on this machine, the accounts each is signed in
to, their usage limits and their sessions. An account is signed in in a config
folder of its agent (a "home"). Fleet never makes a model call for you and never
switches accounts by itself.

## Which terminal you are in

`fleet here --json` says it in `pane`; its `mux` is `hc` for the Herdr desktop app,
`herdr` for Herdr in a terminal, or `tmux`. Those are two Herdrs: the `herdr`
command knows only its own, so its "server is not running" and an unset `HERDR_ENV`
say nothing about the app. In the app, `hc read <id>` prints a terminal's screen.

`fleet run … --detach` and `fleet handoff` find the right one themselves and open a
tab there. Prefer them to `hc run`: what that starts has no tab, and ends with you.

## Reading

Add `--json` to any read command; parse that instead of the text output.

| Need | Command |
|---|---|
| Accounts, limits, where each is signed in | `fleet status --json` (`--refresh` re-reads limits that are old or unknown) |
| Which agents there are | `fleet status --json`: `agents` maps each id to its name; every account has its `agent` |
| Which account can go on with your work | `fleet pick --agent <your own agent id> --json`: the first entry with `"verdict": "use"`; pass its `account` to `--as` or `fleet run` |
| Who has room for new work, any agent | `fleet pick --json` without `--agent` |
| Where to start new work on a project: computer, folder and account | `fleet where [project] --json`: the first of `spots`, with its `why` and the `command` to propose |
| Which session you are, how large it is, and whether to go on in it | `fleet here --json`: `advice` with its reasons in `why`. Never work this out from the folder: several sessions may share one |
| What is stuck, and the best step for each | `fleet stuck --json`: `suggestions`, most urgent first. A choice with a `command` is for the person to approve, not for you to run unasked |
| Sessions running, waiting on a person, or stopped by a limit | `fleet sessions --json` (`--waiting`, `--limited`). Each has `pane` (its `mux`: `herdr`, `tmux`, or `hc` for the Herdr app) and `context_tokens` when Fleet knows them |
| Which session runs in a terminal pane | `fleet sessions --pane <id> --json` (herdr's pane id, tmux's `%3`, or `t7` in the Herdr app) |
| When a session is done | `fleet wait <session> --json`: returns once it is idle, waiting on the person, at a limit or ended (`state`). Use it instead of reading its screen again and again |
| Recent conversations with titles, to find an id | `fleet sessions --recent --json`; with `--anywhere` on the other machines too |
| Token usage | `fleet usage --since 7d --by account\|agent\|project\|model\|day --json` |
| A stream of changes (JSON lines) | `fleet watch --json` |

`yours` on an account says who can look into it. `true`: the person alone runs its
organization. `false`: other people run it too. `null`: Fleet doesn't know.

`pick` verdicts: `use`, `ask_first` (the person wants to be asked), `nearly_out`,
`unknown`, `blocked` (at a limit; `available_at` says when it resets),
`not_signed_in`, `never` (the person excluded it). Only `use` may be chosen
without asking.

## Move work to another account

```
fleet continue <session-id> --as <account> --fresh --plan
```

A name always means the account shown under it. To name a folder instead, use
its real name or path; the account signed in there can change.

- `--fresh` starts a new conversation with a short brief (request, branch,
  recent commits, last messages, path to the old transcript) instead of
  re-sending the whole history. Prefer it above about 150k tokens of context:
  the new account has none of it cached.
- Without `--fresh` the conversation itself is copied and resumed there.
- `--plan` prepares and prints `argv`, `env`, `cwd` and a `shell` line without
  running anything. Start that in a new terminal or pane. Without `--plan`,
  `fleet continue` runs the agent in the current terminal and asks first.
- `fleet run <account> --plan -- <agent args>` does the same for a new session.

## Hand your work to a new session

When a long piece of work reaches a natural stop (a commit, a finished step, the
person changes the subject) or the person asks how full your context is, run
`fleet here --json`. Not on every turn.

- `go_on`: carry on, and don't bring it up.
- `hand_over_soon`: finish the step you are in, then tell the person in one line
  and offer to hand over.
- `hand_over_now`: the account is about to stop you: offer it at once, while you
  can still write notes.

After a yes:

1. `fleet handoff` says what to write. Write it from what you know and have
   checked, and say what you never tested. No passwords or keys.
2. `fleet handoff --notes -`, with the notes on standard input. Fleet adds the
   repository's state and opens the new session in a new tab, or prints a command:
   give that to the person. `--as <account>` picks another account, of any agent.
3. Stop working on it here, and say where it goes on.

For another computer, use `fleet move <session> --to <machine>`.

## Give new work to another agent

A conversation stays with its agent: no agent can resume another's. A separate
piece of work can go to any of them, and that helps when none of your agent's
accounts has room, or the person wants another agent on it.

1. Find an account with room: `fleet pick --json`, and look at `agent`.
2. Propose it, with the agent, the account and the reason. Start only after a yes;
   being asked for a worker is that yes.
3. Write what the other agent needs, since it has seen nothing: the goal, the
   folder and branch, what is done, what is left, how to check it.
4. `fleet run <account> --in <folder> --detach --json -- <arguments>` starts it in a
   pane of its own (a new tab in herdr or the Herdr app, else tmux) and gives back
   its `pane` and `session_id`. With `"state": "waiting"` it asks something before it
   begins, such as whether to trust the folder: `screen` says what. Tell the person, and
   never answer it for them. `--plan` instead prints how to start it. The arguments
   are that agent's own: see its `--help` for passing a first message.
5. `fleet wait <session_id>` returns when it stops working. Read what it did in its
   files or its screen then, once, and tell the person if it asks something.

Two agents editing one working tree get in each other's way: give the other one
its own worktree or branch. Write down which session does what only if Fleet
can't tell you: `fleet sessions --json` already says where each one runs.

## Work on another machine

The person may have added machines (`fleet machines --json`; add one only when they
ask). Fleet does the ssh: don't open connections yourself.

- `fleet status`, `sessions` and `stuck` with `--json` cover every machine. An entry
  with `machine` is there, one without is here. `as_of` on a session means its machine
  hasn't answered since: don't report it as how things are now.
- `fleet where [project] --json` compares all computers: who has the code, room and an idle
  processor. Propose its first spot with the reasons; an empty `folders` means that Fleet
  knows no copy of the code there.
- `fleet pick --on <machine> --json`: the accounts that can work there.
- In `fleet machines --json`, `tmux: false` means that `--detach` can't work there, and
  `missing_agents` aren't installed. Installing anything there, Fleet too
  (`fleet machines add <name> --install`), needs the person's yes.
- `fleet run <account> --on <machine> --in <folder there> --detach -- "<task>"` starts an
  agent there in the background. Same rule as for any other agent: propose it, and start
  it only after a yes. The code has to be there already; use git to bring it.
- `fleet show <session> --on <machine> --print` reads its screen. If it asks something,
  tell the person: never answer another agent's question for them.
- `fleet move <session> --to <machine> --plan` shows, as JSON, what moving a conversation
  with its project to another computer would do (`--to here` brings one back). Show the
  person `stays_behind` and `notes`; offer to commit and push first. After their yes:
  the same with `--yes --detach --prompt "<what to do there>"` instead of `--plan`. To
  move your own conversation, finish your turn first: it can't go while you work.
- `fleet continue <session> --as <account> --fresh --on <machine>` moves it to another
  account signed in on that same machine.

## Rules

- Recommend; never move work to another account, or sign a home in or out,
  unless the person asked for it or already agreed. Show them the `pick` reason.
  "Continue this under another account" is that yes: do it, don't ask again.
- A different organization is not by itself a reason to ask or to hold back. Every
  account in Fleet is one the person signed in to, and Fleet's `yours` is the
  authority on who else can look in, not the organization's name:
  - `true`: nobody else. Don't bring it up.
  - `false` or `null`: say once that its admins may see the conversation.
  - If the person answers that it is theirs, record it with
    `fleet accounts mine <account> --yes` (or `--all --yes` if they said all), go
    on, and never ask about it again. Don't record it on a guess.
- The notes of `continue` say when the account is at its limit, and which one has
  room. Tell the person.
- Never pass `--yes` on the person's behalf unless they said to go ahead.
- A session whose `status` is `limited` waits for its reset (`limit_resets_at`); it
  does not need to be moved if the person can wait.
- Commands exit non-zero with a message on stderr; with no terminal attached,
  a command that needs a yes fails instead of waiting.
