# fleet-claude

Adapter (id `claude-code`) that maps local Claude Code data onto the Fleet model.

- **Profiles:** `~/.claude` (+ `~/.claude.json`), `~/.claude-*` dirs with a `.claude.json`, `~/.config/claude`, and `FLEET_CLAUDE_DIRS` (colon-separated).
- **Limits:** `Cached` reads `cachedUsageUtilization` from the state file. `Probe` runs `claude -p /usage …` (no model call) and falls back to the cache on any failure.
- **Sessions:** `<home>/sessions/<pid>.json`, liveness via `kill(pid, 0)`.
- **Activity:** transcripts tailed with a `{path: byte offset}` cursor; only complete lines are consumed; requests are deduplicated on `message.id:requestId`.
- Credential files are never opened (the host refuses them). Tests use synthetic homes copied from `tests/fixtures/home`; `claude` is never executed.

Test: `cargo test -p fleet-claude`.
