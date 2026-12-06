# Game Icons — Client Half (Flaxative) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Steam game shows its own square icon in the member list's game block (16 px) and in the "Playing" card of the profile popout and modal (32 px). Hand-added games, Steam games without an icon, loading and failures show a controller glyph tile of the same size. It works only on a server that advertises `game_icons`; anywhere else Flaxative looks and sends exactly what it does today. Charles's request [2026-11-28]: "Game icons should be shown in the activity bar."

**Architecture:**
- `fluxer-proto`: `Activity` gains a write-only `steam_app_id` and a read-only, lenient `icon: Option<GameIcon>`; `WellKnown::game_icons()`, `ReadyPayload::game_icons()`; `OwnGameIcon`.
- `fluxer-api`: `own_game_icon(app_id)`.
- `fluxer-core`: `Session::game_icons` (discovery plus READY, no probe); `games::rules::broadcast` adds the app id for `GameKey::Steam`; `ActivityView.icon`; `games::icons` (the own icon lookup: once per app id, plus one retry after 10 s); `media_urls::game_icon`.
- `fluxer-platform` and `fluxer-ui::images`: `RestrictedKind::GameIcon` (media hosts only, 64 KiB streamed cap, WebP, square ≤ 64 px from the header, first frame, `r:game-icon:` disk key); `DecodeKind::GameIcon` (64).
- `fluxer-ui`: a `game_icon` tile widget (icon or glyph); the member row's icon before the game's name; the card's icon beside a name and time column; the settings help sentence.
- `fluxer-devserver`: a `game_icons` scenario with fixture icons and fault cases. The real Steam fetch is server-side only (server plan).

**Tech Stack:** Rust 1.98.1, iced 0.14, tokio, axum devserver, as before. **No new dependency.** WebP decoding uses the `image` crate features the nameplate path already enables. A task that finds it needs another one stops and asks.

**Spec:** `docs/superpowers/specs/2026-11-28-fluxer-native-game-icons-design.md` (cited as *spec §n*; Charles's answers are *spec §11 D1–D3*). The server half is `docs/superpowers/plans/2026-11-28-game-icons-server.md` (*server plan*). The agent contract is `CLAUDE.md`.

## Global Constraints

- Everything in the earlier plans' Global Constraints still applies:
  - The crate rules of `CLAUDE.md`: `fluxer-core` has no I/O, no clock and no randomness (time is `app.notif_settings.now()`, the injected `Clock`; delays are `Effect::Schedule`). `fluxer-ui` has no I/O path but the sanctioned ones. This plan adds one kind to the sanctioned restricted path (`ImageLoader::load_restricted`) and no new path.
  - **Server data never panics or hangs the client.** `icon` is lenient: a bad value reads as "no icon". The image is size-capped while streaming and checked from its header before any pixel is decoded.
  - No tokens in the repo, fixtures, logs, `Debug` output or test output.
  - Nothing on Charles's desktop: every `cargo` command outside `cargo xtask ci` runs under `dbus-run-session` with `FLUXER_GAMES_FORBID=1 FLUXER_OVERLAY_FORBID=1 FLUXER_CAMERA_FORBID=1 FLUXER_KWIN_FORBID=1 FLUXER_NO_DESKTOP_NOTIFICATIONS=1`. No screenshot of a live desktop; goldens only in the docker image below.
  - **Never contact Steam or `fluxer.forked.io` from any test.** Client tests run against `fluxer-devserver` and fixtures. The devserver never imitates Steam (spec §8).
- **Capability rule [Charles, 2026-11-25, member cosmetics]:** "make sure the server emits that capability to the client so that we don't poke servers that don't have it."
  - `Session::game_icons: bool` is set from discovery (`features.game_icons`) and replaced by every READY (`gateway_features` lists `game_icons`; a READY without the list says no). It is `false` after a logout and before discovery. There is no probe.
  - While it is `false` the client sends **no** `steam_app_id`, makes **no** `GET /game-icons/…` and **no** media load under `game-icons/`, and draws rows and cards exactly as today. An `icon` that arrives anyway is ignored.
  - Pinned: `no_game_icon_request_without_capability` (Task 2), `upstream_server_gets_zero_game_icon_requests` (Task 9).
- **What leaves the machine [Charles, 2026-11-28: "yes"] (spec §5.1, §5.4):**
  - `steam_app_id` is sent only when `presence_activities` **and** `game_icons` are true and the broadcast game's key is `GameKey::Steam(id)`.
  - Hidden games, "Show what I'm playing to others" off, detection off, invisible and streaming privacy send no activity, so no id.
  - Hand-added games never send anything new.
  - **Logs and `Debug` never print an app id or an icon hash.** `Debug` of `Activity` is `Activity(Playing)` or `Activity(Playing, icon)`; `GameIcon`'s is `GameIcon(Steam)`.
- **Names, exactly as the spec:** wire `steam_app_id`, `icon: {source: "steam", hash: <16 lowercase hex>}`; capability `features.game_icons` / gateway feature `game_icons`; route `GET /game-icons/steam/{app_id}` → `{icon: {source, hash} | null}`; media URL `{media}/game-icons/steam/{hash}.webp?size={n}`.
- **Sizes and look (spec §7.3):**
  - Member row: a 16×16 tile, radius 4, before the game's name on its 18 px line, 6 px gap, `size=32`. The name loses 22 px of width. **Line heights and `game_row_height` do not change.** The clock line keeps its green controller.
  - Card: a 32×32 tile, radius 6, left of a column of the name (13 px) and the time, `size=64`. The 32 px is the orchestrator's call under Charles's "take whatever fits well" (spec §11 D2): Steam's source is 32×32 and is never upscaled.
  - Glyph tile: `background_tertiary` fill, `IconName::GameController` centred at 10 px (row) or 18 px (card) in `text_tertiary`.
  - Icon tile: the image as it is, plus a 1 px inner border in `border_color` at 40 % alpha.
  - No accessible text of its own; tooltips and labels unchanged ("Playing Hades").
  - **Without `game_icons` no slot is drawn**: today's layout, pixel for pixel.
- **Not in v1 (spec §11 D3, Charles: "not sure about this, lets get back to that later"):** the DM list, friends list, sidebar voice rows, call tiles and the own user-area line keep the controller glyph and their goldens. Task 9 files the follow-up to raise with Charles after v1 ships.
- **Restricted load caps (spec §7.2):** `GAME_ICON_MAX_BYTES = 65_536` (streamed); WebP only; the header must be square and at most `GAME_ICON_MAX_EDGE = 64`; first frame only; disk key prefix `r:game-icon:`; a refusal is final for the run (`ImageError::refused`), and a 404 or a transport error is retried by the existing rule (`RETRY_ATTEMPT_LIMIT` 2, 1 s growing to 10 s).
- **Goldens:** drawn only in the `fluxer-native-shots:u2204` docker image on lavapipe (`docs/screenshots/README.md`, "The screenshot tests"): `WGPU_BACKEND=vulkan VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.x86_64.json`, `--user "$(id -u):$(id -g)" -e HOME=/tmp`. Never from a hardware GPU.
  - New scenes go into a new `GAME_ICON_SCREENS` const in `crates/fluxer-ui/tests/screenshot_suite.rs` and are listed in `docs/screenshots/README.md`.
  - **No existing golden changes**: the 27 `ACTIVITY_SCREENS` and every other scene run without `game_icons`. Every PR shows `git diff --name-only origin/feat-game-icons -- fixtures/golden` listing added files only. `UPDATE_GOLDEN=1` is only ever run for the PR's own new scenes.
  - Icons in goldens and fixtures are made-up art (a coloured square with a letter), never Steam's.
- **Resource rules for agents (2026-11-24 incident):** at most **4 compiling agents across all workflows** (client and server together), each with `CARGO_BUILD_JOBS=6`, `CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0`. Check `free -g` (≥ 20 GB available) and `df -h /home` (≥ 300 GB free) before a wave. One target dir per worktree under `~/src/fluxer-native-target/gi-c<N>`, deleted when the task is merged. No binaries, images or large logs in `/tmp` or the scratchpad.
- **Repository and branching:**
  - The orchestrator cuts **`feat-game-icons`** from `origin/settings` and pushes it before Task 1.
  - Task branches `gameicons-c<N>-<slug>` from `origin/feat-game-icons`; worktrees `~/src/fluxer-native-wt/gi-c<N>`; PRs target `feat-game-icons`.
  - Task PRs merge under the fluxer-native merge authority (reviewed, green, labelled). **Merging `feat-game-icons` into `settings` is Charles's.**
  - Never `git stash`. Never merge your own branch. Delete the task branch and its worktree at merge time.
- **Issues:** label `task`, milestone `Game icons`, title `Game icons C<N>: <name>`. Commits carry `Refs #<issue>`. PR titles `Game icons C<N>: <name> (#<issue>)` with `Closes #<issue>`. Commit trailer `Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>`.
- **The gate:** `FLUXER_SCREENSHOT_TESTS=1 cargo xtask ci`, green locally and on both runners.
- **Registries are append-only; registration files take short additions only and conflicts keep both sides:** `ApiRequest`, `ApiResult`, `CoreEvent`, `Effect`, `RestrictedKind`, `DecodeKind`; `lib.rs`/`mod.rs`, READMEs, `crates/fluxer-core/src/{app.rs,event.rs,effect.rs}`, `crates/fluxer-ui/tests/{screenshots.rs,screenshot_suite.rs}`, `crates/fluxer-devserver/src/http.rs` routes, `docs/parity/*`.
- **Strings:** the one new user-visible string is the spec's (§7.6), word for word: "Others see 'Playing <game>' and since when. For Steam games, Flaxative also tells the server which Steam game it is, so its icon can be shown. Nothing else is sent."

## Decisions made in the plan

The spec leaves these to the plan. Each is final for the tasks below.

1. **The app id is decided in `games::rules::decide`, not in `presence::frame`.** The frame sends the paced broadcast, and the own view reads the broadcast too. With the id on `Broadcast::Show`'s `Activity`, both read one value. A changed id is a changed activity under the existing pacing. The spec's §7.1 was amended on 2026-11-28 to say so.
2. **`steam_app_id: Option<NonZeroU32>`.** `GameKey::Steam` is never zero (spec §5.1), and the type makes the zero case unrepresentable.
3. **`IconHash` is `[u8; 8]`**, parsed from exactly 16 lowercase hex characters and printed back the same way. Uppercase is refused, because the server writes lowercase and the media path requires it.
4. **The own icon lookup is a core state machine**, `games::icons::OwnIcons`, kept per account on `App`:
   - it runs only for the own broadcast's `steam_app_id` and only while `game_icons` is true;
   - one `ApiRequest::OwnGameIcon` per app id per run;
   - after a `null` answer, one more request, 10 s later, through `Effect::Schedule`;
   - a failed request (transport, 5xx) counts as the `null` answer;
   - the map is emptied on logout and when `game_icons` turns false.

   The UI's own view (`status_popout::activity`) reads it.
5. **One tile widget for both places.** `widgets/game_icon.rs` draws either the image or the glyph at a `GameIconSize::{Row, Card}`. Tasks 6 and 7 are its only callers, so the not-in-v1 places (D3) cannot pick it up by accident.
6. **`RestrictedKind::is_image()`** is new and covers the nameplates and `GameIcon`. `is_nameplate()` stays for what is nameplate-only (the animation budget). Every `is_nameplate()` call that means "decode as an image" moves to `is_image()`. Task 5 lists each call it changed.
7. **Devserver icons are checked-in files** (spec §8): `fixtures/game-icons/*.webp`, made-up 32×32 art drawn once by `fluxer_devserver::images::game_icon_picture(letter, rgb)`. A `#[ignore]` test `regenerate_game_icon_fixtures` rewrites them, and an ordinary test checks that each decodes to the size its name says. So goldens never depend on encoder drift.
8. **The vendored OpenAPI** is re-vendored in Task 9 from the fork's `feat-game-icons` head after server Task 9 (`cargo xtask vendor-spec --from ~/src/fluxer-gameicons/fluxer_api/src/api/openapi/openapi.json`; `spec/SOURCE` names that commit). `OwnGameIcon` then joins `spec_contract.rs`. Until then nothing in the client needs the document: the wire is fixed by spec §5. This is the client's only dependency on the server branch, and the PR to `main` need not be merged for it.

---

## Review Focus

The failure modes most likely to bite real users that no single task's tests exercise. Each is pinned by a named test in the task that owns the code.

1. **An app id leaves the machine when it must not**: a hidden game, sharing off, invisible, streaming privacy, an added game, a server without the capability, or a log line. Pinned:
   - `steam_app_id_frame_matrix` (Task 2)
   - `debug_prints_neither_id_nor_hash` (Task 1)
   - `no_game_icon_request_without_capability` (Task 2)
2. **A hostile server makes the client fetch off-host or decode something huge**: an `icon` with a path in its hash, a redirect to another host, a 50 MB body, a 16384×16384 WebP header, an animated WebP. Pinned:
   - `garbage_icons_read_as_none` (Task 1)
   - `off_host_game_icon_refused_before_any_request` (Task 5)
   - `game_icon_over_64_kib_cut_off_while_streaming` (Task 5)
   - `oversized_header_refused_before_decode` (Task 5)
3. **The member list's layout shifts**: rows change height, the viewport maths drifts, a long name overlaps the icon, or rows without a game move. Pinned:
   - `row_height_unchanged_with_icon` (Task 6)
   - `name_width_loses_exactly_22px` (Task 6)
   - Scenes `activity_member_block_icon_long_name` and `activity_member_block_icon_with_status` (Task 6)
4. **The own icon never shows, or the client hammers the lookup**: the 1.5 s race on first play, game switches, a reconnect. Pinned:
   - `own_lookup_once_plus_one_retry` (Task 3)
   - `own_icon_appears_after_the_race` (Task 9)
5. **Without the capability something changes anyway** (a golden, a request, a slot). Pinned:
   - `upstream_server_gets_zero_game_icon_requests` (Task 9)
   - the unchanged `ACTIVITY_SCREENS` (every UI task)

## Dependency graph and waves

```text
Task ← depends on
1 ← —            4 ← 1            7 ← 3, 6
2 ← 1            5 ← —            8 ← 2, 4
3 ← 2            6 ← 2, 4, 5      9 ← 3, 6, 7, 8 (and server Task 9 for the OpenAPI)
```

| Wave | Tasks | What lands |
|---|---|---|
| c1 | 1, 5 | proto types; the restricted kind and decode kind |
| c2 | 2, 4 | capability, broadcast and view; devserver |
| c3 | 3, 6, 8 | own lookup; member row; settings text |
| c4 | 7 | profile card |
| c5 | 9 | acceptance, OpenAPI, docs, parity, follow-ups |

Client work does not wait for the server: everything but Task 9's OpenAPI step runs against the devserver.

## File structure

New in the client:
- `crates/fluxer-proto/src/models/game_icon.rs`; `crates/fluxer-proto/tests/game_icons.rs`
- `crates/fluxer-api/src/game_icons.rs`; `crates/fluxer-api/tests/game_icons.rs`
- `crates/fluxer-core/src/games/icons.rs`; `crates/fluxer-core/tests/{game_icons_capability,game_icons_frame,game_icons_own_lookup}.rs`
- `crates/fluxer-platform/tests/restricted_game_icons.rs`
- `crates/fluxer-ui/src/widgets/game_icon.rs`; `crates/fluxer-ui/tests/{member_list_game_icons,profile_game_icons}.rs`
- `crates/fluxer-devserver/src/game_icons.rs`; `crates/fluxer-devserver/tests/game_icons.rs`; `fixtures/game-icons/*`; `fixtures/scenarios/{game_icons,game_icons_faults}.toml`; `fixtures/gateway/{ready_game_icons,presence_update_activity_icon,presence_update_activity_icon_bad,presence_update_activity_icon_unknown_source,op3_presence_activity_steam}.json`; `fixtures/instance/well_known_game_icons.json`; `fixtures/rest/{own_game_icon,own_game_icon_null}.json`
- `apps/fluxer/tests/game_icons_acceptance.rs`
- `docs/acceptance/game-icons.md`

---

### Task 1: `fluxer-proto` the activity's icon, the app id, the flags

**Depends on:** — · **Crates:** `fluxer-proto`

**Files:**
- Create: `src/models/game_icon.rs`, the fixtures of File structure under `fixtures/gateway/`, `fixtures/instance/` and `fixtures/rest/`, `tests/game_icons.rs`
- Modify: `src/models/activity.rs` (the two fields, `Serialize`, `from_json`, `Debug`, the module doc), `src/models/instance.rs` (`WellKnown::game_icons`), `src/gateway/ready.rs` (`ReadyPayload::game_icons`), `src/models/mod.rs`, README

**Produces:**
```rust
pub enum IconSource { Steam }                       // reads "steam" only
pub struct IconHash([u8; 8]);                       // parse(&str) -> Option<Self>: exactly 16 lowercase hex; Display -> the 16 hex
pub struct GameIcon { pub source: IconSource, pub hash: IconHash }   // Debug: "GameIcon(Steam)"
impl GameIcon { pub fn from_json(value: &Value) -> Option<Self>; }   // lenient, never panics
pub struct OwnGameIcon { pub icon: Option<GameIcon> }                // GET /game-icons/steam/{id}; lenient
// Activity gains:
pub steam_app_id: Option<NonZeroU32>,   // written when Some; never read from the server
pub icon: Option<GameIcon>,             // read leniently; never written
impl Activity { #[must_use] pub fn with_steam_app_id(self, id: NonZeroU32) -> Self; }
impl WellKnown { pub fn game_icons(&self) -> bool; }       // absent = false
impl ReadyPayload { pub fn game_icons(&self) -> bool; }    // gateway_features contains "game_icons"
```

- [ ] **Step 1: Failing tests.**
  - `presence_with_icon_parses`: `presence_update_activity_icon.json` → `icon == Some(GameIcon { Steam, "3f9c0a7d12e4b8a6" })`.
  - `garbage_icons_read_as_none` (**Review Focus 2**): `presence_update_activity_icon_bad.json` has entries whose `icon` is a string, an array, `{}`, a hash of 15 or 17 characters, uppercase hex, `"../../x"`, `"3f9c0a7d12e4b8a6.webp"`, `"https://evil.example/a"`, a number, or a hash that is `null`. Each activity parses with its name and start, and with `icon == None`.
  - `unknown_source_reads_as_none`: `presence_update_activity_icon_unknown_source.json` has `"source": "epic"`.
  - `unknown_members_still_ignored`: an extra key inside `icon` and in the entry.
  - `steam_app_id_written_only_when_some`: the op 3 with an id matches `op3_presence_activity_steam.json` byte for byte, and the one without matches today's `op3_presence_activity.json` byte for byte.
  - `icon_is_never_written`: an `Activity` holding an `icon` serialises without it.
  - `steam_app_id_from_server_is_ignored`: a presence entry carrying `steam_app_id` reads with `steam_app_id == None`.
  - `debug_prints_neither_id_nor_hash` (**Review Focus 1**): `format!("{:?}")` of an `Activity` with both fields, of `GameIcon`, of `IconHash` and of `OwnGameIcon` contains neither `1145360` nor any 16-hex run.
  - `well_known_and_ready_flags`: `well_known_game_icons.json` → true; the existing discovery fixture → false; `ready_game_icons.json` → true; `ready_activity.json` → false.
  - `own_game_icon_reads_icon_and_null`: `own_game_icon.json`, `own_game_icon_null.json`, and garbage give `None`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(proto): game icon on activities, steam_app_id, game_icons flag`.

### Task 2: `fluxer-core` the capability, the app id in the broadcast, the icon in the view

**Depends on:** 1 · **Crates:** `fluxer-core`

**Files:**
- Modify:
  - `src/session.rs`: `pub game_icons: bool`, documented and reset exactly as `member_cosmetics`: false in `new`, false on logout, set from discovery, replaced by READY.
  - `src/games/rules.rs`: `decide` takes the capability. When it is true and the running game's key is `GameKey::Steam(id)`, `Broadcast::Show` carries `activity.with_steam_app_id(id)`.
  - `src/presence.rs`: `ActivityView` gains `pub icon: Option<GameIcon>`, filled by `activity_of` only while `app.session.game_icons`.
  - `src/media_urls.rs`: `game_icon`.
  - `src/lib.rs` re-exports; README.
- Test: `tests/game_icons_capability.rs`, `tests/game_icons_frame.rs`

**Produces:** `pub fn game_icon(endpoints: &Endpoints, icon: &GameIcon, size: u32) -> Option<Url>` → `{media}/game-icons/steam/{hash}.webp?size={size}`; `None` when the media endpoint is missing.

- [ ] **Step 1: Failing tests.**
  - `game_icons_flag_follows_discovery_then_ready`: discovery says yes, then a READY without the feature makes it false; a READY with it makes it true; logout makes it false.
  - `steam_app_id_frame_matrix` (**Review Focus 1**), a proptest over `presence_activities × game_icons × key ∈ {Steam(n), Exe} × {shown, hidden, share off, detect off, invisible, streaming}`. The op 3 frame (`presence::own_frame`) carries `steam_app_id == Some(n)` exactly when both flags are true, the key is `Steam(n)` and the game is shown. Otherwise the frame is the one today's code sends.
  - `changing_only_the_app_id_is_a_frame_change`: under the existing pacing, a change of the running Steam game with the same display name sends a new frame.
  - `activity_of_ignores_icon_without_capability`: a presence with `icon` and `game_icons == false` gives `ActivityView { icon: None, .. }`.
  - `game_icon_url_shape`: `{media}/game-icons/steam/3f9c0a7d12e4b8a6.webp?size=32`; `None` without a media endpoint; the path never contains anything but the 16 hex.
  - `no_game_icon_request_without_capability` (**Review Focus 1**, Charles's rule): `game_icons == false`, a Steam game broadcast for 5 minutes of fake time, presences with `icon` arriving. The effects contain no `ApiRequest::OwnGameIcon` (once Task 3 adds it, the test covers it too) and no frame with `steam_app_id`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(core): game_icons capability; Steam app id in the broadcast; icon in the activity view`.

### Task 3: The own icon lookup (`fluxer-api`, `fluxer-core`, runtime, own view)

**Depends on:** 2 · **Crates:** `fluxer-api`, `fluxer-core`, `apps/fluxer` (one dispatch arm), `fluxer-ui` (one arm of `status_popout::activity`)

**Goal:** spec §6.7 and Decision 4. A user never receives their own presence, so the own row and the own card learn the icon from the lookup route.

**Files:**
- Create: `crates/fluxer-api/src/game_icons.rs`, `crates/fluxer-core/src/games/icons.rs`
- Modify:
  - `crates/fluxer-api/src/lib.rs`;
  - `crates/fluxer-core/src/effect.rs` (`ApiRequest::OwnGameIcon { app_id: NonZeroU32 }`) and `src/event.rs` (`ApiResult::OwnGameIcon { app_id: NonZeroU32, icon: Option<GameIcon> }`; a failure arrives as the existing request-failed result for that request);
  - `crates/fluxer-core/src/app.rs` (`App.own_game_icons: games::icons::OwnIcons`) and the handlers of broadcast changes, `CoreEvent::Timer`, the result and logout;
  - `apps/fluxer/src/runtime.rs` (the arm calling `own_game_icon`);
  - `crates/fluxer-ui/src/screens/main/status_popout.rs` (the own arm of `activity` fills `icon` from `games::icons::own_icon(app, id)`);
  - READMEs.
- Test: `crates/fluxer-api/tests/game_icons.rs`, `crates/fluxer-core/tests/game_icons_own_lookup.rs`, a case in `crates/fluxer-ui/tests/activity_lines.rs`

**Produces:**
```rust
// fluxer-api
impl Client { pub async fn own_game_icon(&self, app_id: NonZeroU32) -> Result<OwnGameIcon>; } // GET /game-icons/steam/{id}; 404 -> Ok(OwnGameIcon { icon: None })
// fluxer-core::games::icons
pub struct OwnIcons { /* app id -> Lookup */ }
pub enum Lookup { Pending, Icon(GameIcon), Null { retry: Option<TimerId> }, Done }
pub fn own_icon(app: &App, app_id: NonZeroU32) -> Option<GameIcon>;
pub(crate) fn on_broadcast(app: &mut App, effects: &mut Effects);   // asks for the shown id if never asked
pub(crate) fn on_result(app: &mut App, app_id: NonZeroU32, icon: Option<GameIcon>, effects: &mut Effects);
pub(crate) fn on_timer(app: &mut App, id: TimerId, effects: &mut Effects);
pub const OWN_ICON_RETRY: Duration = Duration::from_secs(10);
```

- [ ] **Step 1: Failing tests.**
  - `own_game_icon_calls_get_with_the_id` (`fluxer-api`, as the other API tests do); `own_game_icon_404_is_none`; `own_game_icon_garbage_is_none`.
  - `own_lookup_once_plus_one_retry` (**Review Focus 4**):
    - a Steam game shown → one `OwnGameIcon`;
    - a `null` answer → one `Effect::Schedule` of 10 s, and its timer → one more request;
    - a second `null` → nothing more for that id this run;
    - an icon answer → no retry.
  - `failed_request_counts_as_null`: transport error → the same single retry.
  - `switching_games_asks_each_id_once`: A, B, then A again → two requests in all.
  - `no_lookup_for_added_games_or_without_capability`.
  - `logout_and_capability_loss_empty_the_map`: a pending timer firing afterwards sends nothing.
  - `own_view_carries_the_looked_up_icon` (`activity_lines.rs`): after an icon answer, `status_popout::activity(app, me)` has `icon == Some(..)`; before it, `None`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(core): look up the own game's icon`.

### Task 4: `fluxer-devserver` the `game_icons` scenario, fixture icons and faults

**Depends on:** 1 · **Crates:** `fluxer-devserver`

**Goal:** spec §8. The whole client feature runs with `cargo run -p fluxer -- --devserver game_icons`.

**Files:**
- Create:
  - `src/game_icons.rs`:
    - the fixture table: made-up ids 1000001 ("Example Quest", icon Q), 1000002 ("Example Racer", icon R), 1000003 (the race), 1000004 (oversized), 1000005 (non-square), 1000006 (not WebP), 1000007 (no icon);
    - the lookup route;
    - the media route `game-icons/steam/{hash}.webp`.
  - `fixtures/game-icons/` (Decision 7): `q.webp` and `r.webp` (32×32), `race.webp` (32×32), `big.webp` (65 KiB, 32×32), `wide.webp` (48×32), `not-webp.webp` (a PNG body), and a `README.md` naming the generator.
  - `fixtures/scenarios/game_icons.toml` (extends `activity`; `[activity] game_icons = true`; READY `ready_game_icons.json`, in which ada plays 1000001 with its icon and grace 1000002; the signed-in user's other session plays 1000002).
  - `fixtures/scenarios/game_icons_faults.toml` (members whose icons are the fault cases).
  - `tests/game_icons.rs`.
- Modify:
  - `src/presence.rs`: `ActivityConfig` gains `game_icons: bool`. With it, discovery has `features.game_icons` and READY's `gateway_features` has `game_icons`. An op 3 `steam_app_id` in the table publishes `icon` to watchers (`DevServer::presence()`). Without it, the key is dropped as an old gateway would drop it.
  - `src/images.rs`: `pub fn game_icon_picture(letter: char, rgb: [u8; 3]) -> RgbaImage`.
  - `src/http.rs`: the routes; the race icon is 404 until 2 s after its first request.
  - `src/scenario.rs`; README.

- [ ] **Step 1: Failing tests.**
  - `discovery_and_ready_advertise_game_icons_only_when_configured`: `game_icons` yes; `activity` (unchanged) no.
  - `op3_steam_app_id_publishes_icon_to_watchers`; `unknown_id_publishes_no_icon`; `without_flag_steam_app_id_is_dropped`.
  - `lookup_route_answers_icon_null_and_404`: 404 when the scenario lacks the flag.
  - `media_route_serves_fixture_webp`; `race_icon_is_404_then_200_after_2s` (the devserver's injected clock).
  - `fixture_icons_have_their_sizes`: q, r and race are 32×32 WebP; big is over 65,536 bytes; wide is 48×32; not-webp is a PNG.
  - `regenerate_game_icon_fixtures` (`#[ignore]`).
  - `activity_scenario_unchanged`: the existing `tests/activity.rs` passes untouched.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(devserver): game icons scenario, fixture icons and faults`.

### Task 5: The restricted kind `GameIcon` and `DecodeKind::GameIcon`

**Depends on:** — · **Crates:** `fluxer-ui` (`images.rs`: the enum), then `fluxer-platform` (`images.rs`, `decode_pool.rs`: the implementation). One enum variant and its only implementation cannot land apart.

**Goal:** spec §7.2 and Decision 6.

**Files:**
- Modify:
  - `crates/fluxer-ui/src/images.rs`: `RestrictedKind::GameIcon`; `is_image()`; the docs of `load_restricted` name game icons.
  - `crates/fluxer-platform/src/images.rs`:
    - `GAME_ICON_MAX_BYTES`, `GAME_ICON_MAX_EDGE`;
    - `restricted_cap` and `restricted_key` gain the `GameIcon` arms (`r:game-icon:`);
    - a `restricted_from` branch for `GameIcon`: WebP magic only; the header checked square and ≤ 64 before any pixel; first frame only;
    - a refusal is `ImageError::refused`.
  - `crates/fluxer-platform/src/decode_pool.rs`: `DecodeKind::GameIcon` with `max_edge` 64; `of_url` maps the `game-icons` segment to it.
  - `CLAUDE.md` (the restricted-loads sentence names game icons); READMEs.
- Test: `crates/fluxer-platform/tests/restricted_game_icons.rs` (a local HTTP server on 127.0.0.1, as `restricted_loads.rs` uses), unit tests in `decode_pool.rs`

**Produces:** `pub const GAME_ICON_MAX_BYTES: u64 = 65_536;` `pub const GAME_ICON_MAX_EDGE: u32 = 64;` `RestrictedKind::is_image(self) -> bool`; `RestrictedBytes::Image` for a game icon.

- [ ] **Step 1: Failing tests.**
  - `game_icon_loads_from_the_media_host`: a 32×32 WebP → a 32×32 `LoadedImage`.
  - `off_host_game_icon_refused_before_any_request` (**Review Focus 2**): another host and the same host on another port each record zero hits.
  - `redirect_off_the_media_host_is_refused`.
  - `game_icon_over_64_kib_cut_off_while_streaming` (**Review Focus 2**): the server records the connection closed before the end.
  - `oversized_header_refused_before_decode` (**Review Focus 2**): a WebP header declaring 16384×16384 with a tiny body is refused, and the decoder counters show no pixel decoded.
  - `non_square_refused`; `png_and_jpeg_refused`; `animated_webp_gives_its_first_frame`.
  - `refusal_is_final_404_is_retried`: a refused URL is not requested again in the run; a 404 then 200 loads on the retry.
  - `game_icon_disk_key_is_prefixed`: `r:game-icon:` and distinct from an ordinary load of the same URL.
  - `decode_kind_of_game_icon_url_is_game_icon_64` (unit): `…/game-icons/steam/<hash>.webp?size=32` → `GameIcon`; `max_edge() == 64`; other kinds' mappings unchanged.
  - `nameplate_and_font_loads_unchanged`: `restricted_loads.rs` passes untouched.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(images): restricted game icon loads`.

### Task 6: `fluxer-ui` the tile widget and the member row's icon

**Depends on:** 2, 4, 5 · **Crates:** `fluxer-ui`

**Files:**
- Create: `src/widgets/game_icon.rs`
- Modify:
  - `src/screens/main/member_list.rs`: `GameBlock` gains `icon: Option<GameIconSlot>`, filled by `game_block` only while `game_icons`; `game_name_line` draws the 16 px tile, a 6 px gap and the name; the ellipsis is measured on the width less 22 px.
  - `src/screens/main/model.rs`.
  - `src/screens/main/media.rs`: rows near the viewport (`near_viewport`) ask for their game icon through `request_restricted(url, RestrictedKind::GameIcon)`, deduplicated by URL.
  - `src/widgets/mod.rs`.
- Test: `crates/fluxer-ui/tests/member_list_game_icons.rs`; scenes in `tests/screenshots.rs`, listed in `GAME_ICON_SCREENS`

**Produces:**
```rust
pub enum GameIconSize { Row, Card }      // 16 / radius 4 / glyph 10, and 32 / radius 6 / glyph 18
pub enum GameIconSlot { Image(Url), Glyph }  // Glyph: an added game, no icon, loading, or failed
pub fn tile<'a, M: 'a>(slot: &GameIconSlot, image: Option<&Handle>, size: GameIconSize) -> Element<'a, M>;
pub const ROW_ICON_REQUEST: u32 = 32;
pub const CARD_ICON_REQUEST: u32 = 64;
```

- [ ] **Step 1: Failing tests.**
  - `row_height_unchanged_with_icon` (**Review Focus 3**): `game_row_height` and `visible_rows` give identical results for the same members with and without `game_icons`.
  - `name_width_loses_exactly_22px` (**Review Focus 3**): the measured ellipsis width with the slot is the width without it minus 22.
  - `no_slot_without_capability`: `GameBlock.icon == None`, and the row renders pixel-identical to today's (compared against the existing `activity_member_block_under_hour` golden).
  - `added_game_and_missing_icon_draw_the_glyph`.
  - `icon_requested_only_near_the_viewport`: with 500 playing members, the requested icon URLs are those of `near_viewport` only, each once.
  - `loading_and_failure_show_the_glyph_then_the_icon` (a fake loader: pending, then loaded; refused stays the glyph).
  - Scenes, against `game_icons` and `game_icons_faults`, Dark unless named: `activity_member_block_icon`, `light_activity_member_block_icon`, `activity_member_block_icon_glyph` (an added game), `activity_member_block_icon_with_status`, `activity_member_block_icon_long_name`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(ui): game icons in member list game blocks`.

### Task 7: `fluxer-ui` the profile popout and modal card icon

**Depends on:** 3, 6 · **Crates:** `fluxer-ui`

**Files:**
- Modify:
  - `src/screens/main/profile_popout.rs`: `ActivityCard` gains `icon: Option<GameIconSlot>`. `activity_card_view` draws "PLAYING" above `row![tile(Card), column![name, time]]` when the slot is present. Without it, today's row: a 16 px controller, the name and the time.
  - `src/screens/main/profile_modal/overview.rs`: reuses the card, nothing else.
  - `src/screens/main/media.rs`: the open popout or modal requests its card icon at `CARD_ICON_REQUEST`.
- Test: `crates/fluxer-ui/tests/profile_game_icons.rs`; scenes in `GAME_ICON_SCREENS`

- [ ] **Step 1: Failing tests.**
  - `card_without_capability_is_todays_card`: pixel-identical to the existing `activity_profile_card` golden.
  - `card_line_is_32px_tall_with_icon`: the tile is 32×32 and the name-time column fits beside it, with no taller line.
  - `own_card_shows_the_looked_up_icon`: own popout after Task 3's answer.
  - `card_with_no_time_keeps_the_tile_size`: a game without a start shows the name alone beside the 32 px tile, vertically centred.
  - `modal_uses_the_same_card`.
  - Scenes: `activity_profile_card_icon`, `light_activity_profile_card_icon`, `activity_profile_card_icon_glyph`, `activity_profile_modal_icon`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(ui): game icon in the profile card`.

### Task 8: `fluxer-ui` the settings help sentence

**Depends on:** 2, 4 · **Crates:** `fluxer-ui`

**Files:**
- Modify: `src/screens/settings/game_activity.rs`. The help of "Show what I'm playing to others" is the spec's §7.6 sentence (Global Constraints, Strings) while `game_icons` is true, and the current `"Others see 'Playing <game>' and since when. Nothing else is sent."` otherwise.
- Test: `crates/fluxer-ui/tests/settings_game_activity.rs` (extend); scene `settings_game_activity_icons` in `GAME_ICON_SCREENS`

- [ ] **Step 1: Failing tests.**
  - `share_help_names_steam_only_with_capability`: exact strings both ways.
  - `no_new_switch`: the section's controls are the same list with and without `game_icons`.
  - The existing `settings_game_activity_on` scene is unchanged; the new scene is `settings_game_activity_icons`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(ui): say that Steam games send their app id when the server shows icons`.

### Task 9: Acceptance, the vendored OpenAPI, docs, parity, follow-ups

**Depends on:** 3, 6, 7, 8; server Task 9 for Step 2 only · **Crates:** `apps/fluxer`, `fluxer-proto` (vendored spec), docs

**Files:**
- Create: `apps/fluxer/tests/game_icons_acceptance.rs` (in-process against the devserver with `MemoryTokenStore` and `Paths::under(tempdir)`; no window, keyring or desktop), `docs/acceptance/game-icons.md`
- Modify:
  - `crates/fluxer-proto/spec/openapi.json` and `spec/SOURCE` (Decision 8); `crates/fluxer-proto/tests/spec_contract.rs` (`OwnGameIcon`);
  - `docs/parity/activity.md`: the icon rows; deviations: Flaxative-only icons (the web client draws none), and the D3 places keep the glyph;
  - `docs/parity/settings.toml` if the help string is tracked there; `docs/screenshots/README.md`;
  - the program overview (sub-project 12's "Not in it: … game art (#1147)" becomes "square Steam icons built (game icons spec); cover art not");
  - the READMEs of `fluxer-proto`, `fluxer-api`, `fluxer-core`, `fluxer-platform`, `fluxer-ui`, `fluxer-devserver`.

- [ ] **Step 1: Write the tests.**
  - `upstream_server_gets_zero_game_icon_requests` (**Review Focus 5**, Charles's rule): the scenario `activity` (no `game_icons`); the user plays a Steam game for 2 minutes; a member list with icons in its presences; popouts opened. The devserver's `RequestLog` has no `/game-icons/` path, no media request under `game-icons/`, and every op 3 it received lacks `steam_app_id`.
  - `second_account_sees_the_icon`: account 1 plays 1000001; account 2 (the second persona) gets the presence with `icon`, and its member row and popout models hold the icon URL on account 2's media host.
  - `own_icon_appears_after_the_race` (**Review Focus 4**): the user plays 1000003; the first lookup answers `null`, the retry 10 s later answers the icon, and the own row and card then show it.
  - `added_game_sends_no_id_and_shows_the_glyph`.
  - `hiding_the_game_removes_icon_and_id`: "Don't show" → the next op 3 has no activity; no further lookup.
  - `fault_icons_fall_back_to_the_glyph`: `game_icons_faults`; big, wide and not-webp are refused once each and never re-requested; the rows show the glyph.
- [ ] **Step 2: OpenAPI.** Once server Task 9 has pushed `feat-game-icons`, re-vendor (Decision 8); `cargo xtask spec-check` green. If the server branch is not there yet, this step waits and the rest of the task proceeds.
- [ ] **Step 3: `docs/acceptance/game-icons.md`:**
  - what the automated suite covers;
  - **Charles's checklist**, after his server deploy (spec §10 step 4):
    - his Steam game shows its icon to a second account in the member list and the popout within a few seconds;
    - an added game shows the glyph;
    - "Don't show" removes both;
    - Light theme;
    - `feature_game_icons` at 0 makes rows go back to the glyph after a reconnect, and no Steam request is logged;
  - D1–D3 as Charles answered them.
- [ ] **Step 4: Follow-up issues**, label `follow-up`, milestone `Game icons`:
  - **"Game icons in DM, friends and voice rows: ask Charles"** (spec §11 D3): raise it with him after v1 ships, quoting "not sure about this, lets get back to that later";
  - republish running presences after a slow first fetch;
  - `game_icons_upstream`;
  - other launchers;
  - the web client;
  - a `fluxer_admin` page.
- [ ] **Step 5: Full review.** One fresh reviewer reads the whole `feat-game-icons` branch against the spec. They:
  - check every Review Focus test;
  - run `git diff --name-only origin/settings...origin/feat-game-icons -- fixtures/golden` and confirm only added files;
  - grep for `steam_app_id` and `IconHash` in any `tracing` call or `Debug` impl;
  - confirm that `widgets::game_icon::tile` has only the two callers of Decision 5;
  - confirm that no `ApiRequest::OwnGameIcon` and no `RestrictedKind::GameIcon` request can be emitted without `game_icons`.

  Findings become PR comments; anything deferred becomes a `follow-up` issue.
- [ ] `cargo xtask parity-check` green; then the gate.
- [ ] **Commit** `docs: game icons`.
