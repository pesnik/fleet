# Fleet: research for an open-source, local-first platform for Claude Code users, built to support any coding agent

*Researched 2026-12-18 against Claude Code 2.1.352. "Fleet" started as a placeholder and was kept; §12.4 explains the naming constraints. Evidence labels: **doc** = Anthropic documentation · **tested** = verified on a real install during this research · **internal** = an undocumented on-disk format that can change in any release · **community** = third-party sources.*

Contents: 1 TL;DR · 2 Who it's for · 3 What Claude Code exposes · 4 Rules → non-negotiables · 5 Inference pool · 6 Community practice · 7 Landscape · 8 Architecture · 9 Features · 10 UIs · 11 Query contract · 12 Stack, distribution, licence, governance · 13 Roadmap · 14 Risks and open questions · Appendices · Sources

---

## 1. TL;DR

1. **The gap.** Every Claude Code user asks the same questions:
   - How much of my plan is left, and when does it reset?
   - What is running, and what is waiting on me?
   - What did it cost?
   - With several accounts, which account should this work go to?

   The answers are spread over `/usage`, the statusline, claude.ai settings and local files. Claude Code's own views (usage, agent view, cross-session messaging) stop at one config directory. Existing tools each cover one surface (a menu bar, a CLI report or a TUI). Most are macOS-only, and several get their numbers by reading login tokens or browser cookies. **No one offers a cross-platform, local-first hub with one query API (REST, MCP and CLI) that many UIs and agents can share.**
2. **It can all be built without touching credentials.** Documented channels cover limits (statusline `rate_limits`, the Agent SDK's `rate_limit_event`, `/usage`), sessions (hooks, agent view) and activity (OpenTelemetry). Local transcripts add per-request detail. Verified in this research: `claude -p "/usage" --output-format stream-json --verbose --no-session-persistence` returns a structured `usage_report` in about a second. It gives each limit's kind, percent, reset time and severity, plus extra usage. It makes no model call and writes no transcript.
3. **Anthropic's rules shape the product:**
   - The Usage Policy (effective 8 Dec 2026) bans services that "route requests through consumer subscriptions".
   - The Claude Code legal page bars third parties from collecting, storing or intermediating Claude.ai credentials.
   - The Consumer Terms forbid making your account "available to anyone else".

   So the product has no pooling proxy, no credential swapping and no shared access. Automatically jumping to another subscription when one hits its cap falls under the Usage Policy's "bypass… restrictions" language; this report recommends not shipping it.
4. **The allowed "inference pool"** has three parts:
   - **Placement by policy:** start each session in the account that owns that work. Separate config dirs are Anthropic's documented way to use several accounts.
   - **Reset-aware scheduling:** build on Claude Code's native auto-continue.
   - **An API-side pool:** API keys, Console profiles (including the monthly API credits that come with Max, Ultra and Team), and Bedrock, Vertex or Foundry behind a gateway, which Anthropic documents.
5. **Design for everyone, because most people have one account.** The product has to be useful at n=1:
   - forecasts and alerts
   - a queue of sessions waiting on the user (the "needs-you" queue)
   - history that outlives Claude Code's 30-day cleanup
   - cost insight

   Multi-account, multi-machine and team features build on top.
6. **Accounts, not folders.** People run several accounts in at least ten different ways (§6.1). They sign a folder in to another account mid-task, swap credentials into it, share one folder's history with another, move a conversation between accounts, and point Claude Code at other vendors. So limits, usage and cost belong to **accounts**; a config folder is a **home** with a login timeline; and every request is attributed from Claude Code's own owner stamps, never from a folder's current login (§8.1). Fleet 0.1 got this wrong (§13).
7. **Architecture: everything is a plugin, and Claude Code is only the first agent.** Other coding agents come later, so the design is agent-agnostic from the start (decided).
   - **Kernel:** a small hub, one per user, on macOS, Linux and Windows (including WSL). It's modeled on DeepSeek Harness's "everything is a plugin" design (Cordis): plugins contribute services, typed events, and registrations that undo themselves when the plugin unloads. There's no privileged core to patch.
   - **Seams:** agent adapters (Claude Code first; Codex, Gemini CLI, OpenCode, dsh later), data sources, storage, notifiers, placement policies and UI panels each plug into a capability seam.
   - **Source of truth:** an append-only event log. Every number on screen is a projection of it.
   - **One contract:** REST + SSE (OpenAPI), MCP, a CLI with JSON output and exit codes, webhooks, and Prometheus/OTLP export.
   - **Clients:** every UI is a client: a tray app, a web dashboard, a TUI, a statusline and panel inside each agent, launchers, phone push. A Claude Code plugin brings the hub into every session.
8. **Stack and release:**
   - **Core:** Rust, with the daemon, CLI, TUI and MCP server in one binary. A TypeScript/Bun core is the realistic alternative.
   - **Desktop:** a Tauri tray app.
   - **TypeScript:** the web UI, the Claude Code plugin and the client SDK.
   - **Why Rust:** it follows where this space is heading. ccusage's repository is now mostly Rust, and Tally's transcript reader is Rust.
   - **Plugins:** first-party ones are compiled in. Third-party ones run as sandboxed WebAssembly components with declared capabilities, the same model Zed uses for its extensions.
   - **GPUI** (Zed's Rust UI framework, standalone since 9 Dec 2026): a strong native toolkit, but not for v1. It's pre-1.0, has no tray support upstream, and a compiled Rust UI can't load third-party UI plugins the way a web UI can (§12.1).
   - **Licence:** Apache-2.0 (or MIT).
   - **Signing:** sign and notarize builds, because Homebrew is dropping casks that fail macOS's Gatekeeper check.
   - **Name:** keep "Claude Code" and "Anthropic" out of it.

---

## 2. Who it's for

| Persona | Typical setup | What they need most | Notes |
|---|---|---|---|
| **Solo subscriber** (most users) | One Pro, Max or Ultra plan, one profile | Usage meter with reset countdown and forecast, alerts, needs-you notifications, history search, "what is eating my quota" | Plan limits are shared across claude.ai, Desktop, mobile and Claude Code (doc), so the meter covers the whole plan |
| **Two hats** | A work seat (Team or Enterprise) plus a personal plan; consultants with client seats | The right profile for each project, work and personal data kept apart, one combined view, shared config | The documented method is one `CLAUDE_CONFIG_DIR` per account (doc). Community advice: one profile per trust boundary (community) |
| **Parallel power user** | Many sessions, worktrees, background agents | A control tower across sessions and profiles, a needs-you queue, jump-to-terminal, cost per task | Anthropic's own tips suggest 3–5 parallel sessions, each in its own worktree (doc) |
| **API or cloud user** | A Console API key or profile, Bedrock, Vertex, Foundry, or a gateway | Spend tracking, budgets, cost per project | No plan windows; dollars are what matter |
| **Team lead or admin** | A Team, Enterprise or Console org | Adoption and productivity across developers, without reading their prompts | Console and Enterprise orgs have the Claude Code Analytics API. Team-plan orgs don't, so OpenTelemetry is their only programmatic path (doc) |
| **Tool and agent builders** | Scripts, other agents, dashboards | A stable query API and MCP tools: "which profile has room for this?", "what is waiting on me?" | This is the "anyone or anything can query" requirement |
| **Multi-agent user** (later) | Claude Code plus Codex, Gemini CLI, OpenCode or dsh | One view of every agent's limits, sessions and costs | Served by more agent adapters (§8.2). ccusage, CodexBar and Tally show the demand. |

**Design principle: useful with one account, better with many.** Every multi-account feature has to degrade cleanly to a single profile, and every team feature has to be optional.

---

## 3. What Claude Code exposes

Claude Code is the first agent adapter (§8.2). This section describes its data. Other agents get an equivalent section when their adapters are built.

### 3.1 Where things live

| What | macOS and Linux | Windows | Notes |
|---|---|---|---|
| Config dir | `~/.claude` | `%USERPROFILE%\.claude` | `CLAUDE_CONFIG_DIR` moves settings, session history, plugins and `.claude.json` to another dir (doc). Also check the older `~/.config/claude` location, which ccusage still scans (community). |
| Global state file | `~/.claude.json`, or `<dir>/.claude.json` when `CLAUDE_CONFIG_DIR` is set | `%USERPROFILE%\.claude.json` | Account, plan, cached usage (internal) |
| Transcripts | `<dir>/projects/<project>/<session-id>.jsonl` | Same, under the Windows dir | Deleted after `cleanupPeriodDays`, 30 days by default (doc) |
| Live session registry | `<dir>/sessions/<pid>.json` | Not verified | Internal |
| Subscription login | macOS: Keychain, one entry per config dir. Linux: `<dir>/.credentials.json`, mode 0600 | `<dir>\.credentials.json` | **Never read** (§4) |
| Console sign-ins ("Anthropic profiles") | `~/.config/anthropic` | Not documented | Shared by all config dirs; chosen with `ANTHROPIC_PROFILE` (doc) |
| WSL | Linux paths inside each distro | Reached through `\\wsl$\<distro>\…` | Claude-Code-Usage-Monitor already discovers WSL homes (community) |
| Claude Desktop MCP config | `~/Library/Application Support/Claude/claude_desktop_config.json` | `%APPDATA%\Claude\claude_desktop_config.json` | Used for config sync (§9 D) |

### 3.2 Data sources, graded by stability

| Tier | Source | What it gives | How to use it |
|---|---|---|---|
| **A: documented contract** | Statusline JSON on stdin | `rate_limits.five_hour` and `.seven_day`, each with `used_percentage` and `resets_at`; also `context_window`, `cost`, `model`, `session_id`, `worktree` | Live limits while a session runs. The docs list Pro, Max and Ultra, and only after the session's first API response. |
| A | Hooks: 35 events, as `http` or async `command` hooks | Session start and end, prompts, tools, permission requests, compaction. `Notification` types include `permission_prompt`, `idle_prompt`, `agent_needs_input`, `agent_completed`, `quota_auto_resume_*` and `auth_*`. | Session lifecycle and the needs-you queue. HTTP hooks block the session (default timeout 600 s), so keep timeouts tiny or use async command hooks. |
| A | OpenTelemetry metrics and events | `token.usage`, `cost.usage`, `active_time.total`, `lines_of_code.count`, `commit.count`, `pull_request.count`, plus `api_request`, `tool_decision` and other events. Each is tagged with `user.account_uuid`, `organization.id` and `session.id`. | Productivity analytics and the team server. Exporter variables only work in user settings. Prompt and tool content is off by default. |
| A | Mods: plugins with a hooks module | `$.session.usage()` (context and plan limits), `$.ui.status`/`toast`/`notify`, panes, `$.http.fetch`, `$.command.register`, `$.tool.register` | A panel inside every session that also reports that session's limits to the hub |
| A | `claude auth status` (JSON) | Documented: `authMethod`, `configDirectory` (2.1.268+), `loginExpiresAt` (2.1.318+). Also seen (tested): `loggedIn`, `subscriptionType`, `orgName`, `orgId`, `email`, `apiProvider` | Profile inventory and sign-in expiry alerts |
| A | `claude -p "/usage" --output-format stream-json --verbose --no-session-persistence` | `usage_report.rate_limits.limits[]` (`kind`, `group`, `percent`, `resets_at`, `scope`, `severity`, `is_active`) plus `extra_usage` (Appendix A). With `--output-format json` you get the human-readable report and `credential_expires_at` instead. | On-demand refresh for idle profiles. Tested: about 1 s, no model call, no transcript. The shape matches the Agent SDK's documented `SDKUsageReport`. Follow the probe policy in §8.5. |
| A | Agent SDK messages | `rate_limit_event` (`status`, `utilization`, `resetsAt`…), `usage_report` when `/usage` is sent (SDK 0.3.273+), `accountInfo()` | Only for features that authenticate with an API key (R5) |
| A | Admin APIs (Console and Enterprise orgs only) | Claude Code Analytics API (daily metrics per user), Usage & Cost Analytics API | Imported by the team server. Not available to claude.ai Team-plan orgs or to individuals (doc). |
| **B: documented location, undocumented schema** | Transcripts (JSONL) | Per request: model; tokens, including the 5-minute and 1-hour cache-write split; thinking tokens; `speed`; `inference_geo`; `effort`; git branch; subagent flag; request id | Analytics by project and model, API-equivalent cost, search. Deduplicate on message id + request id, because streaming writes repeated lines. Use version-aware parsers. |
| **C: internal** | `.claude.json`: `oauthAccount`, `cachedUsageUtilization` | Account and org UUIDs and plan tier. Also Claude Code's cached copy of the server's usage: every window, including per-model windows, and extra usage | Identity and last-known usage, at no cost. Best-effort: loop over the windows present rather than hardcoding names (Appendix B). |
| C | `sessions/<pid>.json` | Live session registry: pid, session id, cwd, status (`busy`/`idle`/`waiting`/`shell`), version, messaging socket | Live view across profiles. Check that the pid is alive. Never read the `.key` file beside it. |
| **X: never** | OAuth tokens, Keychain secrets, `.credentials.json`, session keys. Private endpoints such as `api.anthropic.com/api/oauth/usage`. claude.ai cookies. Intercepting traffic. | — | Forbidden by §4 |

### 3.3 Facts that shape the data model

- **A profile is not an account.**
  - Several config dirs can be signed in to the same account and org, and then they share one set of limits.
  - One account can belong to several orgs, each with its own limits.
  - Group profiles by `(accountUuid, organizationUuid)` into a **quota group**, and never add up percentages within a group.
  - Claude-Code-Usage-Monitor makes the same point: it scans several dirs "without merging unrelated accounts into one 5-hour window" (tested, community).
  - **Nor is a dir the same account over time.** People sign a dir in to another account mid-task, swap credentials into it, and share its history with other dirs (§6.1). A grouping by current login is only true right now; history needs each home's login timeline and the owner stamps in transcripts (§8.1, §8.4).
- **Meters cover the whole plan.** Pro and Max limits are shared across the Claude apps and Claude Code (doc). Usage from claude.ai, Desktop, other machines or the cloud shows up in the server-side numbers (statusline, `/usage`, the cache), but never in local transcripts. One user reports `/usage` and claude.ai settings showing different percentages at the same moment. So **always show the source and time of every number** (community).
- **Windows vary by plan.**
  - Plans can have 5-hour and weekly windows, per-model weekly windows (Opus, Sonnet) and extra usage.
  - Press reports say verified Ultra accounts have no 5-hour window.
  - Each surface names the windows differently:

    | Surface | Window names |
    |---|---|
    | `/usage` | `session`, `weekly_all` |
    | Statusline | `five_hour`, `seven_day` |
    | Python SDK | `five_hour`, `seven_day`, `seven_day_opus`, `seven_day_sonnet`, `overage` |

  - Normalize to one model (§8.1).
- **Freshness.** Cached numbers go stale while a profile is idle. Once `resets_at` has passed, that window is known to be reset. Every value needs `observed_at`, `source` and a confidence.
- **Native views stop at the config dir.**
  - Cross-session discovery (`/list-agents`) sees only sessions in the same config dir (tested).
  - `/usage`'s "what's contributing" covers "sessions on this machine only".
  - A view across profiles and machines is therefore the product's core value.
- **Retention.** Transcripts are deleted after 30 days by default. Desktop and Cowork sessions follow `desktopSessionCleanupPeriodDays` (doc). The hub should keep its derived rows, and full text if the user opts in.
- **Formats change often.** Claude Code ships several releases a week, and sessions from several versions commonly run side by side. Parsers must tolerate version skew.
- **Console sign-ins don't follow config dirs.** "Separate directories don't keep two Claude Console sign-ins without an API key apart" (doc). For API billing, select a named profile with `ANTHROPIC_PROFILE` in the launcher instead.

---

## 4. Anthropic's rules, turned into non-negotiables

### 4.1 What the documents say (verbatim)

**Claude Code: Legal and compliance**

> "OAuth authentication is intended exclusively for purchasers of Claude Free, Pro, Max, Ultra, Team, and Enterprise subscription plans and is designed to support ordinary use of Claude Code and other native Anthropic applications."
>
> "Anthropic does not permit third-party developers to offer Claude.ai login into their own applications, or to route requests through Free, Pro, Max, or Ultra plan credentials on behalf of their users."
>
> "Moreover, developers may not collect, store, or intermediate Claude.ai credentials or session tokens — sign-in to a Claude account must complete through Anthropic's own flow."
>
> "Nor does it prevent an end user from signing in to the unmodified Claude Code binary with their own Claude subscription…"
>
> "Advertised usage limits for Pro, Max, and Ultra plans assume ordinary, individual usage of Claude Code and the Agent SDK."
>
> "…you can't use the Claude Code or Anthropic names or logos as part of your own product, feature, or company name, in your own logo, or in a way that suggests Anthropic built, endorses, or is partnered with your product."

**Usage Policy** (effective 8 Dec 2026)

> "Resell, proxy, or otherwise provide access to Claude through unauthorized means… including services that route requests through consumer subscriptions or misrepresent the product or client being used."
>
> "Intentionally bypass or interfere with capabilities, restrictions, or guardrails established within our products…"
>
> "Coordinate malicious activity across multiple accounts, or create multiple accounts, to avoid detection… circumvent product guardrails…"

**Consumer Terms** (effective 8 Oct 2025)

> "You may not share your Account login information, Anthropic API key, or Account credentials with anyone else." "You also may not make your Account available to anyone else."
>
> Prohibited: "Except when you are accessing our Services via an Anthropic API Key or where we otherwise explicitly permit it… to access the Services through automated or non-human means, whether through a bot, script, or otherwise."

**Agent SDK overview**

> "Unless previously approved, Anthropic does not allow third party developers to offer claude.ai login or rate limits for their products, including agents built on the Claude Agent SDK."

**Enforcement, per press reports:**

- January 2026: server-side checks against clients that impersonated Claude Code.
- 19 February 2026: the documentation was clarified.
- 4 April 2026: third-party harnesses such as OpenClaw were cut off.

### 4.2 Rules for the project

- **R1 · No credentials.** Never read, store, refresh or forward any agent's OAuth tokens, Keychain secrets, credential files (such as Claude Code's `.credentials.json`), session keys or browser cookies. Sign-in always happens through the agent itself; for Claude Code that's `/login` or `claude auth login`, run in the target profile. The only secrets Fleet ever holds are API keys the user gives it for API-side features, kept in the OS keychain.
- **R2 · No proxying of subscription traffic.** That includes a local "observability" pass-through, which would intermediate the token. Gateway features only handle API credentials.
- **R3 · No shared access.** "Anyone can query" means querying **status**, never borrowing **capacity**. Teams buy seats; the team server only aggregates telemetry.
- **R4 · Unmodified binary, honest identity.**
  - Launch the user's own installed `claude`.
  - Never patch it, intercept its traffic, or spoof headers or user agents.
- **R5 · Automation stays human-scale; LLM features bring their own API key.**
  - The `/usage` probe runs the unmodified binary for the account's owner and makes no inference call. It is still automation, so keep it sparse (§8.5) and separately switchable.
  - Any feature that calls a model (natural-language queries, summaries) uses an API key or cloud credentials that the user configures, never their subscription. That follows from the Agent SDK sentence above.
  - Unattended jobs run on API credentials.
- **R6 · No features that get around limits.**
  - Placement follows policy: which work belongs to which account. Headroom is shown as information.
  - Don't automatically move work to another subscription when one hits its cap. That is the behavior most likely to read as "bypass… restrictions", and it puts users' accounts at risk. (Tally ships it; see §7.)
  - Point users to the sanctioned options instead: auto-continue at reset, extra usage and `/usage-credits`, and plan upgrades.
  - **What's known about several accounts.** In February 2026 an Anthropic staff member said holding several Max accounts is not against the terms and that enforcement targets reselling; users reported bans in the same period, and several guides read using extra accounts to evade limits as prohibited (community, unverified). Third-party tools ship automatic switching anyway (claude-swap at 90 %, clauth at 95 %). Fleet doesn't.
  - **Continuing a conversation on another account** (P5 in §6.1) is something users do by hand with official commands (`/login` then `claude --continue`, or `claude --resume`). Whether Fleet offers it as an explicit, user-initiated command that runs those same commands, with its costs shown first (the prompt cache is lost, and a pending auto-continue is cancelled), is an open decision (§14).
- **R7 · Branding.**
  - Keep "Claude Code" and "Anthropic" out of the name, the logo, and any UI string that implies affiliation.
  - Plain-text compatibility statements such as "works with Claude Code" are fine.
- **R8 · Private and secure by default.**
  - Local-first, with no telemetry unless the user opts in.
  - The API binds to localhost, is authenticated and checks request origin.
  - Secrets are redacted before indexing, and MCP is read-only by default (§8.11).
- **R9 · Each agent adapter carries its vendor's rules.**
  - The rules in this section are Anthropic's. Every other agent's adapter declares, in its manifest:
    - what it reads and what it runs, and how often
    - which files it watches: where the agent keeps a sign-in, so Fleet sees *that* someone signed in or out (whether the file is there, its size and change time) and asks the agent at once, without ever opening it
    - which vendor terms it was checked against
  - The host enforces the manifest for sandboxed plugins (§8.0).

---

## 5. "Inference pool": what's possible

| Approach | Possible? | Allowed? | Notes |
|---|---|---|---|
| Pooling requests across subscriptions with a proxy (ccflare-style) | Yes | **No** | The Usage Policy names "services that route requests through consumer subscriptions". ccflare's last commit was in April 2026. |
| Swapping stored credentials between accounts (switcher apps) | Yes | **No** | Collects and stores credentials |
| Sharing a subscription with teammates through the hub | Yes | **No** | Consumer Terms: may not make the account available to anyone else |
| Hopping to another subscription automatically when one hits its cap | Yes | **Gray: don't ship** | Usage Policy: "bypass… restrictions". Legal page: limits "assume ordinary, individual usage". Tally does this, resuming "the same conversation on the next one". |
| **Placement by policy:** start each session in the profile that owns the work | Yes | **Yes** | Anthropic's documented multi-account method. Headroom is shown, not used to hop. |
| **Reset-aware scheduling** | Yes | Yes, at human scale | Native `autoContinueAtUsageLimit` (2.1.234+) already resumes a waiting session at reset. Build on it. |
| **API pool:** API keys, Console profiles (`ANTHROPIC_PROFILE`), plan API credits, Bedrock, Vertex or Foundry, behind a gateway | Yes | **Yes** | Billed to the key owner. Gateways such as LiteLLM and claude-code-router already exist. |

**Facts for the API pool**

- **Monthly API credits:**

  | Plan | Credits per month |
  |---|---|
  | Max | $100 |
  | Ultra | $200 |
  | Team | $20 per Standard seat and $100 per Premium seat, pooled, up to $500. Claimed by a Primary Owner or Owner. |
  | Pro, Enterprise | None |

  - The credits cover the API, Managed Agents, the Agent SDK and the playground.
  - They don't cover Claude Code or the Claude apps.
  - They expire every month.
- **Console profiles:**
  - Create one with `ant auth login --profile <name>`; Claude Code uses it when `ANTHROPIC_PROFILE` names it.
  - Requests are "billed to its organization".
  - Profiles live outside the config dirs (§3.3).
- **Gateway protocol (doc):**
  - **Endpoints:** expose the Messages API at `ANTHROPIC_BASE_URL` (`/v1/messages`, and optionally `/v1/messages/count_tokens`), or the Bedrock, Vertex or Foundry variants.
  - **Request headers:** forward `anthropic-version` and `anthropic-beta` verbatim.
  - **Response headers:** pass back `anthropic-ratelimit-unified-*`.
  - **Streaming:** never buffer streams.
  - **Credentials:** while a gateway credential is active, subscription limits don't apply to those requests.
  - **Anthropic's position:** it "doesn't endorse, maintain, or audit third-party gateway products".
- **SDK and `claude -p` on a subscription:** billing has changed more than once. The current help-center article (30 Oct 2026) says they "still draw from your subscription limits". Re-check before building anything on it.

---

## 6. What the community does, and what to adopt

### 6.1 Multi-account: what people actually do (survey, Dec 2026)

Fleet 0.1 was built around one practice: one config dir per account, launched with shell aliases. That practice is common, but it's one of at least ten, and people mix them. Fleet has to **observe** all of them correctly. Separately, it chooses which few actions it **performs** itself (R1, R6).

| # | Practice | Who does it, with what | What changes underneath |
|---|---|---|---|
| P1 | One home, one account | Most users | Nothing; the n=1 case |
| P2 | Re-login in place: `/logout` and `/login` (or `claude auth login`) in the same home, often mid-task when a limit hits | Anthropic's official way to switch accounts; at least ten feature requests on anthropics/claude-code ask for something better | The home's account changes, and its history now spans accounts |
| P3 | Swapping credentials into one home | claude-swap (`cswap`; `cswap auto` switches at 90 %), clauth (opt-in fallback chain at 95 %), ccacct, Claude Switcher, ccauth | Like P2, but frequent and sometimes automatic. The IDE extension follows too |
| P4 | One home per account: `CLAUDE_CONFIG_DIR` plus aliases or a manager | Most multi-account guides; cloak, claudenv, ccswap, AgentsRoom, `clauth start` | Each home is meant to be one account, but P2 still happens inside it |
| P4a | …sharing the "brain" across homes with symlinks: skills, `CLAUDE.md`, settings, plugins, MCP servers | "One brain, two wallets" | One settings file serves several accounts |
| P4b | …sharing history by symlinking `projects/` between homes | Multi-account guides | One transcript tree holds several accounts' sessions |
| P4c | …pinning an account to a folder tree (`.claudenvrc`, direnv, `cloak bind`) | claudenv, cloak, AgentsRoom | The account depends on the working directory |
| P5 | Moving a conversation to another account | `/login` then `claude --continue`; `claude --resume` across homes; copying the transcript (`claude-pickup`); SaneCode's Session Relay; Happier's account pools | One conversation spans accounts and may exist as copies in two homes |
| P6 | Waiting, or paying for more | Native auto-continue at reset (on by default; reportedly cancelled by `/login` to another account), `/usage-credits`, API billing | Nothing, but a pending auto-continue is state worth showing |
| P7 | Switching the backend, not the account | `ANTHROPIC_BASE_URL` and `ANTHROPIC_AUTH_TOKEN` in `settings.json`, pointing at DeepSeek, GLM, Kimi or a gateway; cc-switch, ccm, ccs, claude-code-router | Same harness and home, different vendor, models and bill |
| P8 | Switching the agent | Several subscriptions across vendors ("two Max plans plus a Codex plan"); handoff notes (CarryOn, Happier's "continue with another agent") | The work continues in another harness, which starts cold |
| P9 | Several surfaces per person | Claude Desktop and CLI logins "drift apart" (ai-usagebar); IDE extensions and GUI-launched apps don't see `CLAUDE_CONFIG_DIR` (cloak, claudenv) | One person is signed in to different accounts on different surfaces |
| P10 | One account in several orgs | Usage4Claude: "multiple organizations under one account" | Limits belong to (account, org), not to the account alone |

**The folder is the wrong unit, measured.** On one test machine with 10 config dirs, the dirs' own transcripts record 11 distinct (account, org) owners over time. One dir had served 10 of them, and every owner had been used from 2–4 dirs. Fleet 0.1 added usage up per dir, so 6 of those 10 dirs mixed several accounts. Claude Code already records the owner of every conversation (§8.4).

**Other tools already cope with logins changing underneath them.** CodexBar keeps plan history "across OAuth token rotation" and keys identity on "verified account/profile pairs". clauth asks before overwriting stored tokens if "Claude Code signed into a different account while clauth was closed".

**What people say they want:**
- named accounts and fast switching (`claude profile add/switch/list`, `claude auth switch`)
- never losing the conversation when switching: "Switch accounts = log out = lose your conversation"
- knowing which account is active: "Nothing on screen tells you which account is active"
- the same skills, settings and MCP servers in every account
- IDE and desktop support for more than one account
- automatic failover at the limit (contested; see R6)

**Model rules that follow (M1–M8):**

- **M1 · The account is the unit.** Limits, usage and cost belong to an (account, org) pair at a vendor, never to a folder.
- **M2 · A home has a login timeline.** Fleet records every login it observes in every home, emits an event when one changes, and never rewrites the past.
- **M3 · Attribute by stamp, then by timeline, otherwise "unknown".** Use the agent's own owner stamps first, then the home's login at that time; when neither is known, say so. Never assign history to a home's current login.
- **M4 · The backend is per request.** A home can talk to Anthropic today and DeepSeek tomorrow; the route and model come from each request.
- **M5 · Conversations move.** Track sessions by id across homes and copies, and count each request once.
- **M6 · Discovery encodes no one's habit.** Look in every known layout, propose what was found, and let the user confirm. Homes Fleet creates are one more source, not the model.
- **M7 · Observe everything; perform only official actions.** Fleet sees what credential swappers and provider switchers do. It runs only the agent's own login, launch and resume commands.
- **M8 · People name accounts, not folders.** Labels attach to accounts. A home is shown as where an account is signed in right now.

**What Fleet itself does with each practice:**

| Practice | Fleet's own action |
|---|---|
| P1, P2 | Track the login timeline; nothing to configure |
| P3 | Observe the swaps as login changes; never read or store what the swapper keeps (R1) |
| P4 | Find the homes, propose them, let the user confirm and label the accounts. `fleet run <account>` launches the agent in a home signed in to that account. Warn about hooks and scripts that hardcode `~/.claude` |
| P4a | Package shared skills, agents, hooks and MCP servers as a plugin in a personal marketplace, instead of symlinks |
| P4c | Generate direnv or launcher snippets; warn when a session starts under an account that doesn't match the folder's pin. `forceLoginOrgUUID` in a home's settings stops it being signed in to the wrong org |
| P5 | Show where each conversation lives and who served each part. Offering "continue as" is open (R6, §14) |
| P6 | Show pending auto-continues and reset times; point to extra usage |
| P7 | Attribute requests to the backend they went to; a vendor adapter can show that vendor's balance |
| P8 | Later: handoff notes through MCP for agents that support them |
| P9 | Show each surface's login side by side, where it can be read |
| P10 | Key limits on (account, org) |

Users keep asking Anthropic for native multi-account profiles. If that ships, it becomes one more layout to observe.

### 6.2 Usage monitoring

- **Treat statusline `rate_limits` as the live truth,** fall back to labeled estimates, and show where each number came from (Claude-Code-Usage-Monitor). **Adopt:** source and freshness labels everywhere.
- **Exit codes for automation** (Claude-Code-Usage-Monitor's `--once`). **Adopt** for the CLI:

  | Code | Meaning |
  |---|---|
  | 0 | OK |
  | 10 | Near the limit |
  | 11 | Limit hit |
  | 20 | Can't tell |
  | 30 | No data |

- **Historical reports from local logs,** now covering many coding agents (ccusage, about 790k npm downloads a month).
- **The `/usage` probe through the official CLI** (Tally). **Adopt,** but poll adaptively; Tally polls every minute by default.
- **For teams:** OTel → collector → Prometheus/Grafana. There is a community Grafana dashboard (25255), a Grafana Cloud integration and Anthropic's own monitoring-guide repo. **Stay compatible** with existing metric names so those dashboards keep working.

### 6.3 Parallel sessions

- **Native support:** worktrees since v2.1.49 (Feb 2026), agent view and `claude --bg`, and notifications through hooks and `preferredNotifChannel` (doc).
- **Session managers:** claude-squad (tmux), vibe-kanban (kanban), ccmanager, Nimbalyst (formerly Crystal), opcode, CloudCLI (web and mobile).
- **Fleet's role:** watch sessions however they were started, and integrate with these tools rather than replace them.

### 6.4 History and retention

Because transcripts are deleted after 30 days, archive-and-browse tools exist: omnilogue (formerly claude-code-history-viewer) and claude-code-log. Offer an opt-in archive, search and export.

### 6.5 Telemetry norms

ccusage's official releases send an opt-out daily usage ping. Tally sends an anonymous ping, and crash reports only if the user opts in. A tool that reads transcripts should collect **nothing by default**, and anything opt-in should have a published schema.

---

## 7. Landscape

*Repository metadata from the ecosyste.ms mirror of GitHub, fetched 2026-12-18. "Approach" is how each tool gets Claude data, taken from its README.*

| Tool | Stars | Last push | Licence | Language | Approach | Lesson for Fleet |
|---|---|---|---|---|---|---|
| **CodexBar** | 23.7k | Dec 2026 | MIT | Swift | For Claude: "OAuth API, browser cookies, or CLI PTY fallback"; 30+ providers | Excellent menu-bar UX. Its token and cookie methods conflict with R1. |
| **ccusage** | 19.9k | Dec 2026 | MIT | Rust (ships via `npx ccusage`) | Local files only, many agents; opt-out ping | Reference for parsing, deduplication and pricing. Precedent for a Rust core distributed through npm. |
| **ccstatusline** | 13.8k | Dec 2026 | MIT | TS | Statusline | The statusline is a major surface |
| **Claude-Code-Usage-Monitor** | 8.8k | Dec 2026 | MIT | Python | Statusline `rate_limits` as truth plus labeled estimates; WSL discovery; opt-in OAuth API | Adopt source labels and exit codes |
| **Tally** | 10 | Nov 2026 | MIT | Swift app, Rust transcript core | `claude -p "/usage"`, finds every `~/.claude*`, session board, hops accounts on cap | The closest concept. macOS-only, no open query API, and hop-on-cap (R6). |
| claude-account-switcher | 107 | Oct 2026 | — | Python | Stores and swaps credentials | Anti-pattern (R1) |
| ccflare | 1.1k | Apr 2026 | MIT | TS | Proxy over subscriptions | Prohibited (R2) |
| claude-code-router | 38.6k | Nov 2026 | MIT | TS | Router and gateway across models and providers | Part of the API-side pool |
| LiteLLM | 65.2k | Dec 2026 | — | Python, Rust core | Gateway | Part of the API-side pool |
| vibe-kanban | 29.0k | Dec 2026 | Apache-2.0 | Rust | Agent orchestration board | Integrate |
| opcode | 22.5k | Nov 2026 | AGPL-3.0 | TS (Tauri) | GUI and toolkit | Integrate |
| CloudCLI (claudecodeui) | 15.0k | Dec 2026 | AGPL-3.0 | TS | Web and mobile UI | Integrate |
| claude-squad | 9.0k | Nov 2026 | AGPL-3.0 | Go | tmux session manager | Integrate |
| Nimbalyst (formerly Crystal) | 3.1k | Feb 2026 | MIT | TS | Parallel worktree sessions | Integrate |
| omnilogue | 2.4k | Dec 2026 | MIT | TS | History browser for many agents | Archive and search reference |
| claude-code-log · sniffly | 1.3k · 1.3k | Dec 2026 · Aug 2025 | MIT | Python | Transcript-to-HTML · analytics dashboard | Analytics ideas |
| claude-code-otel · Anthropic's claude-code-monitoring-guide | 529 · 398 | Jun 2025 · Jul 2025 | MIT · — | — | OTel stacks | Both inactive; the team-server niche is open |
| **claude-plugins-official** | 49.7k | Dec 2026 | Apache-2.0 | — | Anthropic's official plugin directory | Where the plugin should eventually be listed |

**The gap Fleet fills.** No one combines all seven of these:

1. cross-platform support;
2. no token handling;
3. profile identity and deduplication into quota groups, with freshness;
4. a live session control tower across profiles and machines;
5. an open query contract (REST, MCP and CLI) for other UIs and agents;
6. a Claude Code plugin that brings it into every session;
7. a plugin architecture open to any coding agent.

---

## 8. Architecture

```
┌──────────────────────────────────── Clients ─────────────────────────────────────┐
│ Tray app (Tauri: macOS menu bar · Windows tray · Linux) │ Web dashboard + UI     │
│ plugin panels │ TUI · CLI (--json, exit codes) │ Inside each agent: statusline · │
│ panel · skills · MCP tools │ Launchers │ Status bars │ Phone │ Grafana           │
└────────────────▲─────────────────────────────────────────────────────────────────┘
                 │ REST + SSE (OpenAPI) · MCP (stdio/HTTP) · webhooks · /metrics · OTLP out
     ┌───────────┴──────────────────────────────────────────────────────────┐
     │ hub kernel — one per OS user (launchd / systemd --user / Windows)     │
     │  plugin host: services · typed events · reversible registrations     │
     │  append-only event log → projections (quota state, sessions, usage)  │
     │  SQLite (WAL) · capability broker (paths, commands, network)         │
     ├──────────────────────────────────────────────────────────────────────┤
     │  seam plugins: placement policies · alerts · pricing · archive &     │
     │  search · notifiers · storage · remote collector · team export       │
     └──▲────────────────▲────────────────▲─────────────────▲───────────────┘
        │                │                │                 │
  Claude Code       Codex adapter     dsh adapter       any agent adapter
  adapter (v1):     (later)           (later)           (WASM component or
  files, /usage                                         external process)
  probe, hooks,
  OTLP, statusline
```

### 8.0 Plugin kernel: everything is a plugin

The model is DeepSeek Harness (`dsh`). On its Cordis framework, every part of the product is a plugin, including the model adapter, the tool registry, the session log and the agent loop, so each part is "replaceable from configuration". Fleet applies the same idea to monitoring and orchestration:

- **Plugins contribute three things to a shared context:**
  - **Services:** implementations of a seam.
  - **Typed events.**
  - **Registrations:** effects that unwind when their plugin unloads. Plugins can therefore hot-reload in a long-running daemon without restarts or leaks.
- **Capability seams.** Each seam has three roles: a service definition (the interface), providers (implementations) and consumers. Adding a capability means designing all three. Swapping one provider changes the whole product. For example, a remote-collector provider on the sessions seam makes every UI show remote sessions too.
- **No privileged core.** First-party features use the same seams as third-party ones. Claude Code support is a plugin like any other.
- **The event log is the source of truth.**
  - Adapters append normalized, durable events: limit observed, session started, request completed, hook fired.
  - Quota state, the session table and analytics are projections that fold those events, so every number on screen can be traced back to its events.
  - dsh has the same rule for its agent: "Model-visible means logged."
- **Profiles and bundles.** A running hub is a plugin tree composed from layered config:
  - A *bundle* packages plugins together with their config.
  - A *profile* stacks bundles, for example `desktop`, `headless-collector` or `team-server`.
  - The user's own patch file sits on top.
  - `fleet --dump-config` prints the resulting tree.
- **Plugin tiers:**

| Tier | Form | Isolation | Use for |
|---|---|---|---|
| Built-in | Rust crates compiled into the hub | Trusted | The kernel and first-party adapters (Claude Code) |
| Sandboxed | WebAssembly components (WASI) with a declared capability manifest: which paths to read, which commands to run, whether network is allowed | Host-enforced: paths outside the manifest, and every credential location, can't be opened | Third-party agent adapters, parsers, policies, price tables. Zed runs its extensions the same way. |
| External | Any process that speaks JSON-RPC over stdio, or pushes to the hub's ingest API or OTLP endpoint | Only the OS process boundary; labeled "unsandboxed" | Integrations in any language, existing tools |
| UI | ES-module bundles that register panels and cards in the web UI's slots | Browser sandbox, with a read-only API token by default | Views for each agent, community dashboards |

The sandboxed tier makes R1 enforceable rather than a promise: a plugin can't read a credential file that the host never lets it open.

### 8.1 Domain model

Fleet 0.1 treated a config dir as one account for good. `Profile → Account → QuotaGroup` was a fixed chain, and usage was added up per dir. The survey in §6.1 shows that's wrong, so the model separates places, identities and routes, and joins them through time (rules M1–M8):

| Entity | What it is | Identified by |
|---|---|---|
| `Agent` | A harness: Claude Code, Codex, Gemini CLI, OpenCode, dsh… | Adapter id |
| `Home` | Where a harness keeps its state: a config home (Claude Code's `CLAUDE_CONFIG_DIR`, Codex's `CODEX_HOME`), plus any parts it shares with other homes through symlinks | Agent, machine and canonical path |
| `Account` | An identity that a vendor bills and limits. For an Anthropic subscription it's an (account UUID, org UUID) pair; for an API vendor, a key the user registered with Fleet, by label and fingerprint | Vendor and its ids |
| `Login` | "Home H was signed in as account A from t1 to t2", plus how Fleet knows: observed, stamped by the agent, or reported by its CLI | Home, account and interval |
| `Route` | Where a request went: the provider (Anthropic, Bedrock, Vertex, Foundry, DeepSeek, z.ai, Moonshot, a gateway…) and the credential kind (login, API key, helper) | Provider, credential kind and host |
| `Session` | One conversation. It can exist as copies in several homes and can change account (P5) | Agent and session id |
| `Request` | One model call: time, model, route, tokens, and its account with an attribution grade (`stamped`, `timeline` or `unknown`) | Agent and request id |
| `Quota` | One account's limits on its current plan | Account |
| `LimitWindow` | One window as observed (fields below) | Quota, kind and scope |
| `Machine` | Where homes live (§8.9) | Machine id |

- **Views are projections over time.** "By account" joins homes through their logins. "By home" splits a home's history by account. A request whose account can't be established counts as unknown; it never goes to the home's current login.
- **Names belong to accounts.** People label accounts ("work", "personal Pro"). A home is shown as where an account is signed in right now.
- **Sharing is explicit.** When two homes share a `projects/` tree, it's one source, read once.

A normalized `LimitWindow` has these fields:

| Field | Values |
|---|---|
| `agent`, `account` | The harness it was read through, and the account it belongs to |
| `home` | The home it was observed through |
| `kind` | `rolling` (e.g. 5 hours), `weekly`, `daily`, `monthly`, `credits`, `balance` or `spend` |
| `scope` | Model family, or null |
| `unit` | `percent`, `requests`, `tokens` or `money` |
| `percent` | Percent used, when the agent reports one |
| `resets_at` | Reset time |
| `severity` | As reported |
| `source` | `statusline`, `usage_probe`, `sdk`, `mod`, `cache` or `estimate` |
| `observed_at` | When the value was read |
| `confidence` | Derived from age and source |

Publish this model as JSON Schema; it is the contract every adapter and client shares.

### 8.2 The agent adapter seam

Each agent is one plugin that provides some or all of these services. The hub works with whatever subset an agent can support.

| Service | Claude Code (v1) | What another agent would supply |
|---|---|---|
| `discover` | Homes in every known layout, proposed for the user to confirm (§8.3) | Its config homes. ccusage already maps the local data paths of about 20 agents. |
| `identity` | Per home: the current login, from `.claude.json` and `claude auth status`. Per conversation: the owner stamps in transcripts (§8.4) | Whatever its CLI and logs say about who is signed in and who served each request |
| `limits` | Statusline, the `/usage` probe, the mod, the cache (§8.5) | Its own official channel. Tally, for example, reads Codex limits through `codex app-server`. Agents on API keys report balance or spend. |
| `sessions` | `sessions/*.json`, hooks, agent view | A process registry, hooks or an event stream |
| `activity` | Transcripts, OpenTelemetry (§8.4) | Its session logs; dsh, for example, keeps an append-only session log |
| `integrations` | The Claude Code plugin (hooks, MCP, mod), statusline, OTel env (§8.7) | Its own plugin, hook or MCP mechanism |
| `launch` | `CLAUDE_CONFIG_DIR=<dir> claude` | Its own way to pick a profile |
| `policy` | R1–R9 (§4) | Its vendor's terms, probe limits and forbidden reads, declared in the manifest |
| `pricing` | Anthropic's price table | That provider's price table (OpenAI, DeepSeek, Bedrock…) |

**Harness adapters and vendor adapters.** The services above describe a harness. Accounts and their limits belong to vendors, and one harness can use several: a Claude Code home routed to DeepSeek runs Claude Code sessions billed to a DeepSeek account (P7). So a second plugin type, the vendor adapter, knows one vendor's `accounts`, `limits` and `pricing`. Anthropic subscription limits arrive through the Claude Code harness (its probe and statusline); an API vendor's balance comes from that vendor's API, with a key the user registered.

Keep Claude-specific vocabulary out of the kernel. Names like `five_hour` and `CLAUDE_CONFIG_DIR` live only inside the Claude Code adapter. Sections 8.3–8.5 describe that adapter.

### 8.3 Home discovery and login tracking (Claude Code adapter)

- **Find homes in every layout, then ask** (M6). The default home is followed automatically. Other candidates are proposed, and the user confirms each one:
  - the OS default locations (§3.1)
  - `~/.claude-*` dirs that contain a `.claude.json`
  - the layouts of account managers: cloak (`~/.cloak/profiles/*`), claudenv (`~/.claudenv/accounts/*`), clauth (`~/.clauth/profiles/*`), and others as they appear
  - dirs named in shell aliases and functions, direnv `.envrc` files and `.claudenvrc` files
  - WSL distros on Windows
  - dirs the user adds, and homes Fleet creates for them
- **Skip** other tools' folders that only match a name pattern.
- **Resolve sharing:** follow symlinks, so a `projects/` tree or settings file shared by several homes is recorded once (P4a, P4b).
- **Track logins** (M2): read `oauthAccount` from each home's `.claude.json` on every pass and whenever the file changes, confirm with `claude auth status`, and append a `login_changed` event when the (account, org) pair differs from the last one seen.
- **Credential swappers** (P3) show up as login changes in one home. They need nothing special, and Fleet never reads what they store (R1).
- **Classify each home:** subscription login, Console profile, API key, `apiKeyHelper`, third-party provider (Bedrock, Vertex, Foundry), a compatible backend through `ANTHROPIC_BASE_URL` (P7), or none. `claude auth status` reports `authMethod` and `apiProvider`.

### 8.4 Ingest (Claude Code adapter)

- **File watching:** cross-platform (FSEvents, inotify or ReadDirectoryChangesW, through Rust's `notify`).
- **Transcripts:** tail each JSONL file with a (file id, offset) checkpoint, parse leniently and by version, and deduplicate on message id + request id.
- **Owner stamps** (M3; tested on 2.1.352):
  - A `session-owner` line records the conversation's account and org UUID.
  - An `api-request-route` line records the provider and credential kind.
  - `derived-from` and `continued-in` lines link copies and continuations of a conversation (M5).
  - Each `api-request` line carries an opaque `account` value. In testing it never spanned two owners, but one owner had up to 33 values, so it can't identify an account on its own.
  - These are internal and undocumented. Read them when present, and fall back to the home's login timeline when not.
- **OpenTelemetry** carries `user.account_uuid` and `organization.id` on every metric and event (documented), which makes it the most dependable live source of attribution.
- **Hooks:** async command hooks POST to the hub and never block the session.
- **OTLP receiver:** accept both http/protobuf (the default for `http://` endpoints since 2.1.323) and http/json.
- **Statusline helper:** forwards each snapshot to the hub and then runs the user's existing statusline command.

### 8.5 Probe policy (Claude Code adapter; the only active call)

- **When to probe:** only when an account has no fresh tier-A data, from a statusline, a mod or a recent probe. Probe through one home that is signed in to that account right now.
- **How often:**
  - At least 15 minutes between probes of the same group (configurable), with jitter.
  - Exponential backoff on errors, and no probes while the machine sleeps.
  - Only one probe per account at a time, and only one poller per machine (Tally's "one poller, ever").
  - Remember failed attempts too, so a home that is signed out isn't retried on every pass.
- **How:** run `claude -p "/usage" --output-format stream-json --verbose --no-session-persistence` from a fixed neutral directory. Tested: it writes no transcript, only an empty project folder for that directory.
- **Controls:** the user can turn probing off per account, per home or globally. The product must still work on passive sources alone.

### 8.6 Engines

- **Quota model.** The freshest value wins. Once `resets_at` passes, the window is reset. Confidence comes from age and source.
- **Forecaster.** It computes the burn rate from snapshots plus token flow, the time until the cap, and the pace (used % ÷ elapsed % of the window).
- **Placement.**
  - Policies come first: project, org, client and trust boundary.
  - Headroom is shown as information.
  - Every recommendation explains itself, and placement never hops automatically (R6).
- **Alerts:** thresholds, cap reached, available again at reset, a session waiting longer than N minutes, sign-in expiring, version drift, API credits about to expire.
- **Cost model.** API-equivalent value, from a price table shipped as data:
  - Separate prices for 5-minute and 1-hour cache writes.
  - Cache-hit multipliers by model: 0.05× for Opus and Sonnet 5.5, 0.025× for Fable 5.1 and 5.2, 0.1× for the rest.
  - Fast-mode prices, Haiku 5.5's higher tier above 100k-token prompts, and `inference_geo: "us"` at 1.1×.

  Label the result "API-equivalent value", never "what you paid".

### 8.7 Inside Claude Code: the plugin

**What the plugin contains:**

- async hooks that report to the hub
- an MCP server (a stdio shim to the hub)
- a `/fleet` skill or command
- a mod with a panel and status line (`$.session.usage()`, `$.ui.status`)

Distribute it from the project's own marketplace repository, and later submit it to Anthropic's directory.

Plugins can't set the statusline (nothing in the docs says they can). So ship a `fleet statusline` command, and an opt-in installer that chains the user's existing statusline.

### 8.8 Managed (enterprise) environments

**Admin settings can block the plugin:**

- `allowManagedHooksOnly`
- `disableAllHooks`, which also disables custom statuslines and mods
- `strictKnownMarketplaces` and `blockedMarketplaces`
- `allowedMcpServers` and `deniedMcpServers`
- `strictPluginOnlyCustomization`

**How Fleet responds:**

- When blocked, fall back to passive mode (tiers B and C plus the probe).
- Ship an admin guide with a managed-settings snippet that force-enables the plugin through managed `enabledPlugins`.

### 8.9 Multi-machine

- **Collector mode:** a headless hub on a server, devcontainer or SSH box pushes normalized events to a primary hub, over mTLS or a tailnet.
- **What's global:** server-side limits are per account, so they are the same everywhere.
- **What's per machine:** sessions and per-request detail.

### 8.10 Team server (optional, self-hosted)

- **Inputs:**
  - OTLP from developers' machines, with content logging off.
  - Imports from the Claude Code Analytics API, where the org has it.
- **Outputs:** dashboards compatible with the community Grafana boards.
- **Limits:** it aggregates only and never shares capacity (R3).

### 8.11 Security and privacy

- **Listening:**
  - Listen only on `127.0.0.1` and on a Unix socket or named pipe that only the owner can open.
  - Check `Host` and `Origin` headers against DNS rebinding and CSRF.
  - Require a bearer token for clients other than the browser.
- **MCP:**
  - Read-only by default.
  - Actions (launch a session, message a session, stop a session) need an explicit opt-in plus confirmation.
  - Transcript text returned over MCP is labeled as untrusted content (prompt-injection risk).
- **Data at rest:**
  - Redact secrets before indexing, using gitleaks-style rules.
  - Optional encryption at rest for the archive.
  - Nothing leaves the machine except through opt-in features.
- **Supply chain:** signed updates, an SBOM, and fuzz testing of the parsers.

---

## 9. Feature catalog (★ = MVP)

**A. Usage and limits** (everyone)

- ★ Meters per quota group: 5-hour, weekly, per-model and extra usage, with a reset countdown and a badge showing source and age.
- ★ A forecast: time until the cap, and pace.
- ★ Alerts: thresholds, cap reached, "available again" at reset, sign-in expiring (`loginExpiresAt` or `credential_expires_at`).
- "What's contributing": the official `/usage` tips, plus Fleet's own breakdown by project, model, subagent and MCP server.
- Plan fit: after a few weeks of data, show whether another plan or API billing would suit the user better (API-equivalent value against the plan price).
- A weekly planner, and an informational nudge before a weekly reset when headroom will go unused.

**B. Session control tower** (power users)

- ★ Every session across profiles and machines: status, profile and quota group, project, branch or worktree, model and effort, context %, cost, age.
- ★ The needs-you queue, with notifications on desktop and phone and click-to-focus on the terminal:
  - tmux
  - iTerm2 or Terminal, through AppleScript
  - WezTerm or kitty, through their CLIs
- Clean-up of stale and zombie entries, a warning when two sessions share a branch, open the transcript, stop or resume a session with native commands.
- Integration with agent view, `--bg` and worktrees.

**C. Profiles and placement** (two hats)

- ★ A profile manager:
  - Discover existing profiles, then register and label them.
  - Create new ones: the dir, a shell alias, a direnv snippet, and the org pinned with `forceLoginOrgUUID`.
  - Sign each one in with `claude auth login` inside its own dir.
- ★ Project → profile policies. `fleet run <project>` starts the right profile, and a `SessionStart` hook warns about a mismatch.
- Shared setup across profiles through a personal plugin marketplace.

**D. Config and extensions manager**

- An inventory and diff of `CLAUDE.md`, skills, agents, commands, plugins, MCP servers, hooks and output styles across profiles, with drift detection and sync through plugins.
- Claude Desktop's MCP config managed alongside Claude Code's.

**E. Analytics and productivity**

- Usage by profile, project, branch, model, effort and day: cache-hit ratio, share of thinking tokens, fast-mode spend.
- API-equivalent value against the plan price.
- From OTel:
  - active time, split between the user and Claude
  - lines changed, commits and PRs
  - edits accepted and rejected
  - time to first token
  - errors and refusals
- **Time sessions spend blocked on the user**, from the `Notification` event to the next prompt. This is the key number for anyone running sessions in parallel.
- Weekly reviews and standup summaries. Any LLM summary uses the user's own API key (R5).

**F. History and knowledge**

- An opt-in local archive that outlives `cleanupPeriodDays`.
- Full-text search with secret redaction.
- Export to Markdown or HTML, including redacted exports that are safe to share.

**G. Automation (the allowed kinds)**

- Reset-aware deferral that builds on native auto-continue.
- A job queue for API-key and Console-profile jobs.
- Gateway integration and reminders before API credits expire.

**H. Team** (optional server): OTel ingest, Analytics API import, dashboards, private by default.

**I. Integrations**

- Launchers: Raycast, Alfred, PowerToys, Shortcuts and App Intents, Stream Deck.
- Status bars: SwiftBar and xbar, Waybar and Polybar, tmux.
- Home Assistant, and Prometheus with Grafana.
- Webhooks: Slack, Discord, Telegram, ntfy, Pushover.

**J. Health and hygiene**

- Incidents on status.claude.com compared with the user's own error rates.
- The Claude Code version in each profile, and sign-in health.
- Hygiene checks that never read secrets: credential-file permissions, profiles with no sign-in, oversized transcript folders.

---

## 10. UIs: one contract, many faces

| Surface | Platforms | What it shows | Notes |
|---|---|---|---|
| **Tray or menu-bar app** (Tauri) | macOS, Windows, Linux (AppIndicator) | Rings per quota group and a needs-you count; the popover lists groups, sessions and a launcher | Runs the same web UI inside |
| **Widgets** | macOS (WidgetKit) | One quota, every quota, or the session list | Needs a small Swift extension. Later. |
| **Web dashboard** | Any browser | Charts, tables, search, reports, settings | Served by the hub on localhost |
| **TUI** (`fleet top`) | Anywhere, including over SSH | Quotas, sessions, the needs-you queue | — |
| **CLI** | Anywhere | Everything, with `--json` output and exit codes | For scripts and agents |
| **Inside Claude Code** | All platforms | A statusline segment, a mod panel, the `/fleet` skill, MCP tools | Each session can see the whole picture |
| **Launchers** | Raycast and Alfred (macOS), PowerToys (Windows), Shortcuts | Quick status, launch in the right profile | A `fleet://` URL scheme |
| **Status bars** | SwiftBar and xbar, Waybar and Polybar, tmux | Compact meters | Built on the CLI |
| **Phone** | ntfy, Pushover, Telegram; a native app later | Needs-you alerts, resets, finished jobs | — |
| **Observability** | Grafana, Prometheus | Long-term charts | Through `/metrics` or OTLP export |

---

## 11. The query contract ("which has what")

The contract answers these questions:

- which profile or account has which plan
- how much of each limit is left, and when it resets
- which sessions are running where, and in what state
- what each profile has installed (models, MCP servers, skills, plugins)
- whether each sign-in is healthy
- what API credit and spend look like

- **REST + SSE** (OpenAPI 3.1):
  - `GET /profiles`
  - `GET /quota-groups`
  - `GET /limits`
  - `GET /sessions?state=waiting`
  - `GET /usage?group_by=project&since=7d`
  - `GET /placement?project=…`
  - `GET /events` (SSE)
  - `POST /launch` (opt-in)
  - `POST /jobs` (API pool only)
- **MCP tools**, read-only by default:
  - `status`
  - `which_profile(project)`
  - `list_sessions(state)`
  - `usage_report(range, group_by)`
  - `search_history(query)`: redacted, and labeled as untrusted content

  Actions you opt into: `notify_session` and `launch`.
- **CLI:**
  - `fleet status --json`
  - `fleet sessions --waiting`
  - `fleet use <project>` (prints the `export` line)
  - `fleet run`
  - `fleet top`
  - `fleet statusline`
  - `fleet check --once` (exit codes as in §6.2)
- **Machine formats:**
  - JSON Schema for the domain model, from which Rust, TypeScript, Python and Swift types are generated
  - Prometheus `/metrics`
  - OTLP export that keeps Claude Code's metric names
  - webhooks
- **Natural-language queries (optional):** the user's own API key translates a question into read-only SQL over safe views (R5).
- **Versioning:** the API follows semver. Adapters keep up with Claude Code versions, so clients never have to.

---

## 12. Stack, distribution, licence, governance

### 12.1 Stack

| Component | Recommendation | Why |
|---|---|---|
| Core: daemon, CLI, TUI, MCP | **Rust**: tokio, axum, rusqlite (bundled SQLite with FTS5), notify, serde, rmcp (the official Rust MCP SDK), ratatui, opentelemetry-proto | One static binary per platform. A small always-on footprint, an order of magnitude below a bundled JS runtime. Fast backfill of transcript folders that reach several GB for heavy users. The same language as Tauri. Precedents in this space: ccusage, Tally's core, vibe-kanban. |
| Desktop shell | **Tauri 2** | Tray on all three OSes, small bundles on the system webview, signed auto-updates |
| Web UI | **TypeScript** with React or Svelte (Vite) | Shared by the browser dashboard and the Tauri app |
| Claude Code plugin and mod | **TypeScript** | The mod API is JavaScript |
| Contract | **OpenAPI 3.1 + JSON Schema** as the source of truth | Generate types for every language, so no layer re-declares the schema |
| Plugin runtime | **Wasmtime** (the WebAssembly component model, WASI, interfaces in WIT) for sandboxed plugins; JSON-RPC over stdio for external ones | Capability-based sandboxing makes R1 and R9 enforceable. Plugins can be written in Rust, TypeScript, Go or Python. Zed uses the same model for its extensions. |
| macOS extras (later) | Swift WidgetKit extension plus App Intents | Widgets require native code |

**Alternatives:**

- **TypeScript on Bun:**
  - Tools: `bun build --compile`, `bun:sqlite`, the official TS MCP SDK.
  - It could use Cordis itself, which gives dsh's plugin model ready-made: services, events, reversible effects, hot reload, plugins as npm packages.
  - Pros: the largest contributor pool in the Claude Code ecosystem, and one language end to end.
  - Cons: more memory and bigger binaries, and in-process JS plugins can't be sandboxed, so R1 becomes a review rule instead of an enforced one.
- **Go** is a middle ground.
- **Electron** is heavier than Tauri.
- **Native shells per OS** mean three codebases.

Keeping the core behind the OpenAPI and MCP contract makes it replaceable later.

**What about GPUI?** GPUI is the GPU-accelerated Rust UI framework that Zed is built on. On 9 Dec 2026 it moved into its own repository (Apache-2.0), with a crates.io release (0.3.0) and docs at gpui.rs.

| | GPUI | Tauri + web UI |
|---|---|---|
| Rendering and footprint | Native GPU rendering (Metal, Direct3D 11, Vulkan on Linux) with no webview. Very good for dense live tables. | System webview: heavier than GPUI, far lighter than Electron |
| Language | Rust, the same as the core: types are shared directly, and the hub could even run in-process | A TypeScript UI over the API |
| Platforms | macOS, Windows, and Linux (X11 and Wayland are opt-in features). Web through WASM: WebGPU or WebGL2, one window only, and the multithreaded build needs nightly Rust. iOS is experimental. | macOS, Windows, Linux, and the same UI in any browser |
| Tray / menu bar | **Not in upstream.** Forks add it (adabraka-gpui, fc-gpui), or you combine GPUI with the `tray-icon` crate | First-class |
| Global hotkeys | Not in upstream (use the `global-hotkey` crate) | A plugin |
| Accessibility | AccessKit adapters for macOS, Windows and Linux | The webview's own accessibility |
| Components | gpui-component 1.0 (14 Dec 2026, built on gpui 0.3.0); about 285 crates depend on gpui | Any web component library |
| Stability | "GPUI is pre-1.0, so releases can introduce breaking changes." The crate sat at 0.2.2 for 14 months before 0.3.0, forks filled the gap, and Zed keeps merge rights. | Tauri 2.x is stable |
| Third-party UI plugins | Only by compiling them in. Zed's own extensions are sandboxed WASM, and their documented capabilities include no custom panels. | Load ES-module panels at runtime |
| Contributors | A smaller pool; the docs are new | The largest pool |
| Built with it | Zed, Delta, Cap, GitComet, DBDelve and others | Countless apps |

**Verdict: not for v1, but keep the door open.**

- The tray and menu bar are the app's main surface, and GPUI doesn't support them upstream.
- The plugin model needs a UI that loads third-party panels at runtime, which a compiled Rust UI can't do.
- Pre-1.0 churn in a framework that only just went standalone is a real risk for a small open-source team.

Every UI is a client of the same API, so a GPUI native client can be added later without touching the hub, for example a fast control tower for power users. The decision is reversible. Revisit it once GPUI has tray support upstream and reaches 1.0.

### 12.2 Distribution

- **CLI and daemon:**
  - Homebrew formula, `cargo install`, winget and Scoop
  - deb, rpm and AppImage packages, AUR, Nix
  - an npm wrapper (`npx <name>`), as ccusage does, for Claude Code users who live in npm
- **Desktop app:** Homebrew cask, DMG, MSI through winget, AppImage or Flatpak. The cask has to pass Gatekeeper. Homebrew 5.0.0 deprecated casks that fail it and scheduled them to be disabled in September 2026, and 6.0.0 reaffirmed that.
- **Releases:**
  - GitHub Releases with checksums, build provenance (Sigstore/SLSA) and an SBOM
  - the Tauri updater, with signature checks
- **Into Claude Code:** a plugin in the project's own marketplace repo (`/plugin marketplace add <org>/<repo>`), checked with `claude plugin validate --strict`. Later, submit it to Anthropic's directory through claude.ai/directory/manage, which needs a paid plan.

### 12.3 Signing

- **macOS:** Developer ID signing plus notarization, through the Apple Developer Program (US$99 a year).
- **Windows:** Authenticode signing. Free signing programs exist for open-source projects, such as SignPath Foundation.
- **Linux:** signed package repositories.

### 12.4 Naming

- **Rules:**
  - No "Claude Code" or "Anthropic" in the product, feature or company name or the logo.
  - Nothing that suggests Anthropic built, endorses or partners with the product (legal page).
  - The Agent SDK branding guidance also rules out visuals that mimic Claude Code: "Your product should maintain its own branding and not appear to be Claude Code or any Anthropic product."
  - Anthropic's trademark guidelines require prior approval for any use of its marks, so "Claude" in the name is risky too.
  - Plain-text compatibility statements are fine.
- **Community convention:** a `cc` prefix (ccusage, ccstatusline, ccmanager).
- **"Fleet" collides with other names:** FleetDM (open-source device management), JetBrains Fleet and Rancher Fleet. Claude Code itself appears to use "FleetView" internally for its agent view. Choose something distinctive before the first release.

### 12.5 Licence

- **Apache-2.0 (recommended):** permissive, with an explicit patent grant, and friendly to enterprises. Anthropic's official plugin directory and vibe-kanban use it.
- **MIT** is the most common licence in this niche: ccusage, CodexBar, ccstatusline, Claude-Code-Usage-Monitor.
- **Avoid AGPL** for a platform whose API, SDK and plugin others should embed. opcode, CloudCLI and claude-squad chose AGPL.

### 12.6 Governance and quality

- **Community files:** CONTRIBUTING with DCO sign-off, a code of conduct, and a SECURITY.md with private vulnerability reporting.
- **Compliance:** the checklist in Appendix D goes in the PR template. Before each release, a maintainer re-reads the legal page, the Usage Policy and the Consumer Terms.
- **Fixture corpus:** redacted samples of every internal format across Claude Code versions and operating systems. Users contribute them with `fleet doctor --export-fixtures`, which strips content.
- **Canary CI:** a nightly job installs the latest Claude Code and generates fresh transcripts with a tiny workload on a small model. The project pays for it with an API key, never a subscription. The job then runs every parser against the result, so format drift is caught within a day.
- **Docs:** a docs site, guides for writing adapters and clients, and a public roadmap.

### 12.7 Telemetry

None by default. If it is ever added, make it opt-in, with a documented payload that contains no paths, prompts or identifiers.

---

## 13. Roadmap

| Phase | Scope | Done when |
|---|---|---|
| **0 · Kernel, spec and CLI** | Plugin host, event log and seam definitions (§8.0–8.2), with no Claude-specific names in the kernel; domain model and OpenAPI draft; the Claude Code adapter as the first plugin (`auth status`, the `/usage` probe, `.claude.json`, `sessions/`, transcripts); discovery on all three OSes; `fleet status`, `sessions` and `usage` with `--json`; fixture corpus; compliance checklist | The CLI shows correct status and usage **per account** on macOS, Linux and Windows/WSL, for every practice in §6.1: a home whose login changed, swapped credentials, shared trees, moved conversations and switched backends, each covered by a fixture. The kernel compiles without the Claude adapter |
| **1 · Hub and plugin** | Daemon, SQLite, REST + SSE, MCP server, statusline helper, the Claude Code plugin (async hooks, MCP, `/fleet`), notifications | People use it daily from inside Claude Code, and agents can query it |
| **2 · Desktop** | Tauri tray app on three OSes, dashboard v1, account manager (adding an account runs the agent's own login; labels; homes) and placement policies, needs-you queue with terminal focus | Someone who never opens a terminal can install and use it |
| **3 · Insight** | Analytics and cost model, history archive and search, config and extensions manager, TUI, integrations (launchers, status bars, webhooks, Prometheus) | Weekly reviews and "where did I solve X?" both work |
| **4 · Scale and ecosystem** | More agent adapters (Codex, Gemini CLI, OpenCode, dsh); the WASM plugin runtime with an adapter SDK and UI-panel slots; multi-machine collector mode; team server (OTLP plus the Analytics API); API-pool job queue and gateway integration; macOS widgets; phone app | A second agent works end to end through the same seams; third parties can ship adapters; teams and multi-machine users are covered |

**Lesson from 0.1 (built December 2026).** The first build keyed limits and usage on config dirs and found them by one naming habit (`~/.claude-*`), because it was designed from one person's setup rather than from the practices in §6.1. On real data it mixed accounts in most dirs. The account-centric model in §8.1 replaces it; see `docs/BUILD-NOTES.md`.

---

## 14. Risks and open questions

**Risks**

- **Format churn.** Internal formats change with frequent releases. Mitigate with adapters, the fixture corpus and the canary job, and prefer tier-A sources wherever they are enough.
- **Anthropic builds the feature.** Native multi-account profiles are a frequent request, and agent view and `/usage` keep growing. Stay thin, build on native features, and keep the profile layer replaceable.
- **Policy shifts.** The rules changed several times in 2026. Keep gray-area features out. If automated `/usage` probing ever becomes unwelcome, the product has to keep working on passive sources alone, so the probe is a separate switch.
- **Probe load at scale.** Thousands of installs times several profiles each adds up. Keep defaults conservative and refresh on events wherever possible.
- **Statusline coverage.** The docs list `rate_limits` for Pro, Max and Ultra. Test Team and Enterprise seats.
- **Numbers that disagree between surfaces.** Always show the source and the time.
- **Unknowns:**
  - how the session registry behaves on Windows and WSL
  - where Desktop and Cowork sessions are stored
  - cloud sessions (Claude Code on the web), which leave nothing local
- **Owner stamps are internal.** `session-owner` and its siblings are undocumented and could change or disappear. Fall back to login timelines and OpenTelemetry, and keep fixtures from several versions.
- **Privacy.** Transcripts contain code and secrets, and one bug in the API or MCP server could leak them. Mitigate with read-only defaults, security review and parser fuzzing.

**Open decisions for the maintainers**

1. **Name** (§12.4).
2. **Licence:** Apache-2.0 or MIT.
3. **Core language:** Rust (recommended) or TypeScript/Bun.
4. **Scope: decided.** The design is agent-agnostic now (plugin kernel, §8.0–8.2), and adapters for other agents come later.
5. **UI toolkit:** Tauri + web UI (recommended) or GPUI (§12.1).
6. **Plugin runtime:** a Rust kernel with WASM component plugins (recommended), or a TypeScript core on Cordis like dsh.
7. **Switching accounts automatically at the cap:** recommendation **no** (R6).
8. **Telemetry:** recommendation none, or opt-in only.
9. **Funding:** signing certificates and CI API spend.
10. **"Continue as" (P5):** offer a user-initiated command that runs the agent's own `--resume` in a home signed in to the chosen account, with its costs shown first? Recommendation **yes, explicit and never automatic**, because users already do it by hand and doing it through official commands is safer than copying files around. It's the maintainers' call, given the policy uncertainty (R6).
11. **Fleet-managed homes:** when a user adds an account, Fleet creates a home and runs the agent's own login in it. Recommendation **yes**, as one option next to adopting homes that already exist.

---

## Appendix A: `usage_report` from the structured probe (tested on 2.1.352)

`claude -p "/usage" --output-format stream-json --verbose --no-session-persistence` emits one `"type": "assistant"` line that carries a top-level `usage_report`. The values below are illustrative.

```json
{
  "usage_report": {
    "session": { "total_cost_usd": 0, "total_api_duration_ms": 0, "total_duration_ms": 827,
                 "total_lines_added": 0, "total_lines_removed": 0, "model_usage": {} },
    "rate_limits": {
      "limits": [
        { "kind": "session",    "group": "session", "percent": 42, "resets_at": "2026-12-18T07:30:00+00:00",
          "scope": null, "severity": "normal", "is_active": false },
        { "kind": "weekly_all", "group": "weekly",  "percent": 63, "resets_at": "2026-12-24T00:00:00+00:00",
          "scope": null, "severity": "normal", "is_active": true }
      ],
      "extra_usage": { "is_enabled": false, "monthly_limit": null, "used_credits": null,
                       "utilization": null, "currency": null }
    }
  }
}
```

Notes:

- `--output-format json` returns one object containing `result` (the human-readable report, including "What's contributing"), `credential_expires_at` and `local_command`. It has no `usage_report`.
- On the test account, only `session` and `weekly_all` appeared. Per-model weekly limits (where `scope` is set) and other kinds likely exist, so parse generically.
- `is_active` isn't documented.
- `--bare` does **not** work: it prints a cost summary and doesn't refresh usage.

## Appendix B: `cachedUsageUtilization` in `.claude.json` (internal, 2.1.352)

```json
{ "fetchedAtMs": 1797561435984, "accountUuid": "…",
  "utilization": {
    "five_hour": { "utilization": 0, "utilization_precise": 0, "resets_at": null,
                   "limit_dollars": null, "used_dollars": null, "remaining_dollars": null, "locked_reason": null },
    "seven_day": { "utilization": 27, "utilization_precise": 26.5, "resets_at": "2026-12-24T00:00:00+00:00", "…": "…" },
    "seven_day_opus": null, "seven_day_sonnet": null, "seven_day_oauth_apps": null, "seven_day_cowork": null,
    "pace": null, "indicator": null, "message_limit": null, "usage_scopes": null,
    "extra_usage": { "is_enabled": false, "monthly_limit": null, "used_credits": null, "utilization": null,
                     "currency": null, "spend_limit_reached": false, "…": "…" } } }
```

Loop over every non-null window rather than hardcoding names; the codenamed keys come and go.

## Appendix C: a read-only look at your own profiles (macOS and Linux)

```bash
#!/usr/bin/env bash
# Reads no credentials and sends nothing anywhere.
# Columns: profile dir, account id (8 chars), org id (8 chars), cached 5h %, cached 7d %, cache time (UTC).
row() {  # $1 = profile dir, $2 = its state file
  [ -f "$2" ] || return
  jq -r --arg d "$1" '[ $d,
      ((.oauthAccount.accountUuid // "-")[0:8]),
      ((.oauthAccount.organizationUuid // "-")[0:8]),
      (.cachedUsageUtilization.utilization.five_hour.utilization // "-"),
      (.cachedUsageUtilization.utilization.seven_day.utilization // "-"),
      (if .cachedUsageUtilization.fetchedAtMs then (.cachedUsageUtilization.fetchedAtMs / 1000 | floor | todate) else "-" end)
    ] | @tsv' "$2"
}
row "$HOME/.claude" "$HOME/.claude.json"     # the default profile keeps its state file in $HOME
for d in "$HOME"/.claude-*; do row "$d" "$d/.claude.json"; done
# Rows with the same account and org share one set of limits: trust the newest row.
# Refresh one profile through the official CLI (no model call, no transcript):
#   CLAUDE_CONFIG_DIR=<dir> claude -p "/usage" --output-format stream-json --verbose \
#     --no-session-persistence | jq -c 'select(.usage_report) | .usage_report.rate_limits'
```

## Appendix D: compliance checklist for pull requests

- [ ] Reads no credentials: no Keychain items, `.credentials.json`, session `.key` files, tokens or cookies (R1).
- [ ] Sends nothing to Anthropic except through the user's own unmodified `claude` binary, and proxies no subscription traffic (R2, R4).
- [ ] Gives no one but the account owner use of an account (R3).
- [ ] Any feature that calls a model uses an API key or cloud credentials the user configured, never a subscription (R5).
- [ ] Never switches accounts automatically in response to a limit (R6).
- [ ] No "Claude Code" or "Anthropic" in names, logos or UI text that implies affiliation (R7).
- [ ] Data leaves the machine only through opt-in features. New endpoints are localhost-only and authenticated, and secrets are redacted before indexing (R8).
- [ ] Any new parsing of internal formats tolerates other versions and comes with a redacted fixture.
- [ ] A new agent adapter ships a manifest (what it reads, watches and runs, and how often; which vendor terms it was checked against), and no agent-specific names leak into the kernel (R9).

---

## Sources

**Anthropic: rules and policies**

- [Claude Code: Legal and compliance](https://code.claude.com/docs/en/legal-and-compliance)
- [Usage Policy (effective 8 Dec 2026)](https://www.anthropic.com/legal/aup)
- [Consumer Terms of Service (effective 8 Oct 2025)](https://www.anthropic.com/legal/consumer-terms)
- [Trademark guidelines](https://www.anthropic.com/legal/trademark-guidelines)
- [Agent SDK overview (branding, login)](https://code.claude.com/docs/en/agent-sdk/overview)

**Claude Code documentation**

- [Authentication (multiple accounts, Anthropic profiles, precedence)](https://code.claude.com/docs/en/authentication)
- [The .claude directory (paths, retention)](https://code.claude.com/docs/en/claude-directory)
- [Sessions](https://code.claude.com/docs/en/sessions)
- [Settings reference](https://code.claude.com/docs/en/settings-reference)
- [CLI reference](https://code.claude.com/docs/en/cli-reference)
- [Environment variables](https://code.claude.com/docs/en/env-vars)
- [Status line](https://code.claude.com/docs/en/statusline)
- [Hooks](https://code.claude.com/docs/en/hooks)
- [Monitoring (OpenTelemetry)](https://code.claude.com/docs/en/monitoring-usage)
- [Agent view](https://code.claude.com/docs/en/agent-view)
- [Worktrees](https://code.claude.com/docs/en/worktrees)
- [Cross-session messaging](https://code.claude.com/docs/en/cross-session-messaging)
- [Mods API](https://code.claude.com/docs/en/plugins/mods/api)
- [Plugin components](https://code.claude.com/docs/en/plugins/components)
- [LLM gateways](https://code.claude.com/docs/en/llm-gateway)
- [LLM gateway protocol](https://code.claude.com/docs/en/llm-gateway-protocol)
- [Agent SDK TypeScript reference](https://code.claude.com/docs/en/agent-sdk/typescript)
- [Costs](https://code.claude.com/docs/en/costs)
- [Session limit errors](https://code.claude.com/docs/en/errors#youve-hit-your-session-limit)
- [Claude apps gateway](https://code.claude.com/docs/en/claude-apps-gateway)

**Platform documentation and help center**

- [Pricing](https://platform.claude.com/docs/en/about-claude/pricing)
- [API credits for Max, Ultra and Team](https://platform.claude.com/docs/en/about-claude/api-credits-for-subscribers)
- [Analytics APIs overview](https://platform.claude.com/docs/en/manage-claude/analytics-api)
- [Claude Code Analytics API](https://platform.claude.com/docs/en/manage-claude/claude-code-analytics-api)
- [Usage and Cost Analytics API](https://platform.claude.com/docs/en/manage-claude/usage-cost-analytics-api)
- [Using Claude Code with Pro or Max (shared limits)](https://support.claude.com/en/articles/11145838)
- [About Max plan usage](https://support.claude.com/en/articles/11014257-about-claude-s-max-plan-usage)
- [Agent SDK with your plan](https://support.claude.com/en/articles/15036540)
- [Advanced Claude Code usage tips](https://support.claude.com/en/articles/14554000-advanced-claude-code-usage-tips)

**Press**

- [The Register, 20 Feb 2026](https://www.theregister.com/2026/02/20/anthropic_clarifies_ban_third_party_claude_access)
- [Computerworld: OpenClaw cut-off](https://www.computerworld.com/article/4154440/anthropic-cuts-openclaw-access-from-claude-subscriptions-offers-credits-to-ease-transition-2.html)
- [The Register, 14 May 2026 (SDK billing)](https://www.theregister.com/ai-ml/2026/05/14/anthropic-tosses-agents-into-the-api-billing-pool/5240748)
- [The New Stack: Ultra plan](https://thenewstack.io/claude-ultra-session-limit/)

**Community practice**

- [Multiple Claude Code accounts in one terminal (dev.to)](https://dev.to/harryy2510/multiple-claude-code-accounts-one-terminal-5em5)
- [Running multiple Claude accounts without logging out (madewithlove)](https://madewithlove.com/blog/running-multiple-claude-accounts-without-logging-out.md)
- [CLAUDE_CONFIG_DIR profiles with direnv (Classmethod, Japanese)](https://dev.classmethod.jp/articles/2026-03-28-claude-config-dir-multi-profile/)
- [Feature request: multi-account profiles](https://claudeissues.com/issue/20131-feature-request-multi-account-profile-support)
- [Statusline rate_limits regression issue](https://github.com/anthropics/claude-code/issues/45133)
- [Grafana dashboard 25255 (Prometheus)](https://grafana.com/grafana/dashboards/25255-claude-code-metrics-prometheus/)
- [Grafana Cloud Claude Code integration](https://grafana.com/docs/grafana-cloud/monitor-infrastructure/integrations/integration-reference/integration-claude-code/)
- [Homebrew 6.0.0 release notes](https://brew.sh/2026/06/11/homebrew-6.0.0/)
- [What Homebrew 5.0.0 means (Workbrew)](https://workbrew.com/blog/what-homebrew-5-0-0-means-for-your-mac-fleet)

**UI toolkits and plugin architectures**

- [GPUI moves into its own repository (Zed blog, 9 Dec 2026)](https://zed.dev/blog/gpui-own-repository)
- [GPUI docs: platforms, accessibility, versioning](https://gpui.rs/docs/)
- [gpui on crates.io](https://crates.io/crates/gpui)
- [gpui-component](https://github.com/longbridge/gpui-component)
- [tray-icon crate](https://docs.rs/tray-icon)
- [adabraka-gpui (fork with tray support)](https://docs.rs/adabraka-gpui)
- [Life of a Zed extension: Rust, WIT, Wasm](https://zed.dev/blog/zed-decoded-extensions)
- [Zed extension capabilities](https://zed.dev/docs/extensions/capabilities.html)
- [DeepSeek Harness (dsh)](https://github.com/deepseek-ai/deepseek-harness) and [its docs](https://deepseek-harness.github.io/deepseek-harness/)
- [Cordis](https://github.com/cordiverse/cordis)

**Projects** (metadata via [ecosyste.ms](https://repos.ecosyste.ms) and the npm downloads API, 2026-12-18)

- Usage and limit monitors:
  - [ccusage](https://github.com/ccusage/ccusage)
  - [CodexBar](https://github.com/steipete/CodexBar)
  - [Claude-Code-Usage-Monitor](https://github.com/Maciek-roboblog/Claude-Code-Usage-Monitor)
  - [Tally](https://github.com/jettoai/tally)
  - [ccstatusline](https://github.com/sirmalloc/ccstatusline)
- Account switching and proxies:
  - [claude-account-switcher](https://github.com/Symbioose/claude-account-switcher)
  - [ccswap](https://github.com/vvinhas/ccswap)
  - [ccflare](https://github.com/snipeship/ccflare)
- Gateways:
  - [claude-code-router](https://github.com/musistudio/claude-code-router)
  - [LiteLLM](https://github.com/BerriAI/litellm)
- Session managers and GUIs:
  - [vibe-kanban](https://github.com/BloopAI/vibe-kanban)
  - [opcode](https://github.com/winfunc/opcode)
  - [CloudCLI](https://github.com/siteboon/claudecodeui)
  - [claude-squad](https://github.com/smtg-ai/claude-squad)
  - [ccmanager](https://github.com/kbwo/ccmanager)
  - [Nimbalyst (formerly Crystal)](https://github.com/stravu/crystal)
- History and analytics:
  - [omnilogue](https://github.com/jhlee0409/omnilogue)
  - [claude-code-log](https://github.com/daaain/claude-code-log)
  - [sniffly](https://github.com/chiphuyen/sniffly)
- Team observability:
  - [claude-code-otel](https://github.com/ColeMurray/claude-code-otel)
  - [claude-code-monitoring-guide](https://github.com/anthropics/claude-code-monitoring-guide)
  - [claude-code-metrics-prometheus](https://github.com/rockdarko/claude-code-metrics-prometheus)
- Plugins:
  - [claude-plugins-official](https://github.com/anthropics/claude-plugins-official)

**Multi-account practice (survey, December 2026)**

- Feature requests on anthropics/claude-code:
  - [#41048 Support multiple account profiles for seamless switching](https://github.com/anthropics/claude-code/issues/41048)
  - [#33307 Multi-account profile switching for subscription accounts](https://github.com/anthropics/claude-code/issues/33307)
  - [#35856 Quick account switching](https://github.com/anthropics/claude-code/issues/35856)
  - [#72598 Switching between multiple account profiles](https://github.com/anthropics/claude-code/issues/72598)
  - [#20549 Multi-account / profile support](https://github.com/anthropics/claude-code/issues/20549)
  - [#20131 Multi-account profile support](https://github.com/anthropics/claude-code/issues/20131)
  - [#34341 Multi-account support with automatic rate-limit failover](https://github.com/anthropics/claude-code/issues/34341)
  - [#55621 Multi-account support in the VS Code extension](https://github.com/anthropics/claude-code/issues/55621)
  - [#30565 Multi-account support in Claude Desktop](https://github.com/anthropics/claude-code/issues/30565)
  - [#28585 Can't switch accounts](https://github.com/anthropics/claude-code/issues/28585)
- Write-ups:
  - [One brain, two wallets: two Claude Code accounts on one machine](https://dev.to/daksh-gargas/one-brain-two-wallets-two-claude-code-accounts-on-one-machine-5ejb)
  - [Claude Code multi-account setup without losing context](https://dev.to/ashishxcode/claude-code-multi-account-setup-without-losing-context-49nf)
  - [How I solved Claude Code's biggest missing feature (cloak)](https://dev.to/synth1s/how-i-solved-claude-codes-biggest-missing-feature-1cdi)
  - [An nvm-style account manager for Claude Code (claudenv)](https://dev.to/bodasooqa/i-built-nvm-style-account-manager-for-claude-code-47na)
  - [Claude Code keeps one login at a time (AgentsRoom)](https://agentsroom.dev/blog/how-to-use-multiple-claude-code-accounts)
  - [Hacker News: Claude Code weekly rate limits](https://news.ycombinator.com/item?id=44713757)
- Tools:
  - [claude-swap](https://raw.githubusercontent.com/realiti4/claude-swap/main/README.md)
  - [clauth](https://docs.rs/crate/clauth/0.7.3)
  - [ai-usagebar (macOS)](https://docs.rs/crate/ai-usagebar/0.20.1/source/macos/README.md)
  - [Usage4Claude](https://raw.githubusercontent.com/f-is-h/Usage4Claude/main/README.md)
  - [CodexBar changelog](https://raw.githubusercontent.com/steipete/CodexBar/main/CHANGELOG.md)
  - [cc-switch](https://raw.githubusercontent.com/farion1231/cc-switch/HEAD/README.md)
- Continuing after a limit:
  - [SaneCode: continue the same conversation in another account](https://sanecode.co/blog/claude-usage-limit-switch-account/)
  - [CarryOn: resume an agent after a usage limit](https://carryon.one/guides/resume-ai-coding-agent-after-usage-limit)
  - [Unwait: which limit you hit, and what works](https://unwait.ai/blog/claude-code-usage-limit)
  - [Happier: keep working after a usage limit](https://guides.happier.dev/keep-working-after-a-claude-code-usage-limit)
  - [Keep working on another model (DeepSeek backend)](https://dev.to/sunsiyuan/hit-the-claude-code-usage-limit-keep-working-on-another-model-4nnk)
  - [t3code discussion: continue a thread on another account](https://github.com/pingdotgg/t3code/discussions/18949)
- Policy reporting (secondary sources):
  - [Piunikaweb: Anthropic says no policy changed, but Max users report bans (Feb 2026)](https://piunikaweb.com/2026/02/19/anthropic-claude-max-ban-agent-sdk-clarification/)
  - [Orpheus: multiple Claude Max accounts, what the terms say](https://useorpheus.com/guides/multiple-claude-accounts-terms.html)

**Verified on a real install (Claude Code 2.1.352, macOS):**

- the fields in `claude auth status`
- the `/usage` probe in text, `json` and `stream-json` modes, with and without `--no-session-persistence`, including the files it leaves behind
- that cross-session discovery is limited to one config dir
- the shape of the cached usage file
- the `session-owner`, `api-request-route` and `api-request` lines in transcripts, and how many accounts a single config dir had served over time (anonymized counts in §6.1)
