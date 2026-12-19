---
name: fleet
description: Check coding-agent account limits and move work between accounts with the fleet CLI. Use when a session hit or is near a usage limit, when choosing which account or config home to start work in, when a conversation must continue under another account, when asked which sessions are waiting, stuck or running, or when reporting token usage per account, project or model.
---

# Fleet

`fleet` reads every coding-agent account on this machine (each signed in to a
config home, such as `~/.claude` or a `CLAUDE_CONFIG_DIR`), their usage limits,
and their sessions. It never makes a model call and never switches accounts by
itself.

Add `--json` to any read command; parse that instead of the text output.

## Read

| Need | Command |
|---|---|
| Accounts, limits, where each is signed in | `fleet status --json` (`--refresh` re-reads limits that are old or unknown) |
| Which account to use next, and why | `fleet pick --agent claude --json`: the first entry with `"verdict": "use"`; pass its `account` to `--as` or `fleet run` |
| What is stuck, and the best step for each | `fleet stuck --json`: `suggestions`, most urgent first. A choice with a `command` is for the person to approve, not for you to run unasked |
| Sessions running, waiting on a person, or stopped by a limit | `fleet sessions --json` (`--waiting`, `--limited`) |
| Recent conversations with titles, to find an id | `fleet sessions --recent --json` |
| Token usage | `fleet usage --since 7d --by account\|project\|model\|day --json` |
| A stream of changes (JSON lines) | `fleet watch --json` |

`pick` verdicts: `use`, `ask_first` (the person wants to be asked), `nearly_out`,
`unknown`, `blocked` (at a limit; `available_at` says when it resets),
`not_signed_in`, `never` (the person excluded it). Only `use` may be chosen
without asking.

## Move work to another account

```
fleet continue <session-id> --as <account> --fresh --plan
```

A name always means the account shown under it. To name a folder instead, use
its real name or path (`.claude-work`); the account signed in there can change.


- `--fresh` starts a new conversation with a short brief (request, branch,
  recent commits, last messages, path to the old transcript) instead of
  re-sending the whole history. Prefer it above about 150k tokens of context:
  the new account has none of it cached.
- Without `--fresh` the conversation itself is copied and resumed there.
- `--plan` prepares and prints `argv`, `env`, `cwd` and a `shell` line without
  running anything. Start that in a new terminal or pane. Without `--plan`,
  `fleet continue` runs the agent in the current terminal and asks first.
- `fleet run <account> --plan -- <agent args>` does the same for a new session.

## Rules

- Recommend; never move work to another account, or sign a home in or out,
  unless the person asked for it or already agreed. Show them the `pick` reason.
- Moving work to an account in a different organization lets that
  organization's admins see the conversation. `continue` says so in its notes;
  tell the person before going ahead. They also say when the account is at its
  limit and which one has room.
- Never pass `--yes` on the person's behalf unless they said to go ahead.
- A session whose `status` is `limited` waits for its reset (`limit_resets_at`); it
  does not need to be moved if the person can wait.
- Commands exit non-zero with a message on stderr; with no terminal attached,
  a command that needs a yes fails instead of waiting.
