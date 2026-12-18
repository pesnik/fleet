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

Spec: docs/BUILD.md. 0.1 sources kept in docs/v01/ for reference. Contract files rewritten by the coordinator.
