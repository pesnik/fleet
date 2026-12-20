# 0.2 build spec: accounts, not folders

Read `docs/RESEARCH.md` §4 (rules R1–R9), §6.1 (practices P1–P10, model rules M1–M8) and §8.1–8.5 first. 0.1 keyed everything on config dirs; 0.2 keys limits, usage and cost on **accounts**, gives each **home** (config dir) a login timeline, and attributes each request from Claude Code's own owner stamps. The 0.1 code is in git history (commit `3318563`) for reference: reuse what still fits (probe parsing, limit mapping, transcript tailing, axum server, MCP framing, rendering).

## Ground rules (all workers)

- **Contract files are frozen:** `crates/fleet-core/src/{model,adapter,host,lib}.rs`. Need a change? Append a request to `docs/BUILD-NOTES.md` and work around it.
- **Own only your files.** Run `cargo fmt -p <your crate>` (never workspace-wide `cargo fmt`; it rewrites other workers' files).
- **R1:** never open credential files, `settings.json` (it can hold `ANTHROPIC_AUTH_TOKEN`) or the Keychain; never print emails or tokens. All adapter file/process access goes through `fleet_core::Host`.
- **Never** run `claude` in a way that makes a model call. Allowed: `claude -p /usage …` (probe), `claude auth status --json`, and the interactive `login_command` / `launch_command` / `continue` launches that the *user* triggers. Tests never execute `claude` and never read real user data: build synthetic homes under a temp dir with `Host::with_home`.
- Stable Rust; `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` must pass at the end (the other crate may be mid-rewrite; at minimum your own crate must be clean).
- Be economical: no speculative abstractions. When done, append a 5–10 line summary to `docs/BUILD-NOTES.md`.

## Task A: Claude Code adapter (`crates/fleet-claude/**`)

Rewrite `ClaudeCode` against the new `AgentAdapter` trait. Public API: `ClaudeCode::new()` and `ClaudeCode::with_extra_dirs(Vec<PathBuf>)` (homes the user added; they must be readable and writable under the manifest). Adapter id `"claude-code"`, vendor for account keys `"anthropic"`.

**Manifest:** reads `~/.claude.json`, `~/.claude`, `~/.claude/**`, `~/.claude-*`, `~/.claude-*/**`, `~/.config/claude`, `~/.config/claude/**`, `~/.cloak/profiles`, `~/.cloak/profiles/**`, `~/.claudenv/accounts`, `~/.claudenv/accounts/**`, the Fleet homes dir `dirs::data_local_dir()/fleet/homes/claude-code` (+ `/**`), `FLEET_CLAUDE_DIRS` entries and extra dirs (+ `/**`). writes: the `projects/**` subtree of every one of those home patterns. runs: `claude`. vendor_terms as in 0.1. `min_probe_interval_secs: 900`.

**discover** (rule M6: propose, don't assume). Return `Home`s, deduplicated by canonical path, id `claude-code:<canonical path>`:

| Layout | Where | `auto` | label |
|---|---|---|---|
| `default` | `~/.claude` (state file is `~/.claude.json`) if either exists | true | `default` |
| `xdg` | `~/.config/claude` if it contains `projects/` | true | `xdg` |
| `fleet` | each dir in the Fleet homes dir | true | dir name |
| `env` | `FLEET_CLAUDE_DIRS` (colon-separated, `~` allowed) | true | dir name |
| `claude-dash` | `~/.claude-*` dirs containing `.claude.json` | **false** | suffix after `.claude-` |
| `cloak` | `~/.cloak/profiles/*` containing `.claude.json` or `projects/` | **false** | dir name |
| `claudenv` | `~/.claudenv/accounts/*` containing `.claude.json` or `projects/` | **false** | dir name |

Use `host.glob` / `host.exists`; never touch the filesystem directly. `home_at(path, layout)`: canonicalize, label = dir name, `auto: true`.

**State file:** `~/.claude.json` for the `default` home, `<home>/.claude.json` otherwise.

**login(Cached):** from the state file's `oauthAccount`: `account = account_key("anthropic", accountUuid, Some(organizationUuid))`, `auth: Subscription`, `org_name`, `email`, plan = `organizationType` without a leading `claude_` else `billingType`, `provider: Some("anthropic")`, `source: StateFile`, `observed_at: now`. State file without `oauthAccount` → `auth: None`, account None. No state file → `Ok(None)`.

**login(Probe):** the Cached observation, then run `claude auth status --json` (timeout 30 s; env as for the probe below) and override: `loggedIn:false` → `auth: None`, account None; `authMethod` `"claude.ai"` → Subscription, values containing `console` → ConsoleProfile, containing `api` → ApiKey, `"none"` → None; `apiProvider` `"firstParty"` → provider `anthropic`, `bedrock`/`vertex`/`foundry` → that name with `auth: ThirdPartyProvider`; `subscriptionType` → plan; `loginExpiresAt` → login_expires_at; `source: AuthStatus`. Its output has no account UUID: keep the state file's, but drop it if `orgId` disagrees with the state file's org. Never log the JSON (it contains the email).

**Which reading counts (sync, every agent):** the agent's CLI (`source: AuthStatus`) answers for the moment it is asked and outranks its state file, which can keep a sign-in the CLI no longer has. Once the CLI has spoken for a home, a state-file reading that repeats the claim it overruled is not recorded; a file that names someone new is recorded at once. (Kept per home as the `fleet` cursor `login_file:<home>`; no schema change.)

**limits:** as 0.1 (cached `cachedUsageUtilization`; probe `claude -p /usage --output-format stream-json --verbose --no-session-persistence`, cwd `host.cache_dir()/probe`, 60 s, fallback to cached). New field names: `home_id`; leave `account` None (the kernel fills it). Probe env: the default home removes `CLAUDE_CONFIG_DIR`; others set it to the home path.

**sessions:** as 0.1 with `home_id`.

**activity** (rules M3–M5). Transcripts: `<home>/projects/<slug>/<session>.jsonl` and `<home>/projects/<slug>/<session>/subagents/*.jsonl`; key everything by **canonical path** (so a `projects/` tree symlinked into several homes is one source). Read with `host.open_at` from the stored offset, complete lines only; files that shrank restart at 0; malformed lines are skipped. Per file keep the current **owner** and **route**:
- `{"type":"session-owner","accountUuid":…,"organizationUuid":…}` sets owner = `account_key("anthropic", accountUuid, Some(organizationUuid))`;
- `{"type":"api-request-route","provider":…,"credential":…}` sets provider/credential (`"unrecorded"` → None);
- `"type":"assistant"` lines become requests exactly as in 0.1 (dedupe `message.id:requestId`, keep the larger `output_tokens`, skip model `<synthetic>`), plus `account` = current owner with `attribution: Stamped`, or `Unknown` if no owner line seen yet; `provider`/`credential` from the current route. A subagent file with no owner line of its own inherits its parent transcript's latest owner (still `Stamped`).
- Cursor JSON: `{ "<canonical path>": { "o": offset, "a": owner|null, "p": provider|null, "c": credential|null } }`.

**login_command(home):** `claude auth login`, env `CLAUDE_CONFIG_DIR` (removed for `default`, set otherwise). **launch_command(home, args):** `claude <args>`, same env.

**continue_session(from, to, session_id):** find `from/projects/*/<session_id>.jsonl` (error if absent). Target `to/projects/<same slug>/<session_id>.jsonl`; if it exists, copy nothing; else `host.copy_new` it (and each file of `<session_id>/subagents/`). Launch: `claude --resume <session_id>`, `to`'s env, cwd = the first `cwd` field found in the transcript (if that dir exists). Warnings, in this order:
1. "The new account can't reuse the old one's prompt cache, so the first reply re-reads the whole conversation and costs more of its limit."
2. "If the old session was waiting to auto-continue at its reset, that wait no longer applies here."
3. "The copy in <from label> stays as history; new turns are saved in <to label>."

**Tests** (fixtures under `tests/fixtures/`, synthetic ids only): discovery of every layout with correct `auto`; login Cached (signed in, signed out); auth-status parser on captured-style strings (unit test, no execution); limits (both formats); sessions; activity with owner/route stamps, a mid-file owner change, a subagent inheriting the owner, an incremental cursor that preserves the owner across calls, a symlinked `projects/` read once; continue_session copies, never overwrites, and refuses a target outside the manifest; `.credentials.json` and `settings.json` are never read.

## Task B: kernel store and sync, CLI, API, MCP (`crates/fleet-core/src/{store,sync}.rs`, `crates/fleet-core/Cargo.toml`, `crates/fleet-cli/**`)

**store.rs** (rusqlite bundled, WAL; db `dirs::data_local_dir()/fleet/fleet.db` or `FLEET_DB`; new schema — if an old 0.1 db is found, rename it to `fleet.db.v01` and start fresh):
- `events`: append-only log as in 0.1 for homes, logins, limits and session snapshots (dedupe unchanged observations).
- `requests`: typed table (a column per `RequestRecord` field; unique on `(agent, request_id)`, keep the larger `output_tokens`; first `home_id` wins). Index `(account)`, `(ts)`, `(home_id, ts)`.
- `homes(id PK, agent, path, label, layout, status)` where status ∈ `followed | proposed | ignored`. Auto homes are `followed` on first sight; others start `proposed`. A user decision is never overwritten by discovery.
- `logins(home_id, account NULL, auth, provider, plan, org_name, email, first_seen, last_seen)`: the **login timeline** (M2). Appending an observation extends the home's latest interval (same account, auth and provider) or opens a new one; return whether it changed so sync can report a login change.
- `labels(account PK, label UNIQUE)`.
- `cursors` and the probe-attempt throttle as in 0.1.
- **Attribution (M3):** a request arriving `Unknown` gets the account of its home's login interval containing `ts` (`first_seen <= ts`, before the next interval's `first_seen`) with `attribution: Timeline`; if `ts` is before the home's first observed login it stays `Unknown`. `Stamped` is never overridden.
- **Projections** (serde-serializable):
  - `accounts(now)`: per account key → label, vendor, plan, org_name, email, `homes_now` (homes whose latest login is this account), `homes_seen` count, limits (freshest per normalized kind + scope across all observations whose `account` is this key; `reset_passed` → 0 %; source and age), last activity.
  - `homes()`: home, status, layout, current login (account + label, auth, provider, since), accounts seen (from logins and stamped requests, with request counts), number of login changes.
  - `login_history(home)`: the intervals.
  - `sessions(alive_only, waiting_only)` with the account from the session's latest stamped request, else its home's current login.
  - `usage(since, by)` with `by` ∈ account | home | project | model | day | session | provider; account rows use labels; unattributed requests form an `unknown` row; include attribution counts.
- Account references (CLI/API), as git and docker take refs: exact first — a home's path or id, the name Fleet shows (or one you gave), a full key, a home's folder name or alias (→ that home's current account); then a short id, at least 4 characters of the id Fleet shows in a name (`xF3z`, or `openai:xF3z`), or the start of a full key; a vendor alone (`openai`) stands for each of its accounts. More than one match is an error naming each and where it is signed in, never a guess.

**sync.rs:** `sync(registry, host, store, mode, activity) -> SyncReport` (`login_changes`, `proposed_homes`, `probed`, `errors`, `new_events`). For each adapter: discover → upsert homes; followed homes = auto + status `followed` (user-added ones built with `home_at`). Per followed home: `login(Cached)` → timeline; `limits(Cached)` with `account` filled from this pass's login; sessions; activity if asked (cursor per home). **Probe mode:** per account (from current logins), if its newest limit is older than `min_probe_interval_secs` and the attempt throttle allows, probe through one followed home currently signed in to it: `limits(Probe)` and `login(Probe)`. Also `login(Probe)` for any home whose login changed in this pass. Never probe homes that are signed out.

**CLI** (`fleet`, clap; every listing has `--json`; plain output never shows emails unless `--show-email`, including inside org names):
- `fleet status [--probe] [--check]`: one block per account (label or short key, plan, org, "signed in at: <homes>", limits with reset time, source and age). Then `Not signed in: <homes>` and, if any, `<n> homes found but not followed: run fleet homes`. `--check` exit codes as 0.1 (0 / 10 ≥ 80 % / 11 ≥ 100 % / 20 no data / 30 error).
- `fleet accounts`; `fleet accounts label <account> <label>`; `fleet accounts forget <account…>` (only accounts signed in nowhere; left out of lists, pick and names that fit several; back on its next sign-in; history kept).
- `fleet account add <label> [--home <path>]`: create the home (default `data_local_dir()/fleet/homes/claude-code/<label>`), mark it followed, run the adapter's `login_command` interactively (inherit stdio, wait), sync, then label the account now signed in there. Say that sign-in happens in Claude Code's own login and Fleet never sees the token.
- `fleet homes`; `fleet homes adopt <home…|--all>`; `fleet homes unfollow <home…>` (alias of `ignore`); `fleet homes add <path>`; `fleet homes history <home>`.
- `fleet run <account> [-- args…]`: launch in a followed home currently signed in to that account (prefer the most recent activity); error with guidance if none.
- `fleet continue <session-id-prefix> --as <account> [--yes]`: find the session's home and a followed home signed in to the target account; refuse if it's the same account; call `continue_session`; print the warnings; ask `Continue? [y/N]` unless `--yes`; then run the launch. Never automatic (R6).
- `fleet sessions [--all] [--waiting]`, `fleet usage [--since 7d] [--by …]`, `fleet sync [--probe]`.
- `fleet serve` as 0.1 (127.0.0.1, bearer token, Host check, 60 s background sync with activity) with `/v1/status` (accounts), `/v1/accounts`, `/v1/homes`, `/v1/sessions`, `/v1/usage`, `/healthz`.
- `fleet mcp` as 0.1 with read-only tools `fleet_status`, `fleet_homes`, `fleet_sessions`, `fleet_usage`; emails stripped.
- The CLI constructs the adapter with `ClaudeCode::with_extra_dirs(<paths of followed homes with layout user>)`.

**Tests:** timeline (home switches A→B; a request before the first observation stays unknown; after → Timeline; Stamped wins), copies dedupe across homes, accounts projection (freshest limit across homes, `reset_passed`), proposed vs followed and user decisions surviving rediscovery, labels and reference resolution, check codes, MCP request/response, Host-header check. Use a fake adapter; the real one lands in parallel.
