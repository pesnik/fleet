# Phase 0 build spec

Read `docs/RESEARCH.md` §4 (rules R1–R9) and §8.0–8.5 first. Goal of phase 0: a `fleet` binary that shows correct, deduplicated usage limits, live sessions and token usage for every local Claude Code profile, plus a localhost API and an MCP server, on a kernel that knows nothing about Claude.

## Ground rules (all workers)

- **Contract files are frozen:** `crates/fleet-core/src/{model,adapter,host}.rs`. If you need a change, append a short request to `docs/BUILD-NOTES.md` and work around it; the coordinator decides.
- **Own only your files** (listed per task). Don't edit the other worker's files.
- **R1:** never open credential files or the Keychain, never print emails/tokens. All adapter file and process access goes through `fleet_core::Host` (it refuses credential paths).
- **Never** run `claude` with a prompt that triggers a model call. The only allowed invocation is the `/usage` probe below. Don't use real user data in fixtures or tests: build synthetic homes under a temp dir with `Host::with_home`.
- Keep dependencies few. Stable Rust 1.80+. `cargo fmt`, `cargo clippy --workspace -- -D warnings` and `cargo test --workspace` must pass before you report done.
- Be economical: no speculative abstractions, no docs beyond rustdoc on public items and a short section in your crate's README.md.
- When done, append a 5–10 line summary to `docs/BUILD-NOTES.md` (what works, what doesn't, how to test).

## Task A: Claude Code adapter (`crates/fleet-claude/**`)

Replace the placeholder `ClaudeCode` in `crates/fleet-claude/src/lib.rs` (split into modules as you like). Public API: `fleet_claude::ClaudeCode::new()` implementing `fleet_core::AgentAdapter` with id `"claude-code"`.

**Manifest:** reads `~/.claude.json`, `~/.claude`, `~/.claude/**`, `~/.claude-*`, `~/.claude-*/**`, `~/.config/claude`, `~/.config/claude/**`, plus dirs from env `FLEET_CLAUDE_DIRS` (colon-separated, `~` allowed); runs `claude`; vendor_terms: `https://code.claude.com/docs/en/legal-and-compliance`, `https://www.anthropic.com/legal/aup`, `https://www.anthropic.com/legal/consumer-terms`; `min_probe_interval_secs: 900`.

**discover:** profiles are
- default: home `~/.claude`, state file `~/.claude.json`, label `default` (include if either exists);
- every `~/.claude-*` dir that contains `.claude.json` (state file `<dir>/.claude.json`), label = suffix after `.claude-`;
- `~/.config/claude` if it contains `projects/`; and `FLEET_CLAUDE_DIRS` entries.
Profile id = `claude-code:<absolute home>`. Deduplicate by canonical path.

**identity** (file only): from state file `oauthAccount` object: `accountUuid`→account_id, `organizationUuid`→org_id, `organizationName`→org_name, `emailAddress`→email, plan from `organizationType` with a leading `claude_` stripped (e.g. `claude_team`→`team`) else `billingType`. auth = `Subscription` when `oauthAccount` exists, else `Unknown`. Return None if no state file. observed_at = file mtime.

**limits(Cached):** state file `cachedUsageUtilization` = `{ fetchedAtMs, utilization: { <key>: {...} | null, ... } }`. For every key whose value is an object with a numeric `utilization`:
- `five_hour` → kind Rolling; `seven_day` → Weekly; `seven_day_<x>` → Weekly with scope `<x>`; any other → Other. native_kind = key. percent = `utilization_precise` if present else `utilization`. resets_at = `resets_at` (RFC 3339 string or null). unit Percent. source Cache. observed_at = `fetchedAtMs`.
- `extra_usage` object with `is_enabled: true` → kind Credits, percent = `utilization`, used = `used_credits`, limit = `monthly_limit`.
Skip nulls and non-objects (`pace`, `indicator`, …). Unknown keys must not break parsing.

**limits(Probe):** run `claude -p /usage --output-format stream-json --verbose --no-session-persistence` via `host.run`, cwd `host.cache_dir()/probe`, timeout 60 s. Env: for the default profile **remove** `CLAUDE_CONFIG_DIR` (`("CLAUDE_CONFIG_DIR", None)`, because setting it to `~/.claude` would select a different login); for others set it to the profile home. Parse stdout as JSON lines; the line with a top-level `usage_report` holds `usage_report.rate_limits.limits[]` items `{kind, group, percent, resets_at, scope, severity, is_active}` and `usage_report.rate_limits.extra_usage {is_enabled, monthly_limit, used_credits, utilization, currency}`. Map: kind `session` → Rolling; group `weekly` → Weekly; else Other; native_kind = `kind`; scope = `scope`; severity kept; source UsageProbe; observed_at = now. extra_usage as above when enabled. If the probe fails or yields no report, fall back to Cached results.

**sessions:** `<home>/sessions/*.json` (ignore anything that isn't `<digits>.json`). Fields (all optional except pid): `pid` number, `sessionId`, `cwd`, `name`, `status` (`busy`→Working, `idle`→Idle, `waiting`→Waiting, `shell`→Shell, else Unknown), `version`, `startedAt` and `statusUpdatedAt` (epoch **milliseconds**). `alive`: on unix `libc::kill(pid, 0) == 0` (add `libc` as a `cfg(unix)` dependency); elsewhere `true`. Return all, alive or not.

**activity:** transcripts are `<home>/projects/<project-slug>/<session>.jsonl` and subagent logs at `<home>/projects/<slug>/<session>/subagents/*.jsonl`. Count lines with `"type":"assistant"`:
- dedupe key `request_id = "<message.id>:<requestId>"` (streaming repeats a message across lines; keep the one with the largest `output_tokens`); skip `message.model == "<synthetic>"`;
- `message.usage`: `input_tokens`, `output_tokens`, `cache_read_input_tokens`, `cache_creation.ephemeral_5m_input_tokens` / `ephemeral_1h_input_tokens` (fall back to `cache_creation_input_tokens` as 5m when the split is missing), `output_tokens_details.thinking_tokens` (optional), `speed`, `inference_geo`;
- top level: `timestamp` (RFC 3339), `sessionId`, `cwd` → project, `gitBranch`, `isSidechain` → is_subagent (also true for files under `subagents/`), `effort`.
- **Incremental:** cursor JSON = `{ "<file path>": <byte offset> }`. Read only from the stored offset (`host.read_from`), consume only complete lines, store the new offset; if a file shrank, restart it at 0. Malformed lines are skipped, never fatal. It must handle several GB in total: stream, don't load everything at once.

**Tests:** fixtures under `crates/fleet-claude/tests/fixtures/` (synthetic, no real ids or emails) covering: discovery of default + named profiles, identity, both limit formats (including a null window and an unknown key), the probe parser (unit-test the parser function on a captured-style string; don't execute `claude` in tests), sessions mapping, transcript dedupe and incremental cursor (append a line, second call returns only it), and that `.credentials.json` is never read.

## Task B: store, sync, CLI, API, MCP (`crates/fleet-core/src/{store,sync}.rs`, `crates/fleet-core/Cargo.toml`, `crates/fleet-cli/**`)

**store.rs** (rusqlite with `bundled` feature): append-only log + projections. Default db `dirs::data_local_dir()/fleet/fleet.db`, override with env `FLEET_DB`; WAL mode.
- Table `events(id INTEGER PRIMARY KEY, recorded_at TEXT, agent TEXT, kind TEXT, profile_id TEXT, dedupe_key TEXT, data TEXT)`; unique index on `(kind, dedupe_key)` where dedupe_key is not null. Requests use `agent:request_id` as dedupe_key (later duplicates replace earlier ones only if `output_tokens` is larger). Limits, identities, profiles and sessions are always appended (they're observations).
- Table `cursors(agent, profile_id, cursor TEXT, PRIMARY KEY(agent, profile_id))`.
- Projections (pure functions over the log, fine to implement with SQL):
  - `profiles()`, latest `identity` per profile;
  - `quota_groups(now)`: group profiles by `Identity::quota_group()` (profiles without one form their own group). For each group pick, per `(native_kind, scope)`, the limit with the newest `observed_at` across all profiles of the group. If `resets_at < now`, report percent 0 with `reset_passed: true`. Include for each limit its `source` and age in seconds.
  - `sessions(alive_only)`: the latest snapshot per profile (each sync records a full snapshot; a session absent from the newest snapshot is gone);
  - `usage(since, group_by)` with group_by ∈ project | model | day | profile | session: sums of every token field plus request count.
- Return serde-serializable structs; the CLI, API and MCP all print these.

**sync.rs:** `sync(registry, host, store, mode)` → for each adapter: discover → identity → limits → sessions → activity (with stored cursor) → append events; fill `LimitWindow.group` from the identity. **Probe policy** when mode is Probe: per quota group, probe at most one profile, and only if the group's newest limit is older than the adapter's `min_probe_interval_secs`; all other profiles use Cached. Errors in one profile are logged and skipped.

**CLI** (`clap` derive), binary `fleet`, every command supports `--json`:
- `fleet status [--probe] [--check]`: syncs (Cached, or Probe with `--probe`), then prints one block per quota group: agent, profile labels, plan/org, each limit as `percent`, `resets in 2h13m`, source + age. With `--check` exit codes: 0 ok, 10 any limit ≥ 80%, 11 any ≥ 100%, 20 no limit data, 30 error.
- `fleet sessions [--all] [--waiting]`, `fleet usage [--since 7d] [--by project|model|day|profile|session]`, `fleet profiles`, `fleet sync [--probe]`.
- Never print email addresses in non-JSON output except with `--show-email`; JSON output includes them (local use).
- `fleet serve [--port 7878]` (tokio + axum): bind 127.0.0.1 only; require `Authorization: Bearer <token>` where token is read from / generated into `<data dir>/fleet/token` with 0600 perms; reject requests whose `Host` header isn't `127.0.0.1:<port>` or `localhost:<port>` (DNS rebinding). `GET /v1/status`, `/v1/sessions?all=&waiting=`, `/v1/usage?since=&by=`, `/v1/profiles`, `/healthz` (no auth). Background cached sync every 60 s.
- `fleet mcp`: stdio MCP server, hand-rolled JSON-RPC 2.0 (no SDK): `initialize` (protocolVersion `2025-06-18`, capabilities `{tools:{}}`, serverInfo), `notifications/initialized`, `tools/list`, `tools/call`, `ping`. Read-only tools: `fleet_status`, `fleet_sessions {waiting?: bool}`, `fleet_usage {since?: string, by?: string}`; results as one text content block of pretty JSON. Each call does a cached sync first. Log to stderr only.
- Tests: store projections on synthetic events (group dedupe + freshest wins + reset_passed), cursor round-trip, MCP request/response unit tests, Host-header check. Use the placeholder adapter or a fake adapter defined in tests; the real adapter lands in parallel.
