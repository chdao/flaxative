# Community Profiles Implementation Plan (#1092, a slice of sub-project 20)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** On Settings → Profile, a "Profile type" selector chooses "Global profile" or one of the user's communities. With a community chosen, the page edits that community's nickname, pronouns, avatar and banner (each "Use global profile", "Use custom image" or "Don't show"), accent colour and bio, with the global page's preview card, unsaved-changes bar, source picker and crop steps. One `PATCH /guilds/{g}/members/@me` saves it and "Community profile updated" shows. The guild menu's "Edit community profile" leads there. Charles asked for this on 2026-12-06 and will not be asked again before the build: the spec's §15 lists every choice made for him.

**Architecture:**
- `fluxer-proto`: `MemberProfilePatch` (the profile members of `MyGuildMemberUpdateRequest`), the two `profile_flags` bits, the limit key `feature_per_guild_profiles`.
- `fluxer-api`: `update_own_member_profile`, never repeated, keeping the field paths of a refusal.
- `fluxer-devserver`: the profile members of `PATCH …/members/@me` with the server's rules, the profile answer and the member's pictures reflecting them, two scenarios.
- `flaxative-core`: `profile_edit::community` (the scope, `CommunityDraft`, `AssetChoice`, the reducer), `limits::per_guild_profiles`, the selectors (scope row, community page, bar, preview), `Profiles` forgetting on `GUILD_MEMBER_UPDATE`, the guild menu's row and `OpenCommunityProfile`. No I/O.
- `apps/flaxative`: `profile_rt` carries out `UpdateOwnMemberProfile` (reads the picked files, builds `data:` URIs, one request).
- `flaxative-ui`: radio options that can be disabled and select entries with a picture; the selector and the community form on `screens/settings/profile.rs`; the sheet's row.

**Tech Stack:** Rust 1.98.1, iced 0.14, tokio, axum devserver, as before. **No new dependency**, not even a dev-dependency. A task that finds it needs one stops and says so.

**Spec:** `docs/superpowers/specs/2026-12-06-flaxative-community-profiles-design.md` (cited as *spec §n*; its decisions as *Q1–Q14*). The original web client is the fork at `ba98441b4`, read only (*original*; paths `fork:` from the fork's root, `MP/` = `fork:fluxer_app/src/features/user/components/modals/tabs/`). The Profile plan this extends is `docs/superpowers/plans/2026-11-20-profile.md`. The agent contract is `CLAUDE.md`.

## Global Constraints

- **Tracking issue: #1092.** Every commit carries `Refs #1092` and its task issue. The main session creates the task issues before a wave starts (label `task`, milestone of sub-project 20, title `Community profiles <N>: <name>`, body linking #1092 and this plan). Commit trailer: `Co-Authored-By: Claude <the implementing model> <noreply@anthropic.com>`.
- **Agents commit on their own branch only** (`CLAUDE.md`, Git): no push, no merge, no PR, no CI dispatch, no issue comment. The main session reviews, runs the gate, merges and pushes.
- Everything in the earlier plans' Global Constraints still applies:
  - The crate rules of `CLAUDE.md`. `flaxative-core` has no I/O and no clock. `flaxative-ui` gains **no** I/O path: the pictures come through the page's existing `Outcome`s (`Pick`, `Read`, `Download`, `Keep`, `CropAnimated`, `KeepGif`).
  - **Server data never panics the client.** A profile answer without a member, a member with unknown `profile_flags` bits, a hash that is not a hash: the form shows the load failure or reads the bits it knows; nothing panics.
  - Nothing on Charles's desktop: every `cargo` command outside `cargo xtask ci` runs under `dbus-run-session` with `FLUXER_GAMES_FORBID=1 FLUXER_OVERLAY_FORBID=1 FLUXER_CAMERA_FORBID=1 FLUXER_KWIN_FORBID=1 FLUXER_NO_DESKTOP_NOTIFICATIONS=1`.
  - **Never contact an instance.** Every test uses the devserver or fixtures. Never read the real profile directory, the keyring, the state directory or any secrets file.
- **Values, verbatim from the original (spec §3):** nickname at most 32; pronouns at most 40; the member bio at most 320; `AVATAR_UNSET = 1`, `BANNER_UNSET = 2`; limit key `feature_per_guild_profiles`, default 0; the selector's pictures 28 px round, its label 14.4 px, its line 14 px muted with 8 px above; the server's five rate limits 25 per 30 minutes.
- **Strings, word for word** (spec §9.1; each a `pub const` beside its widget or selector, its doc comment naming the original's file:line): "Profile type"; "Global profile"; "You are editing your per-community profile. This profile will only be visible in this community and will override your global profile."; "Profile customization for {name}"; "Community nickname"; "This nickname will only be visible in this community"; "You can't change your nickname here"; "Use global profile"; "Use custom image"; "Don't show"; "Show your global profile avatar in this community"; "Upload a custom avatar for this community"; "Show default avatar, ignoring your global profile"; "Show your global profile banner in this community"; "Upload a custom banner for this community"; "Show accent color only, ignoring your global profile"; "Customizing your avatar, banner, accent color, and bio for individual communities is not enabled on this instance. Community nicknames and pronouns are available for everyone."; "Community profile updated"; "Confirm your email before editing this community profile. You can still preview it here."; "Switch between your global profile and per-community profiles"; "Change your nickname for a community profile"; "Community profile"; "Per-community profile"; "Profile nickname"; "Nickname". Flaxative's own: "Your community profile couldn't be loaded."; "Nickname, avatar, banner, bio, pronouns and accent color"; "Edit in Profile settings".
- **Privacy (spec §7):** no nickname, bio, pronouns, file name, path or base64 in a log, a `Debug` output or `--record` output. `Debug` of every new type shows lengths (`profile_edit::TextLen`) and a picked file only as its `FileRef`.
- **Goldens are never rendered on the host.** A UI task writes its scenes (code in `crates/flaxative-ui/tests/screenshots.rs`, the `COMMUNITY_PROFILE_SCREENS` const and its `community_profile_screens_are_in_the_suite_and_described` test in `screenshot_suite.rs`, a row each in `docs/screenshots/README.md`) and lists the new and the redrawn scene names in its report. It does **not** run `UPDATE_GOLDEN=1`. The main session draws the PNGs on lavapipe in the CI image and commits them, with their copies in `docs/screenshots/`, on the task branch before review. Because comparison tolerates 0.5 % of pixels, every small element has a behaviour test beside its scene (named in each task).
- **Goldens that may change:** only `settings_profile`, `settings_profile_dirty`, `settings_profile_narrow`, `settings_profile_no_banner`, `settings_profile_image_refused`, `settings_profile_flash` and their `light_` twins if any (the selector appears above the form, Task 10), and the existing cosmetics sheet scenes (its new row, Task 12). Any other changed golden is a defect.
- **The gate, per task:** `cargo xtask ci` green locally (the host has no lavapipe, so the screenshot step stays off there) plus `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings`. The main session then runs CI on both runners after the merge into the integration branch.
- **Resource rules for agents:** at most **4 compiling agents across all workflows**, each with `CARGO_BUILD_JOBS=6 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0`, one target dir per worktree (as `CLAUDE.md`, Git), deleted at merge. Check free memory (at least 20 GB) and disk before a wave. No binaries or large logs in temporary directories.
- **Repository and branching:** the main session cuts **`feat-community-profiles`** from `origin/settings` before Task 1 (Decision 1). Task branches `cp-<N>-<slug>` from it, each in its own worktree. The main session merges a reviewed, green task branch into `feat-community-profiles` (`--no-ff`) and deletes the branch, its worktree and its target dir. `feat-community-profiles` merges into `settings` once Task 13 is green. Never `git stash`; never merge your own branch.
- **CHANGELOG:** Task 11 adds one line under `## Unreleased`, `### Highlights`; Task 12 one under `### Other`. Other tasks add none.
- **Registries are append-only; registration files take short additions and conflicts keep both sides:** `Effect`, `CoreEvent`, `UserAction`, `ApiRequest`, `ApiResult`, `ProfileAction`; `lib.rs`/`mod.rs`, READMEs, `crates/flaxative-core/src/{app.rs,event.rs,effect.rs}`, `apps/flaxative/src/account_link.rs` (`effect_name`), `crates/flaxative-ui/tests/{screenshots.rs,screenshot_suite.rs}`, `docs/parity/*`.

## Decisions made in the plan

1. **An integration branch.** `settings` feeds the nightly, and a selector whose save does not work yet must not ship. The work gathers on `feat-community-profiles` and reaches `settings` in one merge.
2. **A new request type, not more members on `MemberUpdateRequest`.** `MemberProfilePatch` has a `Debug` that hides texts and `data:` URIs; `MemberUpdateRequest` prints its nickname and is used by moderation. The member menu's "Change nickname" keeps `UpdateOwnMember` untouched.
3. **A new request and answer in the store**, `ApiRequest::UpdateOwnMemberProfile` and `ApiResult::OwnMemberProfileSaved`, so that the moderation reducer (`admin/members.rs:2057`), which takes `OwnMemberUpdated` as the answer to its nickname modal, never sees a profile save.
4. **The scope lives in `ProfileEdit`**, not in the page's view state: the guard, the bar, `Save` and `Reset` read it.
5. **`AvatarMode(Custom)` changes nothing in the store.** The UI opens the source picker; the store's draft becomes `Custom(Picked(file))` on `CommunityField::Avatar(file)`. This is the original's rule (spec §3.3) without its state machine.
6. **The community reducer asks for the profile itself** (`effects.api(ApiRequest::FetchProfile { user_id: me, guild_id: Some(g) })`) and reads the keyed `ApiResult::Profile`; it does not go through `Profiles::fetch`, whose cache would answer nothing. `Profiles` caches the answer as it does any other.
7. **`profile_edit::reduce` gains two inputs**: the set of the user's guild ids, and whether the user may change their nickname in the scoped guild (the answer `admin::perms` already computes for the member menu, taken by the store before the call). The reducer stays free of guild state.
8. **The flag constants move to `fluxer-proto`.** `selectors::profile::{AVATAR_UNSET, BANNER_UNSET}` become re-exports, so nothing else changes.
9. **The page's picture pipeline is told its target.** `screens/settings/profile.rs`'s `set_image(slot, file)` becomes scope-aware: in a community scope it emits `ProfileAction::Community(Avatar(file) | Banner(file))`. Source picker, GIF download, crop and animated crop are untouched.
10. **The preview's pictures stay keyed by file id** (`State::previews`); the community form's picked files use the same map, cleared when no form holds a picked file.
11. **The recorded settings rows do not change.** `tests/form_widgets_settings_rows.txt` records five other tabs; the Profile tab is not among them. `the_recorded_rows_are_in_the_index` must stay green without touching the file.

---

## Review Focus

1. **"Saved" while the server dropped it.** Any member the server ignores silently (spec §0 finding 3) must be impossible to make dirty: `avatar`, `banner`, `bio`, `accent_color` without per-community profiles; `nick` without the permission. Pinned by `dropped_members_cannot_become_dirty` (Task 5) and `off_scenario_saves_only_what_the_server_takes` (Task 13).
2. **The wrong profile is written.** A `Save` in a community scope must never send `PATCH /users/@me`, and the reverse; a late profile answer for another guild must not fill the form; a scope change must never happen under a dirty form. Pinned by `save_goes_to_the_scope` and `answers_for_another_guild_are_ignored` (Task 6), and the property test `no_sequence_writes_the_other_profile` (Task 6).
3. **The picture modes send the wrong thing.** Nine transitions per picture, times the flags. Pinned by `request_for_every_choice_transition` and the property test `request_applied_to_the_server_gives_the_draft` (Task 5), and `modes_round_trip_through_the_devserver` (Task 13).
4. **The moderation reducer or the global form reacts to a community save.** Pinned by `the_nickname_modal_ignores_a_profile_save` and `the_global_form_ignores_a_community_save` (Task 6).
5. **Text leaks.** A nickname or bio in `Debug`, a log or `--record`. Pinned by `debug_hides_the_texts` (Tasks 1, 4) and the acceptance test's log assertion (Task 13).
6. **Goldens.** Only the scenes named in Global Constraints may change.

## Dependency graph and waves

```text
Task ← depends on
1 ← —          6 ← 5            11 ← 10
2 ← 1          7 ← 5            12 ← 7, 10
3 ← 1          8 ← 2, 3, 4      13 ← all
4 ← 1          9 ← —
5 ← 4          10 ← 6, 7, 9
```

| Wave | Tasks (parallel within a wave) | What lands |
|---|---|---|
| c1 | 1, 9 | the request type, flags and limit key; the two widgets |
| c2 | 2, 3, 4 | the API call; the devserver's rules; the store's types, actions, ports and stubs |
| c3 | 5, 8 | the community draft and its request; the runtime |
| c4 | 6, 7 | the reducer; the selectors, the cache and the menu row |
| c5 | 10 | the selector and the page's scope |
| c6 | 11, 12 | the community form; the entry points |
| c7 | 13 | the acceptance test, the checklist, parity |

Tasks 6 and 7 touch different files of `flaxative-core` (`profile_edit/` against `selectors/`, `profiles.rs`, `menus/`); Tasks 11 and 12 different files of `flaxative-ui` (`screens/settings/` against `screens/main/modals/`). Their shared files are registries (Global Constraints).

## File structure

New:
- `fixtures/rest/{member_profile_patch_request.json,member_profile_patch_response.json}`; `fixtures/scenarios/{community_profile.toml,community_profile_off.toml}`
- `crates/fluxer-proto/tests/member_profile_patch.rs`
- `crates/fluxer-devserver/src/member_profile.rs`; `crates/fluxer-devserver/tests/member_profile.rs`
- `crates/flaxative-core/src/profile_edit/community/{mod.rs,draft.rs,reduce.rs}`; `crates/flaxative-core/tests/{community_profile_ports,community_profile_draft,community_profile_reducer,community_profile_selectors}.rs`
- `apps/flaxative/tests/{community_profile_runtime,community_profile_acceptance}.rs`
- `crates/flaxative-ui/tests/{settings_profile_scope,settings_profile_community}.rs`
- `docs/acceptance/community-profiles.md`

---

### Community profiles 1: `fluxer-proto` the member profile patch, the flags and the limit key

**Depends on:** — · **Crates:** `fluxer-proto` (and `fixtures/`) · spec §3.5, §6.1

**Files:**
- Modify: `crates/fluxer-proto/src/models/moderation.rs` (the new type beside `MemberUpdateRequest`), `src/models/mod.rs` and `src/lib.rs` (exports), `src/limits.rs` (`FEATURE_PER_GUILD_PROFILES`, its default in `default_limit` beside `FEATURE_ANIMATED_BANNER` at :180), `README.md`
- Create: `fixtures/rest/member_profile_patch_request.json` (the original's wire shape for a save that sets everything: `{"nick":…,"bio":…,"pronouns":…,"accent_color":…,"profile_flags":null,"avatar":"data:image/png;base64,…"}`), `fixtures/rest/member_profile_patch_response.json` (a member with `avatar`, `banner`, `accent_color`, `profile_flags`), `crates/fluxer-proto/tests/member_profile_patch.rs`

**Interfaces:**
- Produces:
```rust
// models/moderation.rs
pub const MEMBER_AVATAR_UNSET: u32 = 1;      // GuildMemberProfileFlags.AVATAR_UNSET
pub const MEMBER_BANNER_UNSET: u32 = 2;      // GuildMemberProfileFlags.BANNER_UNSET
pub const MEMBER_BIO_MAX: usize = 320;       // UTF-16 units
pub const MEMBER_PRONOUNS_MAX: usize = 40;
/// The profile members of `PATCH /guilds/{g}/members/@me` (`MyGuildMemberUpdateRequest`).
/// `None`: absent; `Some(None)`: `null`.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberProfilePatch {
    pub nick: Option<Option<String>>,
    pub avatar: Option<Option<String>>,
    pub banner: Option<Option<String>>,
    pub bio: Option<Option<String>>,
    pub pronouns: Option<Option<String>>,
    pub accent_color: Option<Option<u32>>,
    pub profile_flags: Option<Option<u32>>,
}
impl MemberProfilePatch { pub fn is_empty(&self) -> bool; }
// limits.rs
pub const FEATURE_PER_GUILD_PROFILES: &str = "feature_per_guild_profiles";
```
Every member uses `deserialize_with = "present"` and `skip_serializing_if = "Option::is_none"`, as `MemberUpdateRequest::nick`.

- [ ] **Step 1: Failing tests** in `tests/member_profile_patch.rs`:
  - `absent_null_and_value_for_every_member`: the default serialises to `{}`; each member alone as `Some(None)` gives `{"<member>":null}`; as a value, the value; round trips.
  - `request_fixture_matches_the_original_shape`: the fixture parses and serialises back to the same JSON value.
  - `response_fixture_is_a_member`: parses as `GuildMember` with `profile_flags == Some(MEMBER_BANNER_UNSET)`.
  - `debug_hides_the_texts` (**Review Focus 5**): `format!("{patch:?}")` of a patch with a nickname, a bio, pronouns and a `data:` URI contains none of them and no `base64`; it shows `<n bytes>` for each.
  - `default_limit_is_off`: `default_limit(FEATURE_PER_GUILD_PROFILES) == Some(0.0)`.
- [ ] **Step 2: Run** `cargo test -p fluxer-proto --test member_profile_patch` → FAIL (the type is missing).
- [ ] **Step 3: Implement.** The `Debug` is hand-written (lengths), modelled on `UserPatch`'s.
- [ ] **Step 4: Run** the tests → PASS; gate.
- [ ] **Step 5: Commit** `feat(proto): the member profile patch, its flags and the per-guild profiles limit`.

### Community profiles 2: `fluxer-api` `update_own_member_profile`

**Depends on:** 1 · **Crates:** `fluxer-api` · spec §6.1

**Files:**
- Modify: `crates/fluxer-api/src/moderation.rs` (beside `update_own_member` at :51), `README.md`
- Test: `crates/fluxer-api/tests/moderation.rs` (beside the `update_own_member` case at :117, same stub server)

**Interfaces:**
- Consumes: `MemberProfilePatch` (Task 1).
- Produces:
```rust
impl ApiClient {
    /// `PATCH /guilds/{g}/members/@me` with the profile members. Never repeated. A validation
    /// refusal naming fields is `ApiError::Invalid` with their paths; a 429 is `RateLimited`.
    pub async fn update_own_member_profile(
        &self, guild: Snowflake, patch: &MemberProfilePatch,
    ) -> Result<GuildMember>;
}
```

- [ ] **Step 1: Failing tests:**
  - `own_member_profile_patch_path_and_body`: `PATCH /guilds/{g}/members/@me`, the body the patch's JSON, the answer the response fixture.
  - `own_member_profile_refusal_keeps_field_paths`: a 400 with `errors: [{path: "bio", …}]` is `ApiError::Invalid` whose fields name `bio` (the executor `update_profile` uses without sudo; find it beside `execute_sudo_form_json`, and add the plain form variant if there is none).
  - `own_member_profile_is_never_repeated`: a 500 is reported after one request; a 429 is `RateLimited` after one.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(api): PATCH the own member's profile`.

### Community profiles 3: `fluxer-devserver` the community profile

**Depends on:** 1 · **Crates:** `fluxer-devserver` (and `fixtures/scenarios/`) · spec §3.5, §9.4

**Files:**
- Create: `crates/fluxer-devserver/src/member_profile.rs` (the rules, the stored values and pictures; module doc naming the fork's files and lines as `profile_edit.rs` does), `crates/fluxer-devserver/tests/member_profile.rs`, `fixtures/scenarios/community_profile.toml`, `fixtures/scenarios/community_profile_off.toml`
- Modify: `src/http.rs` (`patch_member` at :3256: a body with any profile member and `@me` goes to `member_profile`; the media routes for `guilds/{g}/users/{u}/avatars/{hash}` and `…/banners/{hash}`), `src/profiles.rs` (`guild_member` and `guild_member_profile` reflect the stored values, :118-126), `src/scenario.rs` (`[community_profile]`: `per_guild_profiles`, and per guild `change_nickname`, `timed_out`), `src/lib.rs`, `README.md`

**Interfaces:**
- Consumes: `FEATURE_PER_GUILD_PROFILES`, the flag constants (Task 1); the shared image helper and limits of `profile_edit.rs` / `admin.rs`.
- Produces: the routes above; scenarios `community_profile` (per-community profiles, banners and animated avatars granted; two communities, the second without `CHANGE_NICKNAME`; `bio_max` as the profile scenario) and `community_profile_off` (the same without per-community profiles).

- [ ] **Step 1: Failing tests** in `tests/member_profile.rs`, each against a started devserver:
  - `sets_and_clears_every_member`: nickname, pronouns, bio, accent colour set, then each `null`; the member answer and `GET /users/{me}/profile?guild_id=` agree after each.
  - `schema_limits`: nickname of 33, pronouns of 41, bio of 321 UTF-16 units, colour `0x1000000`: each a validation refusal on its path with the server's code.
  - `feature_off_drops_four_members_silently`: in `community_profile_off`, a patch with all seven members answers 200; only `nick`, `pronouns` and `profile_flags` changed.
  - `nick_without_permission_is_dropped`: 200, the nickname unchanged; `nick_while_timed_out_is_refused`: the server's `CommunicationDisabledError` code; a patch without `nick` passes for the same member.
  - `pictures`: a PNG avatar and a GIF banner are stored, hashes as the helper makes them (`a_` for the GIF), served byte for byte on the two media routes; `null` removes; over `avatar_max_size` is `IMAGE_SIZE_EXCEEDS_LIMIT`; unreadable bytes `INVALID_IMAGE_FORMAT`; **no** refusal for an animated avatar without the animated grant (spec §3.5).
  - `flags_are_stored`: `profile_flags: 3` then `null`.
  - `rate_limits`: the 26th change of a bio within the window is refused on `bio` with `BIO_CHANGED_TOO_MANY_TIMES`; the same for avatar, banner, pronouns and accent colour with their codes; an unchanged value does not count.
  - `locked_accounts_are_refused`: the tier and the limited-account refusals of the profile scenario apply when the patch has a profile member.
  - `event`: `GUILD_MEMBER_UPDATE` with the member and its full user after a change; none when nothing changed.
  - `moderation_patches_still_work`: `{nick}` alone from the member menu and a timeout patch answer as before (the existing tests stay unchanged).
- [ ] **Step 2: Run** `cargo test -p fluxer-devserver --test member_profile` → FAIL.
- [ ] **Step 3: Implement.** Nothing is applied unless the whole request passes.
- [ ] **Step 4: Run** → PASS; `cargo test -p fluxer-devserver` (the existing suites) → PASS; gate.
- [ ] **Step 5: Commit** `feat(devserver): the community profile on PATCH members/@me`.

### Community profiles 4: `flaxative-core` the types, the actions and the ports (interfaces first)

**Depends on:** 1 · **Crates:** `flaxative-core`, and one line in `apps/flaxative` (`effect_name`), serialised in this task · spec §8.1

**Files:**
- Create: `crates/flaxative-core/src/profile_edit/community/mod.rs` (types and stubs), `crates/flaxative-core/tests/community_profile_ports.rs`
- Modify: `profile_edit/mod.rs` (`pub mod community`; `ProfileEdit.{scope, community}`; `ProfileAction::{SelectScope, Community, RetryCommunity}` with their `Debug`), `profile_edit/limits.rs` (`per_guild_profiles`), `src/effect.rs` (`ApiRequest::UpdateOwnMemberProfile`, in the two classification lists at :1482 and :1696 beside `UpdateOwnMember`), `src/event.rs` (`ApiResult::OwnMemberProfileSaved`, `UserAction::OpenCommunityProfile`), `selectors/profile.rs` (the two flag constants become re-exports, Decision 8), `README.md`; `apps/flaxative/src/account_link.rs` (`effect_name`)

**Interfaces:**
- Consumes: `MemberProfilePatch`, the constants, `FEATURE_PER_GUILD_PROFILES` (Task 1); `admin::form::{Form, ImageValue, Rebase}`; `chat::port::FileRef`.
- Produces:
```rust
// profile_edit/community/mod.rs
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ProfileScope { #[default] Global, Community(Snowflake) }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AssetMode { Inherit, Custom, Unset }
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum AssetChoice { #[default] Inherit, Custom(ImageValue), Unset }
impl AssetChoice { pub fn mode(&self) -> AssetMode; }
#[derive(Clone, Default, PartialEq, Eq)]            // Debug: lengths
pub struct CommunityDraft {
    pub nick: String, pub pronouns: String, pub bio: String,
    pub accent_color: Option<u32>,
    pub avatar: AssetChoice, pub banner: AssetChoice,
}
impl Rebase for CommunityDraft { .. }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommunityLoad { Loading(EffectId), Ready, Failed }
#[derive(Clone, Default, PartialEq, Eq)]            // Debug: lengths
pub struct CommunityFieldErrors { pub nick, pronouns, bio, accent_color, avatar, banner: Option<String> }
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommunityEdit {
    pub guild_id: Snowflake, pub load: CommunityLoad,
    pub form: Option<Form<CommunityDraft>>, pub write: Option<EffectId>,
    pub errors: CommunityFieldErrors, pub notice: Option<ImageNotice>,
}
#[derive(Clone, PartialEq, Eq)]                     // Debug: lengths, a file as its FileRef
pub enum CommunityField {
    Nick(String), Pronouns(String), Bio(String), AccentColor(Option<u32>),
    AvatarMode(AssetMode), BannerMode(AssetMode), Avatar(FileRef), Banner(FileRef),
}
/// `MyProfileTab.tsx:93-96`.
pub const COMMUNITY_PROFILE_UPDATED: &str = "Community profile updated";
// profile_edit/limits.rs
pub fn per_guild_profiles(session: &Session) -> bool;   // off without a limit document
// effect.rs
ApiRequest::UpdateOwnMemberProfile { guild_id: Snowflake, patch: Box<MemberProfilePatch>,
                                     avatar: Option<FileRef>, banner: Option<FileRef> }
// event.rs
ApiResult::OwnMemberProfileSaved { guild_id: Snowflake, member: Box<GuildMember> }
UserAction::OpenCommunityProfile(Snowflake)
```
The reducer does nothing with the new actions yet (Task 6). `UiState` treats `OpenCommunityProfile(_)` as `OpenSettings(Some(SettingsTab::MyProfile))` already in this task, so the action is safe to emit.

- [ ] **Step 1: Failing tests** in `tests/community_profile_ports.rs`:
  - `debug_hides_the_texts` (**Review Focus 5**) for `CommunityDraft`, `CommunityField`, `CommunityFieldErrors`, `ProfileAction::Community(..)` and the request.
  - `asset_choice_modes`; `scope_defaults_to_global`.
  - `per_guild_profiles_resolves_with_traits`: off without a document; on with the key at 1; on only for a trait the session has (the pattern of `tests/profile_limits.rs`).
  - `request_is_classified_like_update_own_member` (whatever the two lists of `effect.rs` decide: the same answer for both requests).
  - `open_community_profile_opens_the_tab`: `ui.settings == Some(MyProfile)` afterwards.
  - `nothing_else_moves`: the new actions leave `ProfileEdit` equal to before (stubs).
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(core): community profile types, actions and ports`.

### Community profiles 5: `flaxative-core` the community draft and its request

**Depends on:** 4 · **Crates:** `flaxative-core` · spec §5.3, §5.4, §5.5, §5.6

**Files:**
- Create: `crates/flaxative-core/src/profile_edit/community/draft.rs`, `crates/flaxative-core/tests/community_profile_draft.rs`
- Modify: `profile_edit/community/mod.rs` (`pub mod draft`)

**Interfaces:**
- Consumes: Task 4's types; `form::cut_utf16`; `images::check`; `ProfileLimits`.
- Produces (all pure):
```rust
/// What the account may edit in this community.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommunityRights {
    pub per_guild: bool,          // feature_per_guild_profiles
    pub nickname: bool,           // CHANGE_NICKNAME and not timed out
    pub limits: ProfileLimits,
}
impl CommunityRights {
    pub fn custom_avatar(&self) -> bool;   // per_guild (Q3)
    pub fn custom_banner(&self) -> bool;   // per_guild && limits.banner (Q4)
    pub fn bio_max(&self) -> usize;        // min(limits.bio_max, MEMBER_BIO_MAX)
}
/// The server's values (spec §5.3 "Filled with"); `None` when the answer has no member or
/// no member profile.
pub fn from_profile(profile: &UserProfileResponse, global_accent: Option<u32>) -> Option<CommunityDraft>;
/// The member's part of the server's values over `old` (a GUILD_MEMBER_UPDATE, the save's answer).
pub fn with_member(old: &CommunityDraft, member: &GuildMember, global_accent: Option<u32>) -> CommunityDraft;
pub fn dirty(form: &Form<CommunityDraft>) -> bool;             // texts trimmed
/// One edit; `Err` is a refused picture. An edit the rights forbid changes nothing.
pub fn edit(draft: &mut CommunityDraft, field: &CommunityField, rights: &CommunityRights)
    -> Result<(), ImageNotice>;
/// The members where `draft` differs from `server`, and the picked files (spec §5.6).
pub fn request(draft: &CommunityDraft, server: &CommunityDraft, global_accent: Option<u32>)
    -> (MemberProfilePatch, Option<FileRef>, Option<FileRef>);
pub fn flags(draft: &CommunityDraft) -> u32;
```

- [ ] **Step 1: Failing tests** in `tests/community_profile_draft.rs`:
  - `filling`: flag set → `Unset` whatever the hash; hash and no flag → `Custom(Server(Some(hash)))`; neither → `Inherit`; the banner's hash from the member, else from the member profile; the colour from the community, else the global one; texts empty when `null`; no member profile → `None`; unknown flag bits ignored.
  - `edits_and_cuts`: nickname at 32, pronouns at 40, bio at `rights.bio_max()` in UTF-16 units, never inside a character; the colour masked to 24 bits.
  - `dirty_after_trimming`: white space alone is not a change.
  - `mode_edits`: `AvatarMode(Inherit)` and `(Unset)` set the choice; `AvatarMode(Custom)` changes nothing (Decision 5); `Avatar(file)` that passes `images::check` gives `Custom(Picked(file))`; one that fails returns the notice and leaves the draft.
  - `dropped_members_cannot_become_dirty` (**Review Focus 1**): without `per_guild`, `Bio`, `AccentColor`, `Avatar(file)`, `Banner(file)` change nothing, while both `Inherit` and `Unset` modes still apply; without `nickname`, `Nick` changes nothing; without `limits.banner`, `Banner(file)` changes nothing.
  - `request_for_every_choice_transition` (**Review Focus 3**), a table of the nine server → draft pairs per picture: unchanged → the member absent; to `Inherit` or `Unset` → `Some(None)`; to `Custom(Picked)` → the member absent in the patch and the file returned; `profile_flags` present exactly when `flags(draft) != flags(server)`, `Some(None)` when zero.
  - `accent_colour_rule`: equal to the global colour → `Some(None)`; different → the value; unchanged → absent.
  - `texts_in_the_request`: trimmed; `Some(None)` when emptied; absent when equal after trimming.
  - proptest `request_applied_to_the_server_gives_the_draft` (**Review Focus 3**): for any server draft, any sequence of edits under any rights, applying the request to a model of the server (pictures as "new hash", `null` as removal, the flags as sent) and filling again gives a draft equal to the edited one after trimming, and the patch `is_empty()` exactly when the form is not dirty.
- [ ] **Step 2: Run** `cargo test -p flaxative-core --test community_profile_draft` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** → PASS; gate.
- [ ] **Step 5: Commit** `feat(core): the community profile draft and its request`.

### Community profiles 6: `flaxative-core` the reducer: scope, loading, saving, changes from elsewhere

**Depends on:** 5 · **Crates:** `flaxative-core` · spec §5.1, §5.2, §5.6, §5.7, §5.9, §5.11

**Files:**
- Create: `crates/flaxative-core/src/profile_edit/community/reduce.rs`, `crates/flaxative-core/tests/community_profile_reducer.rs`
- Modify: `profile_edit/mod.rs` (`reduce` and `guard` call the community reducer; `reduce` gains `guilds: &BTreeSet<Snowflake>`-like membership and `may_change_nickname: bool`, Decision 7), `profile_edit/form.rs` (`guard` and `follow_tab` read the form of the scope; `on_action`'s `Reset`, `Save`, `DismissNotice` go to the scope's form), `src/app.rs` (:577 and :1004: the two extra inputs), `README.md`

**Interfaces:**
- Consumes: Task 5's functions; `ApiRequest::FetchProfile`, `ApiResult::Profile`; `GatewayEvent::{GuildMemberUpdate, GuildMemberRemove, GuildDelete, UserUpdate}`.
- Produces: the behaviour of spec §5.1–§5.7 behind the actions of Task 4. No new public type.

- [ ] **Step 1: Failing tests** in `tests/community_profile_reducer.rs` (the helpers of `tests/profile_form.rs` and `tests/profile_guard.rs`):
  - `select_scope_loads_afresh`: `SelectScope(Community(g))` on the tab sets the scope, `community.load == Loading(id)` and emits one `FetchProfile { me, Some(g) }`, even with that key cached; a guild the user is not in changes nothing.
  - `the_answer_fills_the_form`; `answers_for_another_guild_are_ignored` (**Review Focus 2**); `an_answer_without_a_member_fails`; `a_failed_fetch_and_try_again` (`RetryCommunity` asks once more).
  - `select_scope_refused_while_dirty_or_saving`: global dirty → community refused, `flash + 1`, nothing fetched; community dirty → global and another community refused; while a save is out → refused.
  - `save_goes_to_the_scope` (**Review Focus 2**): in a community scope `Save` emits `UpdateOwnMemberProfile` and never `UpdateProfile`; in the global scope the reverse; nothing when clean or while a save is out.
  - `saved`: the form settles on the member's nickname, pictures and flags and on the texts sent; fields edited after "Save changes" keep the user's value; the toast is `COMMUNITY_PROFILE_UPDATED`; the errors go.
  - `failed`: a refusal naming `bio` and `avatar` shows under them and the bar has no error; one naming nothing known shows in the bar (`refusal_text`); the draft stays; editing a field clears its message.
  - `reset_restores_the_server_values_and_the_notice_goes`.
  - `guard_with_a_dirty_community_form`: another tab, close: `flash + 1`, nothing else.
  - `leaving_the_tab_clean_resets_the_scope`; `leaving_dirty_keeps_scope_and_draft`, and reopening the tab shows it.
  - `open_community_profile`: clean → the tab open, the scope set, the fetch out; with a dirty form → the tab open on the waiting draft, `flash + 1`, the scope unchanged.
  - `own_member_update_from_elsewhere`: a clean form follows the member and one `FetchProfile` goes out; a dirty one keeps the touched fields; the echo of this client's save (the event arriving while `write` is out or equal to the settled server value) asks for nothing.
  - `user_update_moves_the_colour_baseline`: the form was showing the global colour; the global colour changes; a clean form shows the new one and stays clean.
  - `leaving_the_community_drops_everything`: `GuildDelete` and the own `GuildMemberRemove`, with a dirty draft: scope `Global`, no community state, no bar.
  - `logout_drops_everything`.
  - `rights_come_from_the_inputs`: `may_change_nickname == false` → `Nick` edits change nothing; `per_guild_profiles` off → the four fields.
  - `the_nickname_modal_ignores_a_profile_save` and `the_global_form_ignores_a_community_save` (**Review Focus 4**): an `OwnMemberProfileSaved` leaves `admin`'s moderation state and the global `Form<ProfileDraft>` as they were.
  - proptest `no_sequence_writes_the_other_profile` (**Review Focus 2**): over any sequence of scope, edit, save, reset, tab and answer events, every emitted `UpdateOwnMemberProfile` names the scope's guild at the time, and no `UpdateProfile` is emitted while the scope is a community.
- [ ] **Step 2: Run** `cargo test -p flaxative-core --test community_profile_reducer` → FAIL.
- [ ] **Step 3: Implement.** The existing suites `profile_form`, `profile_guard`, `profile_full` must pass unchanged.
- [ ] **Step 4: Run** `cargo test -p flaxative-core` → PASS; gate.
- [ ] **Step 5: Commit** `feat(core): the community profile's scope, loading and saving`.

### Community profiles 7: `flaxative-core` the selectors, the cache and the guild menu's row

**Depends on:** 5 · **Crates:** `flaxative-core` · spec §5.7, §5.8, §5.9, §5.10, §9.2

**Files:**
- Modify: `crates/flaxative-core/src/selectors/profile_edit.rs` (the scope row, the community page, `bar`, `preview`), `src/profiles.rs` (forget on `GUILD_MEMBER_UPDATE` and on `OwnMemberProfileSaved`), `src/menus/guild.rs` (:52-62: the row on every server), `README.md`
- Test: `crates/flaxative-core/tests/community_profile_selectors.rs` (new), `tests/profiles.rs` and the guild menu's test file (cases added)

**Interfaces:**
- Consumes: Task 4's state, Task 5's `dirty`, `CommunityRights`; `selectors::sidebar::guild_order`; `selectors::profile::model`; `admin::perms` (own nickname).
- Produces:
```rust
// selectors/profile_edit.rs
pub const PROFILE_TYPE: &str = "Profile type";
pub const GLOBAL_PROFILE: &str = "Global profile";
pub const EDITING_COMMUNITY_PROFILE: &str = "You are editing your per-community profile. …";
pub const NOT_ENABLED_NOTICE: &str = "Customizing your avatar, banner, accent color, and bio …";
pub const CONFIRM_EMAIL_TO_EDIT_COMMUNITY: &str = "Confirm your email before editing this community profile. …";
pub const COMMUNITY_LOAD_FAILED: &str = "Your community profile couldn't be loaded.";
pub struct ScopeRow {
    pub selected: ProfileScope,
    pub communities: Vec<ScopeChoice>,     // the rail's order
    pub disabled: bool,                    // a form is dirty or a save is out
}
pub struct ScopeChoice { pub guild_id: Snowflake, pub name: String, pub icon: Option<MediaImage> }
pub enum CommunityPage {
    Loading,
    Failed,
    Ready(Box<CommunityForm>),
}
pub struct CommunityForm {               // Debug: lengths
    pub guild_name: String,
    pub nick: String, pub nick_placeholder: String, pub can_change_nick: bool,
    pub pronouns: String,
    pub bio: String, pub bio_length: usize, pub bio_max: usize, pub bio_placeholder: Option<String>,
    pub accent_color: Option<u32>,
    pub avatar: AssetMode, pub has_avatar: bool,
    pub banner: AssetMode, pub has_banner: bool,
    pub rights: CommunityRights,
    pub notice: Option<ImageNotice>,
    pub errors: CommunityFieldErrors,
    pub locked: Option<&'static str>,
}
pub fn scope_row(app: &App) -> ScopeRow;
pub fn community(app: &App) -> Option<CommunityPage>;   // None in the global scope
pub fn rights(app: &App, guild_id: Snowflake) -> CommunityRights;
// bar(app) and preview(app) follow the scope.
// menus/guild.rs: the "edit-community-profile" row on every server:
//   with member cosmetics → OpenCosmeticsPicker(guild) (as today); else → OpenCommunityProfile(guild).
```

- [ ] **Step 1: Failing tests:**
  - `scope_row_lists_the_rail_order_and_disables` (folders flattened as the rail has them; `disabled` with a dirty global form, a dirty community form, a save out).
  - `community_page_per_load_state`; `nick_placeholder_is_the_display_name`; `bio_placeholder_is_the_global_bio`; `locked_uses_the_community_wording` for the unconfirmed-email gate and the global texts for the others.
  - `bar_follows_the_scope`.
  - `preview_fallbacks` (spec §5.8), one case each: nickname else display name; empty community pronouns and bio show the global ones; `Inherit` avatar is the global URL, `Unset` the default avatar, `Custom(Server)` the member's URL, `Custom(Picked)` leaves the server's for the UI to cover; the banner the same, with `Unset` giving none; the draft's accent colour.
  - `profiles_forget_on_member_update`: a cached `(user, guild)` entry goes on `GUILD_MEMBER_UPDATE` for that member and on `OwnMemberProfileSaved` for the own; other keys stay.
  - `guild_menu_row`: present without cosmetics with `OpenCommunityProfile`; with cosmetics `OpenCosmeticsPicker`; its place after "Notification settings" unchanged.
- [ ] **Step 2–4:** FAIL → implement → PASS (`cargo test -p flaxative-core`) → gate.
- [ ] **Step 5: Commit** `feat(core): community profile selectors, cache and the guild menu's row`.

### Community profiles 8: `apps/flaxative` the runtime

**Depends on:** 2, 3, 4 · **Crates:** `apps/flaxative` · spec §5.6, §7

**Files:**
- Modify: `apps/flaxative/src/profile_rt.rs` (`handles` and `perform` take `UpdateOwnMemberProfile`; the module's table gains its row), the dispatcher that routes `ApiRequest`s to `profile_rt` (where `profile_rt::handles` is called), `README.md`
- Create: `apps/flaxative/tests/community_profile_runtime.rs` (`devserver` feature; the pattern of `tests/profile_edit_runtime.rs`)

**Interfaces:**
- Consumes: `update_own_member_profile` (Task 2), the devserver's routes and scenarios (Task 3), the request and answer (Task 4), `dailyuse_rt::image_data_uri`, `UploadReader`.
- Produces: `UpdateOwnMemberProfile` → both files read before anything is sent, each put into the patch as `data:<type>;base64,…`, one request, `ApiResult::OwnMemberProfileSaved`. No sudo. Nothing logged.

- [ ] **Step 1: Failing tests** (scenario `community_profile`):
  - `a_text_only_save_reaches_the_devserver`: the stored member has the nickname, the profile answer the bio.
  - `a_picked_png_and_a_picked_gif_are_sent_byte_for_byte`: the media routes return the files' bytes; the GIF's hash starts with `a_`.
  - `a_file_that_cannot_be_read_fails_before_anything_is_sent`: the devserver saw no `PATCH`.
  - `a_refusal_keeps_its_field_paths`: a bio of 321 comes back as `CoreError::Invalid` naming `bio`.
  - `nothing_is_logged`: the captured log of the run holds neither the nickname, the bio, a path nor `base64`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(app): save the community profile`.

### Community profiles 9: `flaxative-ui` radio options that can be disabled, select entries with a picture

**Depends on:** — · **Crates:** `flaxative-ui` · spec §9.3

**Files:**
- Modify: `crates/flaxative-ui/src/widgets/form.rs` (`radio_group` at :142, `Choice` at :185, `select` at :299), `README.md`
- Test: `crates/flaxative-ui/tests/form_widgets.rs`

**Interfaces:**
- Produces:
```rust
/// One radio of a group.
pub struct RadioOption<'a, T> { pub value: T, pub label: &'a str, pub description: Option<&'a str>, pub disabled: bool }
/// As `radio_group`, with options that can be greyed; a disabled one cannot be picked and
/// stays checked when it is the selected one. `group_disabled` greys them all.
pub fn radio_options<'a, T, M>(options: &[RadioOption<'_, T>], selected: Option<T>,
    group_disabled: bool, on_pick: impl Fn(T) -> M + Clone + 'a) -> Element<'a, M>;
/// A picture before a `select` entry's label, round, 28 px: a loaded image, or an acronym
/// on the dark disc of `ProfileTypeSelector.module.css:45-54`.
pub enum ChoicePicture { Image(iced::widget::image::Handle), Acronym(String) }
impl<T> Choice<T> { pub fn picture(self, picture: Option<ChoicePicture>) -> Self; }
```
`radio_group` keeps its signature and calls `radio_options` with nothing disabled. `select` gains a `disabled: bool` builder if it has none (half opacity, no list).

- [ ] **Step 1: Failing tests** in `tests/form_widgets.rs`:
  - `a_disabled_radio_cannot_be_picked` (a click on it sends nothing; on its neighbour, the neighbour's value); `a_disabled_selected_radio_stays_checked`; `a_disabled_group_sends_nothing`.
  - `radio_group_is_unchanged`: the placed texts and bounds of an existing caller's group are what they were (and `user_settings_rows_unchanged` stays green without rewriting its file, Decision 11).
  - `select_entries_draw_their_picture`: the field and the open list place a 28 px picture before the label; an acronym entry places its letters; an entry without a picture is laid out as before.
  - `a_disabled_select_does_not_open`.
- [ ] **Step 2–4:** FAIL → implement → PASS (`cargo test -p flaxative-ui --test form_widgets`) → gate. No golden changes.
- [ ] **Step 5: Commit** `feat(ui): radio options that can be disabled, select entries with a picture`.

### Community profiles 10: `flaxative-ui` the "Profile type" selector and the page's scope

**Depends on:** 6, 7, 9 · **Crates:** `flaxative-ui` · spec §3.1, §5.2, §5.10, §9.2, §11

**Files:**
- Modify: `crates/flaxative-ui/src/screens/settings/profile.rs` (`view` at :1203: the selector above the section; the scope branch; the loading and failed states; `sync` at :950: the guild icons the selector wants; `Message::{Scope, RetryCommunity}`), `screens/settings/mod.rs` (the `profile-badges` panel is not drawn in a community scope), `screens/settings/search.rs` (:280: the two rows), `screens/settings/search_keywords.rs` (the original's keywords for the two labels, spec §3.6), `README.md`
- Create: `crates/flaxative-ui/tests/settings_profile_scope.rs`
- Test: `tests/screenshots.rs`, `tests/screenshot_suite.rs` (`COMMUNITY_PROFILE_SCREENS`), `tests/settings_search.rs`, `docs/screenshots/README.md`

**Interfaces:**
- Consumes: `scope_row`, `community`, `CommunityPage` (Task 7); `ProfileAction::{SelectScope, RetryCommunity}` (Task 4, live since Task 6); `Choice::picture`, the disabled `select` (Task 9); `media::State` for the icons.
- Produces:
```rust
pub const PROFILE_TYPE: &str = selectors::profile_edit::PROFILE_TYPE;
/// `PROFILE_CUSTOMIZATION_FOR_DESCRIPTOR` (`MyProfileTab.tsx:121-124`).
pub fn customization_title(guild_name: Option<&str>) -> String;
/// The selector with its line under it in a community scope.
fn scope_selector<'a>(row: &ScopeRow, media: &media::State) -> Element<'a, Message>;
/// The community scope's body: the spinner, the failure with "Try again", or the form
/// (Task 11 fills the form; this task draws the title, the description line and an empty column).
fn community_body<'a>(page: &CommunityPage, ..) -> Element<'a, Message>;
```

- [ ] **Step 1: Failing tests** in `tests/settings_profile_scope.rs`:
  - `the_selector_lists_global_first_then_the_rail` with icons and acronyms; `picking_sends_select_scope`; `disabled_while_dirty` (no list opens, drawn at half opacity).
  - `the_line_shows_only_in_a_community_scope`, 14 px, 8 px under the field.
  - `title_per_scope`: "Profile customization" and "Profile customization for Forked".
  - `hidden_in_a_community_scope`: no "Username", "Display name", "Profile local time", "Badges", "Community tag", "Name style" texts are placed; all are placed in the global scope (as before).
  - `loading_and_failed`: the spinner alone; `COMMUNITY_LOAD_FAILED` with "Try again" sending `RetryCommunity`.
  - `escape_closes_the_open_list_first`.
  - in `tests/settings_search.rs`: `profile_type_and_community_nickname_are_found` ("Profile type" by "per-community profile" and "global profile"; "Community nickname" by "nickname"), both opening the Profile tab; `the_recorded_rows_are_in_the_index` unchanged and green.
- [ ] **Step 2: Scenes:** `settings_profile_type`, `settings_profile_type_open`, `settings_profile_community_loading`, `settings_profile_community_failed`. Report these four and the redrawn `settings_profile*` scenes (the selector moves the page down by its height; nothing else in them may differ).
- [ ] **Step 3–5:** FAIL → implement → PASS → gate.
- [ ] **Step 6: Commit** `feat(ui): the Profile type selector`.

### Community profiles 11: `flaxative-ui` the community form

**Depends on:** 10 · **Crates:** `flaxative-ui` · spec §3.2, §3.3, §5.3, §5.4, §5.5, §5.8, §11

**Files:**
- Modify: `crates/flaxative-ui/src/screens/settings/profile.rs` (the community rows; `set_image` scope-aware, Decision 9; `pictures` for the community form's picked files, Decision 10; `Message::{Nick, CommunityPronouns, CommunityBio, CommunityAccent, CommunityAccentReset, Mode(ImageSlot, AssetMode)}`), `README.md`, `CHANGELOG.md`
- Create: `crates/flaxative-ui/tests/settings_profile_community.rs`
- Test: `tests/screenshots.rs`, `tests/screenshot_suite.rs`, `docs/screenshots/README.md`

**Interfaces:**
- Consumes: `CommunityForm`, `preview` (Task 7); `ProfileAction::Community` (Task 4); `radio_options` (Task 9); the page's existing `uploader`, `small`, `note`, `field`, `synced`, `color_field`, `bio_row` helpers, source picker, crop steps and `warning_alert`.
- Produces:
```rust
pub const COMMUNITY_NICKNAME: &str = "Community nickname";
pub const NICKNAME_FOOTER: &str = "This nickname will only be visible in this community";
pub const NICKNAME_NOT_ALLOWED: &str = "You can't change your nickname here";
pub const USE_GLOBAL_PROFILE: &str = "Use global profile";
pub const USE_CUSTOM_IMAGE: &str = "Use custom image";
pub const DONT_SHOW: &str = "Don't show";
pub const AVATAR_MODE_DESCRIPTIONS: [&str; 3];   // spec §3.3
pub const BANNER_MODE_DESCRIPTIONS: [&str; 3];
fn community_rows<'a>(form: &CommunityForm) -> Element<'a, Message>;
fn mode_row<'a>(slot: ImageSlot, form: &CommunityForm) -> Element<'a, Message>;
```
Picking the "Use custom image" radio sends `Message::Change(slot)` (the source picker), not a mode (Decision 5).

- [ ] **Step 1: Failing tests** in `tests/settings_profile_community.rs`:
  - `rows_in_order`: Community nickname, Pronouns, Avatar, Banner, Accent color, About me.
  - `nickname_field`: placeholder the display name, the footer; greyed with `NICKNAME_NOT_ALLOWED` and no message on input when `can_change_nick` is false.
  - `mode_radios`: three options with their descriptions per picture, the server's one checked; "Use global profile" and "Don't show" send `Community(AvatarMode(..))`; "Use custom image" opens the source picker and sends no action; greyed when `rights.custom_avatar()` / `custom_banner()` is false and still checked if selected.
  - `custom_mode_buttons`: "Change avatar" always, "Remove avatar" with a picture, both only in `Custom`; "Remove" sends `AvatarMode(Inherit)`; the banner the same.
  - `a_picked_picture_goes_to_the_community_form`: after the crop's "Save avatar" the outcome edits `Community(Avatar(file))`, not `ProfileField::Avatar`; in the global scope it is `ProfileField::Avatar` as before (**Review Focus 2**).
  - `not_enabled`: the notice between Pronouns and Avatar; the colour and the bio disabled and at half opacity; nickname and pronouns live.
  - `bio`: the counter against `bio_max`, the placeholder the global bio when there is one.
  - `errors_under_their_fields`; `a_refused_picture_shows_the_alert`.
  - `locked_form`: every control disabled, the radios included.
  - `preview_covers_the_picked_picture`: the card draws the page's picture for a picked avatar and banner, the default avatar for `Unset`.
- [ ] **Step 2: Scenes:** `settings_profile_community` (+ `light_`), `settings_profile_community_dirty`, `settings_profile_community_unset`, `settings_profile_community_not_enabled`, `settings_profile_community_no_nickname`, `settings_profile_community_narrow`. Report the seven names.
- [ ] **Step 3–5:** FAIL → implement → PASS → gate.
- [ ] **Step 6: Commit** `feat(ui): edit your profile per community`; CHANGELOG Highlights: "Settings → Profile can now edit your profile for one community: nickname, avatar, banner, bio, pronouns and accent color. (#1092)".

### Community profiles 12: `flaxative-ui` the entry points

**Depends on:** 7, 10 · **Crates:** `flaxative-ui` · spec §5.9, §11

**Files:**
- Modify: `crates/flaxative-ui/src/screens/main/modals/community_profile.rs` (the row above the sections; `Message::EditInSettings`; the module doc drops "#1414 part 2 can add …"), `screens/main/mod.rs` (the message closes the sheet and emits `OpenCommunityProfile`), `README.md`, `CHANGELOG.md`
- Test: `crates/flaxative-ui/tests/cosmetics_picker.rs` or the sheet's test file (cases added), `tests/menus_channel_guild.rs`, `tests/screenshots.rs`, `tests/screenshot_suite.rs`, `docs/screenshots/README.md`

**Interfaces:**
- Consumes: `UserAction::OpenCommunityProfile` (Task 4, live since Task 6); the guild menu's row (Task 7).
- Produces:
```rust
pub const PROFILE_FIELDS_LINE: &str = "Nickname, avatar, banner, bio, pronouns and accent color";
pub const EDIT_IN_PROFILE_SETTINGS: &str = "Edit in Profile settings";
```

- [ ] **Step 1: Failing tests:**
  - `the_sheet_has_the_row_and_its_button`; `the_button_closes_the_sheet_and_opens_the_page`: the sheet's state is closed and the actions are `[OpenCommunityProfile(guild)]`.
  - `the_menu_row_without_cosmetics_opens_the_page`; `with_cosmetics_opens_the_sheet` (the drawn menu, both servers).
  - `with_a_confirm_open_escape_still_cancels_the_confirm_first` (the sheet's existing rule is untouched).
- [ ] **Step 2: Scenes:** `community_profile_sheet_link`; report it and the existing sheet scenes that are redrawn (the row moves the sections down; nothing else may differ).
- [ ] **Step 3–5:** FAIL → implement → PASS → gate.
- [ ] **Step 6: Commit** `feat(ui): "Edit community profile" leads to the community's profile page`; CHANGELOG Other: "\"Edit community profile\" in a community's menu now leads to your profile for that community. (#1092)".

### Community profiles 13: the acceptance test, the checklist and parity

**Depends on:** all · **Crates:** `apps/flaxative` (tests), docs

**Files:**
- Create: `apps/flaxative/tests/community_profile_acceptance.rs` (`devserver` feature; the pattern of `tests/profile_edit_acceptance.rs`), `docs/acceptance/community-profiles.md` (the form of `docs/acceptance/profile.md`: what was tested, the end-to-end tests, Charles's checklist from spec §2, the known gaps of spec §14, the open issues)
- Modify: `docs/parity/profile.md` (rows 2, 6, 14 → done; the new section "The community profile"; the deviations of spec §13), `docs/parity/settings.toml` (`profile-type`, `profile-community-nickname` → `done`, the note naming the page and the tests), `docs/parity/serveradmin.md:96` and `docs/parity/dailyuse.md:111` (the guild menu's row → done), `docs/parity/member-cosmetics.md` (:34, :56: the row on every server, the sheet's new row), `docs/superpowers/specs/2026-11-20-fluxer-native-profile-design.md` §12 (a line "Built: see the community profiles spec" on the per-community row), `crates/flaxative-ui/tests/screenshot_suite.rs` if the parity file must name the new scenes

- [ ] **Step 1: The acceptance test**, one test per item of spec §2, from `UserAction`s through the store, the runtime and the devserver:
  - `the_selector_and_a_community` (1, 2); `texts_and_colour_save_and_show_in_that_community_only` (3: the other community's profile answer is unchanged); `modes_round_trip_through_the_devserver` (4, **Review Focus 3**: custom with a picked picture, then "Don't show", then "Use global profile", the member's hash and flags checked after each); `unsaved_changes_block_the_selector_and_the_tabs` (5); `no_nickname_permission` (6); `off_scenario_saves_only_what_the_server_takes` (7, **Review Focus 1**); `the_guild_menu_leads_there` (8); `a_change_from_elsewhere` (9: a second devserver client patches the member; clean follows, dirty keeps the touched fields); `the_log_holds_no_text` (10) over the whole file's run.
- [ ] **Step 2:** Walk the checklist against the tests: each item names the test that covers it or says "Charles only" (what the second account sees in the web app; whether his instance grants the feature).
- [ ] **Step 3:** `grep -n "later (20)" docs/parity/profile.md` no longer lists rows 2, 6 and 14; `cargo xtask parity-check` green.
- [ ] **Step 4:** Gate.
- [ ] **Step 5: Commit** `docs: community profiles acceptance checklist and parity`.

---

## Self-review notes

- Spec coverage: §0 findings → Tasks 3, 5, 6, 12; §2 → Task 13; §3 values and strings → Global Constraints and Tasks 3, 7, 10, 11; §4 inventory → the Files lists; §5.1 → 6; §5.2 → 6, 10; §5.3 → 5, 11; §5.4 → 5, 9, 11; §5.5 → 4, 5, 11; §5.6 → 5, 6, 8; §5.7 → 6, 7; §5.8 → 7, 11; §5.9 → 4, 7, 12; §5.10 → 10; §5.11 → 7, 11; §6 → 1, 2; §7 → Global Constraints, 1, 4, 8, 13; §8 → 4–7; §9.2 → 7, 10; §9.3 → 9; §9.4 → 3; §10 → each task's tests; §11 → 10, 11, 12; §12 → 13; §13 deviations → 5 (1, 2, 3, 4, 5), 6 (6, 10), 7 (7, 8), 12 (9), 13 (parity text).
- Names used across tasks: `MemberProfilePatch`, `MEMBER_AVATAR_UNSET`, `MEMBER_BANNER_UNSET`, `MEMBER_BIO_MAX`, `FEATURE_PER_GUILD_PROFILES`, `update_own_member_profile`, `ProfileScope`, `AssetMode`, `AssetChoice`, `CommunityDraft`, `CommunityEdit`, `CommunityLoad`, `CommunityField`, `CommunityFieldErrors`, `CommunityRights`, `UpdateOwnMemberProfile`, `OwnMemberProfileSaved`, `OpenCommunityProfile`, `SelectScope`, `RetryCommunity`, `per_guild_profiles`, `scope_row`, `ScopeRow`, `ScopeChoice`, `CommunityPage`, `CommunityForm`, `radio_options`, `RadioOption`, `ChoicePicture`, `COMMUNITY_PROFILE_SCREENS`.
- The spec's "the store's call passes the guilds and the permission answer" is Decision 7; its "the `Outcome` that edits a field carries the scope's action" is Decision 9.
- Open for the main session, not for an agent: creating the task issues and the integration branch, drawing the goldens, and telling Charles that whether his instance grants per-community profiles is seen at item 1 of his checklist (spec §14).
