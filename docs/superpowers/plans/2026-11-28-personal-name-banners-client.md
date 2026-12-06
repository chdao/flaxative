# Personal Name Banners — Client Half (Flaxative) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** On a server that advertises `personal_nameplates`, a user uploads a member-list name banner of their own (one by default), replaces or deletes it, and wears it in a community or in all of them, from the "Your banner" card of the cosmetics picker ("Edit community profile" and Settings → Profile → "Name style"). The card says when a community does not show members' own banners and which banner members see there instead (the fallback). A community's admin turns the display off and on in Community settings → Moderation. Drawing does not change: the server already resolves what each row shows. Anywhere else Flaxative looks and sends exactly what it does today. Charles, 2026-11-28: "each user can upload its own name style banner? kind of like the profile banner?", "One per user is right.", "Yes, communities should have a setting to decide if they display personal banners.", and "Go" (spec §11 D1–D3).

**Architecture:**
- `fluxer-proto`: `NameplateRef.personal`; `Guild.nameplate_flags` as a raw `NameplateFlags(u32)` that keeps every bit; `PersonalNameplate`, `PersonalNameplates`, `MyGuildCosmetics`; `SetCosmetics.personal_nameplate_id`; `ResetCosmetics.personal_nameplate`; `EverywhereAccepted.hidden_count`; `GuildUpdateRequest.nameplate_flags`; `WellKnown::personal_nameplates()`, `ReadyPayload::personal_nameplates()`.
- `fluxer-api`: the five personal calls, by slot.
- `fluxer-core`: `Session::personal_nameplates` (the last live READY) and `Session::personal_nameplates_live()` (what sends); `ApiRequest::needs_personal_nameplates()` beside `is_cosmetics()`, both exhaustive; the personal store (`Cosmetics.personal`, `Cosmetics.my_guild`), actions, errors and selectors (`personal_card`, the §5.3 preview); `FieldEdit::ShowPersonalBanners`; `Effect::ForgetMedia`.
- `fluxer-ui` and `fluxer-platform`: the upload flow moved out of the Banners tab into a shared module; the "Your banner" card; the Moderation switch; the member menu's wording; `Images::forget` plus a disk counterpart.
- `fluxer-devserver`: a `cosmetics_personal` scenario with the routes, the flag, a hiding community, an animated personal banner and a replace on the timeline.

**Tech Stack:** Rust 1.98.1, iced 0.14, tokio, axum devserver, as before. **No new dependency.** A task that finds it needs one stops and asks.

**Spec:** `docs/superpowers/specs/2026-11-28-fluxer-native-personal-name-banners-design.md` (cited as *spec §n*; Charles's answers are *spec §11 D1–D3*; the plans' changes are marked "Amended 2026-11-28 (plans)"). It builds on member cosmetics (*cosmetics spec*, plan `2026-11-25-fluxer-native-member-cosmetics.md`). The server half is `docs/superpowers/plans/2026-11-28-personal-name-banners-server.md` (*server plan*). The agent contract is `CLAUDE.md`.

## Global Constraints

- **Tracking issue: #1516.** Every commit carries `Refs #1516` (and its task issue, if the orchestrator files one) and the trailer `Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>`. Task issues, if filed: label `task`, title `Personal banners C<N>: <name>`, body linking #1516; PR titles `Personal banners C<N>: <name> (#<issue>)` with `Closes #<issue>` and `Refs #1516`.
- Everything in the earlier plans' Global Constraints still applies:
  - The crate rules of `CLAUDE.md`: `fluxer-core` has no I/O, no clock and no randomness (time is the injected `Clock`; delays are `Effect::Schedule`). `fluxer-ui` has no I/O path but the sanctioned ones. This plan adds **no** new I/O path: the file dialog and file read reuse the Banners tab's (`State::take_pick_request`, `State::take_read_request`), and forgetting media goes through the existing image cache.
  - **Server data never panics or hangs the client.** Every new field is lenient: a bad value reads as absent (`personal` → false, `nameplate_flags` → 0, a bad `PersonalNameplate` entry is skipped).
  - No tokens in the repo, fixtures, logs, `Debug` output or test output.
  - Nothing on Charles's desktop: every `cargo` command outside `cargo xtask ci` runs under `dbus-run-session` with `FLUXER_GAMES_FORBID=1 FLUXER_OVERLAY_FORBID=1 FLUXER_CAMERA_FORBID=1 FLUXER_KWIN_FORBID=1 FLUXER_NO_DESKTOP_NOTIFICATIONS=1`. No screenshot of a live desktop; goldens only in the docker image below.
  - **Never contact `fluxer.forked.io` from any test.** Client tests run against `fluxer-devserver` and fixtures.
- **Capability rule [Charles, 2026-11-25]:** "make sure the server emits that capability to the client so that we don't poke servers that don't have it." With lesson (c) of the game icons build:
  - `Session::personal_nameplates: bool` is the answer of the **last live READY** (`gateway_features` holds `personal_nameplates`), kept across a disconnect, never set by discovery alone or by a cached READY, false before the first READY and after logout. `WellKnown::personal_nameplates()` is parsed but only reported (`AccountStatus`), never trusted for sending.
  - `Session::personal_nameplates_live()` is that answer **and** the gateway live on the connection that gave it (its READY, or a RESUMED of it). **Every** personal request and **every** personal field (`personal_nameplate_id`, `personal_nameplate`, `nameplate_flags`) is sent only while it is true. Between a disconnect and the next READY the card's buttons are disabled; a READY without the feature drops every personal draft.
  - Pinned: `no_personal_request_without_capability` (Task 3), `no_personal_field_before_this_connections_ready` (Task 3), `upstream_and_old_fork_get_zero_personal_requests` (Task 10).
- **Lessons from game icons, binding here:**
  - **(b) No id that pairs a user with content in a URL path, a log line or `Debug`.** The client calls `/users/@me/nameplates/{slot}`, never an id path. `Debug` of `PersonalNameplate`, `PersonalNameplates`, `MyGuildCosmetics`, the new `ApiRequest`/`ApiResult` variants and `Effect::ForgetMedia` prints neither a banner id, a hash nor a URL (`PersonalNameplate(slot 0, animated)`, `ForgetMedia(2 urls)`); no `tracing` call names them. The upload's `data:` URI is never in `Debug`. Pinned by `debug_prints_no_id_hash_or_url` (Task 1) and `personal_logs_name_no_banner` (Task 4).
  - **(c) What the client remembers and re-sends survives the round trip.** `nameplate_flags` is kept as the server sent it, every bit, through READY, `GUILD_UPDATE`, the guild store and the Moderation form; the PATCH carries bit 0 only and the server keeps the other bits (Decision 2 as amended 2026-11-28). The picker's "Wear it here" draft is sent only under `personal_nameplates_live()`. Pinned by `nameplate_flags_unknown_bits_survive_the_round_trip` (Tasks 1 and 4) and `personal_draft_dropped_when_a_ready_drops_the_feature` (Task 3).
  - **(h) Cross-component fixtures are shared files.** The wire fixtures are the fork's `packages/constants/fixtures/personal_nameplates/` (server plan Task 1), vendored byte for byte under `fixtures/cosmetics/personal/` with a `SOURCE` file naming the fork commit. Until the server branch has them, Task 1 writes them from spec §5 by hand and says so in `SOURCE`; Task 10 re-vendors and `cmp`s each file.
  - **(i) Screenshot comparison tolerates 0.5 % of pixels**, so every small element this plan draws has a **behaviour test** besides its golden: the card's count ("1 / 1"), the explanation line, the switch's state, the disabled buttons while offline, the animated preview on hover only, the menu wording, and the member row's unchanged layout. Named in each task.
- **Names, exactly as the spec and the server plan:** routes `GET /users/@me/nameplates`, `POST /users/@me/nameplates` `{image}`, `PUT /users/@me/nameplates/{slot}` `{image}`, `DELETE /users/@me/nameplates/{slot}`, `GET /guilds/{g}/members/@me/cosmetics`; fields `personal_nameplate_id`, `personal_nameplate`, `hidden_count`, `nameplate_flags` (bit 0 `HIDE_PERSONAL_NAMEPLATES`, bit 1 reserved for #1494); error codes `MAX_PERSONAL_NAMEPLATES` and 503 `SERVICE_UNAVAILABLE` with `Retry-After`.
- **Strings (spec §8, word for word):** "Your banner"; "Upload banner…"; "Replace…"; "Delete"; "Wear it here"; "Use in all my communities"; "Your new banner replaces this one in every community where you wear it."; "Delete your banner? It comes off in every community where you wear it."; "People who already loaded it may still have a copy."; "{Community} doesn't show members' own banners. Members here see the banner below instead."; "Name banner — shown here when your own banner isn't"; "Applied in {n} communities. {m} don't show members' own banners; your banner below shows there."; "Your instance doesn't allow personal banners on your account right now. It isn't shown anywhere."; "This community blocks your banner."; "Your old banner is still being removed. Try again in a moment."; "Name banners"; "Show members' own banners"; "Members can upload a banner of their own and wear it in every community that shows them. Turn this off to show only instance and community banners here. Choices are kept."; "Block this member's banner here"; "Their own banner is blocked here, and so is any picture they upload in its place."; accessible names "Your banner", "Your banner, animated", "Preview of your banner, cut to 5:1 from the middle".
- **Goldens:** drawn only in the `fluxer-native-shots:u2204` docker image on lavapipe (`docs/screenshots/README.md`, "The screenshot tests"): `WGPU_BACKEND=vulkan VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.x86_64.json`, `--user "$(id -u):$(id -g)" -e HOME=/tmp`. Never from a hardware GPU.
  - New scenes go into a new `PERSONAL_BANNER_SCREENS` const in `crates/fluxer-ui/tests/screenshot_suite.rs`, with its `…_are_in_the_suite_and_described` test, and are listed in `docs/screenshots/README.md`. Scene names use the repository's underscores (spec §8.6's hyphenated names map one to one).
  - **No existing golden changes**: every existing scene runs without `personal_nameplates`. Every PR shows `git diff --name-only origin/feat-personal-nameplates -- fixtures/golden` listing added files only. `UPDATE_GOLDEN=1` is run only for the PR's own new scenes.
  - Pictures in goldens and fixtures are made-up art from `fluxer_devserver::images` (`nameplate_frames` and its siblings), never real banners.
- **Resource rules for agents (2026-11-24 incident):** at most **4 compiling agents across all workflows** (client and server together), each with `CARGO_BUILD_JOBS=6 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0`. Check `free -g` (≥ 20 GB available) and `df -h /home` (≥ 300 GB free) before a wave. One target dir per worktree under `~/src/fluxer-native-target/pb-c<N>`, deleted when the task is merged. No binaries, images or large logs in `/tmp` or the scratchpad.
- **Repository and branching:**
  - The orchestrator cuts **`feat-personal-nameplates`** from `origin/settings` and pushes it before Task 1.
  - Task branches `personal-c<N>-<slug>` from `origin/feat-personal-nameplates`; worktrees `~/src/fluxer-native-wt/pb-c<N>`; PRs target `feat-personal-nameplates`.
  - Task PRs merge under the fluxer-native merge authority (reviewed, green, labelled). **Merging `feat-personal-nameplates` into `settings` is Charles's.**
  - Never `git stash`. Never merge your own branch. Delete the task branch and its worktree at merge time.
- **The gate:** `FLUXER_SCREENSHOT_TESTS=1 cargo xtask ci`, green locally and on both runners.
- **Registries are append-only; registration files take short additions only and conflicts keep both sides:** `ApiRequest`, `ApiResult`, `CoreEvent`, `Effect`, `UserAction`, `FieldEdit`; `lib.rs`/`mod.rs`, READMEs, `crates/fluxer-core/src/{app.rs,event.rs,effect.rs}`, `crates/fluxer-ui/tests/{screenshots.rs,screenshot_suite.rs}`, `crates/fluxer-devserver/src/http.rs` routes, `docs/parity/*`.

## Decisions made in the plan

1. **Two classifications, both exhaustive.** `ApiRequest::is_cosmetics()` keeps its meaning (gated on `cosmetics_supported`), and the five personal requests are in it. A new `ApiRequest::needs_personal_nameplates()` is the second exhaustive match with no catch-all arm: the five personal requests are `true`; `SetMemberCosmetics`, `SetCosmeticsEverywhere`, `ResetMemberCosmetics` and `UpdateGuild` are `false` as requests but have their personal **fields** stripped by `strip_personal_fields(&mut ApiRequest, live: bool)` before any effect leaves the core. A new request does not compile until it is placed in both.
2. **`NameplateFlags(u32)` keeps every bit.** `hide_personal()` reads bit 0; `with_hide_personal(bool) -> Self` changes only bit 0. ~~The Moderation form's `FieldEdit::ShowPersonalBanners(bool)` builds the PATCH value from the store's current flags, so bit 1 (set by a future #1494 build, or by hand) is sent back as it was.~~ **Amended 2026-11-28 (review; the fork's code wins):** the fork's `PersonalDisplaySwitch.prepare` refuses any bit but bit 0 with `INVALID_FORM_BODY` and keeps the community's stored bits, and `guilds.mdx` says "send 0 or 1". So the PATCH carries bit 0 only (`NameplateFlags::default().with_hide_personal(..)`), the server keeps bit 1 and the rest, and the client keeps every bit it reads.
3. **The personal store** (`fluxer-core/src/cosmetics/personal.rs`): `PersonalState::{Unknown, Loading, Loaded { nameplates, limits }, Failed}`, forgotten at READY and refreshed after every upload, replace and delete answer; `my_guild: HashMap<Snowflake, MyGuildCosmetics>`, fetched when the sheet opens for a community, forgotten at READY and after a save there. Both requests count toward the existing cosmetics request budget (`GUILD_LISTS_IN_FLIGHT` is not used; at most one of each in flight).
4. **Errors extend `CosmeticsError`**: `MaxPersonal`, and `Busy { retry_at }` for a 503 with `Retry-After` (spec §8.1). Existing arms unchanged.
5. **Forgetting media is an effect.** When a member update, a `GUILD_MEMBER_UPDATE`, a list answer or the user's own replace/delete answer replaces or removes a `NameplateRef { personal: true }`, the core emits one `Effect::ForgetMedia { urls }` with the old still and animated URLs (`media_urls::nameplate_still`/`nameplate_animated` at every size the UI requests). The runtime hands it to the UI's `Images::forget` and to `fluxer-platform`'s `ImageCache::forget`, which removes the memory entry and the disk files of the plain and the restricted (`r:nameplate:`) keys. Community and instance banners never emit it (their pictures do not change).
6. **The upload flow is moved, not copied** (Task 7): `centre_crop`, `crop_preview`, the pick and read requests and the upload form state move from `entity_settings/guild/banners.rs` to `crates/fluxer-ui/src/screens/main/banner_upload.rs`; the Banners tab calls it, with its golden unchanged.
7. **The vendored OpenAPI** is re-vendored in Task 10 from the fork's `feat-personal-nameplates` head after server Task 12 (`cargo xtask vendor-spec --from ~/src/fluxer-personal/fluxer_api/src/api/openapi/openapi.json`; `spec/SOURCE` names that commit), and the new types join `spec_contract.rs`. Until then nothing in the client needs the document: the wire is fixed by spec §5 and the shared fixtures.

---

## Review Focus

1. **A personal request or field reaches a server that did not advertise it in this connection's READY** (upstream, the fork before this release, a mixed deploy, a cached READY, a reconnect). Pinned:
   - `no_personal_request_without_capability` (Task 3)
   - `no_personal_field_before_this_connections_ready` (Task 3)
   - `upstream_and_old_fork_get_zero_personal_requests` (Task 10)
2. **The client clears bit 1 or another bit it did not mean to change.** Pinned:
   - `nameplate_flags_unknown_bits_survive_the_round_trip` (Tasks 1 and 4)
   - `switch_sends_bit_0_only_and_keeps_the_rest` (Task 9; renamed 2026-11-28 review, Decision 2)
3. **A removed or replaced picture stays on this client** (memory or disk), or a community banner is forgotten needlessly. Pinned:
   - `replace_forgets_the_old_urls` and `community_banner_change_forgets_nothing` (Task 4)
   - `forget_removes_memory_and_disk_files` (Task 6)
   - `replaced_banner_reloads_from_the_new_url` (Task 10)
4. **The card lies** about what a community shows (hidden, blocked, at limit 0, the fallback). Pinned:
   - `card_model_for_each_state` (Task 4)
   - `preview_follows_the_server_rule` (Task 4)
   - `hidden_explanation_is_real_text_in_focus_order` (Task 8)
5. **Drawing changed** for a personal banner, or an existing golden moved. Pinned:
   - `personal_row_layout_equals_community_row_layout` (Task 9)
   - the unchanged existing scenes (every UI task)
6. **A banner id or picture URL leaks into a log or `Debug`.** Pinned:
   - `debug_prints_no_id_hash_or_url` (Task 1)
   - `personal_logs_name_no_banner` (Task 4)

## Dependency graph and waves

```text
Task ← depends on
1 ← —            5 ← 1            9 ← 4, 5
2 ← 1            6 ← 3            10 ← 8, 9, 6 (and server Task 12 for the OpenAPI)
3 ← 1            7 ← —
4 ← 2, 3         8 ← 4, 5, 7
```

| Wave | Tasks | What lands |
|---|---|---|
| c1 | 1, 7 | proto types and fixtures; the shared upload module |
| c2 | 2, 3, 5 | API calls; capability and classification; devserver |
| c3 | 4, 6 | store, actions, selectors; forgetting media |
| c4 | 8, 9 | "Your banner" card; the Moderation switch, menu wording, member row |
| c5 | 10 | acceptance, OpenAPI, docs, parity, review |

Client work does not wait for the server: everything but Task 10's OpenAPI and re-vendoring steps runs against the devserver.

## File structure

New in the client:
- `crates/fluxer-proto/tests/personal_nameplates.rs`; `fixtures/cosmetics/personal/{SOURCE,README.md,member_with_personal.json,guild_with_nameplate_flags.json,my_nameplates.json,my_guild_cosmetics.json,everywhere_answer.json}`; `fixtures/gateway/ready_personal_nameplates.json`; `fixtures/instance/well_known_personal_nameplates.json`
- `crates/fluxer-api/tests/personal_nameplates.rs`
- `crates/fluxer-core/src/cosmetics/personal.rs`; `crates/fluxer-core/tests/{personal_capability,personal_store,personal_selectors}.rs`
- `crates/fluxer-platform/tests/image_forget.rs`
- `crates/fluxer-ui/src/screens/main/banner_upload.rs` (beside `cosmetics_picker.rs`; the Banners tab already imports from `screens::main`, e.g. `media`); `crates/fluxer-ui/tests/{cosmetics_picker_personal,guild_settings_name_banners,member_list_personal}.rs`
- `crates/fluxer-devserver/tests/personal_nameplates.rs`; `fixtures/scenarios/cosmetics_personal.toml`
- `apps/fluxer/tests/personal_banners_acceptance.rs`; `docs/acceptance/personal-name-banners.md`

---

### Task 1: `fluxer-proto` the personal fields, types and flags

**Depends on:** — · **Crates:** `fluxer-proto`

**Files:**
- Modify: `src/models/cosmetics.rs` (`NameplateRef.personal`, `SetCosmetics.personal_nameplate_id: Patch<Snowflake>`, `ResetCosmetics.personal_nameplate: bool`, `EverywhereAccepted.hidden_count: u32` lenient default 0, the new types), `src/models/guild.rs` (`Guild.nameplate_flags: NameplateFlags`), `src/models/guild_admin.rs` (`GuildUpdateRequest.nameplate_flags: Option<NameplateFlags>`, skipped when `None`), `src/models/instance.rs` (`WellKnown::personal_nameplates`), `src/gateway/ready.rs` (`ReadyPayload::personal_nameplates`, `GATEWAY_FEATURE_PERSONAL_NAMEPLATES`), README
- Create: the fixtures of File structure (vendored or hand-written, `SOURCE` says which), `tests/personal_nameplates.rs`

**Produces:**
```rust
pub struct NameplateFlags(u32);                 // lenient: a non-integer or negative reads as 0; serialises the raw u32
impl NameplateFlags { pub const HIDE_PERSONAL: u32 = 1; pub fn bits(self) -> u32; pub fn hide_personal(self) -> bool;
  #[must_use] pub fn with_hide_personal(self, hide: bool) -> Self; }  // touches bit 0 only
// NameplateRef gains: pub personal: bool     (`personal: true` only; anything else is false)
pub struct PersonalNameplate { pub id: Snowflake, pub asset: AssetHash, pub animated: bool, pub slot: u8, pub worn_in_count: u32 }
pub struct PersonalLimits { pub max_personal_nameplates: u8, pub upload_max_bytes: u64 }
pub struct PersonalNameplates { pub nameplates: Vec<PersonalNameplate>, pub limits: PersonalLimits }  // bad entries skipped
pub struct MyGuildCosmetics { pub nameplate_id: Option<Snowflake>, pub personal_nameplate_id: Option<Snowflake>,
  pub name_font_id: Option<Snowflake>, pub personal_displayed: bool }
pub struct PersonalUpload { pub image: String }   // Debug: "PersonalUpload(<n> bytes)"
impl WellKnown { pub fn personal_nameplates(&self) -> bool; }
impl ReadyPayload { pub fn personal_nameplates(&self) -> bool; }
```

- [ ] **Step 1: Failing tests.**
  - `member_with_personal_parses`: `member_with_personal.json` → `cosmetics.nameplate.personal == true`; `member_with_cosmetics.json` (existing) → false.
  - `personal_garbage_reads_false`: `"personal": "yes"`, `1`, `false`, `null` → false, and the rest of the ref parses.
  - `guild_nameplate_flags_parse_leniently`: the fixture's value with bit 1 and an unknown bit kept; absent, `"3"`, `-1`, `1.5`, `null` → 0 (no panic).
  - `nameplate_flags_unknown_bits_survive_the_round_trip` (**Review Focus 2**, lesson c): parse `0b10110`, `with_hide_personal(true)`, serialise → `0b10111`; `with_hide_personal(false)` on `0b10111` → `0b10110`.
  - `guild_update_request_omits_or_carries_nameplate_flags`: `None` → no key, byte for byte today's body; `Some` → the raw integer.
  - `set_cosmetics_personal_patch`: keep → no key; `Set(id)` → the id; `Clear` → `null` (matching the existing `Patch` rules).
  - `reset_cosmetics_personal_flag`: `false` → no key (today's body byte for byte); `true` → `"personal_nameplate": true`.
  - `everywhere_hidden_count`: `everywhere_answer.json` → 1; the existing `everywhere_accepted.json` → 0.
  - `personal_lists_parse_and_skip_bad_entries`: `my_nameplates.json`; an entry with a bad hash, a slot of 300, or a missing id is skipped; limits default to 1 and 4 MiB when absent.
  - `my_guild_cosmetics_parses`.
  - `capability_flags`: `well_known_personal_nameplates.json` → true; the existing discovery fixture → false; `ready_personal_nameplates.json` → true; the existing cosmetics READY → false.
  - `debug_prints_no_id_hash_or_url` (**Review Focus 6**, lesson b): `format!("{:?}")` of each new type, of a `NameplateRef` with `personal`, and of `PersonalUpload` contains no snowflake of the fixture, no hash, no `data:` and no `http`.
  - `fixtures_match_source`: each file under `fixtures/cosmetics/personal/` is listed in `SOURCE` with its SHA-256, and the hash matches (so a hand edit is caught; Task 10 re-vendors).
- [ ] **Step 2–4:** FAIL → implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(proto): personal name banner types, nameplate_flags, personal_nameplates flag`.

### Task 2: `fluxer-api` the personal calls

**Depends on:** 1 · **Crates:** `fluxer-api`

**Files:**
- Modify: `src/cosmetics.rs` (five methods), README
- Test: `tests/personal_nameplates.rs` (as `tests/cosmetics.rs` does it)

**Produces:**
```rust
impl Client {
    pub async fn personal_nameplates(&self) -> Result<PersonalNameplates>;                          // GET /users/@me/nameplates
    pub async fn upload_personal_nameplate(&self, req: &PersonalUpload) -> Result<PersonalNameplate>;  // POST /users/@me/nameplates
    pub async fn replace_personal_nameplate(&self, slot: u8, req: &PersonalUpload) -> Result<PersonalNameplate>; // PUT …/{slot}
    pub async fn delete_personal_nameplate(&self, slot: u8) -> Result<()>;                          // DELETE …/{slot}
    pub async fn my_guild_cosmetics(&self, guild: Snowflake) -> Result<MyGuildCosmetics>;           // GET /guilds/{g}/members/@me/cosmetics
}
```

- [ ] **Step 1: Failing tests.**
  - `each_call_uses_its_route_and_method`; `replace_and_delete_paths_hold_the_slot_not_an_id` (lesson b).
  - `max_personal_maps_to_its_code`: a 400 `MAX_PERSONAL_NAMEPLATES` body → the API error with that code.
  - `busy_503_keeps_retry_after`: a 503 with `Retry-After: 5` → an error carrying 5 s (as the rate-limit errors carry theirs).
  - `garbage_answers_are_errors_not_panics`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(api): personal name banner calls`.

### Task 3: `fluxer-core` the capability, the classification, the stripping

**Depends on:** 1 · **Crates:** `fluxer-core`, `apps/fluxer` (dispatch arms only)

**Files:**
- Modify:
  - `src/session.rs`: `personal_nameplates`, the live-connection tracking and `personal_nameplates_live()`, reset as Global Constraints say; `AccountStatus` reports discovery's value.
  - `src/effect.rs`: `ApiRequest::{PersonalNameplates, UploadPersonalNameplate { file: FileRef }, ReplacePersonalNameplate { slot: u8, file: FileRef }, DeletePersonalNameplate { slot: u8 }, MyGuildCosmetics { guild_id }}`; `is_cosmetics()` places them; `needs_personal_nameplates()` (Decision 1); `Effect::ForgetMedia { urls: Vec<Url> }` (its `Debug` prints the count only); `strip_personal_fields`.
  - `src/event.rs`: the matching `ApiResult` variants.
  - `src/app.rs`: every effect leaving the reducer passes `strip_personal_fields` with `personal_nameplates_live()`; a personal request while not live is dropped before it is emitted (and logged without data).
  - `apps/fluxer/src/runtime.rs`: the five dispatch arms (the file read for the upload as `UploadNameplate` does it); `ForgetMedia` is a no-op here until Task 6.
  - READMEs.
- Test: `tests/personal_capability.rs`; `tests/cosmetics_capability.rs` (its `every_cosmetics_request_is_marked` and `every_request_on_a_cosmetics_route_is_marked` must include the new variants and routes; extend their lists)

- [ ] **Step 1: Failing tests.**
  - `flag_follows_live_ready_only`: discovery yes and no READY → false; a cached READY listing it (the restore path of `app.rs`) → false; a live READY with it → true; the next READY without it → false; logout → false.
  - `live_drops_on_disconnect_and_returns_on_resumed`: READY yes → live; gateway lost → not live, flag still true; RESUMED → live; a new READY without the feature → false.
  - `no_personal_request_without_capability` (**Review Focus 1**, Charles's rule): an account without the feature driven through READY, the picker in both hosts, Settings → Profile, community settings, the member menu, member updates with `personal: true`, and every `UserAction` this plan adds → no effect with `needs_personal_nameplates()` and no request whose body holds a personal field.
  - `no_personal_field_before_this_connections_ready` (**Review Focus 1**): with the flag true from an earlier connection, during a reconnect, `SaveCosmetics` with a personal draft, a reset with `personal_nameplate`, and a Moderation save with the switch → the requests leave without the personal fields (or not at all, for personal-only ones), and with them once the new READY lists the feature.
  - `personal_draft_dropped_when_a_ready_drops_the_feature` (lesson c): a draft pending at the READY that drops the feature is gone; the next Save sends only community fields.
  - `needs_personal_is_exhaustive`: a source scan, as `every_cosmetics_request_is_marked` does, finds every `ApiRequest` variant in `needs_personal_nameplates` with no `_ =>` arm.
  - `forget_media_debug_prints_a_count`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(core): personal_nameplates capability, live gating and field stripping`.

### Task 4: `fluxer-core` the personal store, actions, errors, selectors and forgetting

**Depends on:** 2, 3 · **Crates:** `fluxer-core`

**Goal:** spec §8.1–§8.2, §8.4; Decisions 2–5.

**Files:**
- Create: `src/cosmetics/personal.rs`
- Modify:
  - `src/cosmetics/mod.rs` (`Cosmetics.personal`, `Cosmetics.my_guild`, forgotten at READY), `src/cosmetics/actions.rs` (`CosmeticsError::{MaxPersonal, Busy}`, the writes in flight, `EverywhereResult.hidden`), `src/event.rs` (`UserAction::{UploadPersonalNameplate, ReplacePersonalNameplate, DeletePersonalNameplate, LoadPersonalNameplates, LoadMyGuildCosmetics}`; `SaveCosmetics` and `CosmeticsEverywhere` gain `personal: Patch<Snowflake>`; the reset gains `personal_nameplate`), `src/admin/form.rs` and `src/admin/guild.rs` (`FieldEdit::ShowPersonalBanners(bool)`, building `nameplate_flags` from the store's current value, Decision 2), the guild store (keeps `nameplate_flags` from READY and `GUILD_UPDATE`).
  - `src/selectors/cosmetics.rs`: `personal_card`, `personal_preview`; `picker_banners` marks the worn personal choice; `PickerTitle` gains the "shown here when your own banner isn't" title; `row_cosmetics` unchanged.
  - The member reducers: emit `Effect::ForgetMedia` (Decision 5).
- Test: `tests/personal_store.rs`, `tests/personal_selectors.rs`

**Produces:**
```rust
pub enum PersonalState { Unknown, Loading, Loaded { nameplates: Vec<PersonalNameplate>, limits: PersonalLimits }, Failed }
pub struct PersonalCard {                                        // selectors::cosmetics::personal_card(app, guild: Option<Snowflake>)
    pub banner: Option<PersonalNameplate>, pub count: (u8, u8),  // "1 / 1"
    pub can_upload: bool, pub can_replace: bool, pub can_delete: bool, pub busy: bool,
    pub wear: WearToggle,                                        // Here { on: bool } in the sheet, Everywhere on the Profile card
    pub hidden_here: Option<String>,                             // the community name when it hides personal banners
    pub limit_zero_with_banner: bool, pub error: Option<CosmeticsError>, pub live: bool,
}
pub fn personal_preview(app: &App, guild: Snowflake, draft: &PickerDraft) -> Option<NameplateRef>; // the §5.3 rule over the draft
```

- [ ] **Step 1: Failing tests.**
  - `opening_the_picker_loads_once`: `LoadPersonalNameplates` → one request; a second while loading → none; after `Loaded`, none until READY or a write answer.
  - `sheet_loads_my_guild_cosmetics_once_per_open`.
  - `upload_replace_delete_refresh_the_list`: each answer → one `PersonalNameplates` request.
  - `type_and_size_are_checked_before_sending`: a file over `upload_max_bytes` or of an unknown type → `CosmeticsError::Other` (the Banners tab's wording) and no request.
  - Error mapping, one test each: `MAX_PERSONAL_NAMEPLATES` → `MaxPersonal`; 503 with `Retry-After` → `Busy` with that wait; `NAMEPLATE_BLOCKED_IN_GUILD` → `Blocked`; `UNKNOWN_NAMEPLATE` → `Unknown`; 429 → `RateLimited`.
  - `save_sends_personal_with_the_community_fields`; `everywhere_result_counts_hidden`.
  - `card_model_for_each_state` (**Review Focus 4**): empty; filled and worn here; hidden here (flag bit 0, and `personal_displayed: false` from `MyGuildCosmetics` with the flag clear, e.g. a block); limit 0 with a banner (`limit_zero_with_banner`, delete only); limit 0 without (no card); not live (every `can_*` false, `live` false); busy while a write is in flight. Each asserts the exact fields, including `count` (lesson i).
  - `preview_follows_the_server_rule` (**Review Focus 4**): the personal draft when shown here; the community tile when hidden or when the personal draft is off; none when neither.
  - `replace_forgets_the_old_urls` (**Review Focus 3**): a `GUILD_MEMBER_UPDATE` replacing a `personal: true` ref → one `ForgetMedia` with the old still and animated URLs at every requested size; the user's own replace answer → the same for their old picture; a removal (ref gone) → the same.
  - `community_banner_change_forgets_nothing` (**Review Focus 3**).
  - `nameplate_flags_unknown_bits_survive_the_round_trip` (**Review Focus 2**, store half): READY with `0b110`, `GUILD_UPDATE` with `0b100` → the store holds `0b100`; `FieldEdit::ShowPersonalBanners(false)` → the PATCH carries `1` (Decision 2 as amended; the server's answer brings `0b101` back).
  - `personal_logs_name_no_banner` (**Review Focus 6**): a `tracing` capture over this file's tests holds no banner id, hash or media URL.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(core): personal banner store, actions, card model and media forgetting`.

### Task 5: `fluxer-devserver` the `cosmetics_personal` scenario

**Depends on:** 1 · **Crates:** `fluxer-devserver`

**Goal:** spec §9 "Devserver fakes". The whole client feature runs with `cargo run -p fluxer -- --devserver cosmetics_personal`.

**Files:**
- Modify:
  - `src/cosmetics.rs`: the personal slots per persona (limit, slot ids kept across delete and upload), the five routes, `personal_nameplate_id` on the wear and everywhere routes (with `hidden_count`), `personal_nameplate` on the reset, the resolve rule of spec §5.5 (owner, flag, blocklist, limit, fallback) when building member objects, `nameplate_flags` on the PATCH (bit 0 only, others refused) and in guild objects; a 503 with `Retry-After: 5` while a deleted slot is "being removed" (configurable, 2 s).
  - `src/images.rs`: a personal picture made with `nameplate_frames` (animated) and a still one.
  - `src/http.rs` routes; `src/scenario.rs`; README.
- Create: `fixtures/scenarios/cosmetics_personal.toml` (extends `cosmetics`; the flag on in discovery and READY; one community with `HIDE_PERSONAL_NAMEPLATES`; ada wearing an animated personal banner; a timeline step replacing it after 3 s; the signed-in user with an empty slot; a persona at limit 0 with a banner from before), `tests/personal_nameplates.rs`

- [ ] **Step 1: Failing tests.**
  - `flag_only_in_the_personal_scenario`: `cosmetics_personal` advertises it in discovery and READY; `cosmetics` and `cosmetics_unsupported` do not, and answer 404 to every personal route.
  - `upload_replace_delete_by_slot`; `slot_id_survives_delete_and_upload`; `busy_slot_answers_503_with_retry_after`.
  - `resolve_hides_in_the_hiding_community_and_falls_back`; `resolve_refuses_another_owners_id`.
  - `patch_refuses_bit_1_and_keeps_stored_bits`.
  - `timeline_replace_sends_member_updates_with_the_new_hash`.
  - `existing_cosmetics_scenarios_unchanged`: `tests/cosmetics.rs` passes untouched.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(devserver): personal name banners scenario`.

### Task 6: Forgetting media in memory and on disk

**Depends on:** 3 · **Crates:** `fluxer-platform`, `fluxer-ui` (`images.rs`), `apps/fluxer` (the `ForgetMedia` arm)

**Goal:** spec §8.4; Decision 5.

**Files:**
- Modify: `crates/fluxer-platform/src/images.rs` (`ImageCache::forget(&self, url: &Url)`: the memory tier, the disk file of the plain key and of every restricted key prefix that can hold the URL, the decoded animation; a missing file is fine), `crates/fluxer-ui/src/images.rs` (`Images::forget` already drops the UI entry; its doc names `ForgetMedia`), `apps/fluxer/src/runtime.rs` (the arm calls both), READMEs
- Test: `crates/fluxer-platform/tests/image_forget.rs` (a local HTTP server on 127.0.0.1, as `restricted_loads.rs` does)

- [ ] **Step 1: Failing tests.**
  - `forget_removes_memory_and_disk_files` (**Review Focus 3**): a banner loaded restricted and ordinarily → both disk files exist; `forget` → neither exists, `is_in_memory` is false, and the next load hits the server again.
  - `forget_of_an_unknown_url_is_a_no_op`.
  - `forget_never_touches_other_urls`: a neighbouring banner stays on disk.
  - `forget_during_a_load_does_not_resurrect`: a forget racing an in-flight load leaves nothing on disk for that URL once the load ends.
  - `runtime_forget_media_reaches_both_caches` (an `apps/fluxer` unit test with in-memory caches).
- [ ] **Step 2–4:** FAIL → implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(images): forget a picture in memory and on disk`.

### Task 7: The shared banner upload module

**Depends on:** — · **Crates:** `fluxer-ui`

**Goal:** Decision 6. A move, no behaviour change.

**Files:**
- Create: `crates/fluxer-ui/src/screens/main/banner_upload.rs` (`centre_crop`, `crop_preview`, the form state with `take_pick_request`/`take_read_request`, the `Read` message's handling, the preview widget with its accessible name, "Preview of your banner, cut to 5:1 from the middle" for the personal host and the tab's own text for the tab)
- Modify: `crates/fluxer-ui/src/screens/entity_settings/guild/banners.rs` (calls it), the module tree, the README paragraph on the Banners tab
- Test: the existing `tests/guild_settings_banners.rs` (unchanged and passing); unit tests of `centre_crop` moved with it

- [ ] **Step 1:** move the code and its unit tests; no new test is needed beyond `upload_form_host_texts` (the preview's accessible text per host).
- [ ] **Step 2:** gate. `guild_settings_banners` and `guild_settings_banner_upload_crop` (and `light_`) are **unchanged**.
- [ ] **Step 3: Commit** `refactor(ui): the banner upload flow is a shared module`.

### Task 8: `fluxer-ui` the "Your banner" card

**Depends on:** 4, 5, 7 · **Crates:** `fluxer-ui`

**Goal:** spec §8.1, §8.6 (accessibility).

**Files:**
- Modify:
  - `src/screens/main/cosmetics_picker.rs`: the card above "Name banner", drawn from `personal_card`; the upload flow from Task 7; Replace and Delete with their confirms (focus moves to the confirm); the "Wear it here" switch as a draft (sheet) or "Use in all my communities" (Profile card); the explanation line after the switch in the focus order; the tiles' title while the personal draft is on; the sample rows from `personal_preview`; the animated preview on hover, still under reduced motion or when playback is off.
  - `src/screens/main/modals/community_profile.rs` (opens the loads of Task 4), `src/screens/settings/profile.rs` (the Profile host; the `everywhere_text` with `hidden`).
  - `src/screens/main/media.rs`: the card's still at the picker's scale; its animation only while hovered (`media::Hovered::PersonalBanner`).
- Test: `crates/fluxer-ui/tests/cosmetics_picker_personal.rs`; scenes in `tests/screenshots.rs`, listed in `PERSONAL_BANNER_SCREENS`

- [ ] **Step 1: Failing tests.**
  - `card_shown_only_with_capability`: without it, the picker's view tree equals today's (and the existing `cosmetics_picker_banners` scene is unchanged).
  - `count_text_is_exact` (lesson i): "1 / 1", "0 / 1", "1 / 3".
  - `buttons_disabled_while_not_live` (lesson i): the card's buttons have no `on_press` while `live` is false.
  - `delete_asks_first_with_the_fine_print`; `replace_confirm_text`; `confirms_take_focus`.
  - `wear_switch_is_a_draft_sent_with_save`: toggling it sends nothing; Save sends `personal`.
  - `hidden_explanation_is_real_text_in_focus_order` (**Review Focus 4**): in the hiding community, the exact sentence is a text node right after the switch in the focus order, not a tooltip; the switch stays usable.
  - `tiles_title_changes_while_wearing_here`.
  - `limit_zero_with_banner_shows_the_notice_and_delete_only`.
  - `animated_preview_only_on_hover_without_reduced_motion` (lesson i): no animation URL is requested until hover; none at all under reduced motion.
  - `errors_show_their_texts`: Blocked, MaxPersonal, Busy (with the wait), RateLimited.
  - `accessible_names`: "Your banner", "Your banner, animated", the preview's text.
  - Scenes (Dark and `light_`), against `cosmetics_personal`: `cosmetics_picker_personal_empty`, `cosmetics_picker_personal`, `cosmetics_picker_personal_hidden`, `cosmetics_picker_personal_upload_crop`, `settings_profile_name_style_personal`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(ui): the "Your banner" card in the cosmetics picker`.

### Task 9: `fluxer-ui` the Moderation switch, the menu wording, the member row

**Depends on:** 4, 5 · **Crates:** `fluxer-ui`

**Goal:** spec §8.3, §8.4 ("no drawing change"), §8.6.

**Files:**
- Modify:
  - `src/screens/entity_settings/guild/moderation.rs`: the "Name banners" group above "Banners from other communities", shown with `personal_nameplates` and `MANAGE_GUILD`; the switch is `FieldEdit::ShowPersonalBanners` of the tab's form, saved with "Save changes"; its description as plain text.
  - `src/screens/main/menus/cosmetics.rs`: "Block this member's banner here" and its confirm for a `personal` ref; "Reset banner and font" unchanged.
- Test: `crates/fluxer-ui/tests/guild_settings_name_banners.rs`, `crates/fluxer-ui/tests/member_list_personal.rs`; scenes in `PERSONAL_BANNER_SCREENS`

- [ ] **Step 1: Failing tests.**
  - `group_shown_only_with_capability_and_manage_guild`; `existing_moderation_scene_unchanged` (the existing `guild_settings_moderation_blocked_banners` golden).
  - `switch_state_follows_bit_0` (lesson i): on when the bit is clear; off when set; a pending edit shows the edit.
  - `switch_sends_bit_0_only_and_keeps_the_rest` (**Review Focus 2**; Decision 2 as amended): a guild with `0b110` → turning the display off sends `1` in the PATCH, and the store keeps `0b110` until the server's answer (`0b111`); on again sends `0`.
  - `description_is_plain_text`.
  - `menu_wording_for_personal_ref` (lesson i): exact strings for a personal ref; today's strings for a community ref.
  - `personal_row_layout_equals_community_row_layout` (**Review Focus 5**): a member wearing a personal banner and one wearing a community banner with the same picture → identical row layout (bounds of every element, line heights, the requested still URL's size) and the same `RowBanner` apart from the URL.
  - Scenes (Dark and `light_`): `guild_settings_moderation_name_banners`, `member_menu_cosmetics_personal`, `member_list_personal_banner`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(ui): community switch for members' own banners; personal wording in the member menu`.

### Task 10: Acceptance, the vendored OpenAPI and fixtures, docs, parity, review

**Depends on:** 6, 8, 9; server Task 12 for Steps 2–3 only · **Crates:** `apps/fluxer`, `fluxer-proto` (vendored spec and fixtures), docs

**Files:**
- Create: `apps/fluxer/tests/personal_banners_acceptance.rs` (in-process against the devserver with `MemoryTokenStore` and `Paths::under(tempdir)`; no window, keyring or desktop), `docs/acceptance/personal-name-banners.md`
- Modify:
  - `crates/fluxer-proto/spec/openapi.json`, `spec/SOURCE`, `tests/spec_contract.rs` (the new types); `fixtures/cosmetics/personal/*` and its `SOURCE` (Decision 7, lesson h);
  - `docs/parity/member-cosmetics.md`: the personal rows; deviations: Flaxative-only (the web app has no UI, spec §2), no crop (spec §8.1);
  - `docs/screenshots/README.md`; the program overview's member cosmetics entry; the READMEs of `fluxer-proto`, `fluxer-api`, `fluxer-core`, `fluxer-platform`, `fluxer-ui`, `fluxer-devserver`.

- [ ] **Step 1: Write the tests.**
  - `upstream_and_old_fork_get_zero_personal_requests` (**Review Focus 1**): the scenarios `cosmetics` (member cosmetics, no personal) and `cosmetics_unsupported`; the user opens both picker hosts, community settings and the member menu, saves, presses "Use in all communities" → the devserver's `RequestLog` has no `/users/@me/nameplates` path, no `@me/cosmetics` GET, and no body with a personal field.
  - `upload_wear_and_see_it_from_a_second_account`: account 1 uploads, wears it here; account 2's member list row draws it.
  - `hiding_community_shows_the_fallback_to_others_and_explains_it_to_the_wearer`.
  - `replaced_banner_reloads_from_the_new_url` (**Review Focus 3**): the timeline replace → account 2's image cache no longer holds the old URL (memory or disk) and loads the new one.
  - `delete_takes_it_off_everywhere`.
  - `reconnect_holds_personal_writes_until_ready`: drop the gateway mid-session, press Save with a personal draft → nothing personal sent; after READY, the next Save sends it.
- [ ] **Step 2: OpenAPI and fixtures.** Once server Task 12 has pushed `feat-personal-nameplates`, re-vendor the OpenAPI (Decision 7) and the fixtures (`cmp` each against the fork's file; `SOURCE` names the commit); `cargo xtask spec-check` green; `fixtures_match_source` green. If the server branch is not there yet, this step waits and the rest proceeds.
- [ ] **Step 3: `docs/acceptance/personal-name-banners.md`:**
  - what the automated suite covers;
  - **Charles's checklist**, after his server deploy:
    - upload a banner (still, then animated), wear it here, see it from a second account; hover animates;
    - "Use in all my communities", with the result line;
    - turn "Show members' own banners" off in one community: the second account sees the fallback there; turn it on again: the banner comes back, nothing to choose again;
    - "Block this member's banner here" from the second account; then replace the picture: still blocked;
    - replace and delete: the second account's row follows within seconds;
    - Light theme;
    - the admin panel: the limits page row, "Clear field → Personal name banner", the trait `no_personal_nameplates`;
  - D1–D3 as Charles answered them.
- [ ] **Step 4: Follow-up issues**, label `follow-up`, linking #1516: #1494's switch (bit 1, with its index; spec §11 D3); pan and zoom for the crop; a "report this banner" item if Charles wants one (spec §6.3).
- [ ] **Step 5: Full review.** One fresh reviewer reads the whole `feat-personal-nameplates` branch against the spec. They:
  - check every Review Focus test;
  - run `git diff --name-only origin/settings...origin/feat-personal-nameplates -- fixtures/golden` and confirm only added files;
  - grep for banner ids, hashes and media URLs in any `tracing` call or `Debug` impl the branch adds;
  - confirm that no personal request or field can leave the core without `personal_nameplates_live()`, and that `needs_personal_nameplates` has no catch-all arm.

  Findings become PR comments; anything deferred becomes a `follow-up` issue.
- [ ] `cargo xtask parity-check` green; then the gate. Tick "Client half" on #1516 once `feat-personal-nameplates` is ready for Charles to merge into `settings`.
- [ ] **Commit** `docs: personal name banners`.
