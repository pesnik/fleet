## Coding-agent accounts (Fleet)

Agents on this machine run under several accounts. `fleet`
(https://github.com/pesnik/fleet) knows their limits and sessions. It never
makes a model call for you and never switches accounts by itself.

- Before long work, or when a worker stops at a usage limit, run
  `fleet pick --agent <its agent> --json` (ids: `agents` in `fleet status --json`).
  Use the first entry whose `verdict` is `use`. Ask the person before using any
  other.
- To start a worker when the person asks for one: `fleet where --json` says as which
  account and in which folder, then
  `fleet run <account> --in <folder> --detach --json -- "<task>"` opens it in a tab
  of its own and gives back its `pane` and `session_id`. `fleet wait <session_id>`
  returns when it stops working.
- `fleet here --json` says which terminal you are in (`pane`). `hc` is the Herdr
  desktop app. The `herdr` command belongs to Herdr for the terminal, another
  program: "not running" and an unset `HERDR_ENV` say nothing about the app.
- Agents can't resume each other's conversations. To give new work to another
  agent, choose from `fleet pick --json`, ask first, and write it a full brief.
- To move a stopped conversation, run
  `fleet continue <session-id> --as <account> --fresh --plan` (the entry's `account`), then start the
  printed `shell` line in a new pane. Another organization is a reason to ask only
  when the output's `yours` isn't `true`. If the person says it is theirs, record
  it: `fleet accounts mine <account> --yes`.
- To follow workers, run `fleet watch --json`. It emits `session_state` (to
  `limited` or `waiting`), `limit_threshold` and `login_changed` events.
- Never sign homes in or out, and never pass `--yes`, unless the person said to.
