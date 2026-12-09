# Preset Name Banners Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A member picks one of twenty built-in name banners (gradients, patterns, plain tones) in the name style picker, and every Flaxative build with this work draws it behind the member's name from a recipe it ships: no picture file, nothing downloaded, a quiet motion on hover. The server fork stores and sends only a code, next to `flag`. Charles, 2026-12-08: "can we add more 'generic' name banners?", then: built-in presets anyone can pick, drawn by the client like flag banners, with a small server change.

**Architecture:** Two halves that share only the wire of spec §4. The client half merges and ships without the server half: with the capability off it is today's client.
- **Server (fork `charles/fluxer`):** one nullable text column on the member row, one list of codes, one limit key, one capability. No table, no job, no route, no DDL.
  - `PRESET_BANNER_CODES`, `isPresetBannerCode`; `preset` on the wear request and in member payloads; `preset` / `preset_displayed` on "get my guild cosmetics".
  - The row builder keeps at most one of flag and preset (spec §4.3).
  - `feature_preset_banners`; `features.preset_banners` in discovery; `preset_banners` as an opt-in gateway feature.
- **Client (Flaxative):**
  - `flaxative-ui`: `widgets::preset_banner` (the catalogue of recipes, the painter, the raster cache, the row layer, the motion shader); the member list row; the picker's "Built-in banners" section.
  - `fluxer-proto`: `PresetCode`, the fields, the capability, vendored fixtures.
  - `fluxer-devserver`: the feature and a scenario.
  - `flaxative-core`: `Session::preset_banners`, row precedence, `gate_presets`, the picker draft's one-first-choice rule.
  - `apps/flaxative`: acceptance tests only.

**Tech Stack:** Server: TypeScript (packages and API, vitest with the in-memory harness), Erlang (gateway, eunit). Client: Rust (the workspace toolchain), iced 0.14 with wgpu, WGSL checked by naga (already used by the flag shader's tests). **No new dependency on either side.** A task that finds it needs one stops and asks.

**Spec:** `docs/superpowers/specs/2026-12-08-flaxative-preset-banners-design.md` (cited as *spec §n*; its decisions as *D1–D16*). The agent contract is `CLAUDE.md`. The closest earlier work is flag banners: spec `docs/superpowers/specs/2026-11-29-fluxer-native-flag-banners-design.md`, code `crates/flaxative-ui/src/widgets/flag_banner/`, server notes `.forgejo/DEPLOY-flag-banners.md` in the fork. **Read how flags did a thing before doing it for presets, and do it the same way unless this plan says otherwise.**

## Global Constraints

- **Tracking issue.** The orchestrator opens one issue for the feature on `charles/fluxer-native` before Task 1 (title `Preset name banners`, linking the spec and this plan); it is *the tracking issue* below. Task issues: label `task`, title `Preset banners <N>: <name>`, created by the orchestrator before a wave starts. Server tasks' issues live in the same tracker and say "server fork" in their first line. Every commit carries `Refs #<task issue>` (server commits: `Refs charles/fluxer-native#<task issue>`). Commit trailer: `Co-Authored-By: Claude <the implementing model> <noreply@anthropic.com>`.
- **Charles's answers.** Spec §15 asks him six questions, each with a recommended answer. The plan builds the recommendations. If he answers otherwise before a task starts, the orchestrator amends the spec and this plan first; the tasks most affected are named in "If Charles decides otherwise" at the end. A task that believes a decision is wrong builds it as decided and says so in its report.
- **Never contact `fluxer.forked.io` or any real server** from a test, a script or an agent. Never read the real profile, the keyring, the state directory or `~/projects/fluxer`. Client tests use fixtures and `fluxer-devserver`; server tests use the API's in-memory harness and gateway eunit.
- **Never open a pull request, an issue or a comment on the upstream `fluxerapp/fluxer` repository** (its `CLAUDE.md` forbids AI pull requests). The fork's PR is on `git.forked.io/charles/fluxer` and the orchestrator opens it.
- **Names, exactly as the spec (§4, D1):**
  - Code: `^[a-z][a-z0-9_]{1,15}$`, and a member of the list.
  - The list, in this order: `borealis`, `sunset`, `ocean`, `ember`, `forest`, `dusk`, `grape`, `carbon`, `blueprint`, `halftone`, `awning`, `starfield`, `topo`, `synthwave`, `graphite`, `crimson`, `cobalt`, `emerald`, `gold`, `pearl`.
  - Server: `PRESET_BANNER_CODES`, `PRESET_BANNER_CODE_PATTERN`, `isPresetBannerCode`, `PresetBannerCodeType`; column `guild_members.preset_banner` (model field `presetBanner`); request and response key `preset`; `preset_displayed`; limit key `feature_preset_banners`; `PresetBannerAvailability.ts` with `PRESET_BANNERS_FEATURE_KEY`, `presetBannersAvailable()`, `userMayWearPresetBanner()`; capability `preset_banners` (discovery `features.preset_banners`, READY's `gateway_features`).
  - Client: `PresetCode`; `MemberCosmetics::preset`; `SetCosmetics::preset: Patch<PresetCode>`; `Session::preset_banners`, `preset_banners_live()`; `App::preset_banners_shown()`, `App::preset_banners_live()`; `RowCosmetics::preset`; `effect::{strip_preset_fields, gate_presets, PRESETS_NOT_AVAILABLE}`; module `widgets::preset_banner`; picker module `screens/main/preset_picker.rs`.
- **The one-of rule (spec §4.3)** is the server's, in the one function that builds the member row. The client also sends `flag: null` beside a preset when a flag was worn and flags are live, and never relies on the rule for what it draws (row precedence: flag, preset, picture).
- **Capability rule (client):** `Session::preset_banners` is the answer of the last live READY, by the rule of `flag_banners` (`crates/flaxative-core/src/session.rs`). While it is `false` the account shows no section, draws no preset even when a payload carries one, and sends no `preset`. Pinned by `no_preset_is_sent_without_the_capability` (Task 8) and `upstream_server_gets_no_preset` (Task 12).
- **Server data never panics the client.** `preset` is lenient; an unknown code draws the picture banner; the only server value is the code, which is looked up in a fixed table and never becomes a path, a URL, a size or a shader parameter.
- **Privacy:** no log line or `Debug` output added by this work pairs a member with a preset code, on either side. `PresetCode`'s `Debug` prints `PresetCode(..)`.
- **Art is original.** No recipe, colour set, shader or noise function is copied from anywhere. The integer hash and the value noise are written from their textbook definitions. A task that wants outside art or code stops and asks.
- **Flags do not move.** `widgets/flag_banner/*`, `nameplate.rs` and every existing golden stay byte for byte, except: helpers of `wave.rs` may become `pub(crate)` (Task 11), and `media.rs`, `member_list/mod.rs` and `cosmetics_picker.rs` gain the preset paths. `git diff --stat` over `crates/flaxative-ui/tests/golden` and `docs/screenshots` shows new files only, in every task.
- **Production database is the Postgres key-value backend.** This work adds one field to rows that exist: no DDL, no migration, no new statement. A task that finds it needs a new query stops and asks.
- **Server source is ASCII only** (comments too): the API bundle's build refuses anything else (fork commit `7ee00f0f0`).
- **The crate rules of `CLAUDE.md`.** `flaxative-core` has no I/O. `flaxative-ui` gains no I/O path: painting is pure computation on a short-lived thread, on the flags' pattern (`raster::Job::task`). Protocol changes start in `fluxer-proto`, with fixtures (Task 6).
- **Nothing on Charles's desktop.** Every `cargo` command outside `cargo xtask ci` runs under `dbus-run-session` with `FLUXER_GAMES_FORBID=1 FLUXER_OVERLAY_FORBID=1 FLUXER_CAMERA_FORBID=1 FLUXER_KWIN_FORBID=1 FLUXER_NO_DESKTOP_NOTIFICATIONS=1 FLUXER_TTS_FORBID=1`.
- **Goldens are never rendered on the host.** A UI task writes its scenes (code in `crates/flaxative-ui/tests/screenshots.rs`, the `PRESET_BANNER_SCREENS` const and its `preset_banner_screens_are_in_the_suite_and_described` test in `screenshot_suite.rs`, a row each in `docs/screenshots/README.md`) and lists the new scene names in its report. It does not run `UPDATE_GOLDEN=1` and adds no placeholder PNG. The main session draws the PNGs in the `fluxer-native-shots:u2204` container on lavapipe and commits them, with their copies in `docs/screenshots/`, on the task branch before review.
- **The gate, client, per task:** `cargo xtask ci` green locally (without `FLUXER_SCREENSHOT_TESTS`), plus the Windows clippy `cargo clippy -p flaxative-ui -p flaxative-core -p flaxative-platform -p fluxer-proto -p xtask -p flaxative-media-playback --tests --lib --bins --target x86_64-pc-windows-gnu -- -D warnings`. Expected exception: `screenshot_suite::every_screenshot_test_has_a_golden` (and the docs-reference checks) may fail only for new scenes without a golden.
- **Checks, server, per task** (in the task's worktree; Task 4 runs them all on the whole branch):
  - Once per worktree: `pnpm install --frozen-lockfile`.
  - API: `pnpm --filter fluxer_api exec vitest run <files>`; `pnpm typecheck`; `pnpm lint`. Packages: `pnpm --filter @fluxer/constants test`, `pnpm --filter @fluxer/schema test`, `pnpm --filter @fluxer/limits test`.
  - OpenAPI, for a task that changes a schema: `pnpm openapi:generate`, then `pnpm openapi:validate`.
  - Gateway: inside `erlang:28.5.0.8-slim` (the gateway Dockerfile's base), worktree mounted, `--user "$(id -u):$(id -g)" -e HOME=/tmp`: `rebar3 compile` and `rebar3 eunit --module=<m>`.
  - Each report lists what it ran and what it could not.
- **Resource rules for agents:** at most 4 compiling agents at once across both halves, each client agent with `CARGO_BUILD_JOBS=6 CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0` and its own `CARGO_TARGET_DIR=~/src/fluxer-native-target/presets-<N>`, deleted at merge. One cargo command at a time per agent. No binaries or large logs in the scratchpad. Server images are built only by the fork's CI.
- **Server repository and branching:**
  - Repo: the checkout `~/src/fluxer-activities` (remote `origin` = `charles/fluxer` on `git.forked.io`). **Its working tree and its existing branches are never touched.** Work happens in worktrees added from it.
  - Base: **`origin/main` = `f8cc1930e`**. The orchestrator fetches first; if `main` has moved, it bases on the new head and tells every server task.
  - The orchestrator cuts **`feat-preset-banners`** (a local branch) from that base. Task branches `presets-s<N>-<slug>` from it; worktrees `~/src/fluxer-server-wt/presets-s<N>`.
  - A server task ends with its branch committed and reported: no push, no pull request. The orchestrator reviews it, runs the checks, merges it into `feat-preset-banners`. There is **one** fork PR, `feat-preset-banners` → `main`, opened by the orchestrator after Task 4. **It is not merged and nothing is deployed: both are Charles's.**
  - Never `git stash`. Never force-push.
  - **The GitHub copies** (`chdao/fluxer`, `chdao/flaxative`) have rewritten history. Nothing of this work is pushed there by an agent.
- **Client repository and branching:** the orchestrator cuts **`feat-preset-banners`** from `origin/settings`. Task branches `presets-<N>-<slug>` are cut from the **local** integration branch; worktrees `~/src/fluxer-native-wt/presets-<N>`. Agents commit on their task branch only: no push, no merge, no PR, no CI dispatch, no issue comment. The main session reviews each branch, runs the gate, merges it (`--no-ff`) and deletes the branch, the worktree and the target dir. `feat-preset-banners` is merged into `settings` after Task 12. It does not wait for the server deploy.
- **The repository is public.** No home-directory paths beyond the `~/src/...` names this plan uses, no personal e-mail, no LAN address, no real-looking secret in any file. Fixtures use the existing fake values.
- **Registries are append-only; registration files take short additions and conflicts keep both sides:**
  - Client: `lib.rs`/`mod.rs`, READMEs, `crates/flaxative-core/src/{app.rs,effect.rs,session.rs}`, `crates/flaxative-ui/src/{message.rs,widgets/mod.rs,screens/main/media.rs}`, `crates/flaxative-ui/tests/{screenshots.rs,screenshot_suite.rs}`, `xtask/src/test_runner.rs`, `docs/screenshots/README.md`, `docs/parity/*`, `CHANGELOG.md`.
  - Server: `LIMIT_KEYS` and its companions, `opt_in_gateway_features/0`, `ENABLED_GATEWAY_FEATURES`, `disabledGatewayFeatures`, the `features` object of `InstanceController.ts`, `openapi.json` (regenerated, never hand-merged), `.forgejo/SYNC-NOTES.md`.
- **CHANGELOG:** Task 10 adds one line under `### Highlights` ("Twenty built-in name banners to pick from, drawn by the app, on servers that have them."). Other tasks add none.
- **Strings:** exactly those of spec §7.2, as constants in `preset_picker.rs`, or in whatever the integration branch uses for strings when Task 10 starts.

## Decisions made in the plan

The spec leaves these to the plan. Each is final for the tasks below.

1. **One fork branch, one PR into `main`**, as flag banners and unread counts did.
2. **The art task comes first and depends on nothing.** `catalogue.rs` and `paint.rs` key recipes by `&'static str`; `PresetCode` meets them in Task 9 (`catalogue::get(code.as_str())`). So the contact sheet can be drawn and shown to Charles while the server and the protocol are built.
3. **The art checkpoint does not block the waves.** After Task 5 the main session draws `preset_catalogue` (Dark and Light) and shows Charles. His changes are recipe edits, made on a small follow-up branch at any time before Task 12; the goldens that show presets are redrawn then.
4. **The client catalogue is checked against the server's list by a fixture**, `codes.json`, vendored in Task 6: `the_catalogue_is_the_servers_list` (Task 9). Until then Task 5 checks its list against the Global Constraints' list, written out in its test.
5. **`PresetBannerAvailability.ts` is a copy of `FlagBannerAvailability.ts`** with the other key. No shared abstraction is extracted.
6. **The preset resolver in `MemberCosmeticsView.ts` reads no guild** (there is no community switch): it checks the code, member cosmetics and the member's `feature_preset_banners`, with flags' rule that a failed user read hides it and never throws.
7. **The moderator reset is changed where `nameplate: true` is handled**, not by a new request field (D7); the audit entry gains a `preset` change next to `flag`'s.
8. **The preset layer is its own widget** built from `nameplate.rs`'s public functions, as `flag_banner::layer` is. `nameplate.rs` is not changed.
9. **The preset pipeline is its own type** (`motion::PresetPipeline`); only `wave::{available, broken-style helpers, scoped, poll_now}` are shared, by visibility (D14).
10. **Motion is the last drawing task and can be dropped.** Tasks 9 and 10 draw stills everywhere and take a `Motion` argument that is always `Still` until Task 11.
11. **The picker section is a new file**, `preset_picker.rs`, called from `cosmetics_picker.rs` where `flag_picker::section` is.
12. **Out of this plan, as follow-up issues (Task 12 lists their titles and texts):** a community switch (D5), a trait and admin clear (D6), user-chosen colours (D12), a Light variant per recipe (D11), per-frame procedural motion (D10), presets in the fork's web app.

---

## Review Focus

The six failure modes most likely to reach real users that no single task's tests exercise. Each is pinned by a named test in the task that owns the code.

1. **Something changes for people who never touch presets.** A released client's flag save, an upstream server, a member payload without a preset, an existing golden. Pinned:
   - `a_member_without_a_preset_is_serialised_as_before` (Tasks 2 and 6)
   - `a_flag_save_changes_nothing_else_when_no_preset_is_worn` (Task 2)
   - `rows_without_the_capability_are_unchanged` (Task 9)
   - `upstream_server_gets_no_preset` (Task 12)
2. **A member ends up with a flag and a preset.** Two clients of different ages, "everywhere" jobs, the standing choice. Pinned:
   - `one_of_flag_and_preset` (the table of spec §4.3, row by row; Task 2)
   - `everywhere_and_the_standing_choice_keep_one` (Task 3)
   - `a_row_with_both_draws_the_flag` (Task 8)
   - `picking_one_first_choice_drops_the_others` (Task 8)
3. **A name cannot be read.** Pinned:
   - `every_preset_keeps_the_name_at_4_5_to_1` (drawn pixels, twenty presets, Dark and Light; Task 9)
   - `a_still_preset_layer_equals_a_picture_layer` (Task 9)
   - `the_sheen_never_exceeds_its_cap` (Task 11)
4. **The art differs between machines or runs, or drifts from the server's list.** Pinned:
   - `every_recipe_renders_the_same_bytes_twice` and `no_recipe_makes_a_nan` (Task 5)
   - `the_catalogue_is_the_servers_list` (Task 9)
5. **Motion breaks drawing.** A pipeline error, the software renderer, a jump when the hover starts. Pinned:
   - `ramp_zero_is_the_still` and `the_shader_validates` (Task 11)
   - `a_broken_pipeline_draws_the_still` and `the_software_renderer_draws_the_still` (Task 11)
6. **The feature cannot be turned off.** Pinned:
   - `the_limit_at_zero_refuses_hides_and_unadvertises` (Task 2, with Task 1's discovery and gateway tests)

## Dependency graph and waves

```text
Task ← depends on           Task ← depends on
S  1 ← —                    D  7 ← 6
S  2 ← 1                    C  8 ← 6
S  3 ← 2                    U  9 ← 5, 8
S  4 ← 3                    U 10 ← 9
U  5 ← —                    U 11 ← 10
D  6 ← 1                    A 12 ← 7, 11
```

| Wave | Server (fork) | Client | What lands |
|---|---|---|---|
| w1 | 1 | 5 | the list, schemas, the capability and fixtures; the recipes and the painter (then the art checkpoint) |
| w2 | 2 | 6 | wearing, the one-of rule, payloads; the protocol types |
| w3 | 3 | 7, 8 | "everywhere" and the standing choice; the devserver; core |
| w4 | 4 | 9 | the fork's PR and deploy notes; rasters, the layer, the member list |
| w5 | — | 10 | the picker section |
| w6 | — | 11 | motion |
| w7 | — | 12 | acceptance, parity, documents |

Tasks 9, 10 and 11 are in the same crate and touch the same files (`media.rs`), so they run one after the other. The server half ends at Task 4 with a PR for Charles.

## File structure

Server, new:
- `fluxer_api/src/api/cosmetics/PresetBannerAvailability.ts`
- `fluxer_api/src/api/cosmetics/tests/{PresetBanners,PresetBannersEverywhere,PresetBannersOpenApi}.test.ts`
- `fluxer_api/src/api/instance/tests/PresetBannersDiscovery.test.ts`
- `packages/constants/src/tests/PresetBannerConstants.test.ts`
- `packages/schema/src/domains/cosmetics/PresetBannerSchemas.test.ts`
- `packages/constants/fixtures/preset_banners/` (the eight files of spec §4.6)
- `fluxer_gateway/test/preset_banners_features_tests.erl`
- `.forgejo/DEPLOY-preset-banners.md`

Client, new:
- `crates/flaxative-ui/src/widgets/preset_banner/{mod.rs,catalogue.rs,paint.rs,raster.rs,motion.rs,preset_banner.wgsl}`
- `crates/flaxative-ui/src/screens/main/preset_picker.rs`
- `crates/flaxative-ui/tests/{preset_art.rs,preset_banners.rs,cosmetics_picker_presets.rs,common/presets.rs}`
- `fixtures/cosmetics/presets/` (vendored, with `SOURCE`); `fixtures/cosmetics/scenario/presets/{members.json,wearing.json}`; `fixtures/scenarios/cosmetics_presets.toml`
- `crates/fluxer-proto/tests/preset_banners.rs`; `crates/fluxer-devserver/tests/preset_banners.rs`; `crates/flaxative-core/tests/preset_banners.rs`
- `apps/flaxative/tests/preset_banners_acceptance.rs`
- `docs/acceptance/preset-banners.md`

---

## Phase S — the server fork (`charles/fluxer`, from `f8cc1930e`)

### Preset banners 1: the list, the limit key, schemas, fixtures and the capability

**Phase:** S · **Depends on:** — · **Repo:** server (packages, API, gateway; one capability in three places cannot land apart) · spec §4.1, §4.2, §4.4–§4.6

**Files:**
- Create: `fluxer_api/src/api/cosmetics/PresetBannerAvailability.ts`, `fluxer_api/src/api/instance/tests/PresetBannersDiscovery.test.ts`, `packages/constants/src/tests/PresetBannerConstants.test.ts`, `packages/schema/src/domains/cosmetics/PresetBannerSchemas.test.ts`, `packages/constants/fixtures/preset_banners/*`, `fluxer_gateway/test/preset_banners_features_tests.erl`
- Modify: `packages/constants/src/CosmeticsConstants.ts` (the list, the pattern, the guard, after the flag codes), the limit key's four places (`LIMIT_KEYS`, `LIMIT_KEY_SCOPES`, `packages/constants/src/LimitConfigMetadata.ts`, `packages/limits/src/LimitDefaults.ts`; display name "Preset Banners", category Features, a toggle, default 1 stock and restricted), `packages/limits/src/__tests__/CosmeticsLimitDefaults.test.ts`, `packages/schema/src/domains/cosmetics/CosmeticsSchemas.ts` (`PresetBannerCodeType`; `preset` nullable optional on `MemberCosmeticsUpdateRequest`; `preset` optional on `MemberCosmeticsResponse`; `preset`, `preset_displayed` optional on `MyGuildCosmeticsResponse`), `packages/schema/src/domains/cosmetics/CosmeticsSchemas.test.ts` (the key lists), `packages/schema/src/domains/instance/InstanceSchemas.ts` and `fluxer_api/src/api/instance/InstanceController.ts` (`preset_banners: presetBannersAvailable()`), the three existing discovery tests that list every feature, `fluxer_api/src/api/rpc/RpcService.ts` (`ENABLED_GATEWAY_FEATURES` gains `'preset_banners'`, last; `disabledGatewayFeatures` pushes it when `!presetBannersAvailable()`), `fluxer_gateway/src/session/session_ready_dispatch.erl` (`opt_in_gateway_features/0` gains `<<"preset_banners">>`, last; the comment), the existing gateway feature tests that compare the whole list

**Produces:** the names of the Global Constraints; the schema keys, unused by any service until Task 2 (the wear routes then strip nothing: `preset` parses and is ignored).

- [ ] **Step 1: Failing tests.**
  - `the_list_is_the_twenty_codes_in_order`; `every_code_matches_the_pattern`; `no_code_has_a_flag_codes_shape`; `the_guard_refuses_other_text` (`"Ocean"`, `"ocean "`, `"x"`, `"a_very_long_code_name"`, `""`, `7`, `null`).
  - `update_request_takes_a_code_null_and_absence`, and refuses `"OCEAN"`, `"nope"`, `""`, `1`, each with the issue on `preset`; `the_response_has_preset_only_when_set`.
  - `the_limit_key_defaults_to_one`.
  - `well_known_advertises_preset_banners`, `…_not_when_the_limit_is_zero_everywhere`, `…_not_without_member_cosmetics`.
  - eunit `preset_banners_needs_the_opt_in`: listed with the opt-in, not without it, not when disabled; the other features keep their order.
  - The fixtures parse with the schemas they belong to (`codes.json` equals `PRESET_BANNER_CODES`).
- [ ] **Step 2–4:** FAIL → implement → PASS (the vitest files; the three package test commands; `pnpm typecheck`; `rebar3 compile`, `rebar3 eunit --module=preset_banners_features_tests`).
- [ ] **Step 5: Commit** `feat(presets): the list, the limit key, schemas, fixtures and the capability`.

### Preset banners 2: the column, wearing, the one-of rule and payloads

**Phase:** S · **Depends on:** 1 · **Repo:** server (API) · spec §4.2, §4.3, §4.5; **Review Focus 1, 2, 6**

**Files:**
- Create: `fluxer_api/src/api/cosmetics/tests/PresetBanners.test.ts`
- Modify: `fluxer_api/src/api/database/types/GuildTypes.ts` and `fluxer_api/src/api/models/GuildMember.ts` (`preset_banner` / `presetBanner`, next to the flag's), the two new-member writers (`GuildMemberOperationsService.ts`, `GuildOperationsService.ts`: where `flag_banner` is written, write `preset_banner: null`), `tools/dev/cassandra_target_schema.json`, `fluxer_api/src/api/cosmetics/WearCheck.ts` (`preset` on the choice and the outcome; `userMayWearPresetBanner`; `INVALID_PRESET` for a job's stale code; setting needs member cosmetics as the other fields do), `fluxer_api/src/api/cosmetics/CosmeticsService.ts` (the row builder: `preset_banner`, and the one-of rule; the both-codes refusal before any write; the "did cosmetics change" comparison; `getMyGuildCosmetics`: `preset`, `preset_displayed`; the moderator reset: `nameplate` and the empty body also null `preset_banner`, the audit change `preset`; the error mapping), `fluxer_api/src/api/cosmetics/MemberCosmeticsView.ts` (`resolvePreset`, Decision 6; the builder: `hasPreset`, `cosmetics.preset`), `fluxer_api/src/api/cosmetics/CosmeticsController.ts` (the route descriptions), `fluxer_api/src/api/cosmetics/tests/CosmeticsRepository.test.ts` if it lists the row's columns

**The rule, in the row builder (spec §4.3):** with `choice` the request's fields: both `flag` and `preset` strings → refused before any write, `INVALID_FORM_BODY` on `preset`; `preset` a string → `next.preset_banner = it`, `next.flag_banner = null`; `flag` a string (and `preset` absent or null) → `next.flag_banner = it`, `next.preset_banner = null`; `null` clears only its own column.

- [ ] **Step 1: Failing tests** (the harness and helpers of `FlagBanners.test.ts`):
  - `wearing_a_preset_shows_it_to_others`: the PUT answers the member with `cosmetics.preset`; a second user's member read and the dispatched `GUILD_MEMBER_UPDATE` carry it; `nameplate` is what it was.
  - `null_clears_and_absent_keeps`; `an_unlisted_code_is_refused_on_preset`.
  - `one_of_flag_and_preset` (**Review Focus 2**): the four rows of the table, each from both starting states.
  - `a_flag_save_changes_nothing_else_when_no_preset_is_worn` (**Review Focus 1**): the response and the stored row equal what `main` produces, apart from `preset_banner: null`.
  - `a_member_without_a_preset_is_serialised_as_before`: no `preset` key; a member with nothing has no `cosmetics` key.
  - `a_member_wearing_only_a_preset` → `{nameplate: null, name_font: null, preset}`.
  - `my_guild_cosmetics_reports_preset_and_preset_displayed`.
  - `the_limit_at_zero_refuses_hides_and_unadvertises` (**Review Focus 6**): for one user (their save is `MISSING_PERMISSIONS`, clearing still works, others' payloads of them carry none, `preset_displayed` false) and for everyone.
  - `member_cosmetics_off_hides_presets`.
  - `reset_with_nameplate_true_and_with_an_empty_body_clears_the_preset`; `reset_with_name_font_alone_keeps_it`; the audit entry names `preset`.
  - `a_stored_code_no_longer_listed_is_not_sent` (write the row directly).
  - `no_log_line_pairs_a_user_with_a_code` (the logger spy of the flag tests).
- [ ] **Step 2–4:** FAIL → implement → PASS (this file, `FlagBanners.test.ts`, `PersonalWearing.test.ts`, `CosmeticsDefault.test.ts`; `pnpm typecheck`; `pnpm lint`).
- [ ] **Step 5: Commit** `feat(presets): wear a preset; one of flag and preset; payloads and the reset`.

### Preset banners 3: "Use in all communities" and the standing choice

**Phase:** S · **Depends on:** 2 · **Repo:** server (API, worker job) · spec §4.2, §4.3

**Files:**
- Create: `fluxer_api/src/api/cosmetics/tests/PresetBannersEverywhere.test.ts`
- Modify: `fluxer_api/src/api/cosmetics/CosmeticsEverywhere.ts` and the "everywhere" parts of `CosmeticsService.ts` (the choice record and the job payload carry the preset exactly as they carry the flag: a marker in the job, the code in the request's record), `fluxer_api/src/api/cosmetics/CosmeticsDefaults.ts`, `CosmeticsDefaultRepository.ts` and `fluxer_api/src/api/database/types/CosmeticsTypes.ts` (the `user_cosmetics_defaults` row gains `preset`; the one-of rule on the stored choice; applying it on a join skips the preset where the member already wears one or a flag, as the flag's candidate does), `tools/dev/cassandra_target_schema.json`

- [ ] **Step 1: Failing tests:**
  - `everywhere_sets_the_preset_in_every_community`, and counts against the existing per-minute limit.
  - `everywhere_and_the_standing_choice_keep_one` (**Review Focus 2**): a standing flag then a preset "everywhere" leaves the preset alone in every community and in the standing choice, and the reverse.
  - `a_community_joined_later_gets_the_standing_preset`; `not_when_the_feature_is_off_for_the_user` (the other standing fields still apply).
  - `everywhere_with_null_clears_it_everywhere_and_in_the_standing_choice`.
  - `a_job_with_a_code_no_longer_listed_skips_the_preset_and_applies_the_rest`.
  - `the_job_payload_does_not_hold_the_code`.
- [ ] **Step 2–4:** FAIL → implement → PASS (this file, `CosmeticsDefault.test.ts`, `FlagBanners.test.ts`; `pnpm typecheck`; `pnpm lint`).
- [ ] **Step 5: Commit** `feat(presets): "use in all communities" and the standing choice`.

### Preset banners 4: OpenAPI, documents, sync and deploy notes, the whole branch

**Phase:** S · **Depends on:** 3 · **Repo:** server · spec §9, §11

**Files:**
- Create: `fluxer_api/src/api/cosmetics/tests/PresetBannersOpenApi.test.ts` (the pattern of `FlagBannersOpenApi.test.ts`), `.forgejo/DEPLOY-preset-banners.md`, `packages/constants/fixtures/preset_banners/README.md` if Task 1 left it short
- Modify: `fluxer_api/src/api/openapi/openapi.json` (regenerated), the admin OpenAPI and rexctl's generated client and file hashes if the regeneration changes them (what fork commit `4db0b4d96` regenerated), `fluxer_docs/src/content/docs/http-api/{member-cosmetics.mdx,guild-members.mdx,instance.mdx}` and `gateway/events.md` (a "Preset banners" section, the fields, the capability, the limit key), `.forgejo/SYNC-NOTES.md` (the section of spec §11)

**The deploy notes** follow `.forgejo/DEPLOY-flag-banners.md` section by section: what ships; what changes per image (api: yes; gateway: yes, for the capability name; admin: only the regenerated document, no control; media-proxy and app-proxy: nothing) and that all five images must exist under the pinned tag; no database step; the checks (the Limits page lists "Preset Banners"; discovery prints `True`; a save with `"OCEAN"` answers 400 on `preset`; the logs pair no user with a code); turning it off, with the gateway's held-members caveat; rollback (spec §9); the mixed-version table of spec §9; the GitHub copy brought up to date by the usual rewrite as its own step.

- [ ] **Step 1: Failing test:** `the_openapi_document_has_the_preset_fields` (the three schemas and `features.preset_banners`).
- [ ] **Step 2:** Regenerate (`pnpm openapi:generate`, `pnpm openapi:validate`); write the documents.
- [ ] **Step 3:** The whole branch: every check of the Global Constraints, every cosmetics, instance and gateway feature test, the three packages. `git grep -nP '[^\x00-\x7F]'` over the files this branch changed under `fluxer_api/src` and `packages/*/src` prints nothing.
- [ ] **Step 4: Commit** `docs(presets): OpenAPI, the API documents, sync and deploy notes`.
- [ ] **Step 5:** A fresh reviewer reads the branch against spec §4 and Review Focus 1, 2 and 6. Then the orchestrator opens the fork PR. It is not merged.

---

## Phase U (first part) — the art

### Preset banners 5: `flaxative-ui` the recipes and the painter

**Phase:** U · **Depends on:** — · **Crates:** `flaxative-ui` · spec §5.1, §5.2, §5.4; **Review Focus 4**

**Files:**
- Create: `crates/flaxative-ui/src/widgets/preset_banner/{mod.rs,catalogue.rs,paint.rs}`, `crates/flaxative-ui/tests/preset_art.rs`, `crates/flaxative-ui/tests/common/presets.rs` (a helper that draws a recipe's raster as the picture of `nameplate::layer_on`, for scenes)
- Modify: `crates/flaxative-ui/src/widgets/mod.rs`, `crates/flaxative-ui/tests/{screenshots.rs,screenshot_suite.rs}` (the scene `preset_catalogue` and `light_preset_catalogue`; `PRESET_BANNER_SCREENS`), `docs/screenshots/README.md`, `crates/flaxative-ui/README.md` (a section: what a recipe is, how to add one, that all art is original)

**Interfaces:**
```rust
// catalogue.rs
pub enum Group { Gradient, Pattern, Tone }
pub enum MotionKind { None, Sheen, Flow, Twinkle }
pub struct Recipe { pub code: &'static str, pub name: &'static str, pub group: Group,
                    pub base: Base, pub overlays: &'static [Overlay], pub finish: Finish,
                    pub motion: MotionKind }
pub fn all() -> &'static [Recipe];                 // the twenty, in the list's order
pub fn get(code: &str) -> Option<&'static Recipe>;
// paint.rs
pub fn shade(recipe: &Recipe, u: f32, v: f32, aspect: f32) -> [f32; 3];   // linear light
pub fn render(recipe: &Recipe, width: u32, height: u32) -> Option<Vec<u8>>; // RGBA, opaque; None on a bad size or a NaN
```
`Base`, `Overlay` and `Finish` as spec §5.2. Colours are written as sRGB hex and mixed in OKLab. Every overlay is a distance function smoothed over one texture pixel. `render` applies the fixed 8 × 8 ordered dither. Sizes above 1024 on a side answer `None`.

**The looks** are spec §5.1's table. The implementer chooses the numbers, then checks them against the rules below and against a picture: `render` each at 464 × 80 into the task's scratch directory and look at all twenty before committing (PNG files stay out of the repo).

- [ ] **Step 1: Failing tests** (`tests/preset_art.rs`):
  - `the_catalogue_is_the_plans_list`: the twenty codes, in order, written out in the test; unique names; three groups in order.
  - `every_recipe_renders_the_same_bytes_twice` and `no_recipe_makes_a_nan` (**Review Focus 4**), at 464 × 80, 464 × 120 and 320 × 64; every alpha is 255.
  - `mean_luma_is_in_range`: 0.10 to 0.60, `pearl` at most 0.80; `no_stop_is_too_saturated` (OKLCH chroma at most 0.19).
  - `nothing_reads_as_a_flag`: no recipe has `Stripes` whose two inks differ in hue by more than 30 degrees, and no base has three hard stops (a stop pair closer than 2 % of the axis).
  - `the_left_third_is_quiet`: the luma variance of the left 30 % is at most a quarter of the right 70 %'s, for recipes with overlays.
  - `gradients_do_not_band`: along the main axis of each `Gradient` recipe at 464 px, no run of identical bytes longer than 12 px in any channel that changes over the axis.
  - `oklab_round_trips` and `mixing_two_saturated_hues_stays_saturated`.
  - `a_bad_size_is_refused`: 0, 1025, `u32::MAX`.
  - `render_is_fast_enough`: `#[ignore]`, prints the time of all twenty at 464 × 120 (the spec's estimate; listed in `xtask/src/test_runner.rs` beside `flag_banners`' timed tests if that list needs it).
  - The scene `preset_catalogue`: twenty sample rows in two columns, group titles between them, each a member row ("Charlie", a status line) over the recipe's raster through `nameplate::layer_on`; `preset_banner_screens_are_in_the_suite_and_described`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate. The report lists the two new scene names and attaches nothing.
- [ ] **Step 5: Commit** `feat(ui): preset banner recipes and the painter`.

**After the merge (main session):** draw `preset_catalogue` and `light_preset_catalogue` in the container, commit them, and show both to Charles (the art checkpoint, Decision 3).

---

## Phase D — protocol and devserver

### Preset banners 6: `fluxer-proto` the code, the fields, the capability, the fixtures

**Phase:** D · **Depends on:** 1 (its fixtures) · **Crates:** `fluxer-proto` · spec §4, §7.1

**Files:**
- Create: `fixtures/cosmetics/presets/*` (vendored byte for byte from the fork's `feat-preset-banners`, with `SOURCE` naming the commit and the SHA-256 of each file, as `fixtures/cosmetics/flags/SOURCE`), `crates/fluxer-proto/tests/preset_banners.rs`
- Modify: `crates/fluxer-proto/src/models/cosmetics.rs` (`PresetCode`: at most 16 bytes inline, `Copy`, `Eq`, `Hash`, `new(&str) -> Option`, `as_str()`, `Debug` as `PresetCode(..)`, serde through `new`; `MemberCosmetics::preset` lenient and written only when set, `is_empty`; `SetCosmetics::preset`, `without_preset()`, the emptiness check and its `Debug`; the "my guild cosmetics" type's `preset` and `preset_displayed`), `crates/fluxer-proto/src/models/instance.rs` and `crates/fluxer-proto/src/gateway/{ready.rs,mod.rs}` (the capability, where `flag_banners` is read), `crates/fluxer-proto/spec/openapi.json` (the fork's regenerated document if Task 4 has landed; otherwise the three schemas added by hand and noted in the report for re-vendoring), README

- [ ] **Step 1: Failing tests:**
  - `fixtures_match_source`.
  - `a_code_has_the_wire_shape`: accepts the twenty and `ab`; refuses `""`, `"a"`, `"Ocean"`, `"1abc"`, `"a-b"`, 17 characters, non-ASCII.
  - `a_member_without_a_preset_is_serialised_as_before` (**Review Focus 1**): every existing member fixture round-trips byte for byte.
  - `hostile_presets_read_as_none`: `7`, `{}`, `[]`, `"OCEAN"`, `null` → `None`, and the rest of the member is kept; an unknown well-formed code (`"zz_future"`) is kept.
  - `wear_request_shapes`: set, clear and keep, byte for byte against the fixture; a preset with `flag: null`.
  - `ready_and_discovery_capability`; `a_ready_without_gateway_features_says_no`.
  - `debug_never_prints_the_code`.
  - `every_server_code_parses` (`codes.json`).
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(proto): preset banner code, fields and capability`.

### Preset banners 7: `fluxer-devserver` the feature and the scenario

**Phase:** D · **Depends on:** 6 · **Crates:** `fluxer-devserver` · spec §7.3

**Files:**
- Create: `crates/fluxer-devserver/tests/preset_banners.rs`, `fixtures/scenarios/cosmetics_presets.toml` (`extends = "cosmetics_flags"`), `fixtures/cosmetics/scenario/presets/{members.json,wearing.json}`
- Modify: `crates/fluxer-devserver/src/cosmetics.rs` (`preset_banners` in `[cosmetics]`; the known codes from the vendored `codes.json`; `preset` on both wear routes with the one-of rule; `preset` and `preset_displayed` on the GET; `nameplate: true` and `{}` clearing it; the member payload; discovery and READY), README

**The scenario:** in "Forked", ada wears `ocean` (over her own banner as the fallback), Bob `starfield`, grace `gold`, Linus `carbon`, Zoé keeps her flag, relay keeps her picture, mallory wears `zz_future` (a code no client draws; written straight into the store, since the route refuses it) over the picture "Dunes".

- [ ] **Step 1: Failing tests:** `discovery_and_ready_advertise_it`, `not_when_the_key_is_false` (no feature, no entry, `preset` ignored by the routes as an old server would); `wear_clear_keep`; `an_unlisted_code_is_refused`; `one_of_flag_and_preset` (the table); `the_get_reports_it`; `the_reset_clears_it_with_the_banner`; `the_scenario_loads_and_its_members_carry_their_presets`; `the_request_log_records_preset_saves`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(devserver): preset banners and the cosmetics_presets scenario`.

---

## Phase C — client core

### Preset banners 8: `flaxative-core` capability, rows, the gate, the draft

**Phase:** C · **Depends on:** 6 · **Crates:** `flaxative-core` · spec §7.1, §7.2; **Review Focus 2**

**Files:**
- Create: `crates/flaxative-core/tests/preset_banners.rs`
- Modify: `crates/flaxative-core/src/session.rs` (`preset_banners`, `preset_banners_advertised`, `preset_banners_live()`, cleared where `flag_banners` is), `crates/flaxative-core/src/app.rs` (`preset_banners_shown()`, `preset_banners_live()`; `gate_presets` after `gate_switches` in `App::run`), `crates/flaxative-core/src/effect.rs` (`strip_preset_fields`, `gate_presets`, `PRESETS_NOT_AVAILABLE`; `MyGuildCosmetics` is also kept while presets are live), `crates/flaxative-core/src/selectors/cosmetics.rs` (`RowCosmetics::preset`, kept only while shown; `PickerDraft` gains the preset; `picker_presets(app, guild) -> PresetSection { shown, worn, displayed }`), `crates/flaxative-core/src/cosmetics/mod.rs` (the store hears `preset` and `preset_displayed`; the writes on their way that carry a preset; the refusal), README ("Preset banners")

**Produces:**
```rust
impl App { pub fn preset_banners_shown(&self) -> bool; pub fn preset_banners_live(&self) -> bool; }
pub struct RowCosmetics { /* … */ pub preset: Option<PresetCode> }
pub enum FirstChoice { None, Flag(FlagCode), Preset(PresetCode), OwnBanner }
impl PickerDraft { pub fn first_choice(&self) -> FirstChoice;
                   pub fn pick_preset(&mut self, code: Option<PresetCode>); }
```

- [ ] **Step 1: Failing tests** (the pattern of `tests/flag_banners.rs`):
  - `discovery_alone_does_not_grant_it`; `a_live_ready_grants_it`; `a_ready_without_the_entry_takes_it_back`; `kept_across_a_disconnect`; `logout_and_instance_change_clear_it`; `two_accounts_keep_their_own_flag`.
  - `a_row_draws_a_preset_only_while_shown`: capability off, "Show member name styles" off, member cosmetics off → `None`.
  - `a_row_with_both_draws_the_flag` (**Review Focus 2**): `RowCosmetics` keeps both and the precedence function answers the flag; with flags not shown, the preset.
  - `picking_one_first_choice_drops_the_others` (**Review Focus 2**): preset → flag cleared, "Wear it here" off; flag → preset cleared; "Wear it here" on → both cleared; the save's `SetCosmetics` carries `flag: null` beside the preset only when a flag was worn and flags are live.
  - `no_preset_is_sent_without_the_capability`: every action of the picker on an account without it emits no request with a preset part; a request with other parts goes without it; one with nothing else is answered `PRESETS_NOT_AVAILABLE`.
  - `remove_and_everywhere_carry_the_preset`.
  - `a_refused_preset_offers_save_without_it`.
  - `the_moderator_reset_is_unchanged` (the request and the menu text, for a member wearing a preset).
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(core): preset banners capability, rows, gate and picker draft`.

---

## Phase U (second part) — drawing and the picker

### Preset banners 9: `flaxative-ui` rasters, the layer and the member list

**Phase:** U · **Depends on:** 5, 8 · **Crates:** `flaxative-ui` · spec §5.4, §6.1–§6.3; **Review Focus 1, 3, 4**

**Files:**
- Create: `crates/flaxative-ui/src/widgets/preset_banner/raster.rs`, `crates/flaxative-ui/tests/preset_banners.rs`
- Modify: `crates/flaxative-ui/src/widgets/preset_banner/mod.rs` (`Motion { Still, Moving { since } }`, `layer`, `layer_on`), `crates/flaxative-ui/src/screens/main/media.rs` (`State::presets: preset_banner::Cache`; `presets_wanted`, prepared on each request pass as `flags_wanted` is), `crates/flaxative-ui/src/message.rs` (`PresetRastered`), `crates/flaxative-ui/src/app.rs` (its arm), `crates/flaxative-ui/src/screens/main/member_list/mod.rs` (`row_preset`; the match of spec §7.1: a ready flag, else a ready preset, else the banner), `crates/flaxative-ui/tests/{screenshots.rs,screenshot_suite.rs}`, `docs/screenshots/README.md`, README

**Interfaces:**
```rust
// raster.rs
pub type Key = (PresetCode, u32, u32);
pub const MAX_TEXTURES: usize = 32; pub const SLACK: usize = 16; pub const MAX_IN_FLIGHT: usize = 3;
pub enum Lookup { Ready(Banner), Pending, Unknown }
impl Cache { pub fn lookup(&self, code: &PresetCode, size: (u32, u32)) -> Lookup;
             pub fn prepare(&mut self, wanted: &[Key]) -> Vec<Job>;
             pub fn finish(&mut self, done: Done);
             pub fn prepare_now(&mut self, wanted: &[Key]);   // tests and scenes
             pub fn bytes(&self) -> usize; }
```
A job calls `paint::render` under `catch_unwind`. Texture sizes come from `flag_banner::texture_for_row`. The layer draws, in order: the raster clipped to the row, the scrim and the dimming gradient from `nameplate`'s functions, the corner ring; all at the row's opacity, as `nameplate::layer` does.

- [ ] **Step 1: Failing tests:**
  - `the_catalogue_is_the_servers_list` (**Review Focus 4**): `catalogue::all()`'s codes equal the vendored `codes.json`, in order; `Task 5`'s written-out list test is deleted in its favour.
  - `an_unknown_code_is_unknown_and_draws_the_banner`; `a_pending_raster_draws_the_banner`.
  - `rows_without_the_capability_are_unchanged` (**Review Focus 1**): the models of the existing member list scenes carry no preset and ask for no raster.
  - `a_still_preset_layer_equals_a_picture_layer` (**Review Focus 3**): rendered offscreen, the preset layer of a raster and `nameplate::layer` of the same pixels as a picture of the row's size differ in no pixel by more than 1 of 255.
  - `every_preset_keeps_the_name_at_4_5_to_1` (**Review Focus 3**): on the drawn pixels, at the start, middle and end of the name, in Dark and Light, for the twenty; it also records each one's worst value for the status line in a table in the test.
  - `the_cache_stays_inside_its_bound` (48 rasters, 10.7 MB); `two_members_with_one_preset_share_one_raster`; `at_most_three_jobs_run`.
  - `a_panicking_recipe_draws_the_banner` (a test recipe whose overlay divides by zero into a NaN).
  - Scenes `member_list_presets` and `light_member_list_presets` (the `cosmetics_presets` scenario's Forked: four presets, a flag, a picture, the unknown code), still.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate. The report lists the two new scenes and states that no existing golden is expected to change.
- [ ] **Step 5: Commit** `feat(ui): preset banners behind member rows`.

### Preset banners 10: `flaxative-ui` the picker's "Built-in banners"

**Phase:** U · **Depends on:** 9 · **Crates:** `flaxative-ui` · spec §7.2

**Files:**
- Create: `crates/flaxative-ui/src/screens/main/preset_picker.rs`, `crates/flaxative-ui/tests/cosmetics_picker_presets.rs`
- Modify: `crates/flaxative-ui/src/screens/main/cosmetics_picker.rs` (`Message::PickPreset(Option<PresetCode>)`; the section placed after `flag_picker::section`; the samples preview the draft's preset through `preset_banner::layer_on`; "Save", "Remove" and "Use in all communities" enabled by a preset part and waiting while not live; the refusal and "Save without it"), `crates/flaxative-ui/src/screens/main/media.rs` (the tiles' and the samples' rasters in `presets_wanted`, the picker's first), the two hosts only if they pass the picker a new argument, `crates/flaxative-ui/tests/{screenshots.rs,screenshot_suite.rs}`, `docs/screenshots/README.md`, `CHANGELOG.md`, README

**Layout (spec §7.2):** the title "Built-in banners" in the section title style, with the text button "Remove built-in banner" at its right while one is picked; the subtitle line; then the tiles in the banner tiles' size and style (`TILE_WIDTH` × `TILE_HEIGHT`, the name on the art over the tiles' own scrim, the selected border), wrapping, a new line at each group. The "not displayed" and "refused" lines as real text under the subtitle. Shown only while `App::preset_banners_shown()`.

- [ ] **Step 1: Failing tests:**
  - `the_section_shows_only_with_the_capability`, and sits after the flag section and before "Name banner", in both hosts.
  - `twenty_tiles_in_three_groups`, each asking for its raster at the tile's texture size.
  - `picking_a_tile_previews_it_and_sends_nothing`; `save_sends_the_preset`; `remove_built_in_banner_then_save_sends_null`; `picking_the_picked_tile_again_keeps_it`.
  - `picking_a_preset_turns_wear_it_here_off_and_clears_the_flag_row`, and the reverse two.
  - `buttons_wait_while_not_live`; `the_not_displayed_line`; `the_refusal_and_save_without_it`.
  - `the_strings_are_the_specs`.
  - `the_picker_without_the_capability_is_unchanged`: the element trees of the existing picker scenes' models hold no preset section.
  - Scenes `cosmetics_picker_presets`, `settings_name_style_presets` and their `light_` twins.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate. The report lists the four new scenes.
- [ ] **Step 5: Commit** `feat(ui): built-in banners in the name style picker`.

### Preset banners 11: `flaxative-ui` motion

**Phase:** U · **Depends on:** 10 · **Crates:** `flaxative-ui` · spec §5.3, §6.4; **Review Focus 3, 5** · **This task can be dropped** (Decision 10): presets then ship still.

**Files:**
- Create: `crates/flaxative-ui/src/widgets/preset_banner/{motion.rs,preset_banner.wgsl}`
- Modify: `crates/flaxative-ui/src/widgets/preset_banner/mod.rs` (the layer draws the shader primitive in the picture's place when `Motion::Moving` and motion is available), `crates/flaxative-ui/src/widgets/flag_banner/wave.rs` (**visibility only**: `scoped`, `poll_now` and the availability answer become `pub(crate)`; no line of behaviour changes), `crates/flaxative-ui/src/screens/main/media.rs` (`member_preset_motion(user)`, `preview_preset_motion()`, `preset_moving`; the animation clock ticks while a flag waves **or** a preset moves), `crates/flaxative-ui/src/screens/main/member_list/mod.rs` and `cosmetics_picker.rs` (pass `Motion::Moving` under `member_banner_animates`' gates and for the samples), `crates/flaxative-ui/tests/preset_banners.rs`, `xtask/src/test_runner.rs` (list `flaxative-ui/preset_banners` where `flaxative-ui/flag_banners` is, if its GPU tests need the same treatment), README

**The shader:** one quad, the still's texture, a 32-byte uniform `{time, ramp, opacity, kind, p0, p1, p2, p3}`. `kind` 1 sheen (a band of at most +8 %, 20 % of the width wide, leaning, crossing once per `PERIOD` = 6 s), 2 flow (the sample point moved by two travelling sines, at most 3 % of the height, scaled by `smoothstep(0.25, 0.45, u)` so nothing moves under the name), 3 twinkle (a pixel whose luma exceeds the mean of four taps around it by a threshold is scaled by up to ±35 %, the phase from an integer hash of its cell in a 24 × 6 grid). Every effect is multiplied by `ramp` (0 to 1 over 0.6 s). The numbers live in `motion.rs`, which fills them into the shader source and mirrors the formulas for its tests, as `wave.rs` does. `PresetPipeline` keeps at most 4 textures and is built under wgpu error scopes; an error sets preset motion broken.

- [ ] **Step 1: Failing tests:**
  - `the_shader_validates` (naga, the filled-in source) (**Review Focus 5**).
  - `ramp_zero_is_the_still` (**Review Focus 5**): the mirrored formulas at ramp 0 return the sampled colour unchanged for every kind; on a GPU when the test machine has one (the flags' GPU test pattern), the drawn frame at ramp 0 equals the still within 1 of 255.
  - `the_sheen_never_exceeds_its_cap` (**Review Focus 3**): over a loop, no factor above 1.08; `flow_does_not_move_the_left_quarter`; `twinkle_stays_within_its_range`.
  - `the_loop_closes`: every kind at `time` 0 and `PERIOD` gives the same result.
  - `a_broken_pipeline_draws_the_still` and `the_software_renderer_draws_the_still` (**Review Focus 5**).
  - `motion_follows_the_banner_gates`: no hover, before the dwell, reduced motion, unfocused, `FLUXER_NO_FLAG_WAVE=1` → `Still`; a recipe with `MotionKind::None` → `Still` always.
  - `the_clock_runs_only_while_something_moves`.
  - `flag_waves_are_untouched`: `wave::uniform` and `wave::shader_source()` equal their values before this task (hashes written in the test).
- [ ] **Step 2–4:** FAIL → implement → PASS → gate. No new scene (goldens are stills).
- [ ] **Step 5: Commit** `feat(ui): preset banners move on hover`.

---

## Phase A — acceptance

### Preset banners 12: acceptance tests, the checklist, parity and documents

**Phase:** A · **Depends on:** 7, 11 (or 10, if motion was dropped) · **Crates:** `apps/flaxative` (tests), docs

**Files:**
- Create: `apps/flaxative/tests/preset_banners_acceptance.rs` (`devserver` feature; the pattern of `personal_banners_acceptance.rs`), `docs/acceptance/preset-banners.md` (spec §2's ten items as Charles's steps, each naming the test that covers it or "Charles only")
- Modify: `docs/parity/member-cosmetics.md` (a "Preset banners" section) and `docs/parity/README.md`, the READMEs of `fluxer-proto`, `fluxer-devserver`, `flaxative-core`, `flaxative-ui`

- [ ] **Step 1: Tests** (waits are on conditions with a 10 s limit; models are read, nothing is drawn):
  - `the_rows_carry_their_presets_after_start`: scenario `cosmetics_presets`.
  - `pick_save_and_see_it`: the picker's actions, then the own row's model and the request log (`preset: "ocean"`).
  - `picking_a_preset_takes_the_flag_off`, and the reverse, end to end.
  - `everywhere_and_remove`.
  - `a_moderator_reset_takes_it_off`.
  - `an_unknown_code_shows_the_picture`.
  - `a_restart_shows_the_same`.
  - `upstream_server_gets_no_preset` (**Review Focus 1**): the same walk on `cosmetics_flags` (no preset feature); the request log holds no body with `preset`, no row model has one, the picker has no section.
  - `two_accounts_one_with_presets`.
  - `the_log_names_no_code`.
- [ ] **Step 2:** Walk the checklist against the tests. "Charles only": the look of the twenty on his screens in both themes, banding on his monitors, the motion, a released build beside the new one, the real gateway's READY after the deploy.
- [ ] **Step 3:** The report lists the follow-up issues of Decision 12 (titles and texts) for the orchestrator to open.
- [ ] **Step 4:** Gate (`cargo xtask parity-check` is part of it). A fresh reviewer reads the client branch against spec §5 to §8 and the Review Focus tests. The main session then merges `feat-preset-banners` into `settings`.
- [ ] **Step 5: Commit** `test(app): preset banners end to end; checklist and parity`.

---

## What Charles does

1. Answer the six questions of spec §15, or let the recommendations stand.
2. Look at the contact sheet after Task 5 (`preset_catalogue`, Dark and Light) and say what to change.
3. Nothing else for the client half: it merges into `settings` and reaches a nightly as usual. Until the server is deployed it is today's client.
4. Review and merge the fork's PR `feat-preset-banners` → `main` on `git.forked.io/charles/fluxer`.
5. Deploy with `.forgejo/DEPLOY-preset-banners.md`: pin the tag, roll out `api` (with the worker) and `gateway`. No manifest patch, no database step, no secret.
6. Walk `docs/acceptance/preset-banners.md`.
7. Have the GitHub copies brought up to date by the usual steps.

## Who pays

- **The server:** about 20 bytes on a wearer's member payload; one more field on rows it reads anyway; no job, no storage, no media proxy load. A preset wearer costs the instance less than a picture banner wearer.
- **Each client:** about 2 ms of CPU per (preset, row height) once *(estimated)*; at most 10.7 MB of rasters in the worst case, usually well under 1 MB; one extra draw call while a preset moves. Nothing is downloaded.
- **The build:** no new dependency, no asset files; the client binary grows by code only.
- **Agents:** 12 tasks in 7 waves; never more than 2 compiling client agents at once (waves 1 to 4 pair one server task with one or two client tasks).

## Rollback

- **Before the server deploy:** nothing to roll back; the client draws nothing new.
- **Server:** re-pin the previous images (the deploy notes). Old code ignores `preset` in requests and omits it from payloads; the column survives old writes; rolling forward shows every choice again.
- **Feature off without a rollback:** `feature_preset_banners` to 0 in every limit rule (and a gateway restart to apply it to held members at once).
- **Client:** revert the merge of `feat-preset-banners` into `settings`; or ship without Task 11 (stills only). No setting and no stored client state belongs to this feature, so nothing is left behind.

## If Charles decides otherwise

| Question (spec §15) | Other answer | What changes |
|---|---|---|
| 1 catalogue | other looks, 16 or 24 | Task 5's list, Task 1's list and `codes.json`; tell both before w1 |
| 2 flag with preset | allow both | Task 2 drops the one-of rule; a composition design is needed first: stop and re-plan Tasks 8 to 10 |
| 3 community switch | yes | a new server task after 2 (bit 32, the mask, a display walk as `flag_display_changed`) and a client task after 8 (Moderation switch, the gate's bit, the "doesn't show" line) |
| 4 motion | none | drop Task 11 |
| 5 list on the server | shape only | Task 1 validates the pattern alone; Task 9's list test compares nothing; unknown codes become ordinary |
| 6 rainbow or own colours | yes | rainbow: one more recipe, and question 3 should then be yes; own colours: a new design (the wire carries parameters) |

## Self-review notes

- Spec coverage: §0 → the whole plan; §2 → Task 12; §4.1 → Task 1; §4.2 → Tasks 1, 2, 3; §4.3 → Tasks 2, 3, 7, 8; §4.4, §4.5 → Tasks 1, 2; §4.6 → Tasks 1, 6; §5.1, §5.2 → Task 5; §5.3 → Task 11; §5.4 → Tasks 5, 9; §6.1–§6.3 → Tasks 5, 9; §6.4 → Task 11; §7.1 → Tasks 6, 8, 9; §7.2 → Tasks 8, 10; §7.3 → Task 7; §8 → the Review Focus tests and the Global Constraints; §9 → Task 4's deploy notes; §10 → each task's tests; §11 → Task 4; §12 → Task 12; §14 → the Global Constraints, Decisions 6 to 10 and 12; §15 → "If Charles decides otherwise".
- Names used across tasks: `PRESET_BANNER_CODES`, `isPresetBannerCode`, `PresetBannerCodeType`, `preset_banner`, `presetBanner`, `feature_preset_banners`, `presetBannersAvailable`, `userMayWearPresetBanner`, `resolvePreset`, `preset_banners`; `PresetCode`, `MemberCosmetics::preset`, `SetCosmetics::preset`, `without_preset`, `Session::preset_banners`, `App::preset_banners_shown`, `App::preset_banners_live`, `RowCosmetics::preset`, `FirstChoice`, `strip_preset_fields`, `gate_presets`, `PRESETS_NOT_AVAILABLE`, `Recipe`, `MotionKind`, `catalogue::{all, get}`, `paint::{shade, render}`, `raster::{Key, Cache, Lookup}`, `preset_banner::{layer, layer_on, Motion}`, `PresetPipeline`, `PRESET_BANNER_SCREENS`.
- Decided here rather than in the spec: the art task first and independent (Decision 2), the checkpoint that does not block (3), the fixture as the list's check (4), the copied availability module (5), a resolver that reads no guild (6), where the reset changes (7), the layer and the pipeline as their own types (8, 9), motion last and droppable (10).
- Not verified while writing: the exact files of the "everywhere" record and of the standing choice's row were located (`CosmeticsEverywhere.ts`, `CosmeticsDefaults.ts`, `CosmeticsDefaultRepository.ts`, `CosmeticsTypes.ts`) but not read line by line; Task 3 follows the flag's path through them and reports any difference. The package filter names of the test commands (`@fluxer/limits`) are taken from the directory names; a task corrects one that is wrong and says so.
- Not in this plan, on purpose: a community switch, a trait, an admin clear, own colours, a Light variant, procedural per-frame motion, the web app (spec §1 non-goals; Decision 12).
