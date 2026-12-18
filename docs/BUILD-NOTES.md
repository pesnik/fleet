# Build notes

Workers append requests and summaries here.

## Task A (fleet-claude) — worker A

- `ClaudeCode::new()` (id `claude-code`) implements discover, identity, limits (Cached + Probe with cache fallback), sessions and incremental activity per BUILD.md; `ClaudeCode::with_extra_dirs` is the env-free constructor used by tests.
- Tests: `cargo test -p fleet-claude` (2 unit tests for the probe parser, 10 integration tests on the synthetic home in `tests/fixtures/home`). `claude` is never executed in tests; the probe-fallback test scrubs `PATH`.
- Deviations/workarounds (no contract change needed): (1) listing `~` to find `~/.claude-*` uses `std::fs::read_dir` for names only, because `~` is not in the manifest; every path inside is opened through `Host`. (2) Transcript tailing gates each file with `host.metadata` (manifest + credential check) and then streams it with `BufReader`, since `Host::read_from` loads the rest of the file into memory (multi-GB logs). Suggestion for the coordinator: add a streaming/ranged read to `Host`.
- Cursor = `{ "<path>": offset }`; files that vanish drop out of it. Dedupe is within a call; across calls the store must keep the larger-`output_tokens` duplicate.
- Not done: `login_expires_at` is always None (needs credentials/CLI); no `claude auth status` classification.
- `cargo clippy --workspace -- -D warnings` currently fails in fleet-core `store.rs:373` (`map_or`) and `sync.rs:90` (`map_err(Into::into)`), which are worker B's files. `cargo clippy -p fleet-claude --no-deps --all-targets -- -D warnings` is clean.

## Worker B: store, sync, CLI, API, MCP

- **Works:** `Store` (SQLite WAL, `events` + `cursors`; projections `profiles`, `quota_groups`, `sessions`, `usage`), `sync`/`sync_at` with the probe policy (pass 1 passive read of all profiles, pass 2 at most one probe per quota group, only if the group's newest limit is older than `min_probe_interval_secs`), CLI (`status/sessions/usage/profiles/sync/serve/mcp`, all with `--json`, `status --check` exit codes), axum API (127.0.0.1, bearer token in `<data dir>/fleet/token` 0600, Host check, 60 s cached sync on its own DB connection), hand-rolled MCP (3 read-only tools).
- **Design choices:** sessions are stored as one `session_snapshot` event per profile (full list; unchanged snapshots are not repeated), so an empty snapshot correctly means "no sessions". Limit and identity observations are deduplicated on their content (same source and `observed_at`), so repeated cached reads don't grow the log. MCP output strips `email` keys (it goes to a model); CLI/API JSON keeps them. `status --json` is `{groups, errors}`.
- **Not done:** no frozen-contract change requests. Tests use a fake adapter; the real adapter was not exercised beyond an empty-HOME smoke run.
- **Test:** `cargo test --workspace`; smoke: `HOME=$(mktemp -d) FLEET_DB=/tmp/x.db target/debug/fleet status --check` (exit 20 = no data).
- **Incident:** I ran workspace-wide `cargo fmt`, which reformatted the frozen `fleet-core/src/{adapter,host}.rs` (and may have touched `fleet-claude/**`, which the other worker was editing). I restored adapter.rs/host.rs by hand to their previous text; the coordinator should check `fleet-claude` formatting/state. The repo has no commits yet, so I could not diff.

## Coordinator review (2026-12-18)

- Host gained `open_at` (streaming read from an offset) and `glob` (manifest-checked); the adapter no longer touches the filesystem directly.
- Limits from different sources are matched on normalized kind + scope (a cache's `five_hour` and a probe's `session` are one row; the freshest wins).
- Probe attempts are throttled per quota group even when they fail; profiles with no signed-in identity are never probed.
- `sync(.., activity)`: status, sessions and profiles skip transcript ingestion (status went from ~40 s to <1 s on a slow disk); usage, sync, serve and the MCP usage tool ingest.
- Plain-text output masks email addresses inside organization names unless `--show-email`.
- Verified on a real machine with 13 profiles: 8 quota groups, matching `claude -p /usage`.
- Known gaps: `login_expires_at` unknown; probes leave an empty `<cache>/fleet/probe` project folder in each probed profile (created by Claude Code); first `usage` run on a large history is slow.

## 0.1 superseded (2026-12-18)

- **Defect:** limits and usage were keyed on config dirs, and dirs were found by one naming habit (`~/.claude-*`). On real data, 6 of 10 dirs mixed several accounts' usage, and signed-out or stale dirs showed up as separate "groups".
- **Missing:** each home's login timeline; Claude Code's own owner stamps (`session-owner`, `api-request-route`); conversations copied or continued across homes; backends other than Anthropic.
- **Replacement:** the account-centric model in `docs/RESEARCH.md` §6.1 (practices P1–P10, rules M1–M8), §8.1 and §8.3–8.5. Not published until it's rebuilt.

# 0.2 build (accounts, not folders)

Spec: docs/BUILD.md. 0.1 sources are in git history (commit 3318563). Contract files rewritten by the coordinator.

## Task A (0.2 fleet-claude) — worker A

- `ClaudeCode` now implements the 0.2 `AgentAdapter`: discover (default, xdg, fleet, env, claude-dash, cloak, claudenv; only the first four kinds are `auto`), `home_at`, `login` (Cached from `oauthAccount`; Probe adds `claude auth status --json`, parser unit-tested), limits/sessions (home_id, `account` left None), activity with `session-owner` / `api-request-route` stamps (cursor `{canonical path: {o,a,p,c}}`, subagents inherit the parent's owner, symlinked trees deduped by canonical path), `login_command`, `launch_command`, `continue_session` (3 warnings in spec order; refuses targets outside the manifest via `copy_new`).
- API: `ClaudeCode::new()`, `with_extra_dirs(Vec<PathBuf>)` (also honours `FLEET_CLAUDE_DIRS`), plus `ClaudeCode::custom(fleet_homes_dir, env_dirs, extra_dirs)`, an env-free constructor that tests use so nothing reads the real data dir. No contract changes requested.
- Choices: `Home.path` is the canonical path when the manifest can read it, else the path as given (`Home.id` always uses the canonical path). The default home is `layout == "default"` or `~/.claude`; commands remove `CLAUDE_CONFIG_DIR` for it. If `login(Probe)` can't run `claude`, it falls back to the state-file observation. Spec followed literally for auth status: a kept account is not dropped for `ApiKey` or third-party providers, only on an `orgId` mismatch; the kernel may want to treat those as non-subscription.
- `login_expires_at` is set only from auth status. Cursor entries for vanished files are dropped.
- Tests: 6 unit + 19 integration (`cargo test -p fleet-claude`); `claude` is never executed (the one probe-fallback test scrubs `PATH`, and is a single test so threads can't race on it). `cargo clippy -p fleet-claude --all-targets -- -D warnings` is clean.

## Task B (store, sync, CLI, API, MCP) — worker B

- **store.rs:** new schema (`events` for homes/logins/limits/session snapshots; typed `requests`; `homes` with `followed|proposed|ignored`; `logins` timeline; `labels`; `cursors`). A 0.1 db (`events.profile_id`) is renamed `fleet.db.v01`. Attribution on insert: Stamped kept, else the home's login interval at `ts` (`Timeline`), else `Unknown`; a later stamped copy upgrades a Timeline/Unknown row, larger `output_tokens` wins, first home wins. Projections `accounts`, `homes`, `login_history`, `sessions`, `usage` (by account|home|project|model|day|session|provider, with stamped/timeline/unknown counts); `resolve_account` (exact label, else key/id prefix + home label, ambiguity lists candidates) and `resolve_home`.
- **sync.rs:** discover→upsert (decisions survive), then per followed home: login(Cached)→timeline, limits(Cached) with `account` = the login at `observed_at` (this pass's login if before the first observation; signed-out → no account, so ignored), sessions, activity. Probe mode: per account, one signed-in home, throttled by `probe:<account>` cursor + newest limit age; `login(Probe)` first (if the account no longer matches, the limits probe is skipped), plus `login(Probe)` for homes whose login changed. A home whose state file disappeared is recorded as signed out. Library no longer prints; the CLI prints `report.errors` to stderr.
- **CLI:** all commands in BUILD.md; `fleet usage` defaults to `--by account`; `status --json` is `{accounts, not_signed_in, proposed_homes, errors}`. `fleet continue` finds the session via stored requests/snapshots; the copy happens (via the adapter) before the `Continue? [y/N]` prompt, as specified. `homes add` / `account add --home` pass the new path to `ClaudeCode::with_extra_dirs` so the manifest allows it; later runs pass the followed homes with layout `user`. MCP: `fleet_status|homes|sessions|usage`, emails removed and email-like org names masked. API: `/v1/{status,accounts,homes,sessions,usage}`.
- **Tests:** 20 in fleet-core (timeline, attribution, copy dedupe, accounts projection, proposed/followed + rediscovery, labels/resolution, sync probe policy/login changes, old-db move), 13 in fleet-cli. Smoke-tested on a synthetic HOME with the real adapter (no `claude` executed).
- **Known gaps / notes:** no contract-change requests. A cached limit written by account A and read after a switch to B is attributed to A only if the observation time precedes B's first seen interval. `fleet account add` and `fleet run`/`continue` (interactive launches) are not exercised in tests. Request `home` grouping uses the first home that held the request.

## Coordinator review of 0.2 (2026-12-18)

- Fixed: probe scopes that arrive as objects (`{"model":{"display_name":"Fable"}}`) were read as "no scope" and hid the unscoped weekly window; `fleet homes …` now discovers before acting (fresh installs had nothing to adopt); declining `fleet continue` removes the copies it made.
- Verified on a test machine with 13 homes: 4 current logins shown once each with the homes they're signed in at; signed-out homes listed separately (an expired default login is detected by `auth status`); one account in two orgs shown as two.
- Attribution over ~208k requests: 97 % stamped from `session-owner`, the rest unknown (a home with no subscription login, and old transcripts). One home's history splits into the 10 accounts that passed through it. Full first ingestion: ~2 min on a slow disk.
- Known gaps: requests in homes without owner stamps stay unknown (no timeline before Fleet first observed them); `account add`, `run` and `continue` launches are exercised by hand only.
