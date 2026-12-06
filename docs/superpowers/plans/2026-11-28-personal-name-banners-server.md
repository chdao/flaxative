# Personal Name Banners — Server Half (fork) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Each user may upload `max_personal_nameplates` (default 1) member-list name banners of their own and wear one per community, or in all communities at once. Each community decides, with `nameplate_flags` bit 0, whether its member list displays them; where it does not, the member's row shows their community or instance banner choice there (the fallback slot). The server enforces all of it, so today's Flaxative, the web app and upstream keep working, and an old Flaxative draws a personal banner exactly as the community allows. Charles, 2026-11-28: "each user can upload its own name style banner? kind of like the profile banner?", "One per user is right.", "Yes, communities should have a setting to decide if they display personal banners.", and "Go" (spec §11 D1–D3).

**Architecture:** One fork branch, one PR into `main`.
- **API (TypeScript):**
  - a per-user table `user_nameplates` (stable slot ids); `owner_id` on `guild_nameplates_by_id` under `PERSONAL_SCOPE = 1n`;
  - a second member column `personal_nameplate_id` and its per-community index `guild_personal_nameplate_wearers`; `guilds.nameplate_flags`;
  - `PersonalNameplateService` (upload, replace, delete through `NameplateImageService`), the `/users/@me/nameplates` routes keyed by slot, `GET /guilds/{g}/members/@me/cosmetics`;
  - the wear check's personal steps P1–P4, and the extended member write;
  - `resolveMemberCosmetics` reading the personal row through a 10 s per-process cache, enforcing owner, limit, flag and blocklist at payload-build time, and falling back to the `nameplate_id` slot;
  - three new clearing-job kinds (`personal_replaced`, `personal_deleted`, `personal_display_changed`);
  - a per-minute cron `settlePersonalNameplates` that re-sends settled replaces, deletes retired pictures after a checked grace, and queues lost jobs again from a ledger;
  - the guild PATCH field with its flip limit; `clear_fields` `personal_nameplate` and the admin user response;
  - the limit key, the trait, the error, the capability in discovery and READY.
- **Gateway (Erlang):** `personal_nameplates` in READY's `gateway_features` only on the API's opt-in (`enabled_gateway_features`) and not disabled; `nameplate_flags` normalised as an integer guild field.
- **Media proxy (Rust):** no change; one contract test that a personal banner's URL is an ordinary `nameplates/` path.
- **Admin panel (`fluxer_admin`, Rust):** the user page's preview and the "Personal name banner" clear field.

**Tech Stack:** TypeScript (API, vitest with `createApiTestHarness`, the in-memory Cassandra executor, mock KV, `MockStorageService`), Erlang (gateway, eunit), Rust (media proxy test, `fluxer_admin`). `sharp` is already a dependency. **No new dependency.** A task that finds it needs one stops and asks.

**Spec:** `docs/superpowers/specs/2026-11-28-fluxer-native-personal-name-banners-design.md` in `charles/fluxer-native` (cited as *spec §n*; Charles's answers are *spec §11 D1–D3*; the plans' changes are marked "Amended 2026-11-28 (plans)" there). It builds on member cosmetics (`2026-11-25-fluxer-native-member-cosmetics-design.md`, *cosmetics spec §n*). The client half is `docs/superpowers/plans/2026-11-28-personal-name-banners-client.md` (*client plan*).

## Global Constraints

- **Tracking issue: charles/fluxer-native#1516.** Every commit of this plan carries `Refs charles/fluxer-native#1516` (and its task issue, if the orchestrator files one) and the trailer `Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>`. Task issues, if filed: label `task`, title `Personal banners S<N>: <name>`, first line "Server task (charles/fluxer, branch feat-personal-nameplates)", body linking #1516.
- **Repository.** Charles's checkout `~/src/fluxer` is **read-only for every agent** (its working tree is his): never check out, commit, stash or add a worktree there. Reading `git -C ~/src/fluxer show origin/main:<path>` after `git -C ~/src/fluxer fetch origin` is fine.
  - Clone once: `git clone ssh://git@git.forked.io/charles/fluxer.git ~/src/fluxer-personal` (the orchestrator does this before Task 1).
  - Base: **`origin/main` = `b9d1907e4`** (member cosmetics plus game icons). The orchestrator cuts and pushes **`feat-personal-nameplates`** from it.
  - Task branches `personal-s<N>-<slug>` from `origin/feat-personal-nameplates`; worktrees `~/src/fluxer-personal-wt/s<N>`.
  - A task ends with its branch pushed and reviewed; the orchestrator merges it into `feat-personal-nameplates` and pushes. There is **one** fork PR, `feat-personal-nameplates` → `main`, opened in Task 12. **It is not merged and nothing is deployed: both are Charles's call.**
  - Never `git stash`. Never force-push `feat-personal-nameplates`. Delete each task branch and worktree when it is merged.
- **Never contact `fluxer.forked.io`** (or any other live instance) from a test, script or agent. Every test runs on the in-memory harness, the mock KV and `MockStorageService`; pictures are generated in the test with `sharp`.
- **Names, exactly as the spec:**
  - Constants (`packages/constants/src/CosmeticsConstants.ts`): `PERSONAL_SCOPE = 1n`; `MAX_PERSONAL_NAMEPLATES = 1` (the limit default); `PERSONAL_NAMEPLATES_CEILING = 10` (the most slots any limit can give, the metadata `max`); `PERSONAL_NAMEPLATE_CACHE_TTL_MS = 10_000`, `PERSONAL_NAMEPLATE_CACHE_MAX = 4_096`; `PERSONAL_NAMEPLATE_SETTLE_MS = 15_000`; `PERSONAL_NAMEPLATE_RETIRE_GRACE_MS = 120_000`; `PERSONAL_JOB_RETRY_MS = 900_000`; `PERSONAL_CRON_BATCH = 100`; `NAMEPLATE_FLAGS = {HIDE_PERSONAL_NAMEPLATES: 1, HIDE_EXTERNAL_NAMEPLATES: 2}`; `NAMEPLATE_FLAGS_SUPPORTED = 1` (bit 1 is reserved for #1494 and refused until then, spec §11 D3); `NAMEPLATE_FLAG_FLIPS = {limit: 4, windowMs: 600_000}`.
  - Limit key `max_personal_nameplates`: scope `user`, category `expressions`, label "Personal Name Banners", description "Name banners each user may upload for themselves (0 turns uploading and display off)", `unit: 'count'`, `min: 0`, `max: PERSONAL_NAMEPLATES_CEILING`, `isToggle: false`; default 1 in the restricted and stock defaults. `nameplate_upload_max_size` scope `guild` → `both` (spec §5.2).
  - Trait `no_personal_nameplates` in `UserTraits` (`packages/constants/src/UserTraitConstants.ts`), admin-assignable (not server-managed).
  - Error `MAX_PERSONAL_NAMEPLATES` (400), class `MaxPersonalNameplatesError`, wherever `MAX_GUILD_NAMEPLATES` is registered.
  - Routes (spec §5.7, Amended): `GET /users/@me/nameplates`; `POST /users/@me/nameplates` `{image}`; `PUT /users/@me/nameplates/{slot}` `{image}`; `DELETE /users/@me/nameplates/{slot}`; `GET /guilds/{g}/members/@me/cosmetics`. Changed: `PUT /guilds/{g}/members/@me/cosmetics` and `PUT /users/@me/cosmetics/everywhere` take `personal_nameplate_id`; `DELETE /guilds/{g}/members/{u}/cosmetics` takes `personal_nameplate`; `PATCH /guilds/{g}` takes `nameplate_flags`.
  - Wire: `cosmetics.nameplate.personal: true` (present only on a personal banner); guild object `nameplate_flags` (~~omitted when 0~~ always sent, 0 included: Amended 2026-11-28 (review), the gateway merges `GUILD_UPDATE` into its stored guild); `PersonalNameplate = {id, asset, animated, slot, worn_in_count}`; `MyGuildCosmeticsResponse = {nameplate_id, personal_nameplate_id, name_font_id, personal_displayed}`; everywhere answer `{guild_count, skipped_count, hidden_count}`.
  - Capability: `features.personal_nameplates` (discovery); `"personal_nameplates"` in READY `gateway_features`, present only when the session data's `enabled_gateway_features` lists it and `disabled_gateway_features` does not.
  - Rate-limit buckets (`GuildRateLimitConfig.ts`, next to `COSMETICS_CATALOGUE`): `PERSONAL_NAMEPLATE_UPLOAD` `user:personal_nameplate:upload` 5 per 10 min (POST and PUT together); `PERSONAL_NAMEPLATE_DELETE` `user:personal_nameplate:delete` 10 per 10 min; `PERSONAL_NAMEPLATE_LIST` `user:personal_nameplate:list` 30 per 10 s; `MY_GUILD_COSMETICS_GET` `guild:member_cosmetics:get` 30 per 10 s.
  - KV keys (no user id in any of them): `personal_nameplate:settle` (sorted set; member the banner id; score the due time), `personal_nameplate:retired` (sorted set; member the storage key `nameplates/{id}/{digest}`), `personal_nameplate:jobs` (sorted set, the ledger; member `replaced:{id}`, `deleted:{id}` or `display:{guildId}`; score the time to queue it again). The per-user lock `cosmetics:personal:{userId}` (10 s) guards slot reads and writes only, never an encode.
  - Worker: task `settlePersonalNameplates` on the `batch` lane, cron `'20 * * * * *'` with `{ledger: false}`; clearing-job kinds `personal_replaced {nameplateId}`, `personal_deleted {nameplateId}`, `personal_display_changed {guildId}` in `ClearJobPayload`.
- **Lessons from game icons, binding here** (each is pinned by a Review Focus test):
  - **(a) Stored pictures are deleted only after a re-check at deletion time, and never on a discarded or raced write.** Nothing in this plan calls `NameplateImageService.deleteMedia` or `deleteObject` on a personal picture directly. Every personal picture that stops being current (replaced, deleted, discarded upload, failed row write, account deletion) goes into `personal_nameplate:retired`; only `settlePersonalNameplates` deletes it, once due, and only if no `user_nameplates` row and no `guild_nameplates_by_id` row names that digest for that id **when the cron runs**. Content-hashed keys make the re-check necessary: re-uploading the same picture into the same slot gives the same key.
  - **(b) No id that pairs a user with content goes into a URL path, a log line, a `Debug`/`toString`, or a job payload.** Routes use the slot, never the banner id. Job payloads and KV members carry a banner id or a guild id, never with a user id; the "everywhere" job carries the slot (spec §5.3, Amended). Log lines name the banner id or the user id, never both, and never a hash with a user id. Pinned by `logs_never_pair_user_and_personal_banner` (Task 9) and `no_route_path_holds_a_banner_id` (Task 7).
  - **(c) What a client remembers and re-sends after a reconnect or resume must survive the round trip, and capability-gated fields are only advertised when this server can serve them.** `nameplate_flags` survives the API's guild response, the RPC guild data, the gateway's normalisation, READY and `GUILD_UPDATE`, with its unknown bits kept; the PATCH keeps the stored bits it does not change. READY's flag needs the API's opt-in, so a mixed deploy never advertises routes the API lacks. Pinned by `nameplate_flags_round_trips_through_the_gateway` (Task 2) and `patch_keeps_bits_it_does_not_set` (Task 10).
  - **(d) The worker has no real delayed jobs** (`runAt` is a NAK with delay and holds a `maxAckPending` slot). No job in this plan uses `runAt`. Grace periods are KV sorted sets drained by the per-minute cron, at most `PERSONAL_CRON_BATCH` entries per set per run. Every "one update per community" fan-out is one job that pages its index in pages of 100 with 10 updates in flight, and is rate-limited at its source: replaces at 5 per 10 min per user (≤ 200 communities each), flag flips at 4 per 10 min per community. Pinned by `no_personal_job_uses_run_at` and `cron_run_is_bounded` (Task 9).
  - **(e) Every read of a whole partition has a page or a limit.** `user_nameplates` reads take `limit PERSONAL_NAMEPLATES_CEILING`; wearer walks page with a cursor (`WearerPaging`), never restarting from the first page; the admin list of a user's banners is the same bounded read. Pinned by the Postgres KV plan test (Task 4), which also asserts each read has a `limit`.
  - **(f) "Off" in the admin's limits:** a rule with filters only ever raises a value. Off for everyone is `max_personal_nameplates` at 0 **in every rule that mentions it** (the stock `premium` rule included); off for one user is the trait `no_personal_nameplates`, checked in code. Pinned by `trait_rule_at_zero_does_not_lower_the_limit` and `no_personal_nameplates_trait_refuses_upload_and_wear` (Task 7).
  - **(g) Every mixed-version pair of a rolling deploy, and the rollback, is stated** in "Mixed versions and rollback" below, and the deploy notes repeat it.
  - **(h) Cross-component contracts are fixtures read by both sides**: `packages/constants/fixtures/personal_nameplates/` (Task 1), read by the API, gateway and media-proxy tests, and vendored byte for byte by the client (client plan Task 1).
- **Production database is the Postgres key-value backend** (`FLUXER_DATABASE_BACKEND=postgres`): no DDL; rows are created on first write; an upsert merges columns into the stored row (`kv.row_data || EXCLUDED.row_data`), so a column old code does not know survives its writes. Every new statement is one `PostgresKvQueryExecutor` plans as a key read or a key-prefix range. The Cassandra target schema `tools/dev/cassandra_target_schema.json` is still updated, for dev.
- **Registries are append-only and conflicts keep both sides:** `LIMIT_KEYS`, `LIMIT_KEY_SCOPES`, `LIMIT_KEY_METADATA`, `LimitDefaults`, `ApiErrorCodes`, `ErrorCodeMappings`, `UserTraits`, `WorkerTaskRegistry`, `WorkerLaneConfig`, `WorkerMain.registerCronJobs`, `Tables.ts`, `CosmeticsTypes.ts`, `cassandra_target_schema.json`, `ControllerRegistry.ts`, `GuildRateLimitConfig.ts`, `GUILD_SETTINGS_AUDIT_KEYS`, `fluxer_admin/openapi-admin.json`, `fluxer_api/src/api/openapi/openapi.json` (regenerated with `pnpm openapi:generate`, never hand-merged).
- **Checks, run locally in the task's worktree** (Task 12 runs them all on the whole branch):
  - Once per worktree: `pnpm install --frozen-lockfile`.
  - API: `pnpm --filter fluxer_api exec vitest run <files>`; `pnpm typecheck`; `pnpm lint`.
  - Packages: `pnpm --filter @fluxer/constants test`, `pnpm --filter @fluxer/limits test`, `pnpm --filter @fluxer/schema test`, `pnpm --filter @fluxer/errors test`.
  - OpenAPI, for any task adding or changing a route or schema: `pnpm openapi:generate`, then `pnpm openapi:validate`.
  - Gateway: inside `erlang:28.5.0.8-slim`, worktree mounted, `--user "$(id -u):$(id -g)" -e HOME=/tmp`: `rebar3 compile`, `rebar3 eunit --module=<m>`.
  - Media proxy and admin: `CARGO_BUILD_JOBS=6 cargo test -p fluxer-media-proxy` / `cargo test -p fluxer_admin` (and `cargo clippy -p <crate> -- -D warnings`) with the worktree's own `target/`, deleted when the task is merged. Media proxy native libraries: `make native-deps` into the worktree's `dist/` (never system-wide) or the Dockerfile's builder stage.
  - Each task's report lists what it ran and what it could not.
- **Resource rules (2026-11-24 incident):** at most **4 compiling agents across all workflows** (client and server together), each with `CARGO_BUILD_JOBS=6 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0`. Check `free -g` (≥ 20 GB available) and `df -h /home` (≥ 300 GB free) before a wave. No binaries or large logs in `/tmp` or the scratchpad. Server images are built **only by the fork's CI**, never locally.

## Decisions made in the plan

The spec leaves these to the plan, or the plan found it had to change the spec (each change is marked "Amended 2026-11-28 (plans)" in the spec). Each is final for the tasks below.

1. **One branch, no task PRs on the fork**, as for game icons: task branches are reviewed (in the task issue or #1516) and merged by the orchestrator into `feat-personal-nameplates`; only `feat-personal-nameplates` → `main` is a PR.
2. **Slots, not ids, in the paths** (spec §5.7, Amended; lesson b). `{slot}` is an integer `0 ≤ slot < PERSONAL_NAMEPLATES_CEILING`.
3. **Deletion is checked and delayed by KV sets, not `runAt`** (spec §5.1, §5.6, §6.4, Amended; lessons a and d). The replace's job runs at once (member updates in displayed communities, from a fresh row read, priming this process's cache); the "settle" pass re-sends them 15 s later from the cron, so an update another process built from its 10 s cache is overwritten; the retired picture is deleted no sooner than 2 min after it was retired, by the cron, after its check. A personal deletion never goes through `IAssetDeletionQueue`: an old worker's queue would delete a `nameplates/` key without a check (its `inferAssetReferencesFromS3Key` knows no `nameplates/` reference), so the retired set is a key old code never reads.
4. **A delete is the new kind `personal_deleted`** (spec §5.1, Amended): an old worker's `finishNameplateDeletion` would delete the `by_id` row and lose the stable id. Its end (`finishPersonalNameplateDeletion`) retires the picture, sets the slot `empty`/`hash = null` and keeps both rows (`by_id.available = false`).
5. **The job ledger** (`personal_nameplate:jobs`): every personal job is written there before it is queued and removed when it finishes; the cron queues again any entry `PERSONAL_JOB_RETRY_MS` overdue. Lost jobs (an old worker terminated an unknown kind, a redeploy, a crash) therefore run after the roll forward. Jobs stay idempotent. **Amended 2026-11-28 (review):** one entry stands for every copy of a job, so `ledgerAdd` answers the score it wrote (strictly increasing per instance), every personal job carries it as `ledgerAt`, and `ledgerDone(entry, ledgerAt)` removes the entry only while it still has that score (a job without `ledgerAt` removes it as before). Pinned by `first_walk_finishing_does_not_drop_a_later_flips_ledger_entry` and `first_replace_job_finishing_does_not_drop_the_settle_jobs_ledger_entry`.
6. **Resolve also checks the community's blocklist** for the personal id (spec §5.5, Amended), with the guild already in hand for its flags.
7. **Per-user stop is the trait `no_personal_nameplates`**, checked in code at upload, replace and save (spec §5.7, Amended; lesson f). Display needs no check: the admin removal deletes what is there, and the trait stops a new one.
8. **The capability is per instance and needs the API's opt-in at the gateway** (spec §5.7, Amended): `personalNameplatesAvailable()` is `memberCosmeticsAvailable() && featureAvailableToSomeone('max_personal_nameplates')` (a count key: "available" is ≥ 1 for some context). The session data always carries `enabled_gateway_features: ['personal_nameplates']` from a new API; `disabled_gateway_features` adds `personal_nameplates` when it is off for everyone. A user at limit 0 keeps the capability so they can still list and delete.
9. **Replace and the slot row.** Under the per-user lock: re-read the slot; if it is no longer `active`, the new upload is retired and the answer is `UNKNOWN_NAMEPLATE`; else write the new hash and retire the hash that is current at that moment (last write wins). A row write that fails retires the new upload. No version compare is needed beyond the lock; `version` still increments for the audit.
10. **The display switch's PATCH accepts bit 0 only** until #1494 (spec §11 D3): any other bit set in the request answers `INVALID_FORM_BODY`; the stored value's other bits are kept (`next = (stored & ~SUPPORTED) | (requested & SUPPORTED)`). A flip counts against `NAMEPLATE_FLAG_FLIPS` per community through `rateLimit.checkLimit` (`identifier: nameplate_flags:{guildId}`), answered 429 like a route limit; a PATCH that does not change the bit costs nothing.
11. **The report snapshot extra (spec §6.3) is in Task 11 only if it is one more `cloneProfileAssetForReport` call** with a new asset label; if it needs a new asset kind in the report schema or the admin report view, it is a `follow-up` issue instead.
12. **`worn_in_count`** is `NameplateRepository.countWearers(id)` (one bounded partition count, ≤ the owner's community count), cached as `countWearersCached` is.

---

## Review Focus

The failure modes most likely to bite real users that no single task's tests exercise. Each is pinned by a named test in the task that owns the code.

1. **A picture someone still wears, or uploads again, is deleted** (raced replace, same-picture re-upload, discarded upload, old worker). Pinned:
   - `retired_picture_named_again_is_kept` (Task 9)
   - `same_picture_reuploaded_into_the_slot_survives_its_old_deletion` (Task 9)
   - `racing_replaces_retire_every_loser_and_keep_the_winner` (Task 7)
   - `no_personal_picture_is_deleted_directly` (Task 9: a spy on `deleteMedia`/`deleteObject` across every test of the file)
2. **Someone else's banner, a blocked one, or a hidden one reaches a viewer.** Pinned:
   - `owner_mismatch_is_never_emitted` (Task 6)
   - `hidden_community_gets_the_fallback` (Task 6)
   - `blocked_personal_id_is_not_emitted_even_if_still_worn` (Task 6)
   - `another_users_id_answers_unknown_nameplate` (Task 8)
3. **A user and their banner are paired in a path, a log or a job.** Pinned:
   - `no_route_path_holds_a_banner_id` (Task 7)
   - `everywhere_job_carries_the_slot_not_the_id` (Task 8)
   - `logs_never_pair_user_and_personal_banner` (Task 9)
4. **A replace leaves viewers on the old (then deleted) picture**, or a flip leaves the old display. Pinned:
   - `settle_pass_overwrites_an_update_built_from_a_stale_cache` (Task 9)
   - `replace_job_reads_the_row_not_the_cache` (Task 9)
   - `flip_resends_every_wearer_and_removes_stale_index_rows` (Task 10)
5. **The worker stalls or a fan-out runs away.** Pinned:
   - `no_personal_job_uses_run_at` (Task 9)
   - `cron_run_is_bounded` (Task 9)
   - `fifth_flip_in_ten_minutes_is_refused` (Task 10)
6. **The capability says yes while this server cannot serve it** (mixed deploy), or a flag is lost on the way to a client. Pinned:
   - `ready_lists_personal_nameplates_only_on_opt_in` (Task 2)
   - `nameplate_flags_round_trips_through_the_gateway` (Task 2)
   - `ready_drops_personal_nameplates_when_off_for_everyone` (Task 5)
7. **The admin's off switch does not switch off.** Pinned:
   - `trait_rule_at_zero_does_not_lower_the_limit` (Task 7)
   - `zero_in_every_rule_turns_it_off_for_everyone` (Task 5)

## Mixed versions and rollback

API and worker share the `api` image but roll as separate deployments; the gateway rolls separately. Every pair, and what this plan does about it (the deploy notes of Task 12 repeat this table):

| Pair | What happens | Why it is safe |
|---|---|---|
| new API, old worker | `personal_replaced`/`personal_deleted`/`personal_display_changed` fail the old zod union and terminate; `applyCosmeticsEverywhere` drops the unknown `personalSlot` (a personal-only request is "superseded", nothing written); a `blocked` job leaves the personal column and removes its index row | the ledger queues each lost job again after the roll forward (Decision 5); resolve checks the blocklist itself (Decision 6); the everywhere loss is visible to the user (their banner is not applied) and they can press again |
| old API, new worker | old API queues only old kinds; the new worker's personal-aware `clearPatch` handles them | nothing new is asked of old code |
| new API, old gateway | READY has no `personal_nameplates` (the old gateway lists fixed features); the member key `personal` and the guild key `nameplate_flags` pass through untouched | clients do not use the feature over that connection |
| old API, new gateway | no `enabled_gateway_features` in the session data, so READY does not list `personal_nameplates` | Decision 8 |
| new and old API pods side by side | an old pod builds member payloads without the personal slot (viewers see the fallback until the next update from a new pod); an old pod's guild PATCH drops `nameplate_flags`; an old pod's reset `{nameplate: true}` clears only the community slot | visible only during the roll; no data is lost |
| rollback (all images) | personal choices vanish from payloads; `PERSONAL_SCOPE` rows cannot be worn by old code (`hasGuildMember(1, …)` is false); the cron does not exist, so retired pictures stay stored and nothing is deleted unchecked; ledger and sets stay in KV; the personal column and `nameplate_flags` survive old writes (merge upserts) | roll forward resumes the ledger and the sets; pinned by `old_shape_member_upsert_keeps_personal_column` (Task 4) and `old_wear_check_refuses_personal_scope` (Task 8) |
| admin panel new, API old | the clear field `personal_nameplate` answers `INVALID_FORM_BODY` | harmless |

## Dependency graph and waves

```text
Task ← depends on
1 ← —            5 ← 1            9 ← 7, 8
2 ← 1            6 ← 4            10 ← 6, 9
3 ← 1            7 ← 4            11 ← 9
4 ← 1            8 ← 6, 7         12 ← all
```

| Wave | Tasks | What lands |
|---|---|---|
| s1 | 1 | constants, limit key, trait, error, schemas, rate limits, shared fixtures |
| s2 | **2, 3, 4, 5 in parallel** | gateway; media-proxy contract test; tables and repositories; capability |
| s3 | **6, 7 in parallel** | resolve (what viewers receive); personal upload routes |
| s4 | 8 | wearing, the fallback, the moderator reset |
| s5 | 9 | jobs, ledger, cron, checked deletion, account deletion |
| s6 | **10, 11 in parallel** | community switch; admin removal and panel |
| s7 | 12 | docs, OpenAPI, SYNC-NOTES, deploy notes, whole-branch checks, the PR |

Tasks 2 (Erlang) and 3 (Rust) touch nothing the TypeScript tasks touch. Tasks 6 and 7 share only `CosmeticsConstants.ts` imports. Tasks 10 and 11 touch disjoint files (guild operations versus admin). Within the 4-agent cap.

## File structure

New in the fork:
- `packages/constants/fixtures/personal_nameplates/{README.md,member_with_personal.json,guild_with_nameplate_flags.json,my_nameplates.json,my_guild_cosmetics.json,everywhere_answer.json,storage_key.txt}`
- `packages/errors/src/domains/cosmetics/MaxPersonalNameplatesError.ts`
- `fluxer_api/src/api/cosmetics/{PersonalNameplateRepository,PersonalNameplateService,PersonalNameplateController,PersonalNameplateCache,PersonalRetirement,PersonalDisplaySwitch,PersonalNameplateAvailability}.ts`
- `fluxer_api/src/api/worker/tasks/SettlePersonalNameplates.ts`
- `fluxer_api/src/api/cosmetics/tests/{PersonalNameplateRoutes,PersonalNameplateResolve,PersonalWearing,PersonalJobs,PersonalDisplaySwitch,PersonalFixtures,PersonalNameplatesOpenApi}.test.ts`, `fluxer_api/src/api/database/tests/PersonalNameplatesPostgresKvPlan.test.ts`, `fluxer_api/src/api/instance/tests/PersonalNameplatesDiscovery.test.ts`, `fluxer_api/src/api/admin/tests/PersonalNameplatesAdmin.test.ts`
- `fluxer_gateway/test/personal_nameplates_features_tests.erl`
- `.forgejo/DEPLOY-personal-name-banners.md`

---

### Task 1: Constants, the limit key, the trait, the error, the schemas, the rate limits, the shared fixtures

**Depends on:** — · **Component:** `packages/*`, `fluxer_api` (rate-limit config only), `fluxer_admin/openapi-admin.json`

**Files:**
- Modify:
  - `packages/constants/src/CosmeticsConstants.ts`: every constant of Global Constraints.
  - `packages/constants/src/LimitConfigMetadata.ts`: `max_personal_nameplates` in `LIMIT_KEYS` (alphabetical), `LIMIT_KEY_SCOPES` (`user`) and `LIMIT_KEY_METADATA`; `nameplate_upload_max_size` scope `both`.
  - `packages/limits/src/LimitDefaults.ts`: `max_personal_nameplates: MAX_PERSONAL_NAMEPLATES` in restricted (and so stock).
  - `packages/constants/src/UserTraitConstants.ts`: `NO_PERSONAL_NAMEPLATES: 'no_personal_nameplates'`.
  - `packages/constants/src/ApiErrorCodes.ts`, `packages/errors/src/i18n/ErrorCodeMappings.ts`, and every other file that registers `MAX_GUILD_NAMEPLATES` (find them with `git grep -l MAX_GUILD_NAMEPLATES`, skipping `fluxer_app`): `MAX_PERSONAL_NAMEPLATES`.
  - `packages/schema/src/domains/cosmetics/CosmeticsSchemas.ts`: the schemas below. `MemberCosmeticsUpdateRequest` gains `personal_nameplate_id: SnowflakeType.nullable().optional()`; `MemberCosmeticsResetRequest` gains `personal_nameplate: z.boolean().optional()`; `CosmeticsEverywhereResponse` gains `hidden_count`.
  - `packages/schema/src/domains/guild/GuildMemberSchemas.ts`: the nameplate part of `MemberCosmeticsResponse` gains `personal: z.literal(true).optional()`.
  - `packages/schema/src/domains/guild/GuildResponseSchemas.ts` (`nameplate_flags: z.number().int().min(0).optional()`) and `GuildRequestSchemas.ts` (`nameplate_flags: z.number().int().min(0).max(2_147_483_647).optional()` on `GuildUpdateRequest`).
  - `fluxer_api/src/api/rate_limit_configs/GuildRateLimitConfig.ts`: the four buckets.
  - `fluxer_admin/openapi-admin.json`: the limit key enum gains `max_personal_nameplates`.
- Create: `packages/errors/src/domains/cosmetics/MaxPersonalNameplatesError.ts`; `packages/constants/fixtures/personal_nameplates/*` (File structure) with a README naming, for each file, the tests on each side that read it (as the game icons README does), including "vendored by charles/fluxer-native under `fixtures/cosmetics/personal/`".
- Test: `packages/constants/src/tests/CosmeticsConstants.test.ts` (extend), `packages/limits/src/__tests__/CosmeticsLimitDefaults.test.ts` (extend), `packages/errors/src/__tests__/CosmeticsErrors.test.ts` (extend), `packages/schema/src/domains/cosmetics/CosmeticsSchemas.test.ts` (create or extend), `fluxer_api/src/api/rate_limit_configs/tests/CosmeticsRateLimits.test.ts` (extend)

**Produces:**
```ts
export const PersonalNameplateSlotParam = z.object({slot: z.coerce.number().int().min(0).max(PERSONAL_NAMEPLATES_CEILING - 1)});
export const PersonalNameplateUploadRequest = z.object({image: z.string()});        // data URI or bare base64, as NameplateCreateRequest
export const PersonalNameplateResponse = z.object({id: SnowflakeStringType, asset: z.string(), animated: z.boolean(), slot: z.number().int(), worn_in_count: z.number().int()});
export const PersonalNameplateListResponse = z.object({nameplates: z.array(PersonalNameplateResponse),
  limits: z.object({max_personal_nameplates: z.number().int(), upload_max_bytes: z.number().int()})});
export const MyGuildCosmeticsResponse = z.object({nameplate_id: SnowflakeStringType.nullable(), personal_nameplate_id: SnowflakeStringType.nullable(),
  name_font_id: SnowflakeStringType.nullable(), personal_displayed: z.boolean()});
export class MaxPersonalNameplatesError extends BadRequestError {}   // code MAX_PERSONAL_NAMEPLATES
```

- [ ] **Step 1: Failing tests.**
  - `limit_key_max_personal_nameplates_matches_spec`: scope `user`, category `expressions`, unit count, `min` 0, `max` 10, label and description present (so the limits page lists it).
  - `max_personal_nameplates_defaults_to_1_stock_and_restricted`.
  - `nameplate_upload_max_size_is_both_scoped`; `guild_context_upload_size_unchanged_for_stock_rules`: with the stock rules, a guild-context resolution of `nameplate_upload_max_size` is 4 MiB, as before.
  - `nameplate_flags_constants`: bit values 1 and 2; `NAMEPLATE_FLAGS_SUPPORTED === 1`.
  - `trait_is_not_server_managed`: `isServerManagedTrait('no_personal_nameplates') === false` (an admin can assign it).
  - `max_personal_nameplates_error_is_400_with_code`.
  - Schemas: `slot_param_accepts_0_to_9`, `slot_param_refuses_10_negative_float_text`; `update_request_accepts_personal_id_null_and_absent`; `reset_request_accepts_personal_nameplate`; `member_cosmetics_personal_is_true_or_absent` (`false` refused); `guild_update_nameplate_flags_is_a_non_negative_int`.
  - `personal_rate_limits_match_spec`: the four buckets' names and configs.
  - `fixtures_parse_with_the_schemas`: each JSON fixture parses with its schema (`member_with_personal.json` as `GuildMemberResponse`, `guild_with_nameplate_flags.json` as `GuildResponse`, and so on); `storage_key.txt` is `nameplates/<snowflake>/<8 hex>`.
- [ ] **Step 2:** run → FAIL. **Step 3:** implement. **Step 4:** run → PASS; `pnpm typecheck`, `pnpm lint`, the package test commands.
- [ ] **Step 5: Commit** `feat(personal-banners): constants, limit key, trait, error, schemas, rate limits, fixtures`.

### Task 2: Gateway: the opt-in feature and `nameplate_flags`

**Depends on:** 1 (the fixtures) · **Component:** `fluxer_gateway` (Erlang)

**Files:**
- Modify:
  - `fluxer_gateway/src/session/session_ready_dispatch.erl`: `gateway_features()` stays the always-on list; `gateway_features/1` appends each **opt-in** feature (`[<<"personal_nameplates">>]`) only when `enabled_gateway_features` in the session data is a list holding it, then removes `disabled_gateway_features` as today. `enabled_gateway_features` is stripped from READY like `disabled_gateway_features`. The comment names both keys.
  - `fluxer_gateway/src/guild/guild_data_normalize.erl`: `<<"nameplate_flags">>` joins the `normalize_int_fields` list of `guild/1` (a non-integer value is dropped, as for the others).
- Create: `fluxer_gateway/test/personal_nameplates_features_tests.erl`
- Modify test: `fluxer_gateway/test/member_cosmetics_features_tests.erl` (its expectations of the list stay true)

**Produces:** `-spec gateway_features(map()) -> [binary()].` (unchanged signature; opt-in rule added)

- [ ] **Step 1: Failing tests.**
  - `ready_lists_personal_nameplates_only_on_opt_in` (**Review Focus 6**): no key → absent; `enabled_gateway_features => [<<"personal_nameplates">>]` → present, after `game_icons`; opt-in plus `disabled_gateway_features => [<<"personal_nameplates">>]` → absent; garbage values (`<<"x">>`, a map) → absent.
  - `enabled_key_never_reaches_ready`: the READY map has neither `enabled_gateway_features` nor `disabled_gateway_features`.
  - `nameplate_flags_round_trips_through_the_gateway` (**Review Focus 6**, lesson c): `guild_with_nameplate_flags.json` (Task 1) through `guild_data_normalize:guild/1` keeps `nameplate_flags` with every bit (including bit 1 and an unknown bit 4); a string value `<<"3">>` becomes 3; `null` and a negative are dropped; a guild without the key stays without it.
  - `member_cosmetics_personal_key_passes_through`: `member_with_personal.json`'s member map through the member normalisation keeps `cosmetics.nameplate.personal`.
  - Existing `member_cosmetics_features_tests` and `game_icons_features_tests` pass unchanged.
- [ ] **Step 2–4:** FAIL → implement → PASS (`rebar3 compile`; `rebar3 eunit --module=personal_nameplates_features_tests`, `--module=member_cosmetics_features_tests`, `--module=game_icons_features_tests`).
- [ ] **Step 5: Commit** `feat(gateway): personal_nameplates feature on opt-in; nameplate_flags guild field`.

### Task 3: Media proxy: a personal banner's URL is a nameplate URL

**Depends on:** 1 (the fixture) · **Component:** `fluxer_media_proxy` (Rust), tests only

**Files:**
- Modify test: `fluxer_media_proxy/src/server/asset_path.rs` (unit tests module)

- [ ] **Step 1: Failing test, then make it pass without product code.**
  - `personal_banner_key_parses_as_nameplate`: the path built from `packages/constants/fixtures/personal_nameplates/storage_key.txt` (read with `include_str!` from the repository root, as the game icons key test does) plus `.webp`, still and with `?animated=true`, parses as `AssetKind::Nameplate` with that storage key.
  - If it fails, **stop and report**: the spec assumes no media-proxy change (spec §3.1 "Media", §5.1).
- [ ] **Step 2:** `CARGO_BUILD_JOBS=6 cargo test -p fluxer-media-proxy asset_path`; `cargo clippy -p fluxer-media-proxy -- -D warnings`.
- [ ] **Step 3: Commit** `test(media-proxy): personal banner keys are nameplate keys`.

### Task 4: Tables, columns, rows and repositories

**Depends on:** 1 · **Component:** `fluxer_api`

**Files:**
- Modify:
  - `fluxer_api/src/api/database/types/CosmeticsTypes.ts`: `UserNameplateRow` (`user_id, nameplate_id, slot, hash: string | null, animated, size_bytes, created_at, updated_at, state: 'active' | 'deleting' | 'empty', version`) and its `USER_NAMEPLATE_COLUMNS`; `NameplateByIdRow.owner_id?: bigint | null` and the column; `GuildPersonalWearerRow` (`guild_id, user_id, nameplate_id`) and its columns.
  - `fluxer_api/src/api/database/types/GuildTypes.ts`: `GuildMemberRow.personal_nameplate_id?: bigint | null`, `GuildRow.nameplate_flags?: number | null`, and both column lists.
  - `fluxer_api/src/api/models/GuildMember.ts` (`personalNameplateId`, in `toRow`), `fluxer_api/src/api/models/Guild.ts` (`nameplateFlags: number`, 0 when absent, in `toRow` as `null` when 0).
  - `fluxer_api/src/api/Tables.ts`: `UserNameplates = defineTable<UserNameplateRow, 'user_id' | 'nameplate_id', 'user_id'>` (partition `['user_id']`), `GuildPersonalNameplateWearers = defineTable<GuildPersonalWearerRow, 'guild_id' | 'user_id', 'guild_id'>`.
  - `tools/dev/cassandra_target_schema.json`: both tables, the three new columns.
  - `fluxer_api/src/api/cosmetics/NameplateRepository.ts`: `byIdRow` carries `owner_id`; `createPersonalById(row)` and `setPersonalById(id, {hash, animated, available})` (by-id row only, no `guild_nameplates` row; spec §5.1).
- Create: `fluxer_api/src/api/cosmetics/PersonalNameplateRepository.ts`; `fluxer_api/src/api/cosmetics/PersonalNameplateCache.ts` (the by-id cache that resolve reads and writers prime: `PERSONAL_NAMEPLATE_CACHE_TTL_MS`, `PERSONAL_NAMEPLATE_CACHE_MAX`, reads batched per event-loop turn like `readUserBatched`; here so that Tasks 6 and 7 can run in parallel)
- Test: `fluxer_api/src/api/database/tests/PersonalNameplatesPostgresKvPlan.test.ts`, `fluxer_api/src/api/cosmetics/tests/CosmeticsRepository.test.ts` (extend)

**Produces:**
```ts
class PersonalNameplateRepository {
  listSlots(userId: UserID): Promise<Array<UserNameplateRow>>;              // one partition read, limit PERSONAL_NAMEPLATES_CEILING, slot order
  getSlot(userId: UserID, slot: number): Promise<UserNameplateRow | null>;  // from listSlots (≤ 10 rows); no secondary index
  upsertSlot(row: UserNameplateRow): Promise<void>;
  deleteAllSlots(userId: UserID): Promise<void>;                            // account deletion only
  addGuildWearer(guildId: GuildID, userId: UserID, nameplateId: bigint): Promise<void>;
  removeGuildWearer(guildId: GuildID, userId: UserID): Promise<void>;
  listGuildWearers(guildId: GuildID, afterUserId?: UserID, limit?: number): Promise<Array<GuildPersonalWearerRow>>; // cursor pages of WEARER_PAGE_SIZE
}
// PersonalNameplateCache.ts
export function getPersonalById(id: bigint): Promise<NameplateByIdRow | null>;
export function primePersonalById(row: NameplateByIdRow): void;                  // writers in this process
export function forgetPersonalById(id: bigint): void;
export function clearPersonalNameplateCacheForTesting(): void;
```

- [ ] **Step 1: Failing tests.**
  - `personal_queries_are_planned_by_postgres_kv`: every statement of `PersonalNameplateRepository`, the new `NameplateRepository` methods, a `guild_members` patch of `personal_nameplate_id` and a `guilds` patch of `nameplate_flags` goes through `buildCandidatePlan` and plans as a key read or a key-prefix range, as `CosmeticsPostgresKvPlan.test.ts` checks (reuse its `RecordingExecutor`).
  - `every_partition_read_has_a_limit` (lesson e): each recorded `select` on `user_nameplates` and `guild_personal_nameplate_wearers` binds a `limit`.
  - `slot_rows_round_trip_with_every_column`, including `hash: null` and each `state`.
  - `list_slots_is_in_slot_order_and_bounded`: 12 rows written → 10 returned.
  - `guild_wearers_page_with_a_cursor`: 250 rows → pages of 100, 100, 50, never repeating; the second page's read starts after the cursor (not from the first row).
  - `by_id_owner_id_round_trips`; `community_by_id_rows_have_no_owner`.
  - `old_shape_member_upsert_keeps_personal_column` (rollback): through the Postgres KV executor's merge semantics (`PostgresKvQueryExecutor` with its test client, or the in-memory executor if it implements the merge; the test says which), a member row written with `personal_nameplate_id`, then upserted with a row object lacking the column (as old code writes) → the column is still there.
  - `guild_nameplate_flags_absent_reads_as_0`.
  - `cache_expires_after_10s_and_forget_drops_at_once` (injected clock); `cache_batches_reads_of_one_turn`: 300 lookups of 3 ids in one turn → 3 by-id reads; `cache_holds_at_most_4096`; `prime_replaces_a_cached_row`.
- [ ] **Step 2–4:** FAIL → implement → PASS; `pnpm typecheck`.
- [ ] **Step 5: Commit** `feat(personal-banners): tables, columns and repositories`.

### Task 5: The capability: discovery and READY

**Depends on:** 1 · **Component:** `fluxer_api`

**Files:**
- Create: `fluxer_api/src/api/cosmetics/PersonalNameplateAvailability.ts`
- Modify:
  - `fluxer_api/src/api/instance/InstanceController.ts`: `personal_nameplates: personalNameplatesAvailable()` next to `game_icons`; `packages/schema/src/domains/instance/InstanceSchemas.ts`: the key.
  - `fluxer_api/src/api/rpc/RpcService.ts`: `disabledGatewayFeatures` adds `'personal_nameplates'` when `!personalNameplatesAvailable()`; the session data always carries `enabled_gateway_features: ['personal_nameplates']` (Decision 8).
- Test: `fluxer_api/src/api/instance/tests/PersonalNameplatesDiscovery.test.ts`; `MemberCosmeticsDiscovery.test.ts` and `GameIconsDiscovery.test.ts` pass with their `disabled_gateway_features` expectations unchanged

**Produces:**
```ts
export function personalNameplatesAvailable(snapshot?: LimitConfigSnapshot | null): boolean; // member cosmetics on for someone AND max_personal_nameplates ≥ 1 for someone
export function personalNameplateLimit(user: User | null): number;                          // the user's max_personal_nameplates, clamped to 0..PERSONAL_NAMEPLATES_CEILING
export function personalLimitMayBeBelow(n: number, snapshot?: LimitConfigSnapshot | null): boolean; // whether any context can resolve the key below n (resolve's user-read gate)
```

- [ ] **Step 1: Failing tests.**
  - `well_known_advertises_personal_nameplates`: `features.personal_nameplates === true` by default; `false` with the key at 0 in every rule; `false` with `feature_member_cosmetics` 0 for everyone; `member_cosmetics` and `game_icons` unchanged.
  - `zero_in_every_rule_turns_it_off_for_everyone` (**Review Focus 7**, lesson f): 0 in the unfiltered rule but 1 in a `premium`-trait rule → still `true` (the trait rule raises it); 0 in both → `false`.
  - `ready_drops_personal_nameplates_when_off_for_everyone` (**Review Focus 6**): `disabled_gateway_features` holds `personal_nameplates` then, alongside the others; never otherwise.
  - `session_data_opts_in`: `enabled_gateway_features` deep-equals `['personal_nameplates']` in every session data.
  - `user_at_zero_keeps_the_capability`: a user whose own rules give 0 (an unfiltered rule at 0, a trait rule at 1 that this user lacks, another user who has it) still gets `personal_nameplates` in READY.
  - `limit_is_clamped_to_ceiling`: a rule at 50 → `personalNameplateLimit` 10.
  - `limit_may_be_below_only_when_a_rule_says_so`: stock → `personalLimitMayBeBelow(1) === false`; a rule at 0 → true.
- [ ] **Step 2–4:** FAIL → implement → PASS; `pnpm typecheck`, `pnpm lint`.
- [ ] **Step 5: Commit** `feat(personal-banners): capability in discovery and READY`.

### Task 6: What viewers receive: resolve, the fallback, the guild field

**Depends on:** 4 · **Component:** `fluxer_api`

**Goal:** spec §5.5 (Amended), §5.3's rule. Ownership is enforced here, at payload-build time, whatever the member row says.

**Files:**
- Modify:
  - `fluxer_api/src/api/cosmetics/MemberCosmeticsView.ts`: `resolveMemberCosmetics(member, requestCache?, guild?)`; the personal branch runs first; the `nameplate_id` slot is today's code, unchanged.
  - `fluxer_api/src/api/guild/GuildModel.ts`: `mapGuildToGuildResponse` emits `nameplate_flags` when non-zero; `mapGuildMemberToResponse` takes an optional `guild` and passes it on; the RPC's member mapping (`RpcService.ts`, the guild-data member loop) passes the guild it holds.
- Test: `fluxer_api/src/api/cosmetics/tests/PersonalNameplateResolve.test.ts`

**Produces:**
```ts
export function resolveMemberCosmetics(member: GuildMember, requestCache?: RequestCache,
  guild?: Pick<Guild, 'id' | 'nameplateFlags' | 'nameplateBlocklist'>): Promise<MemberCosmeticsResponse | null>;
```
It reads the personal row through Task 4's `getPersonalById`.
Rule: emit `{id, asset: row.hash, personal: true}` when `personal_nameplate_id` is set, `HIDE_PERSONAL_NAMEPLATES` is clear, the member may show cosmetics, and the row is available, `guild_id === PERSONAL_SCOPE`, `owner_id === member.userId`, `slot < personalNameplateLimit(owner)` (the user is read, batched and request-cached, only when `personalLimitMayBeBelow(slot + 1)`), and the guild's blocklist does not hold the id. Otherwise the `nameplate_id` slot exactly as today. A guild not passed in is read once per request through `requestCache.guilds`. A read failure logs `{nameplateId}` only and falls back; it never throws.

- [ ] **Step 1: Failing tests.**
  - `personal_banner_is_emitted_with_current_hash_and_personal_true`.
  - `hidden_community_gets_the_fallback` (**Review Focus 2**): flag set → the member's `nameplate_id` banner, without `personal`; with no fallback → `nameplate: null` (and the key omitted when the font is absent too).
  - `owner_mismatch_is_never_emitted` (**Review Focus 2**): a hand-written member row naming another user's personal id → the fallback; the same for a community banner's id in `personal_nameplate_id` (`guild_id ≠ PERSONAL_SCOPE`).
  - `blocked_personal_id_is_not_emitted_even_if_still_worn` (**Review Focus 2**, Decision 6).
  - `unavailable_or_empty_slot_is_not_emitted` (deleting, empty).
  - `slot_at_or_beyond_limit_is_not_emitted`: limit 0 → fallback; limit 1 and slot 1 → fallback; limit 2 → emitted.
  - `feature_member_cosmetics_off_emits_nothing`: as today.
  - `member_without_personal_choice_costs_no_read`: a spy on the repository and the user batch shows zero reads.
  - `three_hundred_wearers_of_three_banners_cost_three_reads`: one READY-sized mapping → three by-id reads, batched.
  - `guild_response_carries_nameplate_flags`: omitted at 0; present with every stored bit otherwise; the RPC guild data has it too (`guild_with_nameplate_flags.json` shape).
  - `member_with_personal_matches_fixture`: the mapped member equals `member_with_personal.json` (Task 1) apart from ids generated in the test.
- [ ] **Step 2–4:** FAIL → implement → PASS; `pnpm typecheck`, `pnpm lint`; `cosmetics/tests/MemberCosmetics.test.ts` passes unchanged.
- [ ] **Step 5: Commit** `feat(personal-banners): resolve personal banners at payload build, with the fallback`.

### Task 7: The personal upload routes

**Depends on:** 4 · **Component:** `fluxer_api`

**Goal:** spec §5.1 (Amended), §5.2, §5.7. Upload, replace, delete and list; no wearing yet.

**Files:**
- Create:
  - `fluxer_api/src/api/cosmetics/PersonalNameplateService.ts`
  - `fluxer_api/src/api/cosmetics/PersonalRetirement.ts` (`retirePicture(id, hash)`: `zadd personal_nameplate:retired now+GRACE nameplates/{id}/{digest}`; `markSettle(id)`; `ledgerAdd(entry)`, `ledgerDone(entry)`; the KV keys of Global Constraints)
  - `fluxer_api/src/api/cosmetics/PersonalNameplateController.ts` (the four `/users/@me/nameplates` routes, `LoginRequired`, the buckets of Task 1, `RequestBodyLimit(jsonAssetBodyLimit({nameplate: 1}))` on POST and PUT, `OpenAPI` entries tagged `Users`)
- Modify:
  - `fluxer_api/src/api/cosmetics/NameplateImageService.ts`: `prepare(dataUri, maxUploadBytes, moderation?: {userId: UserID; surface: 'personal_nameplate'})`; `refuseBanned` passes it (spec §5.2). `fluxer_api/src/api/infrastructure/ContentModerationService.ts`: `'personal_nameplate'` in `surface`.
  - `fluxer_api/src/api/app/ControllerRegistry.ts`; the service wiring (`ServiceSingletons.ts` / `ServiceRegistry.ts`, where `CosmeticsService` is built).
- Test: `fluxer_api/src/api/cosmetics/tests/PersonalNameplateRoutes.test.ts`

**Produces:**
```ts
class PersonalNameplateService {
  list(user: User): Promise<PersonalNameplateListResponse>;                                // slots 'empty' left out
  upload(user: User, image: string): Promise<PersonalNameplateResponse>;                   // lowest empty slot, else a new slot below the limit
  replace(user: User, slot: number, image: string): Promise<PersonalNameplateResponse>;
  delete(userId: UserID, slot: number): Promise<void>;                                     // state 'deleting', by_id unavailable, forget, ledger + personal_deleted job (Task 9 runs it)
  deleteAllForAccount(userId: UserID): Promise<void>;                                      // Task 9 calls it from account deletion
}
```
Order of checks, upload and replace: `feature_member_cosmetics` (else `MISSING_PERMISSIONS`); trait `no_personal_nameplates` (else `MISSING_PERMISSIONS`); `personalNameplateLimit(user)` ≥ 1 (else `MISSING_PERMISSIONS`); then `prepare` (outside the lock, in the 2 encode slots); then under `cosmetics:personal:{userId}`: the slot decision (upload: a `deleting` lowest slot → 503 `SERVICE_UNAVAILABLE` with `Retry-After: 5`; no room → `MAX_PERSONAL_NAMEPLATES`; replace: not `active` → `UNKNOWN_NAMEPLATE`), the storage upload, the row and by-id writes, `primePersonalById`, retire the previous hash (Decision 9), `markSettle`, `ledgerAdd('replaced:{id}')` and queue `personal_replaced` (replace only; the job body is Task 9's). A failure after the storage upload retires the new picture. A new slot's id is a snowflake taken once, kept for the account's life.

- [ ] **Step 1: Failing tests.** Pictures generated with `sharp`; the harness's storage and KV.
  - `upload_still_and_animated`: 640×128 WebP stored at `nameplates/{id}/{digest}`, the answer `{id, asset, animated, slot: 0, worn_in_count: 0}`; animated keeps `a_`.
  - `every_refusal_of_the_banner_pipeline_applies`: too small, too many pixels, animated APNG, too long, too large after conversion, banned hash, NSFW (fake media service) → the same errors as a community upload.
  - `upload_size_follows_nameplate_upload_max_size_for_the_user`.
  - `limit_zero_refuses_upload_and_replace_but_not_delete`.
  - `full_slots_answer_max_personal_nameplates`; `upload_reuses_the_lowest_empty_slot_and_its_id`; `deleting_slot_answers_503_retry_after_5`.
  - `replace_keeps_the_id_and_changes_the_digest`; `replace_of_an_empty_or_missing_slot_is_unknown_nameplate`.
  - `racing_replaces_retire_every_loser_and_keep_the_winner` (**Review Focus 1**): two replaces released together → the row holds one of the two hashes; the retired set holds the original and the other; neither storage key the row names is in the retired set.
  - `failed_row_write_retires_the_new_upload` (a repository that throws once); `nothing_is_deleted_from_storage_by_these_routes` (a storage spy).
  - `no_personal_nameplates_trait_refuses_upload_and_wear` (**lesson f**; the wear half joins in Task 8): upload and replace → `MISSING_PERMISSIONS`; delete still 204.
  - `trait_rule_at_zero_does_not_lower_the_limit` (**Review Focus 7**): a trait rule with the key at 0 for this user's trait and the stock unfiltered value 1 → the upload succeeds. It documents why Decision 7 exists.
  - `no_route_path_holds_a_banner_id` (**Review Focus 3**, lesson b): the OpenAPI paths under `/users/@me/nameplates` have no `{id}`/`{nameplate_id}` parameter, only `{slot}`; a request with an id in place of a slot (`PUT /users/@me/nameplates/1420000000000000001`) is 400.
  - `list_leaves_out_empty_slots_and_gives_limits`; `worn_in_count_counts_memberships` (wearer rows added by hand here; Task 8 adds them for real).
  - `delete_marks_deleting_and_queues_one_personal_deleted_job` (the worker spy) `and_writes_the_ledger`.
  - `route_rate_limits_apply`: the sixth upload in 10 minutes is 429; the eleventh delete is 429.
- [ ] **Step 2–4:** FAIL → implement → PASS; `pnpm typecheck`, `pnpm lint`, `pnpm openapi:generate`, `pnpm openapi:validate`.
- [ ] **Step 5: Commit** `feat(personal-banners): upload, replace, delete and list by slot`.

### Task 8: Wearing, the fallback slot, the moderator reset, your own choices

**Depends on:** 6, 7 (uploads come from Task 7's service) · **Component:** `fluxer_api`

**Goal:** spec §5.3 (Amended), §5.7's changed routes.

**Files:**
- Modify:
  - `fluxer_api/src/api/cosmetics/WearCheck.ts`: `CosmeticsChoice.personalNameplateId?: bigint | null`; steps P1–P4 (spec §5.3; P3 also refuses the trait); `WearOutcome.personal?: NameplateByIdRow | null`; `checkWearEverywhere` counts `hiddenGuildIds` (targets with `HIDE_PERSONAL_NAMEPLATES`) when a personal id is chosen.
  - `fluxer_api/src/api/cosmetics/CosmeticsService.ts`:
    - `chosenColumns` writes `personal_nameplate_id`;
    - `writeLocked`: `personalChanged`; before the member write, `nameplate_wearers(id, g, u)` and `guild_personal_nameplate_wearers(g, u)`; after it, the previous personal id's rows go; `confirm` covers the personal id too;
    - `clearPatch`: a `{nameplateId}` match equal to `personal_nameplate_id` clears that column (both columns when both match);
    - `resetCosmetics`: `parts.personalNameplate`; `{nameplate: true}` (and the empty body) clears **both** banner slots; audit `MEMBER_UPDATE` gains `personal_nameplate_id` in `serializeCosmeticsForAudit`;
    - `updateMyCosmetics`, `applyCosmetics`, `setCosmeticsEverywhere` (answer `hidden_count`), `applyRechecked`;
    - `getMyGuildCosmetics(guildId, userId)`.
  - `fluxer_api/src/api/cosmetics/CosmeticsEverywhere.ts`: the payload's `personalSlot: number | null` (never the id; lesson b); `parseApplyEverywhereJob` reads the slot and the job resolves the id from `user_nameplates` (a missing or non-active slot → `refused`); `chosenFields` gains `personal`, so `recordEverywhereRequest`/`liveEverywhereChoice`/`supersedeEverywhereInGuild` order it like the others.
  - `fluxer_api/src/api/cosmetics/CosmeticsController.ts`: the two body fields, `personal_nameplate` on the reset (`both` keeps today's meaning: both banner slots and the font), `GET /guilds/:guild_id/members/@me/cosmetics` (`MY_GUILD_COSMETICS_GET`, membership via `getGuildData` like `updateMyCosmetics`).
- Test: `fluxer_api/src/api/cosmetics/tests/PersonalWearing.test.ts`; `MemberCosmetics.test.ts`, `CosmeticsEverywhere.test.ts`, `NameplateBlocklist.test.ts`, `MemberRemovalRace.test.ts` pass unchanged

**Produces:** `CosmeticsService.getMyGuildCosmetics(guildId: GuildID, userId: UserID): Promise<MyGuildCosmeticsResponse>` (`personal_displayed` is the flag bit clear and the resolve checks passing); `CosmeticsEverywhereResponse.hidden_count`.

- [ ] **Step 1: Failing tests.**
  - `wear_own_personal_banner_here`: the answer's member has `cosmetics.nameplate.personal: true`; one `GUILD_MEMBER_UPDATE`; both index rows written.
  - `another_users_id_answers_unknown_nameplate` (**Review Focus 2**): another user's personal id, a community banner's id and a made-up id all answer `UNKNOWN_NAMEPLATE` with the same body.
  - P1 to P4 one test each: `feature_off_is_missing_permissions_first`; `slot_beyond_limit_is_missing_permissions`; `trait_is_missing_permissions` (completes `no_personal_nameplates_trait_refuses_upload_and_wear`); `blocked_here_is_nameplate_blocked_in_guild`.
  - `save_in_hiding_community_is_stored_and_answer_shows_fallback` (spec §5.3 "does not refuse").
  - `personal_and_community_choice_in_one_save_counts_once` (`member_cosmetics_saves_per_minute`).
  - `taking_off_is_always_allowed`: `personal_nameplate_id: null` at limit 0, with the trait, with the feature off.
  - `everywhere_counts_skipped_and_hidden`: 4 communities, 1 blocking, 1 hiding → `{guild_count: 3, skipped_count: 1, hidden_count: 1}`; the job writes 3.
  - `everywhere_job_carries_the_slot_not_the_id` (**Review Focus 3**): the queued payload has `personalSlot` and no value equal to the banner id.
  - `everywhere_job_refuses_a_slot_deleted_since_the_202`.
  - `moderator_reset_nameplate_clears_both_slots`; `moderator_reset_personal_clears_only_personal`; `reset_audit_names_personal_nameplate_id`.
  - `clear_patch_matches_personal`: a `{nameplateId}` clear of the personal id clears that column and leaves `nameplate_id`.
  - `index_rows_follow_every_write`: wear, change, take off, reset → `nameplate_wearers` and `guild_personal_nameplate_wearers` hold exactly the current choice.
  - `my_guild_cosmetics_answers_both_slots_and_displayed`: displayed true; flag set → false; blocked → false; a non-member → `UNKNOWN_GUILD`.
  - `old_wear_check_refuses_personal_scope` (rollback): today's `WearCheck` code path (the `nameplateId` field) given a `PERSONAL_SCOPE` row's id → `UNKNOWN_NAMEPLATE`, so nobody can wear it as a community banner.
- [ ] **Step 2–4:** FAIL → implement → PASS; `pnpm typecheck`, `pnpm lint`, `pnpm openapi:generate`, `pnpm openapi:validate`.
- [ ] **Step 5: Commit** `feat(personal-banners): wear a personal banner, keep the fallback, reset either slot`.

### Task 9: Jobs, the ledger, the cron, the checked deletion, account deletion

**Depends on:** 7, 8 · **Component:** `fluxer_api`

**Goal:** spec §5.6 (Amended), §6.4 (Amended); Decisions 3–5. Lessons a, b and d.

**Files:**
- Create: `fluxer_api/src/api/worker/tasks/SettlePersonalNameplates.ts`
- Modify:
  - `fluxer_api/src/api/cosmetics/CosmeticsCleanup.ts`: `ClearJob` and `ClearJobPayload` gain `personal_replaced {nameplateId}`, `personal_deleted {nameplateId}` (and `personal_display_changed {guildId}`, whose walk is Task 10's: here it parses and calls `deps.display.walk`, a stub that Task 10 fills); `run` handles the two kinds; `MemberCosmeticsClearer` gains `finishPersonalNameplateDeletion` and `resendPersonal(guildId, userId, requestCache)`.
  - `fluxer_api/src/api/cosmetics/CosmeticsService.ts`: `finishPersonalNameplateDeletion(id)` (retire the picture, slot `empty`/`hash = null`, `by_id` kept unavailable, ledger done); `resendPersonal` (re-read the member under the lock, dispatch `GUILD_MEMBER_UPDATE` only where the banner is still worn and displayed; a stale index row is removed).
  - `fluxer_api/src/api/cosmetics/PersonalRetirement.ts`: `drainSettled(now, limit)`, `drainRetired(now, limit, isNamed)`, `requeueOverdue(now, limit)`.
  - `fluxer_api/src/api/cosmetics/PersonalNameplateService.ts`: `deleteAllForAccount` complete (every slot: `by_id` unavailable, retire, rows deleted, no job: memberships are already gone).
  - `fluxer_api/src/api/user/services/UserDeletionService.ts` (`processUserDeletion`, beside the account's asset cleanup): calls `deleteAllForAccount`, ~~never throwing out of the deletion~~ (logged with the user id only). **Amended 2026-11-28 (review):** a failure is rethrown, so the deletion job is retried (the step is idempotent); swallowing it made one transient failure permanent. Pinned by `account_deletion_is_retried_when_the_banner_cleanup_fails`.
  - `fluxer_api/src/api/worker/WorkerTaskRegistry.ts`, `WorkerLaneConfig.ts` (`batch`), `WorkerMain.ts` (`registerCronJobs`: `cron.upsert('settlePersonalNameplates', 'settlePersonalNameplates', {}, '20 * * * * *', {ledger: false})`).
- Test: `fluxer_api/src/api/cosmetics/tests/PersonalJobs.test.ts`

**Produces:**
```ts
// clearing job bodies
personal_replaced: walk nameplate_wearers(id) with the cursor; for each membership resendPersonal; reads the by-id row
  fresh (never the cache) and primes this process's cache with it first; ledger done at the end.
personal_deleted: walk nameplate_wearers(id), clearWornCosmetics({nameplateId}) each; then finishPersonalNameplateDeletion.
// the cron, one run:
settlePersonalNameplates(): Promise<{settled: number; retiredDeleted: number; retiredKept: number; requeued: number}>;
//  1. ≤ PERSONAL_CRON_BATCH due settle ids → one personal_replaced job each (no runAt), zrem;
//  2. ≤ PERSONAL_CRON_BATCH due retired keys → keep (zrem, count kept) if the by-id or slot row of that id names the digest now;
//     else deleteObject in the CDN bucket, queueCdnPurge of its URL, zrem;
//  3. ≤ PERSONAL_CRON_BATCH overdue ledger entries → queue that job again, push its score PERSONAL_JOB_RETRY_MS later.
```

- [ ] **Step 1: Failing tests.** Injected clock; the harness's worker spy, KV and storage.
  - `replace_job_dispatches_only_where_displayed`: wearer in 3 communities, 1 hiding → 2 `GUILD_MEMBER_UPDATE`s with the new hash.
  - `replace_job_reads_the_row_not_the_cache` (**Review Focus 4**): this process's cache primed with the old hash → the job's updates carry the new one.
  - `settle_pass_overwrites_an_update_built_from_a_stale_cache` (**Review Focus 4**): after a replace, an update dispatched from a second "process" whose cache still holds the old hash; the cron run 15 s later queues one `personal_replaced` whose update carries the new hash.
  - `retired_picture_is_deleted_after_grace_only`: before 2 min, kept in the set; after, deleted and its CDN URL queued for purge.
  - `retired_picture_named_again_is_kept` (**Review Focus 1**): a retired key whose digest the slot names again by the run → not deleted, removed from the set.
  - `same_picture_reuploaded_into_the_slot_survives_its_old_deletion` (**Review Focus 1**): delete, job done, upload the same bytes again into the reused slot (same key), cron after the grace → the object is still there.
  - `delete_job_clears_every_wearer_then_empties_the_slot_and_keeps_the_id`: the `by_id` row remains, unavailable; the next upload gets the same id; the community's block of that id still refuses it.
  - `blocked_personal_id_stays_blocked_through_replace_and_reupload` (spec §9 "Blocklist").
  - `lost_job_is_queued_again_from_the_ledger`: a `personal_deleted` job dropped (the worker spy discards it) → after `PERSONAL_JOB_RETRY_MS` the cron queues it again; after it finishes, the ledger entry is gone and the cron queues nothing.
  - `old_worker_unknown_kind_is_harmless`: today's `ClearJobPayload` (the old union, kept as a fixture copy in the test) refuses each new payload; the ledger then requeues it (the mixed-version row of the table above).
  - `no_personal_job_uses_run_at` (**Review Focus 5**, lesson d): every job queued across this file has no `runAt`.
  - `cron_run_is_bounded` (**Review Focus 5**): 1,000 due entries in each set → one run handles 100 of each and queues at most 200 jobs; the batch lane's `maxAckPending` (read from `WorkerLaneConfig`) is above that.
  - `account_deletion_retires_every_slot_and_removes_the_rows`.
  - `no_personal_picture_is_deleted_directly` (**Review Focus 1**, lesson a): a spy on `NameplateImageService.deleteMedia` and `IStorageService.deleteObject` over every test above (and Task 7's file, rerun here) sees deletions only from `settlePersonalNameplates`.
  - `logs_never_pair_user_and_personal_banner` (**Review Focus 3**, lesson b): a recording logger over this file and Tasks 7–8's files; no entry carries a user id together with a personal banner id or its hash; the worker's "Cleared member cosmetics" line for the new kinds has no user id.
  - `cosmetics_cleanup_tests_unchanged`: `CosmeticsCleanup.test.ts` and `CosmeticsCleanupWalk.test.ts` pass.
- [ ] **Step 2–4:** FAIL → implement → PASS; `pnpm typecheck`, `pnpm lint`.
- [ ] **Step 5: Commit** `feat(personal-banners): replace and delete jobs, the settle cron, checked deletion`.

### Task 10: The community switch: `nameplate_flags`

**Depends on:** 6, 9 · **Component:** `fluxer_api`

**Goal:** spec §5.4 (Amended), §11 D1 and D3; Decision 10.

**Files:**
- Create: `fluxer_api/src/api/cosmetics/PersonalDisplaySwitch.ts`
- Modify:
  - `fluxer_api/src/api/guild/services/data/GuildOperationsService.ts` (`updateGuild`, after its `MANAGE_GUILD` check): `nameplate_flags` goes through `PersonalDisplaySwitch.prepare` (supported bits, the flip limit) into the patch; `'nameplate_flags'` joins `GUILD_SETTINGS_AUDIT_KEYS`; after `dispatchGuildUpdate`, a changed bit 0 calls `PersonalDisplaySwitch.changed` (ledger `display:{guildId}` and one `personal_display_changed` job). Keep the upstream file's diff to these calls.
  - `fluxer_api/src/api/cosmetics/CosmeticsCleanup.ts`: the `personal_display_changed` walk (`listGuildWearers` with the cursor, `resendPersonal` each with 10 in flight, ledger done).
- Test: `fluxer_api/src/api/cosmetics/tests/PersonalDisplaySwitch.test.ts`

**Produces:**
```ts
class PersonalDisplaySwitch {
  prepare(guild: Guild, requested: number | undefined): Promise<number | undefined>;   // the value to store, or undefined; throws INVALID_FORM_BODY / 429
  changed(guildId: GuildID, previous: number, next: number): Promise<void>;
}
```

- [ ] **Step 1: Failing tests.**
  - `patch_needs_manage_guild`; `patch_sets_and_clears_bit_0`; `guild_update_carries_nameplate_flags`; `audit_guild_update_names_nameplate_flags`.
  - `bit_1_and_unknown_bits_are_refused` (Decision 10): `2`, `4`, `3` → `INVALID_FORM_BODY`, nothing stored.
  - `patch_keeps_bits_it_does_not_set` (lesson c): a stored value with bit 1 set by hand → a PATCH of bit 0 keeps bit 1; the answer and `GUILD_UPDATE` show both.
  - `flip_resends_every_wearer_and_removes_stale_index_rows` (**Review Focus 4**): 250 wearers (pages 100, 100, 50) → 250 updates showing the fallback; a stale index row whose member is gone is removed; a flip back → 250 updates showing the personal banners again; no member row is written.
  - `flip_back_during_the_walk_is_harmless`: each update reflects the flag at its own dispatch.
  - `unchanged_bit_costs_nothing`: the same value again → no job, no flip counted.
  - `fifth_flip_in_ten_minutes_is_refused` (**Review Focus 5**): 429 with `Retry-After`; nothing stored.
  - `hidden_choices_are_kept`: after hide and show, every member's `personal_nameplate_id` is unchanged.
- [ ] **Step 2–4:** FAIL → implement → PASS; `pnpm typecheck`, `pnpm lint`, `pnpm openapi:generate`, `pnpm openapi:validate`; `guild/tests/*` that cover `updateGuild` pass.
- [ ] **Step 5: Commit** `feat(personal-banners): the community display switch`.

### Task 11: Instance admin: removal, the admin user response, the panel, the report snapshot

**Depends on:** 9 · **Component:** `fluxer_api`, `fluxer_admin`

**Goal:** spec §5.7 "Admin" (Amended), §6.1, §6.3 (Decision 11).

**Files:**
- Modify:
  - `packages/schema/src/domains/admin/AdminUserSchemas.ts`: `UserProfileFieldEnum` gains `['personal_nameplate', 'personal_nameplate', 'Personal name banners']`; the admin user response schema gains `personal_nameplates: Array<{id, asset, animated, slot}>`.
  - `fluxer_api/src/api/admin/services/AdminUserProfileService.ts`: `profileValues` gives the field's current hashes (for the enforcement record); `clearFields` calls `PersonalNameplateService.delete` for every active slot (the same path as the user's delete, so wearers are cleared and the pictures retired, never deleted directly); the audit stays `clear_fields` with `fields` listing it. Every exhaustive switch on `UserProfileField` the compiler names (the enforcement notice's field labels, with their i18n strings) gains the field.
  - `fluxer_api/src/api/admin/models/UserTypes.ts` (`mapUserToAdminResponse`): the list, from `listSlots` (bounded read).
  - `fluxer_api/src/api/report/ReportService.ts` (Decision 11): the reported user's snapshot clones the worn-anywhere personal banner's current picture (`cloneProfileAssetForReport(reportId, 'personal_nameplate', 'nameplates', id, hash)`), or files the follow-up.
  - `fluxer_admin/src/api/types/user_detail.rs` (the field), `fluxer_admin/src/templates/pages/user_detail_tabs/account.rs` (a 320×64 preview of each personal banner from the media host; "Personal name banner" in `clear_fields_card`), `fluxer_admin/src/routes/user_actions.rs` (the field passes through `clear_fields`); `fluxer_admin/openapi-admin.json` (regenerated or edited as #27 did).
- Test: `fluxer_api/src/api/admin/tests/PersonalNameplatesAdmin.test.ts`; `fluxer_admin` unit tests beside `templates/pages/cosmetics.rs`'s

- [ ] **Step 1: Failing tests.**
  - `clear_fields_personal_nameplate_needs_user_update_profile`.
  - `clear_fields_removes_every_slot_and_clears_wearers`: the `personal_deleted` jobs run → no wearer, slots `empty`, ids kept, pictures in the retired set.
  - `clear_fields_with_enforcement_basis_records_the_decision`: the decision's values hold the field's hash, and the audit `clear_fields` lists `personal_nameplate`.
  - `admin_user_response_lists_personal_nameplates`; `empty_slots_are_left_out`.
  - `trait_then_removal_stops_the_user`: trait `no_personal_nameplates` set through the admin traits route plus the removal → the user's upload answers `MISSING_PERMISSIONS`; removing the trait → the upload works.
  - `report_snapshot_holds_the_personal_banner` (only if Decision 11 kept it in scope).
  - `fluxer_admin`: `user_page_shows_personal_banner_preview`; `clear_fields_card_offers_personal_name_banner`; a user without one shows neither.
- [ ] **Step 2–4:** FAIL → implement → PASS; `pnpm typecheck`, `pnpm lint`, `pnpm openapi:generate`, `pnpm openapi:validate`; `cargo test -p fluxer_admin`, `cargo clippy -p fluxer_admin -- -D warnings`; `admin/tests/audit_coverage/*` pass.
- [ ] **Step 5: Commit** `feat(personal-banners): admin removal, user response and panel`.

### Task 12: Server finish: docs, OpenAPI, SYNC-NOTES, deploy notes, whole-branch checks, the PR

**Depends on:** all · **Component:** whole branch

**Files:**
- Modify:
  - `fluxer_docs/src/content/docs/http-api/member-cosmetics.mdx`: a "Personal name banners" section (routes, slots, the fallback, `personal: true`, what "removed" means, spec §6.4, in plain words);
  - `fluxer_docs/src/content/docs/http-api/guilds.mdx` (`nameplate_flags`, bit 0, bit 1 reserved and refused, `MANAGE_GUILD`, the flip limit);
  - `fluxer_docs/src/content/docs/http-api/instance.mdx` (`features.personal_nameplates`);
  - `fluxer_docs/src/content/docs/http-api/errors.md` (`MAX_PERSONAL_NAMEPLATES`);
  - `fluxer_docs/src/content/docs/gateway/events.md` (the member object's `personal`; READY's `personal_nameplates`);
  - `fluxer_docs/src/content/docs/admin-api/users.mdx` (the clear field; the trait `no_personal_nameplates`; "off for everyone means 0 in every rule");
  - `.forgejo/SYNC-NOTES.md`: a "Fork protocol: personal name banners" section listing the error code, limit key, trait, tables and columns, the job kinds, the cron, the KV keys, the gateway opt-in key, and the upstream files this branch changes and must re-check on every sync (`GuildOperationsService.ts`, `GuildModel.ts`, `RpcService.ts`, `InstanceController.ts`, `UserDeletionService.ts`, `AdminUserProfileService.ts`, `UserTypes.ts`, `ReportService.ts`, `ContentModerationService.ts`, `GuildTypes.ts`, `GuildMember.ts`, `Guild.ts`, `LimitConfigMetadata.ts`, `LimitDefaults.ts`, `UserTraitConstants.ts`, `AdminUserSchemas.ts`, `GuildRequestSchemas.ts`, `GuildResponseSchemas.ts`, `session_ready_dispatch.erl`, `guild_data_normalize.erl`);
  - `fluxer_api/src/api/openapi/openapi.json` (regenerated once more on the merged branch).
- Create: `.forgejo/DEPLOY-personal-name-banners.md`; `fluxer_api/src/api/cosmetics/tests/PersonalNameplatesOpenApi.test.ts`

- [ ] **Step 1: Failing test.** `every_personal_route_is_in_openapi`: the five routes of Global Constraints, the changed request and response fields, and no path parameter holding a banner id.
- [ ] **Step 2: Whole-branch checks** on `feat-personal-nameplates`, every command of Global Constraints: every vitest file under `cosmetics/tests/`, `instance/tests/*`, `admin/tests/PersonalNameplatesAdmin.test.ts`, `admin/tests/audit_coverage/*`, `guild/tests/*`, `user/tests/*Deletion*`, `worker/tests/*`, `database/*PostgresKv*`; `pnpm typecheck`, `pnpm lint`, `pnpm openapi:validate`, the package tests; gateway `rebar3 eunit` (all modules); `cargo test -p fluxer-media-proxy`; `cargo test -p fluxer_admin`.
- [ ] **Step 3: Full server review.** A fresh reviewer reads the branch against spec §5–§7 and checks every Review Focus test of Tasks 2–11. They also grep the diff for: `deleteMedia(`/`deleteObject(` reachable from personal code outside `settlePersonalNameplates`; `runAt` anywhere in the branch's jobs; `Logger.` calls with both `userId` and a nameplate id or hash; path parameters named `id`/`nameplate_id` under `/users/@me/nameplates`; a `listSlots`/`listGuildWearers` call without a limit. Findings go in #1516 (or the task issue); anything deferred becomes a `follow-up` issue in `charles/fluxer-native`.
- [ ] **Step 4: Images.** The orchestrator dispatches `build-images.yaml` on `feat-personal-nameplates` (`workflow_dispatch`, empty `images`, so all five images exist under one tag). The tag `2026.1120.185209-sb.<sha9>` and the digests are recorded in the deploy notes and the PR. No image goes to the cluster. If the run dies at bootstrap with an empty log, re-dispatch once.
- [ ] **Step 5: `.forgejo/DEPLOY-personal-name-banners.md`**, for Charles, following `DEPLOY-game-icons.md`'s shape. No agent runs any of it:
  1. What ships, per image (api with worker, gateway, admin; media-proxy and app-proxy unchanged in behaviour).
  2. Merge (or deploy the branch tag); back up (`k8s` copy and `pg_dump`, `umask 077`).
  3. Pin and apply: `scripts/pin-images.sh "$TAG"`, `kubectl apply -f k8s/50-core.yaml` (not `scripts/apply.sh`), `rollout status` for each deployment. No DDL, no secret, no config variable, no new outbound host.
  4. Checks: the limits page lists `max_personal_nameplates` at 1; discovery says `features.personal_nameplates: true`; a READY (from a client) lists `personal_nameplates`; worker logs show `settlePersonalNameplates` each minute; Charles's checklist of the client plan's acceptance doc.
  5. Turning it off: `max_personal_nameplates` at **0 in every rule that mentions it** (the stock `premium` rule included); for one user, the trait `no_personal_nameplates` plus "Clear field → Personal name banner".
  6. What "removed" means (spec §6.4), and the media host check: whether anything in front of the media host caches `nameplates/…` (spec §6.4 leaves it to the deploy).
  7. Mixed versions and rollback: the table of this plan, in Charles's words.
- [ ] **Step 6:** open the PR `feat-personal-nameplates` → `main` on `charles/fluxer`, titled `Personal name banners (server half)`, linking charles/fluxer-native#1516, the spec and both plans, with the image tag, and the body ending in the session's attribution lines. **Stop there: merging and deploying are Charles's.** Tick "Server half: tasks" on #1516; leave the PR and deploy boxes for Charles.
- [ ] **Commit** `docs(personal-banners): docs, OpenAPI, sync notes and the deploy notes`.
