# Unread Counts Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A community icon in Flaxative's rail shows, in place of the white unread pill, how many messages are unread in that community ("1" to "99", then "99+"). The number comes from Charles's server fork: counted on demand, sent with the read states in READY, filled in by one small route where READY cannot carry it, and kept current in the client from the existing gateway events. A server that does not advertise it keeps today's pill. Charles, 2026-12-06: the server fork counts, not the client; the number replaces the pill; the red mention badge keeps its meaning.

**Architecture:** Two halves, each testable alone. The client half merges and ships without the server half: with the capability off it draws today's rail.
- **Server (fork `charles/fluxer`):** no schema change and no write on the message path.
  - `MessageDataRepository.countMessagesAfter`: a bounded count of the messages after a read marker (cap 100).
  - `UnreadCountService`: authorises (member, community channel, not a thread, viewable according to the gateway) and counts.
  - `POST /read-states/unread-counts`.
  - The session RPC puts `unread_count` and `unread_through` on READY's read states for a session that identified with the flag, inside a time budget.
  - The capability: `features.unread_counts` in discovery, `unread_counts` in READY's `gateway_features`; the identify bit `1 << 30` forwarded as `unread_counts_capable`.
- **Client (Flaxative):**
  - `fluxer-proto`: the two read-state keys, the identify bit, the capability, the route's types.
  - `fluxer-api`: the call. `fluxer-devserver`: counts, the route, scenarios.
  - `flaxative-core`: `Session::unread_counts`; a per-account `unread_counts` store fed by READY, message events, acknowledgements and the route's answers; a planner that asks for unknown counts; `guild_unread_count`.
  - `apps/flaxative`: the runtime arm.
  - `flaxative-ui`: the count tab in the rail.

**Tech Stack:** Server: TypeScript (API, vitest with the in-memory harness `createApiTestHarness`), Erlang (gateway, eunit). Client: Rust (the workspace toolchain), iced 0.14, tokio, the axum devserver, `proptest` (already a workspace dev-dependency). **No new dependency on either side.** A task that finds it needs one stops and asks.

**Spec:** `docs/superpowers/specs/2026-12-07-flaxative-unread-counts-design.md` (cited as *spec §n*; its decisions as *D1–D15*). The agent contract is `CLAUDE.md`.

## Global Constraints

- **Tracking issue.** The orchestrator opens one issue for the feature on `charles/fluxer-native` before Task 1 (title `Unread counts in the community rail`, linking the spec and this plan); it is *the tracking issue* below. Task issues: label `task`, title `Unread counts <N>: <name>`, body linking the tracking issue and this plan, created by the orchestrator before a wave starts. Server tasks' issues live in the same tracker and say "server fork" in their first line. Every commit carries `Refs #<task issue>` (server commits: `Refs charles/fluxer-native#<task issue>`). Commit trailer: `Co-Authored-By: Claude <the implementing model> <noreply@anthropic.com>`.
- **Charles is not asked.** Spec §15 lists every decision with its alternative. A task that believes a decision is wrong builds it as decided and says so in its report. A real blocker gets an issue labelled `question`.
- **Never contact `fluxer.forked.io` or any real server** from a test, a script or an agent. Never read the real profile, the keyring, the state directory or `~/projects/fluxer`. Client tests use fixtures and `fluxer-devserver`; server tests use the API's in-memory harness and gateway eunit.
- **Never open a pull request, an issue or a comment on the upstream `fluxerapp/fluxer` repository.** The fork's PR is on `git.forked.io/charles/fluxer`.
- **Names, exactly as the spec (§5):**
  - Capability: `features.unread_counts` (discovery), `"unread_counts"` in READY's `gateway_features`.
  - Identify bit: `GatewayIdentifyFlags.UNREAD_COUNTS = 1 << 30`; session RPC field `unread_counts_capable`.
  - Read state keys: `unread_count` (integer 0..=100), `unread_through` (snowflake string).
  - Route: `POST /read-states/unread-counts`, body `{channel_ids: [1..=100 ids]}`, answer `{unread_counts: [{channel_id, last_message_id, unread_count, unread_through}]}`; operation id `get_unread_counts`; rate limit `READ_STATE_UNREAD_COUNTS` (bucket `read_state:unread_counts`, 10 per 10 s).
  - Constants (spec §6.1): `UNREAD_COUNT_CAP = 100`, `UNREAD_COUNT_MAX_CHANNELS = 100`, `UNREAD_COUNT_MAX_BUCKETS = 64`, `UNREAD_COUNT_CONCURRENCY = 8`, `UNREAD_COUNT_READY_BUDGET_MS = 1500`, `UNREAD_COUNT_VIEWABLE_TIMEOUT_MS = 1000`.
- **What counts (spec §15 D1–D6):** every stored message of the channel newer than the user's read marker, whoever wrote it and whatever its type, capped at 100. Community channels only: no DM, no thread, no category. The server never looks at authors.
- **Capability rule (client):** `Session::unread_counts` is the answer of the last live READY (`gateway_features` lists `unread_counts`), by the rule of `guild_tags` (`crates/flaxative-core/src/session.rs:181-190`). While it is `false` the account draws no number, ignores `unread_count` in any payload and sends no `ApiRequest::UnreadCounts`. There is no probe. Pinned by `no_unread_count_request_without_capability` (Task 10) and `upstream_server_gets_zero_unread_count_requests` (Task 15).
- **Privacy (spec §6.3, §9):** no count for a channel the user may not view, on READY and on the route; an answer never says why a channel is missing. No message content, author or channel name in a log line or `Debug` output added by this work.
- **Counting never breaks a session start (spec §6.4):** every error and timeout of the READY step ends in a READY without (some) counts. A session without the flag runs no count query.
- **Server data never panics the client:** the new fields are lenient (a bad value reads as absent, a count over 100 as 100); sums saturate; an answer naming a channel that was not asked for is ignored.
- **Production database is the Postgres key-value backend.** This work adds no table and no column: no DDL, no migration, on either backend. Every statement must be one `PostgresKvQueryExecutor` plans without a scan; pinned by `unread_count_queries_are_planned_by_postgres_kv` (Task 2).
- **The crate rules of `CLAUDE.md`.** `flaxative-core` has no I/O and no clock: waits are `Effects::schedule` and `CoreEvent::Timer`; there is no timer cancel, a reducer remembers the id it waits for and ignores the others. `flaxative-ui` gains no I/O path. Protocol changes start in `fluxer-proto`, with a fixture (Task 7).
- **Nothing on Charles's desktop.** Every `cargo` command outside `cargo xtask ci` runs under `dbus-run-session` with `FLUXER_GAMES_FORBID=1 FLUXER_OVERLAY_FORBID=1 FLUXER_CAMERA_FORBID=1 FLUXER_KWIN_FORBID=1 FLUXER_NO_DESKTOP_NOTIFICATIONS=1 FLUXER_TTS_FORBID=1`.
- **Goldens are never rendered on the host.** The UI task writes its scenes (code in `crates/flaxative-ui/tests/screenshots.rs`, the `UNREAD_COUNT_SCREENS` const and its `unread_count_screens_are_in_the_suite_and_described` test in `screenshot_suite.rs`, a row each in `docs/screenshots/README.md`) and lists the new scene names in its report. It does **not** run `UPDATE_GOLDEN=1`. The main session draws the PNGs in the `fluxer-native-shots:u2204` container on lavapipe and commits them, with their copies in `docs/screenshots/`, on the task branch before review. **No existing golden changes in any task**: `git diff --stat` over `crates/flaxative-ui/tests/golden` and `docs/screenshots` shows new files only.
- **The gate, client, per task:** `cargo xtask ci` green locally (without `FLUXER_SCREENSHOT_TESTS`; the host has no lavapipe), plus `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings`. The main session runs the screenshot step in the container for Task 14.
- **Checks, server, per task** (in the task's worktree; Task 6 runs them all on the whole branch):
  - Once per worktree: `pnpm install --frozen-lockfile`.
  - API: `pnpm --filter fluxer_api exec vitest run <files>` (in-memory executor, mock KV: no services); `pnpm typecheck`; `pnpm lint`. Packages: `pnpm --filter @fluxer/constants test`, `pnpm --filter @fluxer/schema test`.
  - OpenAPI, for a task that adds or changes a route or schema: `pnpm openapi:generate`, then `pnpm openapi:validate`.
  - Gateway: inside `erlang:28.5.0.8-slim` (the gateway Dockerfile's base), worktree mounted, `--user "$(id -u):$(id -g)" -e HOME=/tmp`: `rebar3 compile` and `rebar3 eunit --module=<m>`.
  - Each report lists what it ran and what it could not.
- **Resource rules for agents:** at most 4 compiling agents at once across both halves, each client agent with `CARGO_BUILD_JOBS=6 CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0` and its own `CARGO_TARGET_DIR=~/src/fluxer-native-target/unread-<N>`, deleted at merge. Check `free -g` (≥ 20 GB available) and `df -h /home` (≥ 300 GB free) before a wave. No binaries or large logs in `/tmp` or the scratchpad. Server images are built only by the fork's CI, never locally.
- **Server repository and branching:**
  - Repo: Charles's checkout `~/src/fluxer-activities` (remote `origin` = `charles/fluxer` on `git.forked.io`). **Its working tree and its existing branches are never touched**: no checkout, no commit, no stash there. Work happens in worktrees added from it.
  - Base: **`origin/main` = `7cc3023b6`** (the deployed build). The orchestrator runs `git -C ~/src/fluxer-activities fetch origin` first; if `main` has moved, it bases on the new head and tells every server task (the registration files below then have more entries; keep both sides).
  - The orchestrator cuts and pushes **`feat-unread-counts`** from that base. Task branches `unread-s<N>-<slug>` from `origin/feat-unread-counts`; worktrees `~/src/fluxer-unread-wt/s<N>` (`git -C ~/src/fluxer-activities worktree add ~/src/fluxer-unread-wt/s<N> -b unread-s<N>-<slug> origin/feat-unread-counts`).
  - A server task ends with its branch committed and reported. The orchestrator reviews it, runs the checks, merges it into `feat-unread-counts` and pushes. There is **one** fork PR, `feat-unread-counts` → `main`, opened in Task 6. **It is not merged and nothing is deployed: both are Charles's.**
  - Never `git stash`. Never force-push `feat-unread-counts`.
  - **The GitHub copy `chdao/fluxer` has rewritten history** (commits carry noreply e-mail addresses). Nothing of this work is pushed there by an agent. After Charles merges into the fork's `main`, the GitHub copy is brought up to date by the usual rewrite, as its own step (Task 6's deploy notes say so); a plain push of the Forgejo history there would put real addresses on GitHub.
- **Client repository and branching:** the orchestrator cuts **`feat-unread-counts`** from `origin/settings`. Task branches `unread-<N>-<slug>` are cut from it; worktrees `~/src/fluxer-native-wt/unread-<N>`. Agents commit on their task branch only: no push, no merge, no PR, no CI dispatch, no issue comment. The main session reviews each branch, runs the gate, merges it into `feat-unread-counts` (`--no-ff`) and deletes the branch, the worktree and the target dir. `feat-unread-counts` is merged into `settings` after Task 15. It does not wait for the server deploy.
- **Registries are append-only; registration files take short additions and conflicts keep both sides:**
  - Client: `UserAction`, `CoreEvent`, `Effect`, `ApiRequest`, `ApiResult`; `lib.rs`/`mod.rs`, READMEs, `crates/flaxative-core/src/{app.rs,event.rs,effect.rs,session.rs}`, `apps/flaxative/src/{runtime.rs,account_link.rs}`, `crates/fluxer-devserver/src/http.rs`, `crates/flaxative-ui/tests/{screenshots.rs,screenshot_suite.rs}`, `docs/screenshots/README.md`, `docs/parity/*`, `CHANGELOG.md`.
  - Server: `GatewayIdentifyFlags`, `gateway_features()` in `session_ready_dispatch.erl`, the `features` object of `InstanceController.ts`, `RpcSchemas.ts`, `MiscRateLimitConfig.ts`, `fluxer_api/src/api/openapi/openapi.json` (regenerated, never hand-merged), `.forgejo/SYNC-NOTES.md`.
- **CHANGELOG:** Task 14 adds one line under `### Highlights` ("A community's icon shows how many messages are unread, on servers that count them."). Other tasks add none.
- **Strings:** this work adds no user-visible string except the tab's digits and "99+".

## Decisions made in the plan

The spec leaves these to the plan. Each is final for the tasks below.

1. **One fork branch, one PR into `main`**, as the game icons server half did. The capability is on the branch from Task 1, before the route exists; nothing deploys the branch before Task 6, which checks that every piece is there.
2. **The count is a method of `MessageDataRepository`**, next to the statements it reuses, and returns `{count, through}`. It does not call `listMessages` (which maps messages and writes repairs).
3. **`UnreadCountService` is the only caller of the count** and the only place that authorises. The route and the session RPC both go through `countFor`.
4. **The READY step lives in its own function** (`UnreadCountService.countForSession`), so `RpcService` gains one call, one timing step and one `try/catch`.
5. **The batched `channel_state` read** uses `fetchManyInChunks` if Task 2's plan test shows the planner plans it; otherwise point reads with a concurrency of 16. Task 2 decides and Task 5 uses what it exposes (`getChannelStates`).
6. **`IDENTIFY_FLAGS` stays a constant** in `fluxer-proto` and becomes `14 | (1 << 30)` (spec §15 D8). `fluxer-gateway` is not changed.
7. **Interfaces first (client):** Task 10 lands the capability flag and the request, result and action variants as stubs the reducer ignores. Tasks 11 and 13 then work in different crates against them.
8. **The store is its own module**, `crates/flaxative-core/src/unread_counts.rs`, owned by `App` next to `read_state`. `read_state.rs` is not restructured: the store reads markers through `ReadStates::last_read`.
9. **The planner runs after events that mark the store dirty**, not after every event: READY, message create and delete, `MESSAGE_ACK`, `PASSIVE_UPDATES`, an acknowledgement action, a notification-settings change, a channel or role change, the route's answer, its timer.
10. **The tab is drawn in `guild_rail.rs`**, next to the indicator it replaces. `widgets/badge.rs` is not changed; only its `format_count` is reused for the text.
11. **Devserver counts come from its message store**, by the server's rule, so a scenario states messages and markers and never a count. One scenario key leaves READY's counts out to exercise the route.
12. **Out of this plan, as follow-up issues (Task 15):** a setting to hide the number (D10), the tab on the selected community (D7), threads (D4), a cache on the server (spec §6.6), per-connection identify flags (D8).

---

## Review Focus

The five failure modes most likely to reach real users that no single task's tests exercise. Each is pinned by a named test in the task that owns the code.

1. **A count tells a user about a channel they may not view.** A read state outlives a removed role or a left community; the route takes any id. Pinned:
   - `no_count_for_a_channel_the_user_cannot_view` (Task 3)
   - `route_is_silent_about_unknown_and_forbidden_channels` (Task 4)
   - `ready_counts_only_viewable_community_channels` (Task 5)
2. **Counting slows or breaks the session start.** A slow database, a gateway that does not answer "viewable channels", a user with a thousand read states. Pinned:
   - `ready_survives_a_failing_count` and `ready_count_respects_the_budget` (Task 5)
   - `session_without_the_flag_runs_no_count_query` (Task 5)
3. **The number is wrong or stale.** A message counted twice (once by the server, once live), a count kept after the marker moved, a delete that is not followed, a number shown while one channel is unknown. Pinned:
   - `count_and_pill_agree` (property test, Task 11)
   - `a_message_inside_the_horizon_is_not_counted_twice` (Task 11)
   - `a_moved_marker_forgets_the_count` (Task 11)
   - `one_unknown_channel_hides_the_number` (Task 12)
4. **The client asks too much, or asks a server that has no counts.** A request per message in a busy passive community, a retry loop on a failing route, a request to upstream. Pinned:
   - `planner_sends_one_request_at_a_time_and_waits` and `a_failing_route_stops_after_two_retries` (Task 12)
   - `upstream_server_gets_zero_unread_count_requests` (Task 15)
5. **Today's rail changes where nothing should.** An existing golden moves; a hostile value panics; the selected community loses its bar. Pinned:
   - `rail_without_the_capability_is_unchanged` (Task 14)
   - `hostile_counts_read_as_absent` (Task 7)

## Dependency graph and waves

```text
Task ← depends on           Task ← depends on
S  1 ← —                    C 10 ← 7
S  2 ← —                    C 11 ← 10
S  3 ← 1, 2                 C 12 ← 11
S  4 ← 3                    R 13 ← 8, 9, 10
S  5 ← 1, 3                 U 14 ← 12
S  6 ← 4, 5                 A 15 ← 9, 12, 13, 14
D  7 ← —
D  8 ← 7
D  9 ← 7
```

| Wave | Server (fork) | Client | What lands |
|---|---|---|---|
| w1 | 1, 2 | 7 | constants, capability and the identify bit; the count; the protocol types and fixtures |
| w2 | 3 | 8, 9, 10 | the service; the API call; the devserver; the capability flag and the stubs |
| w3 | 4, 5 | 11, 13 | the route; READY; the store; the runtime arm |
| w4 | 6 | 12 | the fork's PR and deploy notes; the planner and the community's number |
| w5 | — | 14 | the tab in the rail |
| w6 | — | 15 | acceptance, parity, documents |

The halves share only the wire of spec §5, fixed by this plan, so neither waits for the other. The server half ends at Task 6 with a PR for Charles. The client half is testable offline at every wave through the devserver (Task 9).

## File structure

Server, new:
- `packages/constants/src/UnreadCountConstants.ts`
- `fluxer_api/src/api/read_state/UnreadCountService.ts`
- `fluxer_api/src/api/read_state/tests/{UnreadCountQuery,UnreadCountService,UnreadCountRoute,UnreadCountReady}.test.ts`
- `fluxer_api/src/api/database/tests/UnreadCountPostgresKvPlan.test.ts`
- `fluxer_api/src/api/instance/tests/UnreadCountsDiscovery.test.ts`
- `fluxer_gateway/test/unread_counts_features_tests.erl`
- `.forgejo/DEPLOY-unread-counts.md`

Client, new:
- `fixtures/dailyuse/{ready_unread_counts.json,unread_counts_response.json}`
- `fixtures/scenarios/{unread_counts,unread_counts_upstream,unread_counts_passive,unread_counts_flaky}.toml`
- `crates/fluxer-devserver/src/unread_counts.rs`; `crates/fluxer-devserver/tests/unread_counts.rs`
- `crates/flaxative-core/src/unread_counts.rs`; `crates/flaxative-core/tests/{unread_counts_capability,unread_counts_store,unread_counts_planner}.rs`
- `apps/flaxative/tests/{unread_counts_runtime,unread_counts_acceptance}.rs`
- `crates/flaxative-ui/tests/unread_count_tab.rs`
- `docs/acceptance/unread-counts.md`

---

## Phase S — the server fork (`charles/fluxer`, from `7cc3023b6`)

### Unread counts 1: constants, schemas, the rate limit, the capability and the identify bit

**Phase:** S · **Depends on:** — · **Repo:** server (packages, API, then gateway; one flag in two places cannot land apart) · spec §5.1–§5.4, §6.1

**Files:**
- Create: `packages/constants/src/UnreadCountConstants.ts`, `fluxer_api/src/api/instance/tests/UnreadCountsDiscovery.test.ts`, `fluxer_gateway/test/unread_counts_features_tests.erl`
- Modify: `packages/constants/src/GatewayConstants.ts` (`GatewayIdentifyFlags.UNREAD_COUNTS: 1 << 30`), `packages/schema/src/domains/gateway/GatewaySchemas.ts` (`ReadStateResponse`: optional `unread_count`, `unread_through`), `packages/schema/src/domains/channel/ChannelRequestSchemas.ts` (`UnreadCountsRequest`, `UnreadCountsResponse`), `packages/schema/src/domains/rpc/RpcSchemas.ts` (`unread_counts_capable`, next to `guild_visits_capable`), `fluxer_api/src/api/rate_limit_configs/MiscRateLimitConfig.ts` (`READ_STATE_UNREAD_COUNTS`), `fluxer_api/src/api/instance/InstanceController.ts` (`unread_counts: true` next to `soundboard`), `fluxer_api/src/api/rpc/RpcService.ts` (read `request.unread_counts_capable === true` into the session parameters, unused until Task 5), `fluxer_gateway/src/session/session_ready_dispatch.erl` (`gateway_features()` gains `<<"unread_counts">>`, last), `fluxer_gateway/src/session/session_manager_shard_drain.erl` (`?IDENTIFY_FLAG_UNREAD_COUNTS`, `unread_counts_capable/1`, `add_unread_counts_capable/2` wrapped around the RPC request as `add_guild_visits_capable`)

**Produces:** the constants of the Global Constraints; `UnreadCountsRequest = {channel_ids: SnowflakeString[1..=UNREAD_COUNT_MAX_CHANNELS]}`; `UnreadCountsResponse = {unread_counts: Array<{channel_id, last_message_id: string | null, unread_count: 0..=UNREAD_COUNT_CAP, unread_through: string | null}>}`; `handleSession`'s parameter `unreadCountsCapable: boolean`.

- [ ] **Step 1: Failing tests.**
  - `well_known_advertises_unread_counts`: `GET /.well-known/fluxer` has `features.unread_counts === true`, and still `member_cosmetics` and `presence_activities`.
  - `read_state_schema_accepts_the_new_keys_and_their_absence`; `unread_counts_request_refuses_0_and_101_ids`.
  - eunit `gateway_features_lists_unread_counts`: the list ends with it and keeps the others in order.
  - eunit `identify_bit_30_sets_unread_counts_capable`: flags `14` → the RPC request has no such key; `14 bor (1 bsl 30)` → `<<"unread_counts_capable">> => true`; a non-integer `flags` → no key.
- [ ] **Step 2–4:** FAIL → implement → PASS (the vitest files; `pnpm typecheck`; `rebar3 compile`, `rebar3 eunit --module=unread_counts_features_tests`).
- [ ] **Step 5: Commit** `feat(unread): capability, identify bit, schemas and constants`.

**Note:** `disabled_gateway_features` is not used: there is no limit key that turns the feature off.

### Unread counts 2: the count query

**Phase:** S · **Depends on:** — · **Repo:** server (API) · spec §6.2

**Files:**
- Modify: `fluxer_api/src/api/channel/repositories/message/MessageDataRepository.ts`
- Create: `fluxer_api/src/api/read_state/tests/UnreadCountQuery.test.ts`, `fluxer_api/src/api/database/tests/UnreadCountPostgresKvPlan.test.ts` (the pattern of `CosmeticsPostgresKvPlan.test.ts`)

**Interfaces:**
```ts
// MessageDataRepository
countMessagesAfter(channelId: ChannelID, after: MessageID | null, cap: number, maxBuckets: number)
  : Promise<{count: number; through: MessageID | null}>;
getChannelStates(channelIds: ReadonlyArray<ChannelID>): Promise<Map<ChannelID, ChannelStateRow>>;
```
`countMessagesAfter` follows spec §6.2 step by step. It selects `columns: ['message_id']`, never maps a `Message`, and performs no write (no `markBucketEmpty`, no `touchBucketWithMessages`, no channel-state repair).

- [ ] **Step 1: Failing tests** (messages are written through the repository's own insert, with ids made from fixed timestamps so that buckets are chosen by the test):
  - `no_messages_is_zero_with_no_horizon`; `marker_at_the_newest_message_reads_no_message_row` (the executor's query log shows the `channel_state` read only).
  - `counts_1_99_100_and_150_as_1_99_100_and_100`.
  - `counts_across_three_buckets`, the marker in the oldest; `counts_everything_without_a_marker`.
  - `a_deleted_message_is_not_counted`; `a_deleted_newest_message_gives_zero_and_the_stored_horizon`.
  - `through_is_the_newest_message`.
  - `more_than_max_buckets_answers_the_cap` (with `maxBuckets = 2` and three sparse buckets).
  - `the_count_writes_nothing`: the executor's write log is empty after every case above.
  - `unread_count_queries_are_planned_by_postgres_kv`: each statement of `countMessagesAfter` and of `getChannelStates` gets an exact, scan-free plan from the Postgres KV planner. If the multi-key `channel_state` read is not planned, `getChannelStates` does point reads (concurrency 16) and the test pins that instead (Decision 5).
- [ ] **Step 2–4:** FAIL → implement → PASS; `pnpm typecheck`; `pnpm lint`.
- [ ] **Step 5: Commit** `feat(unread): a bounded count of the messages after a marker`.

### Unread counts 3: `UnreadCountService`

**Phase:** S · **Depends on:** 1, 2 · **Repo:** server (API) · spec §6.3

**Files:**
- Create: `fluxer_api/src/api/read_state/UnreadCountService.ts`, `fluxer_api/src/api/read_state/tests/UnreadCountService.test.ts`
- Modify: `fluxer_api/src/api/middleware/ServiceSingletons.ts` (`getUnreadCountService`), `fluxer_api/src/api/test/NoopGatewayService.ts` only if it cannot already answer `getViewableChannels` per test

**Interfaces:**
```ts
export interface UnreadCountEntry {
  channelId: ChannelID; lastMessageId: MessageID | null; unreadCount: number; unreadThrough: MessageID | null;
}
class UnreadCountService {
  /** Authorises, then counts. `markers` gives the read marker of a channel; absent = no read state.
   *  `guildIds` is the user's membership when the caller has it, else it is loaded. Never throws for
   *  one channel: a channel that fails is left out. */
  countFor(params: {
    userId: UserID; channelIds: ReadonlyArray<ChannelID>;
    markers: ReadonlyMap<ChannelID, MessageID | null>; guildIds?: ReadonlySet<GuildID>;
    signal?: AbortSignal;
  }): Promise<Array<UnreadCountEntry>>;
}
```
Authorisation is spec §6.3: `loadChannelMeta`; a `guild_id`; not a category, not a thread type (`THREAD_CHANNEL_TYPES`); membership; `getViewableChannels` once per guild, raced against `UNREAD_COUNT_VIEWABLE_TIMEOUT_MS`. Counting runs `UNREAD_COUNT_CONCURRENCY` at a time and stops starting new counts once `signal` is aborted (what is finished is returned).

- [ ] **Step 1: Failing tests** (the gateway is a fake that answers `getViewableChannels` from a table and records its calls):
  - `counts_a_viewable_community_channel_from_its_marker`; `counts_from_the_start_without_a_marker`.
  - `no_count_for_a_channel_the_user_cannot_view` (**Review Focus 1**): not in the viewable list; the user is not a member of the guild; the guild is unknown to the gateway (the call throws); each is left out, and the result does not differ from that of an id that does not exist.
  - `dms_threads_and_categories_are_left_out`.
  - `one_viewable_call_per_guild`: 30 channels of 3 guilds make 3 calls.
  - `a_slow_viewable_call_drops_only_its_guild`.
  - `an_aborted_signal_returns_what_is_done`.
  - `duplicates_and_more_than_max_channels`: duplicates are counted once; ids beyond `UNREAD_COUNT_MAX_CHANNELS` are ignored.
- [ ] **Step 2–4:** FAIL → implement → PASS; `pnpm typecheck`; `pnpm lint`.
- [ ] **Step 5: Commit** `feat(unread): authorise and count`.

### Unread counts 4: the route

**Phase:** S · **Depends on:** 3 · **Repo:** server (API) · spec §5.4

**Files:**
- Modify: `fluxer_api/src/api/read_state/ReadStateController.ts`, `fluxer_api/src/api/read_state/ReadStateRequestService.ts` (`unreadCounts`), `fluxer_api/src/api/middleware/ServiceSingletons.ts`, `fluxer_api/src/api/openapi/openapi.json` (regenerated)
- Create: `fluxer_api/src/api/read_state/tests/UnreadCountRoute.test.ts`

The handler loads the user's read states for the asked channels (the existing by-channel-ids read), builds `markers`, calls `countFor` and maps the entries. `RateLimitMiddleware(RateLimitConfigs.READ_STATE_UNREAD_COUNTS)`, `LoginRequired`, `DefaultUserOnly`, `Validator('json', UnreadCountsRequest)`, `OpenAPI({operationId: 'get_unread_counts', tags: ['Read States'], …})`.

- [ ] **Step 1: Failing tests** (through the harness, two users, one community):
  - `answers_the_count_the_marker_and_the_horizon`.
  - `a_channel_never_read_counts_from_its_start` (`last_message_id: null`).
  - `after_an_ack_the_count_is_zero`; `after_a_manual_ack_the_count_is_the_messages_after_it`.
  - `route_is_silent_about_unknown_and_forbidden_channels` (**Review Focus 1**): an id that does not exist, a channel hidden by an overwrite, a channel of a community the user left, a DM and a thread all give `200` with those entries missing; the bodies for "does not exist" and "hidden" are identical.
  - `refuses_0_and_101_ids`; `bots_are_refused`; `the_route_writes_nothing` (no read state appears for a channel that had none).
  - `every_spec_route_is_in_openapi`: `POST /read-states/unread-counts` is in the regenerated `openapi.json`.
- [ ] **Step 2–4:** FAIL → implement → PASS; `pnpm openapi:generate`; `pnpm openapi:validate`; `pnpm typecheck`; `pnpm lint`.
- [ ] **Step 5: Commit** `feat(unread): POST /read-states/unread-counts`.

### Unread counts 5: counts in READY

**Phase:** S · **Depends on:** 1, 3 · **Repo:** server (API) · spec §5.3, §6.4

**Files:**
- Modify: `fluxer_api/src/api/read_state/UnreadCountService.ts` (`countForSession`), `fluxer_api/src/api/read_state/ReadStateResponseMapper.ts` (an optional second argument with the entry; without it the output is byte for byte today's), `fluxer_api/src/api/rpc/RpcService.ts` (the `count_unread` step and the mapping at `map_read_states`)
- Create: `fluxer_api/src/api/read_state/tests/UnreadCountReady.test.ts`

**Interface:**
```ts
countForSession(params: {
  userId: UserID; readStates: ReadonlyArray<ReadState>; guildIds: ReadonlyArray<GuildID>;
  guildSettings: ReadonlyArray<UserGuildSettings>; budgetMs: number;
}): Promise<Map<ChannelID, UnreadCountEntry>>;   // never rejects
```
It follows spec §6.4: `getChannelStates` for the rows' channels; keep the rows with a newer `last_message_id`; drop thread rows (`isMarked` with the thread flag) and the rows muted by the loaded settings (guild `muted`, or the channel override muted, with a `mute_config` end time in the future or none); keep the `UNREAD_COUNT_MAX_CHANNELS` newest; `countFor` with an `AbortSignal` that fires at `budgetMs`. In `RpcService` it runs only when `unreadCountsCapable && !user.isBot`, inside `timings.time('count_unread', …)`, and a rejection (there should be none) is caught and logged without the user's channels.

- [ ] **Step 1: Failing tests:**
  - `ready_rows_carry_the_count_and_the_horizon` for a session with the flag.
  - `rows_that_are_read_carry_no_count`; `a_row_with_a_deleted_newest_message_carries_zero`.
  - `ready_counts_only_viewable_community_channels` (**Review Focus 1**): rows for a hidden channel, a left community, a DM and a thread keep `mention_count` and `last_message_id` and gain no `unread_count`.
  - `muted_rows_are_not_counted`, and `an_expired_mute_is_counted`.
  - `at_most_max_channels_newest_first`: 130 unread rows → the 100 with the newest activity are counted.
  - `session_without_the_flag_runs_no_count_query` (**Review Focus 2**): the executor's query log of the session RPC is the same as on the base commit; the rows have no new key. The same for a bot with the flag.
  - `ready_survives_a_failing_count` (**Review Focus 2**): the count throws for one channel, then for all; the session RPC answers with the other rows intact.
  - `ready_count_respects_the_budget` (**Review Focus 2**): counts that never finish; with a budget of 50 ms (injected) the RPC answers within the test's margin and the rows have no count.
  - `mapper_output_is_unchanged_without_an_entry`.
- [ ] **Step 2–4:** FAIL → implement → PASS; the neighbouring suites (`read_state/tests`, `read_state/*.test.ts`, `instance/tests`); `pnpm typecheck`; `pnpm lint`.
- [ ] **Step 5: Commit** `feat(unread): counts on READY's read states for sessions that ask`.

### Unread counts 6: server finish: docs, sync notes, whole-branch checks, images, the PR

**Phase:** S · **Depends on:** 4, 5 · **Repo:** server

**Files:**
- Modify: `fluxer_docs` (the read-state page: the two keys and the route; the gateway page: the identify bit and the capability; the instance page: the feature), `.forgejo/SYNC-NOTES.md` (to re-check at every upstream sync: identify bit 30, `unread_count` and `unread_through` on `ReadStateResponse`, `POST /read-states/unread-counts`, `features.unread_counts`, `unread_counts` in `gateway_features()`, `unread_counts_capable` in the session RPC)
- Create: `.forgejo/DEPLOY-unread-counts.md`

- [ ] **Step 1: Whole-branch checks** on `feat-unread-counts`: every vitest file of Tasks 1–5; the neighbouring suites (`read_state`, `channel/tests` that touch messages, `database/*PostgresKv*`, `instance/tests`, `rpc`); `pnpm typecheck`, `pnpm lint`, `pnpm openapi:validate`; gateway `rebar3 compile` and `rebar3 eunit`.
- [ ] **Step 2: Full server review.** A fresh reviewer reads the branch against spec §5, §6 and §9 and checks every Review Focus test named in Tasks 3–5. Findings go to the orchestrator; anything deferred becomes a `follow-up` issue.
- [ ] **Step 3: Images.** The orchestrator dispatches `build-images.yaml` on `feat-unread-counts` (`images` = `api,gateway`; the other images are unchanged) and records the tag `2026.1120.185209-sb.<sha9>` (or the current `.forgejo/upstream-version`) and the two digests in the deploy notes. The moving `:soundboard` tag is pushed only from `main`, so the branch build does not move it. If the run dies at bootstrap with an empty log, dispatch it once more.
- [ ] **Step 4: `DEPLOY-unread-counts.md`**, for Charles, nothing done by an agent. It follows `.forgejo/DEPLOY-member-cosmetics.md` section by section and says where this release is smaller:
  1. Merge `feat-unread-counts` into `main` (or deploy the branch tag).
  2. Back up as usual (the pin script; no database change is made, so the dump is the routine one).
  3. Pin: `scripts/pin-images.sh "$TAG"`. **No manifest patch**: no new image, no new environment variable, no secret.
  4. Apply and wait for `api`, `worker` and `gateway` to roll out. The gateway restart reconnects every client once.
  5. Database: **nothing**. No table, no column, no DDL, on Postgres KV or Cassandra.
  6. Check: `/.well-known/fluxer` has `features.unread_counts: true`; in Flaxative (a build with the client half) the items of `docs/acceptance/unread-counts.md`; in the session timings, the `count_unread` step's duration for his own account.
  7. Rollback: the previous tag. Old code ignores the identify bit; Flaxative shows plain pills again at its next READY.
  8. Afterwards: bring the GitHub copy `chdao/fluxer` up to date by the usual history rewrite (noreply addresses). Never push the Forgejo branch there as it is.
- [ ] **Step 5:** open the PR `feat-unread-counts` → `main` on `git.forked.io/charles/fluxer`, titled `Unread counts (server half)`, linking the server task issues. **Stop there: merge and deploy are Charles's.**
- [ ] **Commit** `docs(unread): docs, sync notes and the deploy step`.

---

## Phase D — client protocol, API, devserver

### Unread counts 7: `fluxer-proto` the keys, the bit, the capability, the route's types

**Phase:** D · **Depends on:** — · **Crates:** `fluxer-proto` · spec §5, §7.6

**Files:**
- Modify: `crates/fluxer-proto/src/models/read_state.rs` (`unread_count: Option<u32>`, `unread_through: Option<Snowflake>`, both `#[serde(default)]`, lenient, skipped when `None`; `UnreadCountsRequest`, `UnreadCountsResponse`, `UnreadCountEntry`; `UNREAD_COUNT_CAP: u32 = 100`, `UnreadCountsRequest::MAX_CHANNELS = 100` and `batches`, as `ReadStatesAck::batches`), `crates/fluxer-proto/src/gateway/identify.rs` (`IDENTIFY_FLAG_UNREAD_COUNTS: u32 = 1 << 30`; `IDENTIFY_FLAGS = 14 | IDENTIFY_FLAG_UNREAD_COUNTS`), `crates/fluxer-proto/src/gateway/ready.rs` (`GATEWAY_FEATURE_UNREAD_COUNTS`, `ReadyPayload::unread_counts()`), the `WellKnown` model (`unread_counts()`), README
- Create: `fixtures/dailyuse/ready_unread_counts.json` (a READY whose read states carry the keys on some rows), `fixtures/dailyuse/unread_counts_response.json`
- Test: `crates/fluxer-proto/tests/` (extend the read-state, gateway and discovery tests)

- [ ] **Step 1: Failing tests.**
  - `read_state_without_the_keys_is_as_before`: every existing READY fixture parses to `None`, `None` and serialises byte for byte as before.
  - `read_state_with_counts_parses`: the new fixture.
  - `hostile_counts_read_as_absent` (**Review Focus 5**): `unread_count` of `-1`, `"7"`, `1.5`, `null`, `{}` → `None`; `4294967295` and `101` → `Some(100)`; `unread_through` of `"x"`, `0`, `null` → `None`. Nothing panics; the rest of the row is kept.
  - `identify_flags_carry_bit_30`: `IDENTIFY_FLAGS == 1_073_741_838`.
  - `ready_and_discovery_capability`; `a_ready_without_gateway_features_says_no`.
  - `unread_counts_request_serialises_ids_as_strings`; `batches_cut_at_100`; `response_fixture_parses`, and a response with a bad entry keeps the good ones.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate (`fluxer-gateway`'s tests compare against the constant and stay green).
- [ ] **Step 5: Commit** `feat(proto): unread counts on read states, the identify bit, the capability`.

### Unread counts 8: `fluxer-api` the call

**Phase:** D · **Depends on:** 7 · **Crates:** `fluxer-api`

**Files:** Modify the client module that holds `ack_read_states`, README. Test: the crate's HTTP tests (extend).

**Produces:** `pub async fn unread_counts(&self, request: &UnreadCountsRequest) -> Result<UnreadCountsResponse, ApiError>`: `POST /read-states/unread-counts`, the account's token, the usual error mapping (429 with its retry time, 404/405 as their own statuses).

- [ ] **Step 1: Failing tests** against the crate's mock server: `unread_counts_posts_the_ids`; `a_429_carries_the_retry_time`; `a_404_is_reported_as_missing`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(api): POST /read-states/unread-counts`.

### Unread counts 9: `fluxer-devserver` counts, the route, the scenarios

**Phase:** D · **Depends on:** 7 · **Crates:** `fluxer-devserver` · spec §10

**Files:**
- Create: `crates/fluxer-devserver/src/unread_counts.rs` (the pattern of `guild_tags.rs`: the discovery feature, the READY entry, the rows' keys, the route), `crates/fluxer-devserver/tests/unread_counts.rs`, the four `fixtures/scenarios/unread_counts*.toml`
- Modify: `crates/fluxer-devserver/src/{http.rs,scenario.rs,social.rs,lib.rs}`, README

**Scenario keys** (`[unread_counts]`): `advertised = true|false`; `ready_counts = true|false` (false: READY rows carry no count, the route answers); `route_failures = <n>` (the first n calls answer 503); `refuse = [channel names]` (left out of READY and of the route's answer, as a channel the user may not view).

**Scenarios:**
- `unread_counts` (`extends = "dailyuse"`): communities with 0, 3, 42 and 150 unread messages; one with 7 unread of which 2 mention the user; one muted with 5 unread and a mention; one with a channel that was never read (no read state, 4 messages); one with a refused channel. A timeline step sends a message, deletes one, and acknowledges from "another device".
- `unread_counts_upstream`: the same data, `advertised = false`.
- `unread_counts_passive`: one community marked passive that sends only `PASSIVE_UPDATES` on the timeline; `ready_counts = false`.
- `unread_counts_flaky`: `route_failures = 2`, `ready_counts = false`.

Counts are computed from the devserver's message store by the server's rule (ids newer than the marker, cap 100), never written in a scenario (Decision 11).

- [ ] **Step 1: Failing tests:**
  - `discovery_and_ready_advertise_it`, and `not_when_advertised_is_false` (no feature, no entry, no keys, the route answers 404).
  - `ready_rows_carry_counts_from_the_store`: 3, 42 and 100 (for 150); a read row has no key; the muted community's rows have keys too (the devserver does not skip muted rows, so the client's own rule is what the tests exercise).
  - `ready_counts_false_leaves_the_keys_out`.
  - `route_counts_from_the_marker`, `…_from_the_start_without_a_read_state`, `…_after_an_ack` (0), `…_after_a_manual_ack`.
  - `route_leaves_out_refused_dm_and_unknown_channels`; `route_refuses_0_and_101_ids`; `route_failures_fail_the_first_n_calls`.
  - `the_request_log_records_the_route` (so client tests can count requests).
  - `only_a_session_with_bit_30_gets_counts`: an identify with flags `14` gets rows without keys.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(devserver): unread counts: READY, the route, scenarios`.

---

## Phase C — client core and runtime

### Unread counts 10: `flaxative-core` the capability flag and the stubs

**Phase:** C · **Depends on:** 7 · **Crates:** `flaxative-core` · spec §5.1, §7.6

**Files:**
- Modify: `crates/flaxative-core/src/session.rs` (`pub unread_counts: bool`, `pub unread_counts_advertised: bool`, the session id that granted it, `unread_counts_live()`, cleared where `guild_tags` is), `crates/flaxative-core/src/effect.rs` (`ApiRequest::UnreadCounts(UnreadCountsRequest)`, `ApiRequest::is_unread_counts()`, the request's place in the classification lists next to `AckReadStates`), `crates/flaxative-core/src/event.rs` (`ApiResult::UnreadCounts(UnreadCountsResponse)`), `crates/flaxative-core/src/app.rs` (`App::unread_counts_supported()`), `crates/flaxative-core/src/lib.rs`, README
- Create: `crates/flaxative-core/src/unread_counts.rs` (the public types of Task 11 with empty reducers), `crates/flaxative-core/tests/unread_counts_capability.rs`

**Produces:**
```rust
impl App { pub fn unread_counts_supported(&self) -> bool; }   // Session::unread_counts_live()
pub enum ChannelUnread { Read, Known(u32), Unknown }
pub fn unread_count(app: &App, channel: Snowflake) -> ChannelUnread;        // Task 11
pub fn guild_unread_count(app: &App, guild: Snowflake) -> Option<u32>;      // Task 12; `None` here
```

- [ ] **Step 1: Failing tests** (the pattern of `tests/personal_capability.rs`):
  - `discovery_alone_does_not_grant_it`; `a_live_ready_grants_it`; `a_ready_without_the_entry_takes_it_back`; `kept_across_a_disconnect`; `logout_and_instance_change_clear_it`.
  - `two_accounts_keep_their_own_flag`, through `Client`.
  - `no_unread_count_request_without_capability`: an account without the flag, fed a READY whose rows carry counts, messages, deletes, acknowledgements, passive updates and timers, emits no `Effect::Api` whose request `is_unread_counts()`, and `guild_unread_count` is `None` for every guild.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(core): unread counts capability and interfaces`.

### Unread counts 11: `flaxative-core` the store

**Phase:** C · **Depends on:** 10 · **Crates:** `flaxative-core` · spec §7.1–§7.3

**Files:**
- Modify: `crates/flaxative-core/src/unread_counts.rs`, `crates/flaxative-core/src/app.rs` (the store in `App`; reduced after `read_state` and after `apply_passive`, so it sees the new markers and `last_message_id`s), README
- Create: `crates/flaxative-core/tests/unread_counts_store.rs`

**What it does:** `UnreadCounts` and `Entry` as spec §7.1. `reduce` applies spec §7.2 and §7.3 for: READY (entries from the rows, only with the capability), `MESSAGE_CREATE`, `MESSAGE_DELETE`, `MESSAGE_DELETE_BULK`, `MESSAGE_ACK`, `READ_STATE_UPDATE` (the row's keys if it has them, else the entry is dropped), `CHANNEL_DELETE` and leaving a guild (entries dropped), the local acknowledgement actions, and `ApiResult::UnreadCounts` (merged by the marker rule, with the live messages remembered during the request). `unread_count(app, channel)` is the table of spec §7.1. Everything is a no-op without the capability.

- [ ] **Step 1: Failing tests:**
  - `ready_rows_become_entries`; `a_new_ready_drops_the_old_entries`.
  - `a_message_in_a_read_channel_makes_one`; `a_message_adds_one_up_to_the_cap`.
  - `a_message_inside_the_horizon_is_not_counted_twice` (**Review Focus 3**): READY says 3 through id X; a `MESSAGE_CREATE` with id ≤ X changes nothing; one with a newer id makes 4.
  - `my_own_message_reads_the_channel`.
  - `a_delete_after_the_marker_takes_one`; `a_delete_before_the_marker_changes_nothing`; `a_bulk_delete_takes_each`; `a_delete_at_the_cap_makes_it_unknown`; `deleting_the_last_unread_message_leaves_zero`.
  - `reading_here_makes_it_read`; `a_remote_ack_at_the_newest_makes_it_read`.
  - `a_moved_marker_forgets_the_count` (**Review Focus 3**): a `MESSAGE_ACK` at an older message, and a local "Mark as unread", both give `Unknown`.
  - `an_answer_for_another_marker_is_ignored`; `an_answer_adds_the_messages_seen_meanwhile`; `a_delete_during_the_request_drops_the_answer`; `an_answer_for_a_channel_not_asked_is_ignored`.
  - `a_passive_update_past_the_horizon_makes_it_unknown`.
  - `count_and_pill_agree` (**Review Focus 3**, proptest): for random sequences of READY rows, creates, deletes, acks and answers over three channels, replayed against a model that keeps the full message list: whenever `unread_count` is `Known(n)`, `n` equals `min(100, messages newer than the marker)` of the model, and `Read` holds exactly when `has_unread_messages` is false.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(core): the unread count store`.

### Unread counts 12: `flaxative-core` the planner and the community's number

**Phase:** C · **Depends on:** 11 · **Crates:** `flaxative-core` · spec §7.4, §7.5

**Files:**
- Modify: `crates/flaxative-core/src/unread_counts.rs`, `crates/flaxative-core/src/app.rs` (the planner's call after the reducers, when the store is dirty), README
- Create: `crates/flaxative-core/tests/unread_counts_planner.rs`

**Constants:** `REQUEST_GAP = 2 s`; `RETRY_AFTER = [5 s, 30 s]`; `PASSIVE_REFRESH = 30 s` per channel.

**What it does:** the wanted set (spec §7.4 step 1, from `selectors::channel_tree` and `read_state::unread`), one `ApiRequest::UnreadCounts` at a time, ordered and cut at 100, the gap and the retries by `Effects::schedule`, the "refused until the next READY or permission change" set, and "a `MarkUnread` waits for its ack's result". `guild_unread_count` is spec §7.5.

- [ ] **Step 1: Failing tests:**
  - `after_ready_only_the_unknown_unread_channels_are_asked`: rows with counts are not asked for; a channel never read is; a read channel is not; a muted channel, a channel of a muted category and a channel of a muted community are not; a channel the user may not view is not.
  - `planner_sends_one_request_at_a_time_and_waits` (**Review Focus 4**): 250 unknown channels → 100, then after the answer and the gap 100, then 50; never two under way; no request before the gap's timer.
  - `the_selected_community_goes_first`.
  - `a_failing_route_stops_after_two_retries` (**Review Focus 4**): failures at 0 s, 5 s and 35 s, then nothing until a new READY; `a_429_waits_what_it_says`; `a_404_stops_asking_for_the_session`.
  - `a_channel_left_out_of_the_answer_is_not_asked_again`, until the next READY.
  - `mark_unread_asks_after_its_ack`: no request before `ApiResult` of the ack; one after.
  - `passive_updates_ask_at_most_every_30_s_per_channel`.
  - `unmuting_a_channel_asks_for_it`.
  - `the_number_is_the_sum_over_the_pills_channels`: 3 + 4 → `Some(7)`; a muted channel's 5 is not added.
  - `one_unknown_channel_hides_the_number` (**Review Focus 3**); `zero_is_none`; `the_sum_saturates_and_100_is_100`; `without_the_capability_none`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(core): ask for unknown unread counts; a community's number`.

### Unread counts 13: `apps/flaxative` the runtime arm

**Phase:** R · **Depends on:** 8, 9, 10 · **Crates:** `apps/flaxative`

**Files:**
- Modify: `apps/flaxative/src/dailyuse_rt.rs` (the arm for `ApiRequest::UnreadCounts`, in the table of the module's header), `apps/flaxative/src/runtime.rs` (the two classification matches that list `AckReadStates`), `apps/flaxative/src/account_link.rs` if `effect_name` needs it
- Create: `apps/flaxative/tests/unread_counts_runtime.rs` (`devserver` feature)

- [ ] **Step 1: Failing tests** (the request is dispatched by hand here; the planner arrives with Task 12):
  - `the_request_reaches_the_devserver_and_the_answer_comes_back` as `ApiResult::UnreadCounts`.
  - `a_503_comes_back_as_a_failure`; `a_404_comes_back_as_missing`.
  - `the_log_names_no_channel_name_or_message`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(app): carry out the unread counts request`.

---

## Phase U — client UI

### Unread counts 14: `flaxative-ui` the count tab

**Phase:** U · **Depends on:** 12 · **Crates:** `flaxative-ui` · spec §8, §11

**Files:**
- Modify: `crates/flaxative-ui/src/screens/main/model.rs` (`GuildRailItem::unread_count: Option<u32>` from `guild_unread_count`), `crates/flaxative-ui/src/screens/main/guild_rail.rs` (`slot` takes the count; `count_tab`; the module's doc comment), `crates/flaxative-ui/src/screens/main/rail_model.rs` (`RailGroup::collapse`'s doc: the DM button never takes a number), `crates/flaxative-ui/tests/{screenshots.rs,screenshot_suite.rs}`, `docs/screenshots/README.md`, `CHANGELOG.md`, README
- Create: `crates/flaxative-ui/tests/unread_count_tab.rs`

**Values (spec §8.1), as constants beside `INDICATOR_UNREAD_HEIGHT`:** `COUNT_TAB_HEIGHT = 16.0`; `COUNT_TAB_MIN_WIDTH = 16.0`; `COUNT_TAB_PAD_LEFT = 4.0`; `COUNT_TAB_PAD_RIGHT = 5.0`; `COUNT_TAB_TEXT = 10.0` (line height 10); `COUNT_TAB_RING = 2.0`; radius `COUNT_TAB_HEIGHT / 2` on the right corners only; fill `text_primary`; text and ring `background_secondary`; font `FONT_SANS_SEMIBOLD`. Text: `count_tab_text(n)` = the digits for 1..=99, "99+" from 100.

**Rule (spec §8.3):** selected → the 40 px bar; else `unread_count == Some(n)` → the tab; else `unread` → the 8 px pill; else nothing. The DM button and the DM rows pass `None`.

- [ ] **Step 1: Failing tests.**
  - `count_tab_text`: 1 → "1", 99 → "99", 100 → "99+", 5000 → "99+".
  - `the_left_edge_rule`: the four cases above, as a pure function `left_edge(selected, unread, count) -> LeftEdge`.
  - `rail_without_the_capability_is_unchanged` (**Review Focus 5**): for the apps of the existing rail scenes, every `GuildRailItem::unread_count` is `None`.
  - `a_collapsed_group_shows_no_number`.
  - Scenes (spec §11), each built from an `App` with the capability and entries set directly: `rail_unread_counts` and `light_rail_unread_counts`, `rail_unread_counts_voice`, `rail_unread_counts_accounts`; `unread_count_screens_are_in_the_suite_and_described`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate. The report lists the four new scene names for the main session to draw, and states that no existing golden is expected to change.
- [ ] **Step 5: Commit** `feat(ui): the unread count in place of the rail's pill`.

---

## Phase A — acceptance

### Unread counts 15: acceptance tests, the checklist, parity and documents

**Phase:** A · **Depends on:** 9, 12, 13, 14 · **Crates:** `apps/flaxative` (tests), docs

**Files:**
- Create: `apps/flaxative/tests/unread_counts_acceptance.rs` (`devserver` feature; the pattern of `member_cosmetics_acceptance.rs`), `docs/acceptance/unread-counts.md` (spec §2's twelve items as Charles's steps, each naming the test that covers it or "Charles only")
- Modify: `docs/parity/dailyuse.md` and `docs/parity/README.md` (spec §12: "Flaxative and fork addition, not in upstream"), `crates/flaxative-core/README.md`, `crates/flaxative-ui/README.md`, `crates/fluxer-devserver/README.md`, `crates/fluxer-proto/README.md`

- [ ] **Step 1: Tests** (waits are on conditions with a 10 s limit; the rail model is read, nothing is drawn):
  - `the_numbers_are_there_after_start`: scenario `unread_counts`; the communities show `None`, 3, 42, 100, 7 (with 2 mentions), `None` for the muted one, and 4 for the never-read channel once the route answered.
  - `a_live_message_a_delete_and_a_remote_ack_move_the_number`: the scenario's timeline.
  - `reading_a_channel_takes_its_messages_off`; `mark_unread_brings_the_number_back`; `mark_community_read_removes_it`.
  - `a_restart_shows_the_same_numbers`: a second run against the same devserver state.
  - `the_route_fills_what_ready_left_out`: `unread_counts_flaky` shows plain pills, then the numbers after the retries; the request log holds 3 calls.
  - `a_passive_community_is_asked_again`: `unread_counts_passive`.
  - `upstream_server_gets_zero_unread_count_requests` (**Review Focus 4**): `unread_counts_upstream`, the whole walk above; the request log has no `POST /read-states/unread-counts`, every `unread_count` is `None`, and the pills are today's.
  - `two_accounts_one_with_counts`: `multi` with one instance advertising; each group follows its own server.
  - `the_log_names_no_channel_name_or_message`.
- [ ] **Step 2:** Walk the checklist against the tests. "Charles only": the look of the tab on his screens, the web app as the other device (item 5), the real gateway's "viewable channels", the `count_unread` timing after the deploy.
- [ ] **Step 3:** Open the follow-up issues of Decision 12 (the orchestrator does; the task lists their titles and texts in its report).
- [ ] **Step 4:** Gate (`cargo xtask parity-check` is part of it). A fresh reviewer reads the client branch against spec §7 to §9 and the Review Focus tests. The main session then merges `feat-unread-counts` into `settings`.
- [ ] **Step 5: Commit** `test(app): unread counts end to end; checklist and parity`.

---

## What Charles does

1. Nothing for the client half: it merges into `settings` and reaches a nightly as usual. Until the server is deployed it shows today's pills.
2. Review and merge the fork's PR `feat-unread-counts` → `main` on `git.forked.io/charles/fluxer`.
3. Deploy with `.forgejo/DEPLOY-unread-counts.md`: pin the tag, roll out `api`, `worker` and `gateway`. No manifest patch, no database step, no secret.
4. Walk `docs/acceptance/unread-counts.md`.
5. Have the GitHub copy `chdao/fluxer` brought up to date by the usual rewrite.

## Self-review notes

- Spec coverage: §0 → the whole plan; §2 → Task 15; §4 (count on demand) → Task 2; §5.1/§5.2 → Tasks 1, 7, 10; §5.3 → Tasks 1, 5, 7; §5.4 → Tasks 1, 4, 8, 9; §6.1 → Task 1; §6.2 → Task 2; §6.3 → Task 3; §6.4 → Task 5; §6.5/§14 timing → Task 6's deploy check; §7.1–§7.3 → Task 11; §7.4/§7.5 → Task 12; §7.6 → Tasks 7, 8, 10, 13; §8 → Task 14; §9 → the Review Focus tests; §10 → each task's tests and Task 9's scenarios; §11 → Task 14; §12 → Tasks 6 and 15; §15 decisions → Global Constraints and Decisions 6, 12.
- Names used across tasks: `UNREAD_COUNT_CAP`, `UNREAD_COUNT_MAX_CHANNELS`, `countMessagesAfter`, `getChannelStates`, `UnreadCountService::{countFor, countForSession}`, `UnreadCountEntry`, `unread_counts_capable`, `READ_STATE_UNREAD_COUNTS`; `IDENTIFY_FLAG_UNREAD_COUNTS`, `GATEWAY_FEATURE_UNREAD_COUNTS`, `UnreadCountsRequest`, `UnreadCountsResponse`, `Session::unread_counts`, `App::unread_counts_supported`, `ApiRequest::UnreadCounts`, `ApiRequest::is_unread_counts`, `ApiResult::UnreadCounts`, `UnreadCounts`, `ChannelUnread`, `unread_count`, `guild_unread_count`, `GuildRailItem::unread_count`, `count_tab`, `UNREAD_COUNT_SCREENS`.
- Decided here rather than in the spec: one fork branch and PR (Decision 1), where the count and the authorisation live (2, 3, 4), the batched read's fallback (5), the constant identify flags (6), the stubs-first task (7), the dirty-driven planner (9), devserver counts from its store (11).
- Not in this plan, on purpose: a setting, the tab on the selected community, threads, DMs, a server cache, the web app (spec §1 non-goals; Decision 12).
