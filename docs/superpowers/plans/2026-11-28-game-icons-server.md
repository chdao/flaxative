# Game Icons — Server Half (fork) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Steam game's square icon reaches every viewer of a "Playing" activity from the instance's own media host. The player's Flaxative adds the Steam app id to its activity; the API looks the icon up on Steam once per game (fixed hosts, fixed shapes), re-encodes and stores it, and the published activity carries only the stored icon's hash (`icon: {source: "steam", hash}`). The admin can turn it off with a limit key and block any icon. Charles's request [2026-11-28]: "Game icons should be shown in the activity bar."

**Architecture:** One fork branch, one PR into `main`.
- **Gateway (Erlang):** `presence_activities:parse_input` keeps a valid `steam_app_id` and always drops a client `icon`; a new `parse_validated` reads the API's answer and `visible/3`, keeping a well-formed `icon` and dropping `steam_app_id`. `gateway_features()` gains `game_icons`.
- **API (TypeScript):** a `game_icons` table (partition `source`, clustering `app_id`) with a per-process LRU; `SteamIconFetcher` (GetItems lookup through `IUnfurlerService.fetchExternal`, then the 32×32 image through `IMediaService.getMetadata` with `nsfw: 'block'`, then `sharp` to lossless WebP); `GameIconService` (single flight, 1.5 s budget inside the synchronous `validate_activities` RPC, lifetimes, per-user and per-instance budgets, background refresh, daily sweep); `PresenceActivitiesValidator` adds `icon`; limit key `feature_game_icons`; `features.game_icons` and `disabled_gateway_features`; `GET /game-icons/steam/{app_id}` (own lookup); `GET /admin/game-icons`, `DELETE /admin/game-icons/steam/{app_id}`.
- **Media proxy (Rust):** `game-icons/steam/<16 hex>.webp` as `AssetKind::GameIcon` (16..64 px, never enlarged, immutable).

**Tech Stack:** TypeScript (API, vitest with the in-memory harness `createApiTestHarness`), Erlang (gateway, eunit), Rust (media proxy). `sharp` is already an API dependency. **No new dependency.** A task that finds it needs one stops and asks.

**Spec:** `docs/superpowers/specs/2026-11-28-fluxer-native-game-icons-design.md` in `charles/fluxer-native` (cited as *spec §n*; Charles's answers are *spec §11 D1–D3*). The activity carrier this extends is `2026-11-21-fluxer-native-game-activity-design.md` (*Activity §n*).

## Global Constraints

- **Repository.** Charles's checkout `~/src/fluxer` is **read-only for every agent** (its working tree is on `old-main-wip` with his own work): never check out, commit, stash or add a worktree there.
  - Clone once: `git clone ssh://git@git.forked.io/charles/fluxer.git ~/src/fluxer-gameicons` (the orchestrator does this before Task 1).
  - Base: **`origin/main` = `6f3713f15`** (member cosmetics merged, #26 and #27). The orchestrator cuts and pushes **`feat-game-icons`** from it.
  - Task branches `gameicons-s<N>-<slug>` from `origin/feat-game-icons`; worktrees `~/src/fluxer-gameicons-wt/s<N>` (`git -C ~/src/fluxer-gameicons worktree add …`).
  - A task ends with its branch pushed and reviewed. The orchestrator then merges it into `feat-game-icons` and pushes (Decision 1). There is **one** fork PR: `feat-game-icons` → `main`, opened in Task 9. **It is not merged and nothing is deployed**: both need Charles's word.
  - Never `git stash`. Never force-push `feat-game-icons`.
- **Never contact Steam or `fluxer.forked.io` from any test, script or agent.** Steam answers come from `fluxer_api/src/api/game_icons/tests/fixtures/steam_getitems_1145360.json` (Task 5) and images generated in the test with `sharp`; `IUnfurlerService` and `IMediaService` are fakes that record every URL they were asked for. No `curl` to Steam either: the probe was done once, for the spec (§3.3).
- **Names, exactly as the spec:**
  - Wire, client → server: `steam_app_id`, an integer 1..4,294,967,295 (spec §5.1).
  - Wire, server → client: `icon: {source: "steam", hash: <16 lowercase hex>}` (spec §5.2). The app id is never republished.
  - Capability: `features.game_icons` (discovery), `"game_icons"` in READY's `gateway_features`, removed through `disabled_gateway_features`.
  - Limit key: `feature_game_icons` (scope `user`, category `features`, toggle, default 1 stock and 1 restricted).
  - Routes: `GET /game-icons/steam/{app_id}` → `{icon: {source, hash} | null}`; `GET /admin/game-icons?source=steam&state=`; `DELETE /admin/game-icons/steam/{app_id}` (ACL `asset:purge`). **Amended 2026-11-28:** plus `POST /admin/game-icons/steam/{app_id}/unblock` (same ACL; Task 8 amendment).
  - Media path: `game-icons/steam/<hash>.webp`; storage key `game-icons/steam/<hash>` in `Config.s3.buckets.cdn`.
  - KV lock: `game_icon:steam:<id>`, 30 s.
- **Constants** (`packages/constants/src/GameIconConstants.ts`, Task 1): `GAME_ICON_SOURCES = ['steam']`; `STEAM_APP_ID_MIN = 1`, `STEAM_APP_ID_MAX = 4_294_967_295`; `GAME_ICON_HASH_PATTERN = /^[0-9a-f]{16}$/`; `STEAM_COMMUNITY_ICON_PATTERN = /^[0-9a-f]{40}$/`; `STEAM_LOOKUP_HOST = 'api.steampowered.com'`, `STEAM_IMAGE_HOST = 'shared.fastly.steamstatic.com'`, `STEAM_IMAGE_FALLBACK_HOST = 'cdn.akamai.steamstatic.com'`, `STEAM_ALLOWED_HOSTS` (the three); `STEAM_LOOKUP_MAX_BYTES = 65_536`; `GAME_ICON_SOURCE_MAX_BYTES = 65_536`; `GAME_ICON_SOURCE_MIN_EDGE = 16`, `GAME_ICON_SOURCE_MAX_EDGE = 256`; `GAME_ICON_STORED_MAX_EDGE = 64`; `GAME_ICON_VALIDATION_BUDGET_MS = 1_500`; `GAME_ICON_LOCK_TTL_S = 30`; `GAME_ICON_OK_RECHECK_MS` 30 days, `GAME_ICON_NONE_RECHECK_MS` 7 days, `GAME_ICON_FAILED_BASE_MS` 1 h, `GAME_ICON_FAILED_MAX_MS` 24 h, `GAME_ICON_RETIRED_KEEP_MS` 7 days, `GAME_ICON_BUDGET_EMPTY_RETRY_MS` 10 min; `GAME_ICON_LRU_MAX = 10_000`, `GAME_ICON_LRU_TTL_MS` 10 min; `GAME_ICON_USER_FETCHES_PER_HOUR = 20`; `GAME_ICON_STEAM_REQUESTS_PER_MINUTE = 30`, `GAME_ICON_STEAM_REQUESTS_PER_DAY = 3_000`; `GAME_ICON_LOOKUP_PER_MINUTE = 30`.
- **SSRF rules (spec §6.2):** no URL from Steam's answer or from a client is ever fetched. Every URL is built from the integer app id, a checked 40-hex hash and the constants, and passes `assertAllowedSteamUrl` (HTTPS, host in `STEAM_ALLOWED_HOSTS`, no port, no userinfo, no fragment) immediately before the call. Any 3xx is `failed`. Pinned by `no_host_outside_the_allow_list_is_ever_requested` (Task 5).
- **Privacy (spec §5.4):** the `game_icons` table has no user column. No log line carries a user id and an app id together. Fetch logs carry the app id, the state and timings. The gateway and the API never put `steam_app_id` into a presence object. Pinned by `presence_object_never_carries_steam_app_id` (Task 3) and `validated_activity_has_no_steam_app_id` (Task 7).
- **The RPC is synchronous** in the user's presence process (gateway timeout 10 s): `validate` never waits more than `GAME_ICON_VALIDATION_BUDGET_MS` for Steam, and an icon failure never fails the activity. Only a refused name clears it, as today.
- **Production database is the Postgres key-value backend** (`FLUXER_DATABASE_BACKEND=postgres`): no DDL runs, rows are created on first write. Every new query must be one `PostgresKvQueryExecutor` plans: equality on the partition key plus a clustering prefix. The Cassandra target schema is still updated, for dev. Pinned by `game_icon_queries_are_planned_by_postgres_kv` (Task 4).
- **Registries are append-only and conflicts keep both sides:** `LIMIT_KEYS`, `LimitConfigMetadata`, `LimitDefaults`, `AdminAuditActions`, `WorkerTaskRegistry`, `WorkerLaneConfig`, `Tables.ts`, `tools/dev/cassandra_target_schema.json`, `ControllerRegistry.ts`, `admin/controllers/index.ts`, `fluxer_admin/openapi-admin.json`, `fluxer_api/src/api/openapi/openapi.json` (regenerated with `pnpm openapi:generate`, never hand-merged).
- **Checks, run locally in the task's worktree** (Task 9 runs them all on the whole branch):
  - Once per worktree: `pnpm install --frozen-lockfile`.
  - API: `pnpm --filter fluxer_api exec vitest run <files>` (in-memory Cassandra executor, mock KV, `TestMediaService`, `MockStorageService`: no services needed); `pnpm typecheck`; `pnpm lint`.
  - Packages: `pnpm --filter @fluxer/constants test`, `pnpm --filter @fluxer/limits test`, `pnpm --filter @fluxer/schema test`.
  - OpenAPI, for any task adding or changing a route or schema: `pnpm openapi:generate`, then `pnpm openapi:validate`.
  - Gateway: inside `erlang:28.5.0.8-slim` (the gateway Dockerfile's base), worktree mounted, `--user "$(id -u):$(id -g)" -e HOME=/tmp`: `rebar3 compile` and `rebar3 eunit --module=<m>`.
  - Media proxy: `CARGO_BUILD_JOBS=6 cargo test -p fluxer-media-proxy` with the worktree's own `target/`, deleted when the task is merged. If its native libraries are missing, `make native-deps` into the worktree's `dist/` (never system-wide) or run inside the Dockerfile's builder stage.
  - Each task's report lists what it ran and what it could not.
- **Resource rules (2026-11-24 incident):** at most **4 compiling agents across all workflows** (client and server together), each with `CARGO_BUILD_JOBS=6 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0`. Check `free -g` (≥ 20 GB available) and `df -h /home` (≥ 300 GB free) before a wave. No binaries or large logs in `/tmp` or the scratchpad. Server images are built **only by the fork's CI**, never locally.
- **Issues:** in `charles/fluxer-native`'s tracker, label `task`, milestone `Game icons`, title `Game icons S<N>: <name>`, first line "Server task (charles/fluxer, branch feat-game-icons)". Commits carry `Refs charles/fluxer-native#<issue>` and the trailer `Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>`.

## Decisions made in the plan

The spec leaves these to the plan. Each is final for the tasks below.

1. **One branch, no task PRs.** Only `feat-game-icons` → `main` is a fork PR (spec §10 step 1, "Fork PR (one)"). Task branches are reviewed in the fluxer-native issue and the orchestrator merges them into `feat-game-icons`. That merge is into the feature branch, not the fork's `main`. If Charles wants per-task PRs on the fork, the orchestrator opens them against `feat-game-icons` instead; nothing else changes.
2. **Table key `((source), app_id)`**, not the spec's first `((source, app_id))`. The spec was amended on 2026-11-28 (§6.1) because the admin list and the sweep need a plannable partition read on Postgres KV. It is the `cosmetic_fonts` pattern.
3. **The retired blob** after an icon change is kept in `retired_hash` / `retired_at` on the row and deleted by a daily cron task `sweepGameIcons` (`0 30 4 * * *`) through `AssetDeletionQueue.queueDeletion`. The worker has no delayed jobs, and a 7-day-later deletion is otherwise unreachable. The same sweep enqueues `refreshGameIcon` for `ok` and `none` rows past `next_check_at` that no validation has touched.
   - **Amended 2026-11-28 (as built, Tasks 6 and 6b):** the sweep refreshes **`ok` rows only**, at most `SWEEP_REFRESH_CAP` a day (worst case half the daily Steam budget), most overdue first, spread `SWEEP_REFRESH_SPACING_MS` apart. `none` and `failed` rows are re-checked only when a validation finds them due, and the sweep **deletes** `none`/`failed` rows whose `checked_at` is older than 90 days (`GAME_ICON_UNUSED_ROW_KEEP_MS`), so games nobody plays do not stay in the table.
   - **Amended 2026-11-28 (as built): blob candidates and the deletion-time re-check.** Blobs are content-addressed and may be shared by rows. A blob a discarded fetch uploaded, or a retired blob displaced by a second change, goes into a KV sorted set `game_icon:blob_candidates:steam` with the time it stopped being used; the sweep queues each candidate's deletion once it is 7 days old and no row uses it. Nothing deletes a blob directly: `ProcessAssetDeletionQueue` has a `game-icons/` branch that asks `isGameIconStorageKeyReferenced` again when the queue runs and keeps any blob a row serves or still retires.
   - **Amended 2026-11-28 (whole-branch reviews, branch `gi-fix`):** the fork's worker implements `runAt` by NAK with a delay, and a delayed message keeps counting against the lane's `maxAckPending` (100 on `batch`), so spaced jobs could stall the lane. `SWEEP_REFRESH_CAP` / `SWEEP_REFRESH_SPACING_MS` are gone. A new task `refreshDueGameIcons` (batch lane, cron `0 40 * * * *`, `GameIconService.refreshDue`) queues at most `REFRESH_PASS_CAP` = 10 refreshes of due `ok` rows per hour, most overdue first, never with `runAt`, reading the table in pages. 10 is the third of each minute's Steam budget that first fetches may not use (30 − 20): a typical refresh is one lookup, so a pass never refuses a first fetch; the worst case (every icon changed, three requests each) is one minute's budget; a day is at most 720 requests. `sweepGameIcons` keeps the retired-blob, candidate and unused-row cleanup only (`{retiredDeleted, unusedDeleted}`). A test reads the batch lane's `maxAckPending` and asserts one pass stays far below it, and that no job carries `runAt`.
   - **Amended 2026-11-28 (whole-branch reviews, branch `gi-fix`):** the deletion queue reads the partition once per run: `createGameIconStorageKeyCheck` (replacing `isGameIconStorageKeyReferenced`) caches the hashes in use for the run.
4. **Refresh on read** (spec §6.3 step 2) enqueues the worker task `refreshGameIcon {source, app_id}`. The single-flight lock makes repeated enqueues cheap no-ops.
   - **Amended 2026-11-28 (whole-branch reviews, branch `gi-fix`):** for a due `none` or `failed` row the validation first takes the player's fetch budget (`takeUserFetch`, in the API process; the job carries no user id) and queues nothing when it is spent; the worker charges refreshes of non-`ok` rows to the `first_fetch` share. Due `ok` rows are queued as before.
5. **A miss runs in the API process.** The fetch is started under the lock and awaited for at most 1.5 s. The promise keeps running after the answer, and its outcome is written to the row. If the process dies mid-fetch, the lock expires after 30 s and the next validation retries.
6. **Feature checks are shared.** `memberCosmeticsAvailable` and `userMayWearCosmetics` hold the "available to someone" and "this user" logic for one key. Task 7 moves that logic into `fluxer_api/src/api/limits/FeatureAvailability.ts` as `featureAvailableToSomeone(key: LimitKey, snapshot?)` and `userHasFeature(key: LimitKey, user: User | null)`. The cosmetics functions become one-line callers, their tests stay unchanged and pass, and the game icon functions are the second pair of callers.
7. **`game_icons_upstream` is folded into the limit** (spec §6.5 allowed it): v1 has no instance config. With `feature_game_icons` at 0 for everyone, no Steam request is made. The separate switch is a follow-up (spec §12).
8. **Budgets are constants, not limit keys** (spec §6.3: "a constant, like `MAX_INSTANCE_FONTS`"). They are counted in KV, in `GameIconBudget`: per user a 1 h window; per instance a 60 s window and a UTC-day window. An empty instance budget writes `failed` with `next_check_at = now + GAME_ICON_BUDGET_EMPTY_RETRY_MS` and does not count as a failure for the doubling.
   - **Amended 2026-11-28 (as built, Task 6b):** a **first fetch** (a validation's never-seen app) may use at most **two thirds** of each instance window (20 a minute, 2,000 a day); refreshes may use the whole window, so one account starting many new games cannot starve the refreshes of icons everyone sees. The per-user window is sliding (this clock hour plus the previous one, weighted), not a fixed hour. A refused take is not counted.
9. **NSFW-blocked (if an NSFW endpoint is configured; with one configured but down, the image is not stored either) and malformed images are `failed`** (spec §6.3 "a bad image"), with the doubling retry up to 24 h, not `none`.
10. **The fixture.** (**Amended 2026-11-28 (whole-branch reviews, branch `gi-fix`):** replaced by answers recorded from the public endpoint on 2026-11-28 for ids 1145360, 1 and 4000000001, byte for byte; see the fixtures README.) `fluxer_api/src/api/game_icons/tests/fixtures/steam_getitems_1145360.json` is Steam's GetItems answer for Hades in the shape recorded by the spec's 2026-11-27 probe (`store_items[0]`: `appid`, `success`, `visible`, `name`, `assets.community_icon`, the asset file names). If the orchestrator holds that probe's output, it checks it in trimmed. Otherwise the task writes it by hand from spec §3.3. **No agent requests it from Steam.** Its README says which it was.
11. **The own lookup route answers 404 `NOT_FOUND`** when `feature_game_icons` is 0 for the caller (spec §6.7), with the same body as an unknown route. It is rate-limited per user at 30 a minute by an ordinary route limit (`UserRateLimitConfigs.GAME_ICON_LOOKUP`).
    - **Amended 2026-11-28 (whole-branch reviews, branch `gi-fix`):** the route is `POST /game-icons/steam/lookup` with `{"app_id": <integer 1..4294967295>}` (`OwnGameIconLookupRequest`, a strict JSON integer), so the id never reaches an edge access log; the 404 gate runs before the body is validated. Operation id `lookup_own_game_icon`.
12. **Amended 2026-11-28 (whole-branch reviews, branch `gi-fix`):** further changes from the reviews, each with its spec section: the fetcher matches the GetItems item by `id` and reads `success: 15` before `appid` (§6.2; recorded fixtures replace the hand-written ones, Decision 10); `disabled_gateway_features` lists `game_icons` also when the session's user has the key at 0 (§5.3, §6.5); the admin list takes `limit` (default 1,000, max 5,000) and `after` (§6.6); the block's audit entry has `previous_hash` (§6.6); a gateway logger filter redacts proc_lib crash reports (§5.4); cross-seam fixtures in `packages/constants/fixtures/game_icons/` (§9).

---

## Review Focus

The failure modes most likely to bite real users that no single task's tests exercise. Each is pinned by a named test in the task that owns the code.

1. **The server crawls Steam on a client's behalf, or fetches a URL it did not build.** Pinned:
   - `no_host_outside_the_allow_list_is_ever_requested` (Task 5)
   - `answer_urls_are_never_fetched` (Task 5)
   - `twenty_first_new_app_in_an_hour_starts_no_fetch` (Task 6)
   - `feature_off_for_everyone_makes_zero_steam_requests` (Task 7)
2. **A slow or broken Steam stalls or clears a user's activity.** The RPC is synchronous in the presence process. Pinned:
   - `slow_fetch_answers_without_icon_within_budget` (Task 6)
   - `icon_failure_keeps_the_activity` (Task 7)
   - `bad_steam_app_id_drops_only_the_key` (Task 3)
3. **The app id leaks to viewers, or a client forges an icon.** Pinned:
   - `presence_object_never_carries_steam_app_id` (Task 3)
   - `client_icon_is_always_dropped` (Task 3)
   - `validated_activity_has_no_steam_app_id` (Task 7)
4. **Many sessions starting the same new game cause many fetches**, or a refresh races a block. Pinned:
   - `two_validations_cause_one_fetch` (Task 6)
   - `block_wins_over_a_running_refresh` (Task 8)
5. **The capability says yes while the server cannot serve icons**, or says no while it can. Pinned:
   - `ready_drops_game_icons_when_off_for_everyone` (Task 7)
   - `game_icons_feature_listed_in_order` (Task 3)

## Dependency graph and waves

```text
Task ← depends on
1 ← —            4 ← 1            7 ← 3, 6
2 ← —            5 ← 1            8 ← 6, 7
3 ← —            6 ← 4, 5         9 ← 2, 8
```

| Wave | Tasks | What lands |
|---|---|---|
| s1 | **1, 2, 3 in parallel** | constants, limit key and schemas; media proxy kind; gateway parsers and feature |
| s2 | **4, 5 in parallel** (2 and 3 may still be running) | table and repository; Steam fetcher |
| s3 | 6 | the icon service, worker refresh, sweep, budgets |
| s4 | 7 | validator, capability, `disabled_gateway_features` |
| s5 | 8 | own lookup route, admin routes |
| s6 | 9 | docs, OpenAPI, deploy notes, whole-branch checks, the PR to `main` |

Tasks 2 (Rust) and 3 (Erlang) touch nothing the TypeScript tasks touch. They may run alongside any wave, inside the 4-agent cap.

## File structure

New in the fork:
- `packages/constants/src/GameIconConstants.ts`, `packages/constants/src/tests/GameIconConstants.test.ts`
- `packages/schema/src/domains/user/GameIconSchemas.ts`
- `fluxer_api/src/api/game_icons/{GameIconRepository,GameIconLru,SteamIconFetcher,GameIconEncoder,GameIconBudget,GameIconService,GameIconAvailability,GameIconController}.ts`, `fluxer_api/src/api/game_icons/tests/*.test.ts`, `fluxer_api/src/api/game_icons/tests/fixtures/{steam_getitems_1145360.json,README.md}`, `fluxer_api/src/api/game_icons/tests/FakeSteam.ts`
- `fluxer_api/src/api/database/types/GameIconTypes.ts`
- `fluxer_api/src/api/limits/FeatureAvailability.ts`
- `fluxer_api/src/api/admin/controllers/GameIconsAdminController.ts`, `fluxer_api/src/api/admin/tests/audit_coverage/{GameIconsAdminAuditCases,GameIconsAdminAuditCoverage.test}.ts`
- `fluxer_api/src/api/worker/tasks/{RefreshGameIcon,SweepGameIcons}.ts`
- `fluxer_gateway/test/game_icons_features_tests.erl`
- `fluxer_docs/src/content/docs/http-api/game-icons.mdx`, `fluxer_docs/src/content/docs/admin-api/game-icons.mdx`
- `.forgejo/DEPLOY-game-icons.md`

---

### Task 1: Constants, the limit key, the activity schemas, the lookup rate limit

**Depends on:** — · **Component:** `packages/*`, `fluxer_api` (config only), `fluxer_admin/openapi-admin.json`

**Files:**
- Create: `packages/constants/src/GameIconConstants.ts` (every constant of Global Constraints, plus `type GameIconSource = 'steam'` and `type GameIconState = 'ok' | 'none' | 'failed' | 'blocked'`), `packages/schema/src/domains/user/GameIconSchemas.ts`
- Modify:
  - `packages/constants/src/LimitConfigMetadata.ts`: `'feature_game_icons'` in `LIMIT_KEYS` (alphabetical: after `feature_early_access`, before `feature_global_expressions`), `feature_game_icons: 'user'` in the scope map, metadata `{key, label: 'Game Icons', description: 'Show the icon of the Steam game being played', category: 'features', scope: 'user', isToggle: true}`
  - `packages/limits/src/LimitDefaults.ts`: `feature_game_icons: 1` in both the stock and the restricted defaults
  - `fluxer_admin/openapi-admin.json`: the limit key enum gains `feature_game_icons`, as #27 did for its keys
  - `packages/schema/src/domains/user/PresenceActivitySchemas.ts`: `PresenceActivityPayload` gains `steam_app_id: z.number().int().min(STEAM_APP_ID_MIN).max(STEAM_APP_ID_MAX).optional()`; `PresenceActivityResponse` gains `icon: GameIconRef.optional()`
  - `fluxer_api/src/api/rate_limit_configs/UserRateLimitConfig.ts`: `GAME_ICON_LOOKUP: {bucket: 'user:game_icon_lookup', config: {limit: 30, windowMs: ms('1 minute')}}`
- Test: `packages/constants/src/tests/GameIconConstants.test.ts`, `packages/limits/src/__tests__/GameIconLimitDefaults.test.ts`, `packages/schema/src/domains/user/PresenceActivitySchemas.test.ts` (extend), `fluxer_api/src/api/rate_limit_configs/tests/GameIconRateLimits.test.ts`

**Produces:**
```ts
export const GameIconRef = z.object({source: z.literal('steam'), hash: z.string().regex(GAME_ICON_HASH_PATTERN)});
export const OwnGameIconResponse = z.object({icon: GameIconRef.nullable()});
export const SteamAppIdParam = z.object({app_id: z.coerce.number().int().min(STEAM_APP_ID_MIN).max(STEAM_APP_ID_MAX)});
export const AdminGameIconQuery = z.object({source: z.literal('steam').default('steam'), state: z.enum(['ok','none','failed','blocked']).optional()});
export const AdminGameIconRow = z.object({source, app_id: z.string(), state, hash: z.string().nullable(), checked_at: z.string().nullable(), next_check_at: z.string().nullable(), failures: z.number().int()});
export const AdminGameIconListResponse = z.array(AdminGameIconRow);
```

- [ ] **Step 1: Failing tests.**
  - `limit_key_feature_game_icons_matches_spec`: scope `user`, category `features`, `isToggle`, label and description present (so the admin limits page lists it).
  - `feature_game_icons_defaults_to_1_stock_and_restricted`.
  - `steam_app_id_accepts_1_and_u32_max`; `steam_app_id_refuses_0_negative_too_large_float_string` (each a zod failure).
  - `payload_without_steam_app_id_parses_as_today`: the existing schema tests still pass unchanged.
  - `response_icon_is_steam_with_16_hex`: 15 and 17 characters, uppercase, another `source` → refused.
  - `allowed_hosts_are_exactly_three_https_hosts`: `STEAM_ALLOWED_HOSTS` deep-equals the three constants.
  - `game_icon_lookup_rate_limit_is_30_per_minute`.
- [ ] **Step 2:** run → FAIL. **Step 3:** implement. **Step 4:** run → PASS; `pnpm typecheck`, `pnpm lint`, the three package test commands.
- [ ] **Step 5: Commit** `feat(game-icons): constants, limit key, activity schemas`.

### Task 2: Media proxy: `game-icons/steam/<hash>.webp`

**Depends on:** — · **Component:** `fluxer_media_proxy` (Rust)

**Files:**
- Modify:
  - `fluxer_media_proxy/src/constants.rs`: `AssetKind::GameIcon`; `dims_for(AssetKind::GameIcon) => Dims { min: 16, max: 64 }`.
  - `fluxer_media_proxy/src/server/asset_path.rs`:
    - `"game-icons" => AssetKind::GameIcon` in `parse_standard_asset_path`;
    - `valid_asset_owner_key` gets a `game-icons` arm that accepts only the sources of a `GAME_ICON_SOURCES: &[&str] = &["steam"]` constant;
    - for `game-icons` the hash must be exactly 16 lowercase hex characters, with no `a_` prefix, and the extension `webp`.
  - `fluxer_media_proxy/src/server/stored/mod.rs`: `GameIcon` with no `size` serves the stored file, as `Nameplate` does; with a `size`, the size is clamped to 16..64 and **never enlarges** the source. If the transform enlarges today, add a no-enlarge rule for this kind only.
  - `fluxer_media_proxy/src/server/transform/cache_key.rs` (`"game_icon"`) and every other exhaustive `AssetKind` match the compiler names.
- Test: unit tests in `asset_path.rs`; `routes/dispatch.rs` tests beside the existing asset ones (stub storage holding one 32×32 WebP generated in the test).

- [ ] **Step 1: Failing tests.**
  - `parses_game_icon_path`: `/game-icons/steam/3f9c0a7d12e4b8a6.webp` → `GameIcon`, storage key `game-icons/steam/3f9c0a7d12e4b8a6`.
  - `game_icon_owner_must_be_a_listed_source`: `1420000000000000001`, `Steam`, `epic`, `..`, and an empty owner → `None`.
  - `game_icon_hash_must_be_16_lowercase_hex`: 15 and 17 characters, uppercase, `a_` plus 16 hex, non-hex, a `.png` or `.jpg` extension → `None`.
  - `game_icon_size_is_clamped_to_16_64`: `size=8` → 16, `size=512` → 64.
  - `game_icon_is_never_enlarged`: `size=64` of the stored 32×32 → a 32×32 answer.
  - `game_icon_without_size_serves_stored_bytes`: byte-identical to the stored object.
  - `unknown_game_icon_is_404`.
  - `game_icon_cache_control_is_immutable`: the same header as other hashed assets.
  - `nameplate_and_avatar_paths_unchanged`: the existing `asset_path.rs` tests pass untouched.
- [ ] **Step 2–4:** FAIL → implement → PASS (`CARGO_BUILD_JOBS=6 cargo test -p fluxer-media-proxy`; `cargo clippy -p fluxer-media-proxy -- -D warnings`).
- [ ] **Step 5: Commit** `feat(media-proxy): game icons`.

### Task 3: Gateway: `steam_app_id` in, `icon` out, the `game_icons` feature

**Depends on:** — · **Component:** `fluxer_gateway` (Erlang)

**Files:**
- Modify:
  - `fluxer_gateway/src/presence/presence_activities.erl`:
    - `parse_playing` keeps `steam_app_id` when it is an integer in 1..4294967295. Any other value drops **the key only**, and the activity stands.
    - A client `icon` key is never kept.
    - New export `parse_validated/1`: the same shape rules, plus it keeps `icon` only when it is a map of exactly `source = <<"steam">>` and `hash` of 16 lowercase hex characters, else it drops the key. It always drops `steam_app_id`.
    - `visible/3` uses `parse_validated`.
    - Module doc updated.
  - `fluxer_gateway/src/utils/presence_activities_validation.erl`: `parse_response/1` uses `parse_validated`.
  - `fluxer_gateway/src/session/session_ready_dispatch.erl`: `gateway_features()` → `[<<"presence_activities">>, <<"member_cosmetics">>, <<"game_icons">>]`; the comment names both features that `disabled_gateway_features` may drop.
  - Unchanged on purpose: `gateway_handler_dispatch.erl:282`, `session_init.erl:406` and `session_manager_shard_drain.erl:277` parse **client input** and keep using `parse_input`.
- Test: `fluxer_gateway/test/presence_activities_tests.erl` (extend), `fluxer_gateway/test/game_icons_features_tests.erl`

**Produces:** `-spec parse_validated(term()) -> {ok, activities()} | invalid.`

- [ ] **Step 1: Failing tests.**
  - `parse_input_keeps_valid_steam_app_id`: 1, 1145360 and 4294967295 are kept.
  - `bad_steam_app_id_drops_only_the_key` (**Review Focus 2**): 0, -1, 4294967296, `<<"1145360">>`, `1.5` and `null` each give `{ok, [#{type, name, started_at}]}` without the key.
  - `client_icon_is_always_dropped` (**Review Focus 3**): a well-formed `icon` in client input is not kept by `parse_input`.
  - `parse_validated_keeps_well_formed_icon`.
  - `parse_validated_drops_bad_icon_only`: another source, 15 and 17 hex, uppercase, not a map, extra keys → the activity without `icon`.
  - `presence_object_never_carries_steam_app_id` (**Review Focus 3**): `parse_validated` and `visible/3` over an entry with both keys → no `steam_app_id`; `presence_payload` built from such a session has none either.
  - `changed_app_id_is_a_changed_input`: two inputs differing only in `steam_app_id` are not `=:=`, so `apply_session_activities` validates the second; an identical input costs no RPC (the existing test extended with the key).
  - `visible_still_hides_everything`: offline, invisible and profile-restricted with an `icon` → `[]`.
  - `game_icons_feature_listed_in_order` (**Review Focus 5**): `gateway_features()` is the three binaries in that order; `gateway_features(#{<<"disabled_gateway_features">> => [<<"game_icons">>]})` leaves the other two.
- [ ] **Step 2–4:** FAIL → implement → PASS (`rebar3 compile`; `rebar3 eunit --module=presence_activities_tests`, `--module=game_icons_features_tests`, `--module=member_cosmetics_features_tests`).
- [ ] **Step 5: Commit** `feat(gateway): steam_app_id in activities, icon in presences, game_icons feature`.

### Task 4: The `game_icons` table, repository and LRU

**Depends on:** 1 · **Component:** `fluxer_api`

**Files:**
- Modify: `tools/dev/cassandra_target_schema.json` (the table of spec §6.1, primary key `((source), app_id)`), `fluxer_api/src/api/Tables.ts` (`GameIcons = defineTable<GameIconRow, 'source' | 'app_id', 'source'>`, partition `['source']`)
- Create: `fluxer_api/src/api/database/types/GameIconTypes.ts`, `fluxer_api/src/api/game_icons/GameIconRepository.ts`, `fluxer_api/src/api/game_icons/GameIconLru.ts`
- Test: `fluxer_api/src/api/game_icons/tests/GameIconRepository.test.ts`, `fluxer_api/src/api/database/tests/GameIconPostgresKvPlan.test.ts`

**Produces:**
```ts
interface GameIconRow { source: GameIconSource; app_id: bigint; state: GameIconState; hash: string | null; steam_icon: string | null;
  checked_at: Date | null; next_check_at: Date | null; failures: number; retired_hash: string | null; retired_at: Date | null }
class GameIconRepository {
  get(source: GameIconSource, appId: bigint): Promise<GameIconRow | null>;
  upsert(row: GameIconRow): Promise<void>;
  list(source: GameIconSource): Promise<Array<GameIconRow>>;   // one partition read
}
class GameIconLru {            // per process; GAME_ICON_LRU_MAX entries, GAME_ICON_LRU_TTL_MS each
  constructor(clock?: () => number);
  get(source, appId): GameIconRow | null | undefined;          // undefined = not cached; null = cached "no row"
  set(source, appId, row: GameIconRow | null): void;
  forget(source, appId): void;
  clear(): void;
}
```

- [ ] **Step 1: Failing tests.**
  - `game_icon_queries_are_planned_by_postgres_kv`: `get`, `upsert` and `list` go through `buildCandidatePlan` without throwing and plan as a key read and a partition read, as `CosmeticsPostgresKvPlan.test.ts` does.
  - `rows_round_trip_with_every_column`, including nulls and `retired_*`.
  - `list_returns_the_whole_steam_partition_in_app_id_order`.
  - `the_table_has_no_user_column`: the column list contains no `user` or `user_id` (spec §5.4).
  - `lru_expires_after_10_minutes` (injected clock); `lru_evicts_oldest_past_10000`; `lru_caches_absence_as_null`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5: Commit** `feat(game-icons): table, repository, LRU`.

### Task 5: The Steam fetcher and the encoder

**Depends on:** 1 · **Component:** `fluxer_api`

**Goal:** spec §6.2. Pure functions over two injected services; no state, no table.

**Files:**
- Create: `fluxer_api/src/api/game_icons/SteamIconFetcher.ts`, `fluxer_api/src/api/game_icons/GameIconEncoder.ts`, `fluxer_api/src/api/game_icons/tests/FakeSteam.ts` (an `IUnfurlerService` and an `IMediaService` subclass of the test ones, which record every request and answer from a script), `fluxer_api/src/api/game_icons/tests/fixtures/{steam_getitems_1145360.json,README.md}` (Decision 10)
- Test: `fluxer_api/src/api/game_icons/tests/SteamIconFetcher.test.ts`, `fluxer_api/src/api/game_icons/tests/GameIconEncoder.test.ts`

**Produces:**
```ts
function buildLookupUrl(appId: number): URL;                         // https://api.steampowered.com/IStoreBrowseService/GetItems/v1?input_json=…
function buildImageUrls(appId: number, communityIcon: string): [URL, URL]; // fastly community_assets path, then the akamai steamcommunity path
function assertAllowedSteamUrl(url: URL): void;                      // throws GameIconUrlRefused
type SteamLookup = {kind: 'icon'; communityIcon: string}
  | {kind: 'none'; reason: 'unknown' | 'invisible' | 'no_icon' | 'bad_answer'}
  | {kind: 'failed'; reason: 'transport' | 'status' | 'redirect' | 'too_large'};
type SteamImage = {kind: 'ok'; bytes: Buffer; width: number; height: number}
  | {kind: 'failed'; reason: 'transport' | 'status' | 'format' | 'not_square' | 'edge' | 'too_large' | 'animated' | 'nsfw'};
class SteamIconFetcher {
  constructor(unfurler: IUnfurlerService, media: IMediaService);
  lookup(appId: number): Promise<SteamLookup>;
  fetchImage(appId: number, communityIcon: string): Promise<SteamImage>; // primary host, then the fallback on transport/5xx only
}
function encodeGameIcon(bytes: Buffer): Promise<{webp: Buffer; hash: string; edge: number}>; // lossless WebP, metadata stripped, ≤ 64 px, never enlarged; hash = sha256(webp) hex [0..16]
```
`input_json` is built from the integer and constants only: `{ids: [{appid}], context: {language: 'english', country_code: 'US'}, data_request: {include_assets: true}}`. The image goes through `media.getMetadata({type: 'external', url, with_base64: true, nsfw: 'block'})`.

- [ ] **Step 1: Failing tests.**
  - `lookup_reads_the_recorded_answer`: the fixture → `{kind: 'icon', communityIcon: <its 40 hex>}`.
  - Lookup refusals, one test each, from mutations of the fixture: `success_15_is_none_unknown`; `invisible_is_none`; `missing_community_icon_is_none`; `non_hex_or_39_char_icon_is_none_bad_answer`; `other_appid_in_answer_is_none_bad_answer`; `non_json_is_none_bad_answer`; `answer_over_64_kib_is_failed_too_large`; `5xx_is_failed_status`; `3xx_is_failed_redirect`; `transport_error_and_timeout_are_failed_transport`.
  - `lookup_url_is_built_from_integer_and_constants`: the decoded `input_json` deep-equals the expected object, for 1145360 and for 4294967295.
  - `image_url_is_fastly_community_assets_then_akamai`.
  - `no_host_outside_the_allow_list_is_ever_requested` (**Review Focus 1**): across every test of this file, each URL the fakes recorded passes `assertAllowedSteamUrl`. Also `assertAllowedSteamUrl` refuses `http:`, another host, `api.steampowered.com.evil.example`, a port, userinfo and a fragment.
  - `answer_urls_are_never_fetched` (**Review Focus 1**): a lookup answer whose `assets` hold full URLs to another host (`https://evil.example/x.jpg` in every string field) → the only image request is the one built from the app id and the hash.
  - Image refusals (images generated with `sharp`): `non_square_is_failed`; `15px_and_257px_are_failed_edge`; `over_64_kib_is_failed_too_large`; `animated_webp_and_gif_are_failed`; `avif_svg_are_failed_format`; `nsfw_verdict_is_failed_nsfw` (the fake answers `nsfw: true`).
  - `fallback_host_used_only_after_primary_transport_or_5xx`: a 404 from the primary gives `failed` without trying the fallback.
  - Encoder: `32_jpeg_becomes_32_lossless_webp`; `256_png_becomes_64`; `20px_stays_20` (never enlarged); `output_has_no_exif_icc_xmp`; `hash_is_first_16_hex_of_sha256_of_output`; `same_input_same_hash`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5: Commit** `feat(game-icons): Steam lookup and image fetch over fixed hosts; WebP encoder`.

### Task 6: The icon service: single flight, budget, lifetimes, refresh, sweep

**Depends on:** 4, 5 · **Component:** `fluxer_api`

**Goal:** spec §6.3, every row of its lifetimes table, and both rate limits.

**Files:**
- Create: `fluxer_api/src/api/game_icons/GameIconService.ts`, `fluxer_api/src/api/game_icons/GameIconBudget.ts`, `fluxer_api/src/api/worker/tasks/RefreshGameIcon.ts`, `fluxer_api/src/api/worker/tasks/SweepGameIcons.ts`
- Modify: `fluxer_api/src/api/worker/WorkerTaskRegistry.ts`, `fluxer_api/src/api/worker/WorkerLaneConfig.ts` (both tasks on the lane `clearNameplateWearers` uses), `fluxer_api/src/api/worker/WorkerMain.ts` (`registerCronJobs`: `cron.upsert('sweepGameIcons', 'sweepGameIcons', {}, '0 30 4 * * *', {ledger: false})`), the service wiring where `PresenceActivitiesValidator` is constructed (the service is created there but not yet used)
- Test: `fluxer_api/src/api/game_icons/tests/GameIconService.test.ts`, `fluxer_api/src/api/game_icons/tests/GameIconBudget.test.ts`, `fluxer_api/src/api/game_icons/tests/GameIconSweep.test.ts`

**Produces:**
```ts
class GameIconBudget {
  constructor(kv: IKVProvider, clock?: () => number);
  takeUserFetch(userId: UserID): Promise<boolean>;     // GAME_ICON_USER_FETCHES_PER_HOUR per user per hour
  takeSteamRequest(): Promise<boolean>;                // per minute AND per UTC day; one call per Steam request (lookup and image each count)
}
class GameIconService {
  constructor(deps: {repository: GameIconRepository; lru: GameIconLru; fetcher: SteamIconFetcher; storage: IStorageService;
    kv: IKVProvider; budget: GameIconBudget; worker: WorkerService; deletions: IAssetDeletionQueue; clock?: () => number});
  resolveForValidation(userId: UserID, appId: number): Promise<GameIconRef | null>; // ≤ GAME_ICON_VALIDATION_BUDGET_MS
  lookupStored(appId: number): Promise<GameIconRef | null>;                           // LRU and table only; never fetches
  refresh(appId: number): Promise<GameIconRow>;                                       // the worker task's body; under the lock
  sweep(): Promise<{retiredDeleted: number; refreshesQueued: number}>;
}
```
Writing an `ok` row uploads the WebP to `game-icons/steam/<hash>` (`contentType: 'image/webp'`). A changed `community_icon` stores the new blob and moves the old hash to `retired_hash`/`retired_at`. An unchanged `community_icon` refreshes `checked_at`/`next_check_at` and makes no image request.

- [ ] **Step 1: Failing tests.** All of them use `FakeSteam` (Task 5), the harness's mock KV and `MockStorageService`, and an injected clock.
  - `ok_hit_answers_icon_without_steam`; `none_and_blocked_hits_answer_null_without_steam`; `failed_before_retry_answers_null_without_steam`.
  - `miss_fetches_stores_and_answers_icon`: one lookup, one image request, one storage write at `game-icons/steam/<hash>`, a row `ok` with `next_check_at` 30 days later.
  - `two_validations_cause_one_fetch` (**Review Focus 4**): two concurrent `resolveForValidation` for one new app id, from two users → one lookup and one image request; both answer the icon.
  - `slow_fetch_answers_without_icon_within_budget` (**Review Focus 2**): Steam answers after 3 s → `null` within 1.6 s of fake time; after the fetch completes the row is `ok`, and the next call answers the icon.
  - Lifetimes, one test per row of spec §6.3: `ok_past_30_days_queues_refresh_and_answers_current`; `none_rechecked_after_7_days`; `failed_retries_after_1h_2h_4h_capped_24h`; `blocked_is_never_rechecked`.
  - `changed_community_icon_stores_new_hash_and_retires_old`; `unchanged_community_icon_fetches_no_image`.
  - `twenty_first_new_app_in_an_hour_starts_no_fetch` (**Review Focus 1**): one user, 21 never-seen app ids within an hour → 20 lookups; the 21st answers `null` and leaves no row. Cached ids do not count.
  - `instance_budget_31st_request_in_a_minute_is_refused`: the row is `failed` with the 10 min retry and `failures` unchanged (Decision 8). The same holds for the day window at 3,000.
  - `lookup_stored_never_fetches`: a miss → `null`, zero Steam requests, no row written.
  - `sweep_deletes_retired_blobs_older_than_7_days_only`: through `AssetDeletionQueue.queueDeletion` with the storage key and its CDN URL.
  - `sweep_queues_refresh_for_stale_ok_and_none_rows`.
  - `refresh_task_is_registered_and_runs_under_the_lock`: `refreshGameIcon` is in the registry and the lane config; two runs at once make one fetch.
  - `logs_never_pair_user_and_app_id`: a recording logger over every test above; no entry carries both a user id and an app id.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5: Commit** `feat(game-icons): icon service, budgets, refresh and sweep`.

### Task 7: The validator, the switch, the capability

**Depends on:** 3, 6 · **Component:** `fluxer_api` (and the gateway's feature from Task 3)

**Files:**
- Create: `fluxer_api/src/api/limits/FeatureAvailability.ts` (Decision 6), `fluxer_api/src/api/game_icons/GameIconAvailability.ts`
- Modify:
  - `fluxer_api/src/api/cosmetics/MemberCosmeticsView.ts`: `memberCosmeticsAvailable` and `userMayWearCosmetics` become callers of the shared functions; behaviour unchanged.
  - `fluxer_api/src/api/user/services/PresenceActivitiesValidator.ts`: the constructor gains `gameIconService: GameIconService`. `validate` keeps today's checks in today's order. Then, for an entry with `steam_app_id` and `userMayUseGameIcons(user)`, it adds `icon` from `resolveForValidation`. The answer never contains `steam_app_id`, and a throw from the icon path is caught, logged without the user id, and gives no `icon`.
  - `fluxer_api/src/api/instance/InstanceController.ts`: `game_icons: gameIconsAvailable()` next to `member_cosmetics`.
  - `fluxer_api/src/api/rpc/RpcService.ts`: `disabled_gateway_features` is built from both checks (`['member_cosmetics']`, `['game_icons']`, both, or the key left out).
- Test: `fluxer_api/src/api/user/tests/PresenceActivitiesGameIcons.test.ts`, `fluxer_api/src/api/instance/tests/GameIconsDiscovery.test.ts`, `fluxer_api/src/api/limits/tests/FeatureAvailability.test.ts`; the existing `PresenceActivitiesRpc.test.ts` and `MemberCosmeticsDiscovery.test.ts` pass unchanged

**Produces:** `featureAvailableToSomeone(key: LimitKey, snapshot?: LimitConfigSnapshot | null): boolean`; `userHasFeature(key: LimitKey, user: User | null): boolean`; `gameIconsAvailable(snapshot?): boolean`; `userMayUseGameIcons(user: User | null): boolean`.

- [ ] **Step 1: Failing tests.**
  - `rpc_with_steam_app_id_answers_icon`: through the `validate_activities` RPC as `PresenceActivitiesRpc.test.ts` calls it, with `FakeSteam` → `{type, name, started_at, icon: {source: 'steam', hash}}`.
  - `validated_activity_has_no_steam_app_id` (**Review Focus 3**): every answer of this file, serialised, has no `steam_app_id`.
  - `rpc_without_steam_app_id_is_byte_identical_to_today`.
  - `icon_failure_keeps_the_activity` (**Review Focus 2**): `GameIconService` throwing, Steam 5xx, and a timeout each give the activity without `icon`, never a refusal.
  - `refused_name_still_clears`: a moderation-refused name with a valid id → the RPC errors as today, and no Steam request is made.
  - `feature_0_for_user_strips_id_and_fetches_nothing`: a trait rule setting 0 for that user → no `icon`, zero Steam requests; another user still gets icons.
  - `feature_off_for_everyone_makes_zero_steam_requests` (**Review Focus 1**): limit 0 in every context; 50 validations with ids → zero requests recorded by `FakeSteam`.
  - `well_known_advertises_game_icons`: `features.game_icons === true` by default; `false` when 0 for everyone; `presence_activities` and `member_cosmetics` unchanged.
  - `ready_drops_game_icons_when_off_for_everyone` (**Review Focus 5**): the session data's `disabled_gateway_features` is `['game_icons']`; with cosmetics off as well, both; with neither off, the key is absent.
  - `feature_availability_matches_cosmetics_behaviour`: the cases of `MemberCosmeticsDiscovery.test.ts` rerun through `featureAvailableToSomeone('feature_member_cosmetics', …)`.
- [ ] **Step 2–4:** FAIL → implement → PASS; `pnpm typecheck`, `pnpm lint`.
- [ ] **Step 5: Commit** `feat(game-icons): icons in validated activities; feature_game_icons; capability`.

### Task 8: The own lookup route and the admin routes

**Depends on:** 6, 7 · **Component:** `fluxer_api`

**Files:**
- Create:
  - `fluxer_api/src/api/game_icons/GameIconController.ts` (`GET /game-icons/steam/{app_id}`, `RateLimitMiddleware(UserRateLimitConfigs.GAME_ICON_LOOKUP)`, session auth, `OpenAPI` with `OwnGameIconResponse`).
  - `fluxer_api/src/api/admin/controllers/GameIconsAdminController.ts`:
    - `GET /admin/game-icons` with `AdminRateLimitConfigs.ADMIN_LOOKUP` and `requireAdminACL(AdminACLs.ASSET_PURGE)`, recorded with `recordAdminRead` (a new `AdminAuditReadActions.LIST_GAME_ICONS`);
    - `DELETE /admin/game-icons/steam/{app_id}` with `RateLimitConfigs.ADMIN_USER_MODIFY` and `ASSET_PURGE`, recorded with `recordAdminWrite` (action `block_game_icon`, target type `game_icon`, target id the app id).
    - Security: `adminApiKey` and `sessionToken`, as the cosmetics admin routes have.
  - `fluxer_api/src/api/admin/tests/audit_coverage/{GameIconsAdminAuditCases.ts,GameIconsAdminAuditCoverage.test.ts}`.
- Modify: `fluxer_api/src/api/app/ControllerRegistry.ts`, `fluxer_api/src/api/admin/controllers/index.ts`, `fluxer_api/src/api/admin/AdminAuditActions.ts`, `GameIconService` (`block(appId, actor)`, `list(state?)`), `fluxer_api/src/api/openapi/openapi.json` (regenerated), `fluxer_admin/openapi-admin.json` if the admin spec vendors admin routes
- Test: `fluxer_api/src/api/game_icons/tests/OwnGameIconRoute.test.ts`, `fluxer_api/src/api/admin/tests/GameIconsAdmin.test.ts`

**Produces:** `GameIconService.block(appId: number, actorId: UserID): Promise<void>` sets the row to `blocked` (creating it if absent), forgets it in this process's LRU, and queues the blob and its CDN URL for deletion. `GameIconService.list(state?: GameIconState): Promise<Array<GameIconRow>>`.
- **Amended 2026-11-28 (as built, Tasks 8 and 9):**
  - `block(appId): Promise<GameIconRow>` and `unblock(appId): Promise<boolean>` both run **under the app's KV lock**, waiting up to 35 s (`BLOCK_LOCK_WAIT_MS`, the lock's 30 s plus a margin) for a running fetch, re-reading the row under the lock; a writer never turns a `blocked` row back. When the lock never frees they throw `GameIconBusyError`, which the routes answer with 503 `SERVICE_UNAVAILABLE`, `Retry-After: 5`.
  - `DELETE /admin/game-icons/steam/{app_id}` answers **200 with the blocked row** (`AdminGameIconRow`), not 204.
  - **New route** `POST /admin/game-icons/steam/{app_id}/unblock` (Task 9, from review: without it a mistaken block was permanent): `asset:purge`, `admin:user:modify` bucket, audited as a write `unblock_game_icon`, 200 `{unblocked: boolean}`. It deletes a `blocked` row so the next validation fetches the app as new; `false` and no change for a row not blocked.

- [ ] **Step 1: Failing tests.**
  - `own_lookup_answers_stored_icon`; `own_lookup_answers_null_for_unknown_none_failed_blocked`.
  - `own_lookup_never_fetches`: a never-seen id → `{icon: null}`, zero Steam requests.
  - `own_lookup_is_404_when_feature_0_for_caller` (Decision 11): the body equals an unknown route's.
  - `own_lookup_refuses_bad_ids`: 0, 4294967296, `abc` → 400 `INVALID_FORM_BODY`.
  - `own_lookup_rate_limit_is_30_per_minute`.
  - `admin_list_needs_asset_purge`; `admin_list_filters_by_state`; `admin_list_is_recorded_as_read`.
  - `admin_block_needs_asset_purge`; `admin_block_sets_blocked_and_queues_deletion`: the storage key and the CDN URL are queued, and `recordAdminWrite` is called with the app id.
  - `after_block_validation_answers_no_icon_and_no_refetch`: in the same process, including after `next_check_at` would have passed.
  - `block_wins_over_a_running_refresh` (**Review Focus 4**): a refresh holding the lock finishes after the block → the row stays `blocked`; the refresh re-reads the row before it writes.
  - `block_of_unknown_id_creates_blocked_row`: a later validation of that id makes no Steam request.
  - `game_icons_admin_audit_coverage`: `describeAdminAuditCoverage('GameIconsAdminController', GameIconsAdminAuditCases)`, and `AdminAuditRouteCoverage.test.ts` still passes.
- [ ] **Step 2–4:** FAIL → implement → PASS; `pnpm openapi:generate`, `pnpm openapi:validate`.
- [ ] **Step 5: Commit** `feat(game-icons): own icon lookup and admin block`.

### Task 9: Server finish: docs, OpenAPI, deploy notes, whole-branch checks, the PR

**Depends on:** 2, 8 (so all) · **Component:** whole branch

**Files:**
- Modify:
  - `fluxer_docs/src/content/docs/gateway/commands.md` (activity object: `steam_app_id` on input; the drop rules);
  - `fluxer_docs/src/content/docs/gateway/events.md` (activity object: `icon`; never `steam_app_id`; the `game_icons` gateway feature);
  - `fluxer_docs/src/content/docs/http-api/instance.mdx` (`features.game_icons`);
  - `fluxer_docs/src/content/docs/media-proxy/routes.mdx` (`game-icons/…`);
  - `.forgejo/SYNC-NOTES.md`: the upstream files this branch changes and must re-check on every sync: `presence_activities.erl`, `presence_activities_validation.erl`, `session_ready_dispatch.erl`, `PresenceActivitySchemas.ts`, `PresenceActivitiesValidator.ts`, `RpcService.ts`, `InstanceController.ts`, `LimitConfigMetadata.ts`, `LimitDefaults.ts`, `asset_path.rs`, `constants.rs`;
  - `fluxer_api/src/api/openapi/openapi.json` (regenerated once more on the merged branch).
- Create: `fluxer_docs/src/content/docs/http-api/game-icons.mdx`, `fluxer_docs/src/content/docs/admin-api/game-icons.mdx`, `.forgejo/DEPLOY-game-icons.md`
- Test: `fluxer_api/src/api/game_icons/tests/GameIconsOpenApi.test.ts`

- [ ] **Step 1: Failing test.** `every_game_icon_route_is_in_openapi`: the three routes of Global Constraints are in `openapi.json`, and the activity response schema has `icon` and no `steam_app_id`.
- [ ] **Step 2: Whole-branch checks** on `feat-game-icons`, every command of Global Constraints:
  - every vitest file under `game_icons/`, `user/tests/PresenceActivities*`, `instance/tests/*`, `cosmetics/tests/*` (Decision 6 touched cosmetics), `admin/tests/GameIconsAdmin.test.ts`, `admin/tests/audit_coverage/*`, and `database/*PostgresKv*`;
  - `pnpm typecheck`, `pnpm lint`, `pnpm openapi:validate`, the three package test commands;
  - gateway `rebar3 eunit` (all modules);
  - `cargo test -p fluxer-media-proxy`.
- [ ] **Step 3: Full server review.** A fresh reviewer reads the branch against spec §5 and §6 and checks every Review Focus test of Tasks 3–8. They also grep the diff for any `fetchExternal` or `getMetadata` call whose URL is not built by `buildLookupUrl`/`buildImageUrls`, and for log calls holding both a user id and an app id. Findings go in the fluxer-native issue; anything deferred becomes a `follow-up` issue.
- [ ] **Step 4: Images.** The orchestrator dispatches `build-images.yaml` on `feat-game-icons` (`workflow_dispatch`), as for cosmetics: api, gateway and media-proxy at least. The tag `2026.1120.185209-sb.<sha9>` and the image digests are recorded in the PR. No image goes to the cluster. If the run dies at bootstrap with an empty log, re-dispatch once.
- [ ] **Step 5: `.forgejo/DEPLOY-game-icons.md`**, for Charles. No agent runs any of it:
  1. Merge `feat-game-icons` into `main` (or deploy the branch tag above).
  2. In `~/projects/fluxer`: `scripts/pin-images.sh <tag>`; check that `FORK_IMAGES` covers api, worker, gateway and media-proxy; `kubectl apply -f k8s/50-core.yaml` (not `scripts/apply.sh`, which regenerates secrets); `scripts/upgrade.sh`. The gateway restart briefly disconnects clients.
  3. No DDL (Postgres KV), no secret, no new outbound host to open: unfurl and the media proxy already reach the internet.
  4. Checks: the admin limits page lists `feature_game_icons` at 1; `/.well-known/fluxer` has `features.game_icons: true`; Charles's checklist of spec §10 step 4.
  5. Off switch: `feature_game_icons` 0 for everyone. Rollback: the previous tag. Old clients ignore `icon`, and an old gateway drops `steam_app_id`.
- [ ] **Step 6:** open the PR `feat-game-icons` → `main` on `charles/fluxer`, titled `Game icons (server half)`, linking every server issue and the spec, with the PR body ending in the session's attribution lines. **Stop there: merging and deploying are Charles's.**
- [ ] **Commit** `docs(game-icons): docs, OpenAPI and the deploy notes`.
