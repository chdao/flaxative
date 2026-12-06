# Fluxer Native Server Administration Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** What an owner, administrator or moderator of a community does most often, from the native client and with the original's look and strings: edit, delete, duplicate and reorder channels and categories; permission overrides; roles and their hierarchy; member moderation (nickname, roles, timeout, kick, ban); community settings (Overview, Moderation, Invites, Bans); the members page; delete community and transfer ownership behind the identity check. Sub-project 9 of the program (spec §17 Q1); sub-project 10 (spec §16) takes the rest of the inventory.

**Architecture:** As Daily use. `fluxer-core` decides everything in pure reducers and selectors in one new module, `admin` (`perms`, `perm_spec`, `form`, `guild`, `roles`, `members`, `bans`, `invites`, `channel`, `overwrites`, `reorder`, `sudo`), plus new rows in `menus`. `fluxer-proto` gains the types and server-shaped fixtures, `fluxer-api` the endpoints and the sudo header, `fluxer-ui` the shared full-screen settings shell (`screens/entity_settings/`), the members page, the moderation modals and two widgets (`widgets::reorder`, `widgets::color_field`), `apps/fluxer` executes it all in `admin_rt.rs`. `fluxer-gateway` does not change.

**Tech Stack:** as Daily use; no new crate, no new dependency expected. A task that finds it needs one stops and asks.

**Spec:** `docs/superpowers/specs/2026-11-15-fluxer-native-serveradmin-design.md` (cited as *spec §n*). It names the original's file for every item. **The original is `~/src/fluxer-soundboard` (branch `main`, ba98441b4)** — not `~/src/fluxer`, which is on a stale branch (spec, "Which checkout"); read it for exact values and strings, never modify it. Path prefixes as in the spec (`app/`, `feat/`, `AM/`, `GT/`, `CT/`, `DLG/`, `api/`, `S/`, `C/`).

**Builds on #663** (create channel and category, treated as merged): its `POST /guilds/{id}/channels` API method, proto request type, `ApiRequest`, name normalisation and modals are reused, never duplicated. A task that needs one of them reads the merged code for the real names; the names below marked *(#663)* are placeholders for whatever it called them.

## Global Constraints

- Everything in the Foundation, Voice, Screen share, Text chat and Daily use plans' Global Constraints still applies (toolchain, crate rules of `CLAUDE.md`, attribution lines, no tokens, server data never panics the client, `fluxer-ui` has no I/O path but the sanctioned ones).
- Integration branch is `serveradmin` (cut from `origin/textchat` once #663 is merged there). Task branches `serveradmin-N-<slug>`, worktrees `~/src/fluxer-native-wt/sa-N`, review worktrees `~/src/fluxer-native-wt/sa-review-N`, target dir `~/src/fluxer-native-target/<worktree basename>`, `CARGO_BUILD_JOBS=4`. PRs target `serveradmin`; only Charles (or the orchestrator acting for him) merges. `N` keeps its letter (`serveradmin-9a-ports`).
- Issues: label `task`, milestone `Server administration`, title `Server admin N: <name>`. Commits `Refs #<issue>`, PR title `Server admin N: <name> (#<issue>)`, body `Closes #<issue>` plus a `Closes #…` line for every existing issue listed under the task's **Closes**.
- **Dependencies are explicit.** Each task has a `Depends on:` line listing the tasks of this plan whose merged code it needs; a task may start when all of them are merged into `serveradmin`.
- **At most three tasks are built at once** (the waves below). A wave starts when the previous wave is merged.
- **File ownership.** Two tasks of the same wave never modify the same file, except the registration files: `crates/*/src/lib.rs`, `crates/*/README.md`, `crates/fluxer-proto/src/models/mod.rs`, `crates/fluxer-proto/src/gateway/events.rs` (a variant and its dispatch name), `crates/fluxer-proto/tests/spec_contract.rs`, `crates/fluxer-core/src/admin/mod.rs`, `crates/fluxer-ui/src/theme/icons.rs`, `crates/fluxer-ui/src/screens/{mod.rs,main/mod.rs,main/modals/mod.rs,entity_settings/mod.rs}`, `crates/fluxer-ui/tests/screenshots.rs`, `apps/fluxer/src/runtime.rs` (one routing arm). They take short additions only. A task that finds it must change a file another unmerged task owns stops and asks the orchestrator.
- **One crate per task**, as `CLAUDE.md`; the tasks that must touch two say so and why (9a, 9b, 18, 20).
- **Fixtures shaped like the server.** Every new request, answer and event gets a fixture copied from the schema file the spec cites and checked against `crates/fluxer-proto/spec/openapi.json` (field names, optional versus nullable, decimal-string permissions). The fixture's commit message names the server file. A fixture invented from the Discord API is a review blocker.
- **Reuse before adding.** Extended, never duplicated: `ApiRequest::{EditChannel, DeleteChannel, UpdateMemberVoice, CreateChannelInvite, FetchChannelInvites}`, #663's create request and normalisation, `chat::Confirm` + `UserAction::CloseConfirm` and the generic confirm modal (`screens/main/message_actions/confirm.rs`), `invites::invite_modal`, `chat::dms::check_group_icon` and the icon crop of Daily use 37a, `fluxer_api::voice::rtc_regions`, `MenuModel`/`MenuItem`, the user-settings navigation and row widgets, `Guilds::{guild_permissions, permissions_in}`.
- **Strings are the original's**, copied from the fork's English source (`msg\`…\`` and `<Trans>`); the spec quotes some. Where the spec does not quote a string, the task reads the component the spec names and records the strings in its PR.
- **Gating.** Nothing administrative is shown without the permission (spec §7); what sub-project 10 builds is omitted, not disabled, and has a `later (10)` row in `docs/parity/serveradmin.md`. Every decision about roles and hierarchy goes through `admin::perms`; no other module compares role positions.
- **Optimistic changes revert.** Every write that shows its result before the answer keeps the server's last word and returns to it on failure, with the original's message. The store changes membership, roles, channels and bans from **gateway events**, not from REST answers alone.
- **Secrets.** The identity-check password and code are never stored in `App`, persisted, logged or recorded; the sudo token lives only in the runtime's memory (spec §12). A test asserts each.
- **Screenshots.** Every golden is a test in `crates/fluxer-ui/tests/screenshots.rs`, rendered on lavapipe, its image in `fixtures/golden/`, its reference in `docs/screenshots/<screen-with-dashes>.png`; Task 34 lists them in `crates/fluxer-ui/tests/screenshot_suite.rs`. Renderer tests stay `#![cfg(not(windows))]` (#93).
- No test needs a display, credentials, the live instance or a second machine. **Never contact the live server**; `--record` output keeps no token and no verification field.
- Local gate before pushing: `FLUXER_SCREENSHOT_TESTS=1 cargo xtask ci`.

## Review Focus

1. Hierarchy is the original's (spec §3.4, §3.5): owner unrestricted, nobody manages the owner or themselves, higher position wins, equal positions by lower id, @everyone never locked; a non-owner cannot grant what they lack nor remove their own permission — table tests in Task 9b and 10; no role-position comparison outside `admin::perms`.
2. Writes never clobber: the guild PATCH carries only changed fields; `features` is always the guild's whole current list with exactly one name added or removed; the overrides PATCH carries the whole array with a 0/0 @everyone left out; a role reorder leaves out @everyone and locked roles — Tasks 11, 12, 17.
3. Unsaved changes: nothing is sent before "Save changes"; "Reset" restores; leaving while dirty flashes and stays; a gateway update re-syncs a clean form and never overwrites a dirty one — Task 11's proptest and Task 7.
4. Reorder: one-element request exactly as the original builds it, optimistic order dropped on the event or on failure, a reorder made elsewhere (`CHANNEL_UPDATE_BULK`, `GUILD_ROLE_UPDATE_BULK`) applied — Tasks 2, 9b, 18.
5. Menus contain exactly the rows of spec §3.1 marked In, in the original's positions, with their conditions; nothing shown to a member without the permission — table tests in Task 20.
6. Identity check: the request is replayed unchanged plus the verification fields; password and code never reach the store, the settings file, the log or a recording; at most two re-prompts — Tasks 4, 19, 22.
7. Server data never panics: unknown feature names, verification levels, overwrite types, ban and member-search answers — proptests in Tasks 1–3.

## Dependency graph and waves

```text
Task  ← depends on (direct)            Task  ← depends on (direct)
1     ← —                              18    ← 9b
2     ← —                              19    ← 11
3     ← —                              20    ← 13, 16, 19
4     ← 1, 3                           21a   ← 1, 2, 3
5     ← 2, 3                           21b   ← 21a
6     ← —                              22    ← 4, 5, 9a, 21b
7     ← —                              23    ← 7, 8, 11
8     ← —                              24    ← 14, 23
9a    ← 1, 2, 3                        25    ← 6, 8, 12, 23
9b    ← 9a                             26    ← 10, 25
10    ← 9b                             27    ← 8, 13, 20
11    ← 9b                             28    ← 15, 27
12    ← 10, 11                         29    ← 7, 8, 16, 20
13    ← 9b                             30    ← 14, 29
14    ← 11                             31    ← 17, 26, 29
15    ← 13                             32    ← 6, 18
16    ← 11                             33    ← 19, 23, 27
17    ← 10, 16                         34    ← 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33
                                       35    ← 22, 34
```

The graph has no cycle: the waves below are a topological order of it (every task's dependencies are in earlier waves). 37 tasks (1–35, with 9a/9b and 21a/21b).

Suggested order, at most three building at once:

| Wave | Tasks | What lands |
|---|---|---|
| 1 | 1, 2, 3 | protocol types and fixtures |
| 2 | 6, 7, 9a | the reorder widget (the plan's main unknown, early), the settings shell, the core ports |
| 3 | 4, 5, 21a | API methods, devserver scenario |
| 4 | 8, 9b, 21b | form widgets, hierarchy rules, devserver endpoints |
| 5 | 10, 11, 13 | permission specs, forms and community settings, member actions |
| 6 | 12, 16, 18 | roles, channel settings, reorder |
| 7 | 14, 15, 19 | bans and invites, members page, identity check with delete and transfer |
| 8 | 17, 20, 22 | overrides, menus, runtime |
| 9 | 23, 27, 29 | community settings screen, moderation modals and menus, channel settings screen |
| 10 | 24, 25, 32 | Moderation / Invites / Bans tabs, Roles tab, sidebar drag |
| 11 | 26, 28, 30 | role permissions, members page, voice overview and channel invites |
| 12 | 31, 33 | channel Permissions tab, identity-check / delete / transfer modals |
| 13 | 34 | parity list and screenshot suite |
| 14 | 35 | acceptance |

If Task 6's spike fails (spec §17 Q6), the orchestrator asks Charles; the fallback keeps Tasks 18 and 12 unchanged (the core move operations) and replaces the drag in Tasks 25 and 32 by menu rows.

Existing issues closed by this plan: **#640** (13, 20, 27; closed by 27).

---

## Phase 0 — Protocol, API, primitives

### Task 1: `fluxer-proto` community settings and roles

**Closes:** —
**Depends on:** —

**Files:**
- Create: `crates/fluxer-proto/src/models/guild_admin.rs`, fixtures `fixtures/rest/{guild_update_request.json,guild_response_admin.json,role_create.json,role_update.json,role_positions.json,transfer_ownership.json,guild_delete_sudo.json}`, `fixtures/gateway/{guild_update_admin.json,guild_role_update_bulk.json}`
- Modify: `crates/fluxer-proto/src/models/{guild.rs,mod.rs}`, `crates/fluxer-proto/src/gateway/events.rs`, `crates/fluxer-proto/src/enums.rs`, `crates/fluxer-proto/tests/spec_contract.rs`, README
- Test: `crates/fluxer-proto/tests/guild_admin.rs`

**Interfaces:**
- Produces: `Guild` gains `afk_channel_id: Option<Snowflake>`, `afk_timeout: Option<u32>`, `system_channel_flags: SystemChannelFlags` (bitflags, `SUPPRESS_JOIN_NOTIFICATIONS = 1 << 0`, unknown bits kept), `default_message_notifications: MessageNotifications` (the existing enum), `verification_level: VerificationLevel::{None, Low, Medium, High, Unknown(u8)}`, `mfa_level: MfaLevel::{None, Elevated, Unknown(u8)}`, `explicit_content_filter: ExplicitContentFilter::{Disabled, MembersWithoutRoles, AllMembers, Unknown(u8)}`, `splash: Option<String>` — all defaulted when absent (`S/guild/GuildResponseSchemas.ts`, `C/GuildConstants.ts`); `guild_features::{INVITES_DISABLED, TEXT_CHANNEL_FLEXIBLE_NAMES, DETACHED_BANNER, HIDE_OWNER_CROWN, BANNER, ANIMATED_ICON, ANIMATED_BANNER, DISCOVERABLE, AUDIO_BITRATE_128, …}` string constants and `TOGGLEABLE: [&str; 7]` (`api/guild/services/data/GuildOperationsService.ts`).
- `GuildUpdateRequest` (only set fields are serialised; `icon`, `banner`, `system_channel_id`, `afk_channel_id` as `Option<Option<_>>`; `features: Option<Vec<String>>`; `#[serde(flatten)] sudo: SudoVerification`); `SudoVerification { password: Option<Secret>, mfa_method: Option<MfaMethod::{Totp}>, mfa_code: Option<Secret> }` (skipped when empty; `Secret` is a string newtype whose `Debug` prints `…`; the other methods' fields are sub-project 10's), `GuildDeleteRequest { #[serde(flatten)] sudo }`, `TransferOwnershipRequest { new_owner_id, #[serde(flatten)] sudo }` — all in `guild_admin.rs`, so that Tasks 2 and 3 need nothing of this task.
- `RoleCreateRequest { name, color: Option<u32>, permissions: Option<Permissions>, icon_source_role_id: Option<Snowflake> }`, `RoleUpdateRequest { name, color, permissions, hoist, mentionable }` (all `Option`, only set fields), `RolePosition { id, position }` (`S/guild/GuildRoleSchemas.ts`); `GatewayEvent::GuildRoleUpdateBulk { guild_id, roles: Vec<Role> }` (listed by name only today, `gateway/events.rs`).
- Shapes from `S/guild/GuildRequestSchemas.ts`, `S/auth/AuthSchemas.ts` (`SudoVerificationSchema`).

- [ ] **Step 1: Write failing tests**: `guild_admin_fields_parse_and_default`, `unknown_levels_kept`, `system_channel_flags_keep_unknown_bits`, `guild_update_serialises_only_set_fields`, `guild_update_null_icon_and_absent_icon_differ`, `features_sent_whole`, `sudo_fields_flatten_and_skip_when_empty`, `secret_debug_prints_no_value`, `transfer_and_delete_bodies_with_and_without_sudo`, `role_create_minimal_body`, `role_update_only_set_fields_permissions_decimal_string`, `role_positions_body_is_array`, `guild_role_update_bulk_parses`, proptest `arbitrary_guild_json_never_panics`, `spec_contract_guild_admin_types`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(proto): community settings and roles`.

### Task 2: `fluxer-proto` channel administration

**Closes:** —
**Depends on:** —

**Files:**
- Create: `crates/fluxer-proto/src/models/channel_admin.rs`, fixtures `fixtures/rest/{channel_update_text.json,channel_update_voice.json,channel_update_overwrites.json,channel_positions.json,follower_stats.json}`, `fixtures/gateway/channel_update_bulk.json`
- Modify: `crates/fluxer-proto/src/models/{channel.rs,mod.rs}`, `crates/fluxer-proto/src/gateway/events.rs`, `crates/fluxer-proto/tests/spec_contract.rs`, README
- Test: `crates/fluxer-proto/tests/channel_admin.rs`

**Interfaces:**
- Produces: `Channel` gains `rtc_region: Option<String>`, `voice_connection_limit: Option<u16>`, and `url` if #663 did not add it; `ChannelUpdateRequest { name, topic: Option<Option<String>>, rate_limit_per_user, r#type: Option<ChannelType>, url, bitrate, user_limit, voice_connection_limit, rtc_region: Option<Option<String>>, permission_overwrites: Option<Vec<PermissionOverwrite>> }` (only set fields; `S/channel/ChannelRequestSchemas.ts`; the existing `EditChannelRequest` stays the group-DM body); `ChannelPosition { id, position: Option<i32>, parent_id: Option<Option<Snowflake>>, preceding_sibling_id: Option<Option<Snowflake>>, lock_permissions: Option<bool> }`; `FollowerStats` (the answer of `GET /channels/{id}/follower-stats`, shape from the controller); `PermissionOverwrite` checked to serialise `{id, type: 0|1, allow, deny}` with decimal strings and an `OverwriteType::Unknown` fallback; `GatewayEvent::ChannelUpdateBulk { channels: Vec<Channel> }` (`api/guild/controllers/GuildChannelController.ts`).

- [ ] **Step 1: Write failing tests**: `channel_update_only_set_fields`, `topic_null_clears_and_absent_keeps`, `rtc_region_null_is_automatic`, `overwrites_array_decimal_strings`, `unknown_overwrite_type_kept`, `positions_body_one_element_as_the_original` (the body `GuildCommands.moveChannel` builds), `parent_null_versus_absent`, `channel_update_bulk_parses`, `voice_fields_parse`, `follower_stats_parse`, proptest `arbitrary_channel_json_never_panics`, `spec_contract_channel_admin_types`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(proto): channel administration`.

### Task 3: `fluxer-proto` members, bans, member search, invite events, error codes

**Closes:** —
**Depends on:** —

**Files:**
- Create: `crates/fluxer-proto/src/models/moderation.rs`, fixtures `fixtures/rest/{member_update_nick.json,member_update_timeout.json,ban_create.json,bans.json,member_search_request.json,member_search_response.json,member_search_indexing.json,error_sudo_required.json,error_sudo_invalid.json}`, `fixtures/gateway/{guild_ban_add.json,guild_ban_remove.json,invite_create.json,invite_delete.json}`
- Modify: `crates/fluxer-proto/src/models/mod.rs`, `crates/fluxer-proto/src/gateway/events.rs`, `crates/fluxer-proto/src/errors.rs`, `crates/fluxer-proto/tests/spec_contract.rs`, README
- Test: `crates/fluxer-proto/tests/moderation.rs`

**Interfaces:**
- Produces: `MemberUpdateRequest { nick: Option<Option<String>>, roles: Option<Vec<Snowflake>>, communication_disabled_until: Option<Option<Timestamp>>, timeout_reason: Option<String> }` (the voice fields stay in `MemberVoicePatch`; `S/guild/GuildRequestSchemas.ts`); `BanCreateRequest { delete_message_seconds: u32, reason: Option<String>, ban_duration_seconds: u64 }`; `GuildBan { user: UserPartial, reason: Option<String>, moderator_id: Snowflake, banned_at: Timestamp, expires_at: Option<Timestamp> }`; `MemberSearchRequest { query, limit, offset, role_ids, joined_at_gte, joined_at_lte, sort_by: MemberSort, sort_order: SortOrder }` (only set fields), `MemberSearchResponse { guild_id, members: Vec<MemberSearchResult>, page_result_count, total_result_count, indexing }`, `MemberSearchResult` (as `S/guild/GuildMemberSearchSchemas.ts`: the member, the user's creation, the join source and invite code when present; unknown join sources kept); `GatewayEvent::{GuildBanAdd { guild_id, user }, GuildBanRemove { guild_id, user }, InviteCreate(InviteMetadata), InviteDelete { code, channel_id, guild_id }}` (`api/guild/services/GuildModerationService.ts`, `api/invite/InviteService.ts`).
- Error codes as typed constants (`C/ApiErrorCodes.ts`, `C/ValidationErrorCodes.ts`): `SUDO_SECOND_FACTOR_REQUIRED`, `TWO_FACTOR_REQUIRED`, `MISSING_PERMISSIONS`, `RESOURCE_LOCKED`, `MAX_GUILD_ROLES`, `MAX_GUILD_CHANNELS`, `MAX_CATEGORY_CHANNELS`, `USER_IS_NOT_BANNED`, `GUILD_FEATURE_NOT_TOGGLEABLE`, `CANNOT_REORDER_EVERYONE_ROLE`, `TIMEOUT_CANNOT_EXCEED_365_DAYS`, `MUST_ENABLE_2FA_BEFORE_REQUIRING_FOR_MODS`, `UNKNOWN_ROLE`, `UNKNOWN_MEMBER`, `INVALID_FORM_BODY` with `ApiError::field_errors() -> Vec<(path, message)>` if not already there (the identity check reads the error path, `feat/platform/transport/RestTransport.ts` `isSudoVerificationFailure`).

- [ ] **Step 1: Write failing tests**: `member_update_nick_null_clears`, `timeout_and_remove_timeout_bodies`, `ban_body_as_the_original`, `bans_parse_with_and_without_expiry`, `member_search_request_only_set_fields`, `member_search_response_and_indexing`, `unknown_join_source_kept`, `ban_and_invite_events_parse`, `error_codes_match_server`, `invalid_form_body_field_paths`, proptests `arbitrary_ban_json_never_panics`, `arbitrary_member_search_json_never_panics`, `spec_contract_moderation_types`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(proto): members, bans, member search, invite events`.

### Task 4: `fluxer-api` community, roles and the sudo header

**Closes:** —
**Depends on:** 1, 3

**Files:**
- Create: `crates/fluxer-api/src/roles.rs`
- Modify: `crates/fluxer-api/src/{guilds.rs,client.rs,lib.rs}`, README
- Test: `crates/fluxer-api/tests/{guild_admin.rs,roles.rs,sudo.rs}`

**Interfaces:**
- Consumes: Task 1 and 3 types.
- Produces: `update_guild(guild, &GuildUpdateRequest) -> Guild` (`PATCH /guilds/{id}`), `delete_guild(guild, &GuildDeleteRequest)` (`POST /guilds/{id}/delete`), `transfer_ownership(guild, &TransferOwnershipRequest) -> Guild`, `create_role`, `update_role`, `delete_role`, `update_role_positions(guild, &[RolePosition])` (`PATCH /guilds/{id}/roles`, 204).
- The sudo header: `ApiClient` can be given a `SudoToken` (an opaque, non-`Debug`-printing newtype) that it sends as `X-Fluxer-Sudo-Mode-JWT` on the methods marked sudo-capable (the three above), and each of those returns the token the answer carried, if any (`Sudo<T> { value: T, token: Option<SudoToken> }`). The header name is `api/middleware/SudoModeMiddleware.ts`'s. Neither the token nor a verification field is ever written to a log line or an error's `Display`.

- [ ] **Step 1: Write failing tests** (wiremock): `update_guild_patch_body_and_answer`, `delete_guild_is_post_delete`, `transfer_ownership_body`, `role_crud_paths_and_bodies`, `role_positions_204`, `sudo_required_maps_to_typed_error`, `sudo_header_sent_when_token_set_and_only_on_sudo_methods`, `sudo_token_read_from_answer`, `token_and_password_absent_from_debug_and_errors`, `missing_permissions_and_resource_locked_typed`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(api): community settings, roles, sudo header`.

### Task 5: `fluxer-api` channels, members, bans, member search, invites

**Closes:** —
**Depends on:** 2, 3

**Files:**
- Create: `crates/fluxer-api/src/{channels_admin.rs,moderation.rs}`
- Modify: `crates/fluxer-api/src/{invites.rs,lib.rs}`, README
- Test: `crates/fluxer-api/tests/{channels_admin.rs,moderation.rs}`

**Interfaces:**
- Produces: `update_channel(channel, &ChannelUpdateRequest) -> Channel`, `update_channel_positions(guild, &[ChannelPosition])` (204), `follower_stats(channel)`; `update_member(guild, user, &MemberUpdateRequest) -> GuildMember`, `update_own_member(guild, &MemberUpdateRequest)` (`…/members/@me`), `add_member_role`, `remove_member_role` (`PUT`/`DELETE …/members/{u}/roles/{r}`, 204), `kick_member` (`DELETE …/members/{u}`), `ban_member(guild, user, &BanCreateRequest)`, `list_bans`, `unban_member`, `search_members(guild, &MemberSearchRequest)` (`POST /guilds/{id}/members-search`), `list_guild_invites(guild) -> Vec<InviteMetadata>`, `delete_invite(code)`. Guild-channel deletion reuses the existing `DELETE /channels/{id}` method.

- [ ] **Step 1: Write failing tests** (wiremock): one per method for method, path, body and answer; `own_member_goes_to_me`, `kick_and_unban_204`, `member_search_post_body`, `user_is_not_banned_error`, `timeout_too_long_error`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(api): channel administration and moderation`.

### Task 6: `widgets::reorder` — drag a row of a list (spike, then the widget)

**Closes:** —
**Depends on:** —

The client has no drag and drop inside the window (only file drops and the PiP card); this is the plan's main unknown, so it lands first and alone in its crate.

**Files:**
- Create: `crates/fluxer-ui/src/widgets/reorder.rs`, `crates/fluxer-ui/tests/reorder.rs`
- Modify: `crates/fluxer-ui/src/widgets/mod.rs`, `crates/fluxer-ui/tests/screenshots.rs`, README

**Interfaces:**
- Produces: `reorder::list(rows: Vec<Row<'a, Id, M>>, on_drop: impl Fn(Drop<Id>) -> M) -> Element<'a, M>` where `Row { id, content, draggable: bool, accepts: Accepts::{Gap, Onto, Both, None}, depth }` and `Drop<Id> { dragged, target: DropTarget::{Before(Id), After(Id), Onto(Id), End} }`; the caller decides what a drop means. Behaviour: a press that moves more than 5 px starts the drag (a plain click still reaches the row); a ghost of the row follows the pointer; a 2 px line marks the gap, a highlight a row that accepts `Onto`; rows that do not accept show nothing and refuse the drop; Escape or release outside cancels; the list scrolls when the pointer is within 32 px of its top or bottom. Dimensions and colours from the original's channel drag styles (`app/…/features/app/components/layout/ChannelItem.module.css`, the drop indicator), named in the PR.
- **Step 0 (spike, one day at most):** prove on a throwaway list of 30 rows inside a `scrollable` that an iced custom widget can do the above with the versions pinned in this repo. If not, stop and report to the orchestrator (spec §17 Q6); do not ship a partial widget.

- [ ] **Step 1: Write failing tests** (synthetic pointer events through the headless harness): `click_without_move_is_a_click`, `drag_past_threshold_starts`, `drop_before_after_and_onto`, `non_draggable_row_never_starts`, `refused_target_cancels`, `escape_cancels`, `edge_scroll_while_dragging`; goldens `reorder_dragging_gap`, `reorder_dragging_onto`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(ui): reorder widget`.

### Task 7: The full-screen settings shell and the unsaved-changes bar

**Closes:** —
**Depends on:** —

**Files:**
- Create: `crates/fluxer-ui/src/screens/entity_settings/{mod.rs,shell.rs,bar.rs}`, `crates/fluxer-ui/tests/entity_settings_shell.rs`
- Modify: `crates/fluxer-ui/src/screens/{mod.rs,settings/nav.rs}` (the navigation column made reusable: headings, rows, a danger row at the bottom, a slot above the rows for the Roles tab's own list), `crates/fluxer-ui/tests/screenshots.rs`, README

**Interfaces:**
- Produces: `shell::view(ShellModel, page: Element, bar: Option<BarModel>) -> Element` with `ShellModel { title, nav: Vec<NavGroup>, danger: Option<NavItem>, sidebar_override: Option<Element> }` and `BarModel { text, reset_label, save_label, saving: bool, error: Option<String>, flash: u32 }` — plain UI types, so this task needs no core type; Tasks 23 and 29 fill them from core models. The bar is the original's (`DLG/shared/UnsavedChangesBannerContent.tsx`, `DLG/components/SettingsModalHeader.tsx`): "You have unsaved changes.", "Reset", "Save changes", sliding in from the bottom, shaking and turning to the danger colour when `flash` changes (`feat/user/hooks/useUnsavedChangesFlash.ts`); Escape and the close button emit `Close` (the caller decides whether it closes). Layout and dimensions from `DLG/shared/DesktopEntitySettingsView.tsx` and `SettingsModalLayout.tsx` with their CSS.

- [ ] **Step 1: Write failing tests**: `nav_groups_headings_and_danger_row`, `sidebar_override_replaces_rows`, `bar_absent_when_none`, `bar_buttons_emit_reset_and_save`, `saving_disables_buttons`, `flash_counter_restarts_animation`, `escape_emits_close`; goldens `entity_settings_shell`, `entity_settings_bar`, `entity_settings_bar_error`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(ui): entity settings shell and unsaved-changes bar`.

### Task 8: Form widgets: colour field, tri-state permission buttons, stop slider, multi-line field

**Closes:** —
**Depends on:** —

**Files:**
- Create: `crates/fluxer-ui/src/widgets/{color_field.rs,tri_state.rs,form.rs}`, `crates/fluxer-ui/tests/form_widgets.rs`
- Modify: `crates/fluxer-ui/src/widgets/{mod.rs,slider.rs,text_input.rs}`, `crates/fluxer-ui/src/theme/icons.rs`, `crates/fluxer-ui/tests/screenshots.rs`, README

**Interfaces:**
- Produces: `color_field::view(value: u32, on_change)` — the swatch, the hex field (accepting `#rgb`, `#rrggbb`, `rgb()`, `hsl()` and CSS names as the original's `ColorPickerField`, read from the component `RoleEditor.tsx` imports) and its preset swatches; 0 is "no colour"; `tri_state::view(TriState::{Deny, Neutral, Allow}, disabled: Option<&str>, on_change)` — the three buttons of `DLG/shared/PermissionComponents.tsx` (`PermissionStateButtons`) with the disabled reason as tooltip; `slider::stops(value, &[u32], format, on_change)` — a slider that snaps to given stops (slowmode's 14, bitrate's range); `text_input::multiline(value, max, on_change)` with the `n / max` counter; `form::{section, labelled, switch_row, radio_group, select}` — thin wrappers over the rows the user settings already draw (`screens/settings/mod.rs` `Choice` and its switch rows), moved here so both settings screens share them; a searchable `select` (channel and role pickers, the region list).

- [ ] **Step 1: Write failing tests**: `hex_and_css_colour_parsing_table`, `invalid_colour_keeps_last_value`, `tri_state_click_cycles_to_the_clicked_state`, `disabled_tri_state_emits_nothing_and_has_tooltip`, `stop_slider_snaps`, `multiline_counter_and_max`, `select_filters_by_query`, `user_settings_rows_unchanged` (the existing settings goldens still pass); goldens `color_field`, `tri_state_buttons`, `stop_slider`, `form_rows`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(ui): form widgets for administration`.

---

## Phase 1 — Core

### Task 9a: `fluxer-core` administration ports: actions, requests, confirms, state skeleton

**Closes:** —
**Depends on:** 1, 2, 3

Lands every enum variant and type the later core tasks fill, so that after it no task edits `event.rs` or `effect.rs` except to fill a stub. Touches two crates (the runtime must answer the new requests): serialised, nothing else of this plan is in `apps/fluxer` until Task 22.

**Files:**
- Create: `crates/fluxer-core/src/admin/{mod.rs,perms.rs,perm_spec.rs,form.rs,guild.rs,roles.rs,members.rs,bans.rs,invites.rs,channel.rs,overwrites.rs,reorder.rs,sudo.rs}` (each with its state type, `Default`, a stub reducer wired into `App::apply`, stub selectors returning empty models)
- Modify: `crates/fluxer-core/src/{event.rs,effect.rs,app.rs,lib.rs}`, `crates/fluxer-core/src/chat/actions.rs` (new `Confirm` variants), `crates/fluxer-ui/src/screens/main/message_actions/confirm.rs` (the exhaustive `match` draws nothing for the new variants until Task 27), `apps/fluxer/src/runtime.rs` (each new `ApiRequest` answers 501 `CLIENT_NOT_WIRED` until Task 22), README
- Test: `crates/fluxer-core/tests/admin_ports.rs`

**Interfaces:**
- Produces: `UserAction::Admin(AdminAction)` with `AdminAction::{OpenGuildSettings { guild_id, tab }, OpenChannelSettings { channel_id, tab }, SelectTab(..), CloseSettings, Form(FormAction::{Edit(FieldEdit), Reset, Save}), Role(RoleAction::{Create, Select, Edit(RoleEdit), TogglePermission, ClearPermissions, Move(RoleMove), Duplicate, Delete { confirmed }, Search}), Member(MemberAction::{OpenNickname, SetNickname, ToggleRole, OpenTimeout, Timeout { duration, reason }, RemoveTimeout { confirmed }, Kick { confirmed }, OpenBan, Ban(BanForm), OpenTransfer, Transfer { confirmed }}), Bans(BanListAction::{Search, Details, Revoke { confirmed }}), Invites(InviteListAction::{Revoke { confirmed }, SetPaused { paused, confirmed }}), MembersPage(MembersPageAction), Channel(ChannelAdminAction::{Delete { confirmed }, OpenDuplicate, Duplicate { name }, SetAnnouncement { on, confirmed }}), Overwrite(OverwriteAction::{Select, Add(OverwriteTarget), Set { permission, state }, SetAll(state), Remove, SyncWithCategory, Search, SearchTargets}), MoveChannel(ChannelMove), DeleteGuild { confirmed }, Sudo(SudoAction::{Submit(SudoAnswer), Cancel}), CloseModal, DismissError}`. `SudoAnswer` carries the secret in a type whose `Debug` prints `…` and which is not `Serialize`.
- `ApiRequest`/`ApiResult` pairs for every method of Tasks 4 and 5 (`UpdateGuild`, `DeleteGuild`, `TransferOwnership`, `CreateRole`, `UpdateRole`, `DeleteRole`, `UpdateRolePositions`, `UpdateChannel`, `UpdateChannelPositions`, `FetchFollowerStats`, `UpdateMember`, `UpdateOwnMember`, `AddMemberRole`, `RemoveMemberRole`, `KickMember`, `BanMember`, `FetchBans`, `UnbanMember`, `SearchMembers`, `FetchGuildInvites`, `DeleteInvite`, `FetchRtcRegions` if no request exists for it yet); the three sudo-capable ones carry `sudo: Option<SudoAnswer>`; `CoreEvent::SudoToken { valid_until }` (the runtime tells the store it holds a token; the store never sees it). Existing `EditChannel`, `DeleteChannel` and #663's create request are kept unchanged.
- `chat::Confirm` gains `DeleteChannel { channel_id }`, `DeleteRole { guild_id, role_id }`, `KickMember { guild_id, user_id }`, `RemoveTimeout { .. }`, `RevokeBan { .. }`, `RevokeInvite { code }`, `PauseInvites { guild_id, paused }`, `AnnouncementOff { channel_id, followers }`, `DeleteGuild { guild_id }`, `TransferOwnership { guild_id, user_id }` — the one store confirm, closed by `CloseConfirm`.
- `app.admin: Admin` as spec §6.1, all `None`/empty; `MenuItemId` gains the new row ids (kebab-case, as the existing ones).

- [ ] **Step 1: Write failing tests**: `state_defaults`, `stubs_emit_nothing`, `new_confirm_variants_close_with_close_confirm`, `sudo_answer_debug_hides_the_secret`, `logout_resets_admin_state`, `existing_tests_untouched` (run the whole suite).
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): administration ports`.

### Task 9b: `fluxer-core` hierarchy, tabs, moderation capabilities; bulk events in the store

**Closes:** —
**Depends on:** 9a

Touches the store's guild and channel reducers as well as `admin::perms` (same crate).

**Files:**
- Modify: `crates/fluxer-core/src/admin/perms.rs`, `crates/fluxer-core/src/{guilds.rs,channels.rs}` (apply `GUILD_ROLE_UPDATE_BULK`, `CHANNEL_UPDATE_BULK`, the new guild fields from `GUILD_UPDATE`; expose what `perms` needs)
- Test: `crates/fluxer-core/tests/admin_perms.rs`

**Interfaces:**
- Produces, exactly as spec §3.4 and §3.5 (`feat/permissions/utils/PermissionUtils.ts`, `feat/permissions/hooks/useRoleHierarchy.ts`, `feat/guild/utils/GuildModerationCapabilityUtils.ts`, `GT/GuildRolesTab.tsx`): `perms::highest_role(app, guild, user) -> Option<&Role>`, `is_role_higher(a, b)` (position, then lower id), `can_manage_role(app, guild, role)`, `can_manage_target(app, guild, user)`, `is_role_locked(app, guild, role)`, `moderation_caps(app, guild, user) -> ModerationCaps { nickname, roles, timeout: TimeoutCap::{No, Timeout, Remove}, kick, ban, transfer }`, `settings_tabs(app, guild) -> Vec<GuildTab>` (Overview, Roles, Moderation, Invites, Bans — and `Members` as a link row — by spec §3.2's gates, in its order and groups), `can_delete_guild`, `channel_tabs(app, channel) -> Vec<ChannelTab>` (by type and permission), `can_manage_channels(app, guild)`, `threads_active(app, guild)` (the same test Text chat uses; `feat/threads/state/ThreadGuilds.ts`).
- The store applies `GUILD_ROLE_UPDATE_BULK` (replace each listed role) and `CHANNEL_UPDATE_BULK` (replace each listed channel) — a reorder made in another client is visible without a restart.

- [ ] **Step 1: Write failing tests**: table `role_hierarchy` (owner, administrator, moderator, member × role above, equal position with lower and with higher id, below, @everyone), table `target_hierarchy` (self, owner, bot, higher, equal, lower, administrator, target not cached), table `moderation_caps_by_permission`, table `settings_tabs_by_permission` (each single permission, none, owner), `channel_tabs_by_type_and_permission`, `timed_out_user_cannot_change_own_nickname`, `role_bulk_event_reorders_roles`, `channel_bulk_event_moves_channels`, `guild_update_carries_new_fields`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): role hierarchy, settings tabs, bulk events`.

### Task 10: `fluxer-core` permission lists and disabled reasons

**Closes:** —
**Depends on:** 9b

**Files:**
- Modify: `crates/fluxer-core/src/admin/perm_spec.rs`
- Test: `crates/fluxer-core/tests/admin_perm_spec.rs`

**Interfaces:**
- Produces: `perm_spec::guild(app, guild) -> Vec<PermissionGroup { title, permissions: Vec<PermissionRow { permission: Permissions, title, description }> }>` — the five groups of spec §3.4 in order, the thread bits only when `threads_active`; `perm_spec::channel(app, channel) -> Vec<PermissionGroup>` per channel type as spec §3.7 (forum and media: the two common groups only, until sub-project 10); titles and descriptions copied from `feat/permissions/utils/PermissionLabelDescriptors.ts` (every string in one table in this file, with the fork line in a comment); `perm_spec::search(groups, query)` (match on title and description, best first, as the original's `match-sorter` call — record its options in the PR); `perm_spec::role_switch(app, guild, role, permission) -> SwitchState { on, disabled: Option<DisabledReason> }` and `perm_spec::overwrite_switch(app, channel, overwrite, permission) -> (TriState, Option<DisabledReason>)` with `DisabledReason::{NeedManageRoles, RoleAtOrAboveYours, CannotGrantWhatYouLack, WouldRemoveYourOwn}` and the original's text for each (`getPermissionDisabledReason`, `wouldRemoveOwnPermission`); `perm_spec::mask_for_save(app, guild, permissions)` (thread bits masked when threads are inactive).

- [ ] **Step 1: Write failing tests**: `guild_groups_and_order`, `thread_bits_only_when_active`, table `channel_groups_by_type` (text, announcement, link, voice, category, forum, media), `every_row_has_title_and_description`, `search_ranks_title_before_description`, table `role_switch_disabled_reasons`, table `overwrite_switch_disabled_reasons`, `owner_is_never_blocked`, `mask_for_save_drops_thread_bits`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): permission lists and disabled reasons`.

### Task 11: `fluxer-core` unsaved-changes forms; community Overview, Moderation and feature switches

**Closes:** —
**Depends on:** 9b

**Files:**
- Modify: `crates/fluxer-core/src/admin/{form.rs,guild.rs,mod.rs}`
- Test: `crates/fluxer-core/tests/{admin_form.rs,admin_guild.rs}`

**Interfaces:**
- Produces: `form::Form<T> { server, draft, saving, error }` with `dirty()`, `reset()`, `begin_save()`, `saved(new_server)`, `failed(message)`, `resync(new_server)` (replaces `server`; replaces `draft` only when clean) and `form::guard(settings) -> Guard::{Allow, Flash}` used by `SelectTab`, `CloseSettings` and the danger rows (spec §3.2, §6.2).
- `OpenGuildSettings` (only for a tab `settings_tabs` allows; else the first allowed; nothing when none), `SelectTab`, `CloseSettings` (guarded); `admin::guild::settings_model(app) -> Option<GuildSettingsModel { title, nav, danger, tab, bar: Option<BarState { saving, error, flash }>, page: GuildPage }>`.
- Overview draft and page model (spec §3.3; `GT/guild_overview_tab/*`, `feat/guild/utils/guild_tabs/GuildOverviewTabUtils.tsx`): name (1–100), icon and banner (picked files checked with the existing icon check against the account's avatar limit and `C/AssetFormatPolicy.ts`; animated only with the feature; banner only with `BANNER`; "Remove"), detached banner (feature switch, shown with `BANNER`), idle channel (voice channels or "No AFK channel") and timeout (60/300/900/1800/3600), system channel (text and announcement channels, or none) and "Hide join messages", default notifications (forced and disabled for a large guild — the store's existing large-guild test), flexible channel names and hide owner crown (feature switches). Moderation draft: verification level (None disabled when `DISCOVERABLE`), content filter (disabled when discoverable), 2FA requirement (owner only; disabled unless the user has 2FA; its save is sudo-capable, Task 19 finishes it).
- Save: one `UpdateGuild` with only the changed fields; a changed feature switch sends the guild's whole `features` with that one name added or removed; images as `FileRef`s the runtime turns into data URIs; the answer or `GUILD_UPDATE` calls `saved`/`resync`; a refusal maps to the original's text (`GUILD_FEATURE_NOT_TOGGLEABLE`, `MISSING_PERMISSIONS`, `MUST_ENABLE_2FA_BEFORE_REQUIRING_FOR_MODS`, validation errors per field).
- `InviteListAction::SetPaused` (the `INVITES_DISABLED` feature through the same writer, with `Confirm::PauseInvites`; `feat/invite/components/DisableInvitesButton.tsx`), shared by the community and channel Invites tabs.
- The settings close by themselves when `settings_tabs` becomes empty or the guild goes away.

- [ ] **Step 1: Write failing tests**: `edit_changes_draft_only`, `save_sends_only_changed_fields`, `feature_switch_sends_whole_list_plus_or_minus_one`, `unknown_features_are_preserved`, `reset_restores`, `gateway_update_resyncs_clean_form`, `gateway_update_keeps_dirty_draft`, `close_tab_switch_and_danger_flash_while_dirty`, `failure_keeps_draft_and_shows_message`, `large_guild_forces_only_mentions`, `discoverable_disables_none_and_filter`, `mfa_switch_owner_only`, `icon_too_large_and_animated_without_feature_refused`, `pause_invites_confirms_then_toggles_feature`, `settings_close_when_permission_lost`, proptest `edits_saves_failures_and_events_converge_when_clean`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): settings forms, community overview and moderation`.

### Task 12: `fluxer-core` roles: list, create, edit, permissions, reorder, duplicate, delete

**Closes:** —
**Depends on:** 10, 11

**Files:**
- Modify: `crates/fluxer-core/src/admin/roles.rs`
- Test: `crates/fluxer-core/tests/admin_roles.rs`

**Interfaces:**
- Produces: `admin::roles::model(app) -> RolesModel { list: Vec<RoleRow { id, name, color, locked, selected, draggable }>, can_create, editor: Option<RoleEditorModel { name, color, hoist, mentionable, is_everyone, locked, groups: Vec<PermissionGroupModel>, search }> }` (roles by position, highest first, @everyone last; `GT/GuildRolesTab.tsx`, `GT/guild_roles_tab/*`); `RoleAction::Create` → `CreateRole { name: "New role" }`, selected when its `GUILD_ROLE_CREATE` arrives (`MAX_GUILD_ROLES` → the original's text); `Edit`, `TogglePermission` (through `perm_spec::role_switch`; a blocked switch changes nothing), `ClearPermissions` into `edits`; `Move(RoleMove { role, target })` into the pending `order` (`GT/RoleMoveOperation.ts`, `GT/RoleReorderStateMachine.ts`: a locked role cannot move and cannot be crossed in a way the server would refuse; @everyone never moves); the bar's save: one `UpdateRole` per changed role with only its changed fields and masked permissions, then `UpdateRolePositions` with the order without @everyone and locked roles (`feat/guild/utils/GuildRoleOrderUtils.ts` `createSubmittableRoleOrderIds`); the form is clean when every answer is in; a failure keeps the remaining edits and shows the message; a locked reorder (423 `GENERAL_ERROR`, `Retry-After: 2`, spec §3.4; not `RESOURCE_LOCKED`) is not sent again: it fails like any other refusal, as in the original.
- `Duplicate` (`AM/RoleContextMenu.tsx`): create "{name} copy" (cut to 100) with `permissions & mine`, then `UpdateRole { hoist, mentionable }`, then the order placing it below the source; `Delete` → `Confirm::DeleteRole` from the editor, immediate from the context menu; not for @everyone or a locked role; `roles::context_menu(app, role) -> MenuModel` ("Copy role ID", "Duplicate role", "Delete role").

- [ ] **Step 1: Write failing tests**: `list_order_and_everyone_last`, `create_selects_on_event`, `max_roles_error_text`, `edits_accumulate_per_role`, `blocked_switch_changes_nothing`, `clear_permissions`, `move_within_manageable_roles`, `locked_role_cannot_move_or_be_crossed`, `save_sends_changed_roles_then_order_without_everyone_and_locked`, `partial_failure_keeps_remaining_edits`, `locked_reorder_is_not_sent_again`, `duplicate_three_requests_in_order`, `delete_confirms_in_editor_not_in_menu`, `everyone_shows_permissions_only`, `role_deleted_elsewhere_drops_its_edits_and_selection`, `bulk_event_while_dragging_keeps_pending_order_valid`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): roles`.

### Task 13: `fluxer-core` member moderation: nickname, roles, timeout, kick, ban

**Closes:** — (refs #640)
**Depends on:** 9b

**Files:**
- Modify: `crates/fluxer-core/src/admin/members.rs`
- Test: `crates/fluxer-core/tests/admin_members.rs`

**Interfaces:**
- Produces: `MemberAction::ToggleRole { guild, user, role }` → `AddMemberRole`/`RemoveMemberRole` at once, the member's roles changed optimistically and reverted on failure (`AM/items/GuildMemberMenuItems.tsx`, `feat/member/commands/GuildMemberCommands.ts`); `members::roles_menu(app, guild, user) -> Vec<RoleCheck { role, name, color, checked, enabled }>` (every role but @everyone, by position; enabled with MANAGE_ROLES and `can_manage_role`).
- Modals as `app.admin.moderation` with their models (`members::modal(app) -> Option<ModerationModalModel>`): nickname (`BaseChangeNicknameModal.tsx`: ≤ 32, empty clears; `UpdateOwnMember` for oneself, `UpdateMember` otherwise), timeout (`TimeoutMemberOptions.ts`: 60 s, 5 min, 10 min, 1 h default, 1 d, 1 w; reason ≤ 512; `communication_disabled_until = now + d` through the store's clock), remove timeout (`Confirm::RemoveTimeout`; `null`), kick (`Confirm::KickMember`, no reason), ban (`BanMemberModal.tsx`: the ten durations with Custom 60–63 072 000 s, the seven history options with 24 h default, reason ≤ 512; `BanMember`). Each closes on its answer; failures map to the original's texts (`MISSING_PERMISSIONS`, `UNKNOWN_MEMBER`, `TIMEOUT_CANNOT_EXCEED_365_DAYS`, `TWO_FACTOR_REQUIRED`, default); the member leaves the store through `GUILD_MEMBER_REMOVE` / `GUILD_BAN_ADD`.
- A target whose member record is not cached: `MemberAction::Open*` first asks for the member (the request the profile popout already uses) and opens when it arrives; `moderation_caps` is `None` until then.

- [ ] **Step 1: Write failing tests**: `toggle_role_puts_and_deletes`, `toggle_role_reverts_on_failure`, `roles_menu_enabled_by_hierarchy`, `nickname_self_goes_to_me`, `empty_nickname_clears`, `timeout_options_and_iso_time`, `remove_timeout_sends_null`, `kick_confirms_and_has_no_reason`, `ban_body_from_form_defaults`, `custom_ban_duration_clamped`, `failure_texts_by_code`, `modal_closes_on_answer_member_removed_by_event`, `uncached_target_is_fetched_first`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): member moderation`.

### Task 14: `fluxer-core` bans and invites lists

**Closes:** —
**Depends on:** 11

**Files:**
- Modify: `crates/fluxer-core/src/admin/{bans.rs,invites.rs}`
- Test: `crates/fluxer-core/tests/admin_bans_invites.rs`

**Interfaces:**
- Produces: opening the Bans tab → `FetchBans`; `bans::model(app) -> BansModel { state: Loading | Failed | Rows(Vec<BanRow { user, tag, reason, expires }>), search, empty_text }` (search over display name, username, tag and reason as `GT/GuildBansTab.tsx`); `Details` → `ModerationModal::BanDetails` (Reason, Banned on, Banned by; `feat/moderation/components/modals/BanDetailsModal.tsx`); `Revoke` → `Confirm::RevokeBan` → `UnbanMember`; `GUILD_BAN_ADD` refetches, `GUILD_BAN_REMOVE` drops the row; `bans::row_menu` ("View details", "Revoke ban"; `AM/BannedUserContextMenu.tsx`).
- Opening a community Invites tab → `FetchGuildInvites`, a channel's → the existing `FetchChannelInvites`; `invites::list_model(app, scope) -> InviteListModel { rows: Vec<InviteRow { inviter, channel, code, uses, max_uses, created, expires: Option<Countdown> }>, date_column: Created | Expires, paused, can_pause, can_create }` (`GT/GuildInvitesTab.tsx`, `CT/ChannelInvitesTab.tsx`, `feat/invite/components/{InviteListItem,InviteDateToggle}.tsx`); copy link (the existing invite URL and clipboard effect), `Revoke` → `Confirm::RevokeInvite` → `DeleteInvite`; `INVITE_CREATE|DELETE` update the open list; the countdown text recomputed from the store's clock on a 1 s `Effect::Schedule` while a tab with expiring invites is open; "Create invite" (channel tab) opens the existing invite modal.

- [ ] **Step 1: Write failing tests**: `bans_fetch_on_open_and_states`, `ban_search_fields`, `ban_details_model`, `revoke_ban_confirms_then_unbans`, `ban_events_update_list`, `guild_and_channel_invite_lists`, `uses_and_expiry_columns`, `date_toggle`, `revoke_invite_confirms`, `invite_events_update_list`, `countdown_ticks_only_while_open`, `create_invite_opens_existing_modal`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): bans and invites lists`.

### Task 15: `fluxer-core` members page

**Closes:** —
**Depends on:** 13

**Files:**
- Modify: `crates/fluxer-core/src/admin/members.rs`, `crates/fluxer-core/src/ui.rs` (the members page as what the main area shows for a guild, in place of a channel), `crates/fluxer-core/src/keynav.rs` (a channel key leaves the page)
- Test: `crates/fluxer-core/tests/admin_members_page.rs`

**Interfaces:**
- Produces: `MembersPageAction::{Open { guild_id }, Query(String), SetRoles(Vec<RoleId>), SetJoined(DateFilter::{Any, PastHour, Past24h, Past7d, Past2w, Past3w, Past4w, Past3m, Custom { from, to }}), Sort(Newest | Oldest), Page(u32), PageSize(12 | 25 | 50 | 100), Close}`; one `SearchMembers` per change (the query 300 ms after the last edit, through `Effect::Schedule`), each with a request id so a late answer is dropped; `indexing: true` → the "indexing" state and a retry in 5 s; `members::page_model(app) -> Option<MembersPageModel { toolbar, columns, rows: Vec<MemberRow { user, name, tag, joined, created, join_method, roles: Vec<RoleChip>, more: usize }>, pages: Vec<PageButton> (≤ 7), total, state }>` as `feat/channel/components/guild_members_page/*` (`GuildMembersPageShared.ts` for the options, `MembersTableView.tsx` for the columns and the join-method texts); the "Members" row of community settings closes the settings and opens the page; the row's menu is `menus::user` with the guild's context; members removed or updated by gateway events change the open page's rows in place.
- Open only with one of the six permissions the server asks (spec §3.5); the page closes when they are lost.

- [ ] **Step 1: Write failing tests**: `open_sends_first_search_with_defaults`, `query_debounced_300ms`, `each_filter_sort_page_change_sends_one_search`, `stale_answer_dropped`, `indexing_retries_after_5s`, `date_filter_bounds`, `page_buttons_window_of_7`, `row_fields_and_join_method_texts`, `member_events_update_rows`, `settings_members_row_opens_page`, `page_closes_without_permission`, `channel_navigation_leaves_page`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): members page`.

### Task 16: `fluxer-core` channel and category settings; delete and duplicate

**Closes:** —
**Depends on:** 11

**Files:**
- Modify: `crates/fluxer-core/src/admin/channel.rs`
- Test: `crates/fluxer-core/tests/admin_channel.rs`

**Interfaces:**
- Produces: `OpenChannelSettings` (a tab `channel_tabs` allows, else the first; nothing when none); `admin::channel::settings_model(app) -> Option<ChannelSettingsModel { title, nav, danger: "Delete channel" | "Delete category", tab, bar, page: ChannelPage }>`; the Overview draft by type (spec §3.6; `CT/ChannelOverviewTab.tsx`, `CT/channel_overview_tab/*`): name (label "Category name" for a category; normalised as #663 does unless the guild has `TEXT_CHANNEL_FLEXIBLE_NAMES`), topic ≤ 1024 (text, voice, announcement), slowmode (the 14 stops), link URL, the announcement switch (text ↔ announcement; turning it off asks `FetchFollowerStats` and `Confirm::AnnouncementOff` with the count), voice: bitrate (8 kbps to `max_bitrate(guild)` = 96, or 128 / 256 / 384 by feature, `C/GuildConstants.ts` `getMaxVoiceChannelBitrate`; sent in bit/s), participant limit 0–99, connection limit 1–100, region (with UPDATE_RTC_REGION; options from the existing regions request, "Automatic" = null; a user with only UPDATE_RTC_REGION gets the region alone). Save: one `UpdateChannel` with only the changed fields; `CHANNEL_UPDATE` re-syncs; refusals mapped to the original's texts.
- `ChannelAdminAction::Delete` → `Confirm::DeleteChannel` (a category's body counts its channels; `feat/channel/utils/ChannelDeleteModalUtils.ts`, `AM/items/CategoryMenuData.tsx`) → the existing `DeleteChannel`; `CHANNEL_DELETE` removes it, closes its settings and, if it was open, selects the guild's first channel (the rule `keynav` already has). `OpenDuplicate` → the duplicate modal state prefilled with the name; `Duplicate { name }` (and the Shift path with the source's name) → #663's create request with the source's type, parent, url, bitrate, user limit, connection limit and overwrites (`feat/channel/components/modals/ChannelDuplicateModal.tsx`); limits (`MAX_GUILD_CHANNELS`, `MAX_CATEGORY_CHANNELS`) → the original's texts.
- The settings close when the channel goes away or `channel_tabs` becomes empty.

- [ ] **Step 1: Write failing tests**: table `overview_fields_by_type` (text, announcement, voice, link, category), `name_normalised_unless_flexible`, `slowmode_stops`, `bitrate_max_by_feature_and_sent_in_bits`, `region_only_user_sees_region_alone`, `announcement_off_fetches_stats_and_confirms`, `save_sends_only_changed_fields`, `channel_update_resyncs_clean_form`, `delete_channel_confirms_then_selects_first_channel`, `delete_category_counts_children`, `duplicate_copies_fields_and_overwrites`, `shift_duplicate_skips_modal`, `limit_error_texts`, `settings_close_when_channel_deleted`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): channel settings, delete, duplicate`.

### Task 17: `fluxer-core` permission overrides

**Closes:** —
**Depends on:** 10, 16

**Files:**
- Modify: `crates/fluxer-core/src/admin/overwrites.rs`
- Test: `crates/fluxer-core/tests/admin_overwrites.rs`

**Interfaces:**
- Produces: `overwrites::model(app) -> OverwritesModel { list: Vec<OverwriteRow { target: Role | Member, name, color, selected }> (roles by position, then members, @everyone last), can_edit, sync: Option<SyncState::{Synced, NotSynced}> (only with a category), editor: Option<OverwriteEditorModel { groups: Vec<TriStateGroup>, set_all_enabled, can_remove, search }>, adding: Option<AddOverrideModel { query, roles, members, searching }> }` (`CT/ChannelPermissionsTab.tsx`, `CT/channel_permissions_tab/*`); `Add(target)` adds a 0/0 override to the draft and selects it; the add list hides targets already present, lists roles by position and members from the cache plus a `SearchMembers` for the typed query (`DLG/shared/{AddOverridePopout.tsx,AddOverrideMemberSearch.ts}`); `Set { permission, state }` through `perm_spec::overwrite_switch` (blocked changes nothing); `SetAll(state)` sets every permission the user may set; `Remove` (not @everyone); the bar's save: one `UpdateChannel { permission_overwrites: whole draft, a 0/0 @everyone left out, thread bits masked when inactive }` (`feat/channel/commands/ChannelCommands.ts` `updatePermissionOverwrites`); `SyncWithCategory` replaces the draft with the category's overrides and saves at once (`SyncWithParentBanner.tsx`); "synced" = the two sets are equal ignoring order; `CHANNEL_UPDATE` re-syncs a clean draft; `overwrites::row_menu` ("Delete role" / "Delete user"; `OverwriteContextMenu.tsx`).
- Opening needs MANAGE_ROLES; editing MANAGE_CHANNELS and MANAGE_ROLES (`can_edit`), else every control is disabled with the original's notice.

- [ ] **Step 1: Write failing tests**: `list_order_roles_members_everyone`, `add_starts_neutral_and_hides_present_targets`, `member_search_merges_cache_and_server`, `tri_state_sets_allow_and_deny_bits_exclusively`, `blocked_switch_changes_nothing`, `set_all_skips_what_the_user_cannot_set`, `remove_not_for_everyone`, `save_sends_whole_array_without_empty_everyone`, `thread_bits_masked_when_inactive`, `synced_is_set_equality`, `sync_with_category_replaces_and_saves`, `view_only_without_manage_channels`, `channel_update_resyncs_clean_draft_only`, `deleted_role_drops_its_override_from_draft`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): permission overrides`.

### Task 18: `fluxer-core` channel reorder

**Closes:** —
**Depends on:** 9b

Touches the sidebar selector as well as `admin::reorder` (same crate).

**Files:**
- Modify: `crates/fluxer-core/src/admin/reorder.rs`, `crates/fluxer-core/src/selectors/sidebar.rs` (the pending move applied to the order; each row's `draggable` and what it accepts)
- Test: `crates/fluxer-core/tests/admin_reorder.rs`

**Interfaces:**
- Produces: `ChannelMove { channel, target: MoveTarget::{Before(ch), After(ch), IntoCategory(cat), NoCategory} }` → `reorder::operation(app, mv) -> Option<ChannelPosition>` exactly as `app/…/layout/utils/ChannelMoveOperation.ts` (`createChannelMoveOperation`): `{id, parent_id, preceding_sibling_id, position, lock_permissions: false}`; a category's parent is always null and it only moves among categories; a text channel dropped among voice channels of a category lands where the original puts it (the original groups text before voice — follow `ChannelReorderStateMachine.ts` and record the rule in the README); a no-op drop sends nothing. `UpdateChannelPositions` with that one element, retried up to 5 times on a transient failure as `feat/guild/commands/GuildCommands.ts` `moveChannel`; `PendingMove` shows the new order at once in `selectors::sidebar` and is dropped on `CHANNEL_UPDATE_BULK`, on the answer's failure (with the original's text) or after 10 s without either; `MAX_CATEGORY_CHANNELS` checked before sending; rows are `draggable` only with MANAGE_CHANNELS and under whatever further conditions `ChannelItem.tsx`'s `canDrag` has (the task reads it — in particular what happens while "Hide muted channels" hides rows — and records the answer in the README).

- [ ] **Step 1: Write failing tests**: table `move_operations` (within a category, to another category, out of any category, onto a category, category among categories, first and last positions) against bodies written from `ChannelMoveOperation.ts`, `category_never_gets_a_parent`, `noop_sends_nothing`, `pending_order_shown_then_dropped_on_bulk_event`, `failure_restores_order_and_shows_text`, `retries_up_to_five`, `category_full_refused_locally`, `not_draggable_without_manage_channels`, proptest `any_sequence_of_drops_yields_a_valid_order`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): channel reorder`.

### Task 19: `fluxer-core` identity check; delete community; transfer ownership

**Closes:** —
**Depends on:** 11

**Files:**
- Modify: `crates/fluxer-core/src/admin/{sudo.rs,guild.rs}`
- Test: `crates/fluxer-core/tests/admin_sudo.rs`

**Interfaces:**
- Produces: the sudo machine of spec §3.9 and §6.2 (`feat/platform/transport/RestTransport.ts`, `feat/auth/state/SudoPrompt.tsx`, `feat/auth/components/modals/SudoVerificationModal.tsx`): an `ApiResult` failing with `SUDO_MODE_REQUIRED` for a sudo-capable request opens `SudoPrompt { request, methods }` where `methods` comes from the account (`Password` when the user has no 2FA, `Totp` when they have an authenticator; neither → the original's "no supported methods" text); `SudoAction::Submit(answer)` re-sends the kept request with the answer attached and nothing kept; an `INVALID_FORM_BODY` naming a verification field shows that field's error and asks again, twice at most, then the action fails; `Cancel` fails it quietly; `CoreEvent::SudoToken { valid_until }` is remembered so the model can say whether a prompt is expected; logout clears everything. `sudo::model(app) -> Option<SudoModel { title, method, error, submitting }>` with the original's strings.
- `DeleteGuild` → `Confirm::DeleteGuild` (the original's plain confirm, "I changed my mind"; `feat/guild/components/modals/GuildDeleteModal.tsx`) → `DeleteGuild` through sudo → `GUILD_DELETE` removes the guild (the existing reducer selects the DMs); guarded by the unsaved-changes flash. `MemberAction::OpenTransfer` / `Transfer` (`feat/guild/components/modals/TransferOwnershipModal.tsx`) → `TransferOwnership` through sudo → the answer and `GUILD_UPDATE` change `owner_id`; the settings re-gate. The Moderation form's `mfa_level` save goes through the same machine (Task 11's `UpdateGuild` is sudo-capable).

- [ ] **Step 1: Write failing tests**: `sudo_required_opens_prompt_with_the_request`, `method_by_account_2fa`, `no_method_text`, `submit_replays_request_with_answer`, `secret_not_in_state_after_submit` (the whole `App` debug-printed and searched), `wrong_password_reprompts_twice_then_fails`, `cancel_fails_quietly`, `token_event_remembered_and_cleared_on_logout`, `non_sudo_request_never_prompts`, `delete_guild_confirm_then_sudo_then_event`, `delete_guild_flashes_when_form_dirty`, `transfer_updates_owner_and_regates_settings`, `mfa_level_save_goes_through_sudo`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): identity check, delete community, transfer ownership`.

### Task 20: `fluxer-core` administration rows in the menus

**Closes:** — (refs #640)
**Depends on:** 13, 16, 19

Touches `fluxer-core` and one file of `fluxer-ui` (the voice participant menu builds its rows there today); serialised with nothing else in that file.

**Files:**
- Modify: `crates/fluxer-core/src/menus/{channel.rs,guild.rs,user.rs,mod.rs}`, `crates/fluxer-ui/src/screens/main/participant_menu.rs` (its moderation rows come from `menus::user`'s builders)
- Test: `crates/fluxer-core/tests/menus_admin.rs`, `crates/fluxer-ui/tests/participant_menu.rs` (extend)

**Interfaces:**
- Produces, each row in the original's group and position (spec §3.1 rows 36, 59–61, 63–68; `AM/items/{ChannelMenuData,CategoryMenuData,GuildMenuData,GuildMemberMenuItems,VoiceParticipantMenuData}.tsx`, `AM/GuildMemberContextMenu.tsx`): channel menu "Edit channel" (MANAGE_CHANNELS, or UPDATE_RTC_REGION on voice; only when `channel_tabs` is not empty), "Duplicate channel" (MANAGE_CHANNELS; the action carries whether Shift was held), "Delete channel" (danger); category menu "Edit category", "Delete category"; guild menu "Community settings ▸" (a submenu, one row per `settings_tabs` entry by its label, the row itself opening the first; absent when empty); user menu in a guild: "Change nickname" (group 2), "Transfer ownership", "Timeout" / "Remove timeout", "Kick member", "Ban member" (group 6, danger where the original's are), "Roles ▸" as checkboxes from `members::roles_menu` when the user has MANAGE_ROLES and the read-only list otherwise (#640); the voice participant menu gains the same nickname, timeout, kick and ban rows; "Copy role ID" stays with Task 12's role menu.
- `docs/parity` is not touched here (Task 34).

- [ ] **Step 1: Write failing tests**: table `channel_menu_admin_rows` (text, voice, category, forum × MANAGE_CHANNELS, UPDATE_RTC_REGION only, none), table `guild_menu_settings_submenu` (per permission set; absent when empty), table `user_menu_moderation_rows` (owner, moderator, member × target self, owner, higher, lower, administrator, bot, timed out), `roles_submenu_checkboxes_vs_read_only`, `rows_are_in_the_original_groups_and_order` (the whole menu's ids against a list written from the fork), `participant_menu_rows_match_user_menu`, `existing_menu_tests_untouched`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): administration rows in the menus`.

---

## Phase 2 — Devserver, runtime

### Task 21a: `fluxer-devserver` `serveradmin` scenario: READY, community, roles

**Closes:** —
**Depends on:** 1, 2, 3

**Files:**
- Create: `fixtures/scenarios/{serveradmin.toml,serveradmin_moderator.toml}`, `fixtures/gateway/{serveradmin_ready.json,serveradmin_moderator_ready.json}`, `fixtures/serveradmin/{bans.json,invites.json,members.json}`, `crates/fluxer-devserver/src/{admin.rs,permissions.rs}`
- Modify: `crates/fluxer-devserver/src/{scenario.rs,http.rs,gateway.rs,lib.rs}`, README
- Test: `crates/fluxer-devserver/tests/serveradmin.rs`

**Interfaces:**
- Produces: spec §9's scenario, first half. `serveradmin` (extends `dailyuse`): "Forked" with the user as owner, roles Admins > Moderators > Helpers > Members > @everyone (two of them at the same position to exercise the id tie-break), the guild's admin fields set, features `BANNER` and `INVITES_DISABLED` off, a member holding Admins, a bot, a timed-out member, 40 members for paging; `serveradmin_moderator`: the same guild with the user holding Moderators (KICK, BAN, MODERATE, MANAGE_ROLES, MANAGE_CHANNELS, MANAGE_NICKNAMES, MANAGE_GUILD off). `permissions.rs`: the server's permission and hierarchy checks for the scripted user (enough to answer `MISSING_PERMISSIONS` as the server would; `api/guild/services/GuildRoleService.ts`). REST and events: `PATCH /guilds/{id}` (validation limits, the feature rule with `GUILD_FEATURE_NOT_TOGGLEABLE`, `GUILD_UPDATE`), roles create / update / delete / positions (`GUILD_ROLE_CREATE|UPDATE|DELETE|UPDATE_BULK`, `MAX_GUILD_ROLES` at a scenario limit, the role-order lock's 423 `GENERAL_ERROR` with `Retry-After: 2` (spec §3.4; not `RESOURCE_LOCKED`) once when `[serveradmin] lock_next_reorder = true`), a scripted "other client" that reorders roles and channels on a timer for the bulk-event tests.

- [ ] **Step 1: Write failing tests**: `both_readys_parse_with_proto_types`, `guild_patch_echoes_update`, `feature_outside_toggleable_refused`, `role_crud_emits_events`, `role_positions_emit_bulk_with_changed_roles_only`, `moderator_cannot_edit_role_above`, `moderator_cannot_grant_what_they_lack`, `resource_locked_once` (the 423 above), `scripted_reorder_emits_bulk`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(devserver): serveradmin scenario, community and roles`.

### Task 21b: `fluxer-devserver` `serveradmin` scenario: channels, members, bans, invites, sudo

**Closes:** —
**Depends on:** 21a

**Files:**
- Create: `crates/fluxer-devserver/src/{moderation.rs,sudo.rs}`
- Modify: `crates/fluxer-devserver/src/{admin.rs,chat.rs,invites.rs,http.rs,scenario.rs}`, README
- Test: `crates/fluxer-devserver/tests/serveradmin.rs` (extend)

**Interfaces:**
- Produces: `PATCH /channels/{id}` for guild channels (fields and limits of spec §3.6, whole-array overwrites, `CHANNEL_UPDATE`), `PATCH /guilds/{id}/channels` (`preceding_sibling_id` and `parent_id` applied as the server does — `api/guild/services/channel/ChannelOperationsService.ts` — `CHANNEL_UPDATE_BULK`, the 50-per-category limit), `DELETE /channels/{id}` for a guild channel and a category (children lose their parent), `GET /channels/{id}/follower-stats`; member PATCH for nick, roles and timeout (`GUILD_MEMBER_UPDATE`), `…/members/@me`, role PUT/DELETE, kick (`GUILD_MEMBER_REMOVE`), ban (`GUILD_BAN_ADD` then `GUILD_MEMBER_REMOVE`), bans list, unban (`GUILD_BAN_REMOVE`, `USER_IS_NOT_BANNED`), `members-search` (query, roles, dates, sort, paging; `indexing: true` for the first answer when `[serveradmin] indexing_first = true`), guild invites list, `DELETE /invites/{code}` (`INVITE_DELETE`); sudo: `POST /guilds/{id}/delete`, `transfer-ownership` and an `mfa_level` change answer `SUDO_MODE_REQUIRED` without a valid token or verification, `INVALID_FORM_BODY` with the `password` / `mfa_code` path for a wrong one, and success with `X-Fluxer-Sudo-Mode-JWT` for the scenario's password (`[serveradmin] password`) or code (`totp_code`, when `account_has_2fa = true`); every accepted body is recorded for assertions.

- [ ] **Step 1: Write failing tests**: `channel_patch_echoes_update`, `overwrites_replaced_whole`, `positions_apply_parent_and_sibling_and_emit_bulk`, `delete_category_orphans_children`, `member_patch_nick_roles_timeout`, `kick_and_ban_events_in_order`, `unban_and_not_banned_error`, `members_search_filters_sort_paging`, `indexing_first_answer`, `invite_delete_event`, `sudo_required_then_password_then_token`, `wrong_password_field_error`, `totp_when_account_has_2fa`, `transfer_changes_owner_and_emits_guild_update`, `moderator_refusals`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(devserver): serveradmin channels, members, bans, invites, sudo`.

### Task 22: `apps/fluxer` administration runtime

**Closes:** —
**Depends on:** 4, 5, 9a, 21b

**Files:**
- Create: `apps/fluxer/src/admin_rt.rs`, `apps/fluxer/tests/admin_runtime.rs`
- Modify: `apps/fluxer/src/{runtime.rs,record.rs,lib.rs}` (one routing arm; the 501 stubs of Task 9a go away; redaction), README

**Interfaces:**
- Produces: `admin_rt::perform(request) -> ApiResult` — one `fluxer-api` call for each `ApiRequest` of Task 9a; guild icon and banner `FileRef`s read through the existing `UploadReader` into data URIs (as `dailyuse_rt::image_data_uri`); the sudo token: kept by the runtime (never in the store), attached to sudo-capable calls, replaced by the one an answer carries, dropped 4.5 minutes after it was received (`feat/auth/state/AuthSudo.ts`) and on logout, and reported to the store as `CoreEvent::SudoToken { valid_until }`; a `SudoAnswer` is moved into the request body and dropped; `--record` redacts `password`, `mfa_code` and the sudo header in both directions and a test asserts the recorded file holds none of them.

- [ ] **Step 1: Write failing tests** (devserver + fakes): `guild_overview_save_round_trip`, `role_create_edit_reorder_round_trip`, `channel_edit_and_overwrites_round_trip`, `channel_move_round_trip`, `member_role_toggle_round_trip`, `timeout_kick_ban_round_trip`, `bans_and_invites_lists`, `members_search_round_trip`, `icon_sent_as_data_uri`, `delete_guild_asks_sudo_then_succeeds`, `second_sudo_action_within_4_5_minutes_is_not_asked`, `token_dropped_after_expiry_and_on_logout`, `record_file_has_no_password_code_or_token`, `no_request_answers_501`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(app): administration runtime`.

---

## Phase 3 — UI

Every UI task: clone the fork component the spec names, add the Phosphor icons it needs through `theme::icons`, a headless model test, and golden tests (Linux) in `crates/fluxer-ui/tests/screenshots.rs` against the devserver `serveradmin` scenario's data (as owner, and as moderator where a locked or disabled state is shown). PRs attach the screenshot next to a reference from the Electron app where available; otherwise they state which fork component and CSS file the dimensions came from. Strings are the original's.

### Task 23: Community settings screen and the Overview tab

**Closes:** —
**Depends on:** 7, 8, 11

**Files:**
- Create: `crates/fluxer-ui/src/screens/entity_settings/guild/{mod.rs,overview.rs}`
- Modify: `crates/fluxer-ui/src/screens/{mod.rs,entity_settings/mod.rs}`, `crates/fluxer-ui/src/app.rs` (the screen shown over the main screen while `app.admin.guild_settings` is set; Escape), `crates/fluxer-ui/src/theme/icons.rs`
- Test: `crates/fluxer-ui/tests/guild_settings.rs`, `crates/fluxer-ui/tests/screenshots.rs`

**Interfaces:**
- Consumes: Task 7's shell, Task 8's rows, `admin::guild::settings_model`.
- Produces: the community settings screen (sidebar with the "People" group, the Members link row, "Delete community" as the danger row; tabs not built by this plan are absent); the Overview page (`GT/guild_overview_tab/index.tsx` and its sections): icon with upload / remove and the existing crop step, name, banner and "Detached banner" when the guild has `BANNER`, idle channel and timeout, system channel and "Hide join messages", default notifications with the large-guild notice, the collapsed "Advanced" section; the unsaved-changes bar; field errors under their fields. The picked file comes through the existing `Dialogs`/`LocalFiles` path only.

- [ ] Tests: `sidebar_rows_follow_core_tabs`, `overview_fields_emit_edits`, `banner_section_only_with_feature`, `bar_appears_when_dirty_and_saves`, `escape_with_dirty_form_flashes`, `members_row_emits_open_members_page`; goldens `guild_settings_overview`, `guild_settings_overview_dirty`, `guild_settings_overview_moderator` (no Delete community row).
- [ ] Commit `feat(ui): community settings and overview`.

### Task 24: Moderation, Invites and Bans tabs

**Closes:** —
**Depends on:** 14, 23

**Files:**
- Create: `crates/fluxer-ui/src/screens/entity_settings/guild/{moderation.rs,invites.rs,bans.rs}`, `crates/fluxer-ui/src/screens/entity_settings/invite_list.rs` (the list shared with the channel tab of Task 30), `crates/fluxer-ui/src/screens/main/modals/ban_details.rs`
- Modify: `crates/fluxer-ui/src/screens/entity_settings/guild/mod.rs`, `screens/main/modals/mod.rs`, `screens/main/message_actions/confirm.rs` (draws `Confirm::{RevokeBan, RevokeInvite, PauseInvites}`)
- Test: `crates/fluxer-ui/tests/guild_settings.rs` (extend), `crates/fluxer-ui/tests/screenshots.rs`

**Interfaces:**
- Produces: Moderation (`GT/GuildModerationTab.tsx`): the verification radio with its helper texts, the content filter radio, the 2FA requirement section (owner only); Invites (`GT/GuildInvitesTab.tsx`): the pause button with its confirm, the Created / Expires toggle, rows with copy and revoke, the empty state; Bans (`GT/GuildBansTab.tsx`): search, rows, the row menu and the details modal, the empty and no-match states.

- [ ] Tests: `moderation_radios_emit_edits`, `mfa_section_owner_only`, `invite_rows_and_toggle`, `revoke_invite_confirm_strings`, `pause_confirm_strings`, `ban_search_filters_rows`, `ban_row_menu_and_details`; goldens `guild_settings_moderation`, `guild_settings_invites`, `guild_settings_invites_paused`, `guild_settings_bans`, `ban_details_modal`.
- [ ] Commit `feat(ui): moderation, invites and bans tabs`.

### Task 25: Roles tab: list, drag, create, the role editor's display fields

**Closes:** —
**Depends on:** 6, 8, 12, 23

**Files:**
- Create: `crates/fluxer-ui/src/screens/entity_settings/guild/{roles.rs,role_editor.rs}`
- Modify: `crates/fluxer-ui/src/screens/entity_settings/guild/mod.rs`, `screens/main/message_actions/confirm.rs` (`Confirm::DeleteRole`), `theme/icons.rs`
- Test: `crates/fluxer-ui/tests/roles_tab.rs`, `crates/fluxer-ui/tests/screenshots.rs`

**Interfaces:**
- Produces: the Roles tab as `GT/GuildRolesTab.tsx` with `GT/guild_roles_tab/{RoleSidebar,RoleItem,RoleEditor}.tsx`: the role list in the sidebar slot (colour dot, name, a lock on locked roles, the drag through `widgets::reorder` for draggable rows only, "Create role"), the role context menu, the editor's name field, colour field, "Show this role separately", "Allow mentions for this role", "Delete role"; @everyone shows only the colour field of the display fields (no name, hoist or mentionable; spec §3.4); a locked role's fields are disabled with the original's notice. The permission list is Task 26's (an empty slot here).

- [ ] Tests: `list_rows_and_lock_icons`, `drag_emits_role_move`, `locked_row_not_draggable`, `create_button_only_with_permission`, `editor_fields_emit_edits`, `everyone_has_no_display_fields`, `context_menu_rows`, `delete_confirm_strings`; goldens `roles_tab`, `roles_tab_everyone`, `roles_tab_moderator_locked`, `roles_tab_dragging`, `role_context_menu`.
- [ ] Commit `feat(ui): roles tab`.

### Task 26: Role permission list

**Closes:** —
**Depends on:** 10, 25

**Files:**
- Create: `crates/fluxer-ui/src/screens/entity_settings/permission_list.rs` (the group, row and search components shared with Task 31)
- Modify: `crates/fluxer-ui/src/screens/entity_settings/guild/role_editor.rs`
- Test: `crates/fluxer-ui/tests/roles_tab.rs` (extend), `crates/fluxer-ui/tests/screenshots.rs`

**Interfaces:**
- Produces: the permission list of the role editor (`DLG/shared/PermissionComponents.tsx`): the search field, group headings, each permission's title, description and switch, a disabled switch with its reason as tooltip, "Clear permissions"; the original's default (comfy, one column) layout; `permission_list::{group, row}` generic over a switch or tri-state control.

- [ ] Tests: `groups_and_rows_from_core_model`, `switch_emits_toggle`, `disabled_switch_emits_nothing_and_shows_reason`, `search_filters_rows`, `clear_permissions`; goldens `role_permissions`, `role_permissions_search`, `role_permissions_moderator_disabled`.
- [ ] Commit `feat(ui): role permission list`.

### Task 27: Administration rows in the menus and the moderation modals

**Closes:** #640
**Depends on:** 8, 13, 20

**Files:**
- Create: `crates/fluxer-ui/src/screens/main/modals/{nickname.rs,timeout.rs,ban.rs}`
- Modify: `crates/fluxer-ui/src/screens/main/menus/{mod.rs,channel.rs,guild.rs,user.rs}` (the new row ids, the checkbox submenu, Shift read for "Duplicate channel"), `screens/main/modals/mod.rs`, `screens/main/message_actions/confirm.rs` (`Confirm::{KickMember, RemoveTimeout, DeleteChannel, AnnouncementOff}`), `theme/icons.rs`
- Test: `crates/fluxer-ui/tests/{menus_admin.rs,moderation_modals.rs}`, `crates/fluxer-ui/tests/screenshots.rs`

**Interfaces:**
- Produces: the new rows drawn in the channel, category, guild, user and voice participant menus (they come from the core models; this task adds icons, the "Roles ▸" checkbox submenu that stays open while roles are ticked, as the original's, and the "Community settings ▸" submenu); the modals: "Change nickname" (`feat/user/components/modals/BaseChangeNicknameModal.tsx`), "Timeout" (`TimeoutMemberModal.tsx`: the duration select, the reason field), "Ban member" (`BanMemberModal.tsx`: the duration select with Custom, the history radio, the reason field); kick, remove timeout and delete channel / category through the generic confirm with the original's titles, bodies and danger buttons.

- [ ] Tests: `menu_rows_drawn_in_core_order`, `roles_submenu_checkbox_emits_toggle_and_stays_open`, `settings_submenu_rows`, `shift_duplicate_flag`, `nickname_modal_max_and_clear`, `timeout_modal_options_and_reason`, `ban_modal_defaults_custom_duration_and_reason`, `confirm_strings_for_each_new_variant`; goldens `member_menu_moderation`, `member_menu_roles_checkboxes`, `guild_menu_settings_submenu`, `channel_menu_admin`, `category_menu_admin`, `nickname_modal`, `timeout_modal`, `ban_modal`, `kick_confirm`, `delete_channel_confirm`, `delete_category_confirm`.
- [ ] Commit `feat(ui): administration menus and moderation modals`.

### Task 28: Members page

**Closes:** —
**Depends on:** 15, 27

**Files:**
- Create: `crates/fluxer-ui/src/screens/main/members_page/{mod.rs,toolbar.rs,table.rs,date_range.rs}`
- Modify: `crates/fluxer-ui/src/screens/main/{mod.rs,header.rs}` (the page in the main area with its header), `theme/icons.rs`
- Test: `crates/fluxer-ui/tests/members_page.rs`, `crates/fluxer-ui/tests/screenshots.rs`

**Interfaces:**
- Produces: the members page as `feat/channel/components/GuildMembersPage.tsx` and `guild_members_page/{MembersTableToolbar,MembersTableHeaderRow,MembersTableView,RolesFilterMenuContent}.tsx`: the search field, the sort and date filter menus with "Custom range…" (`GT/GuildMembersDateRangeModal.tsx`), the role filter, the table (Name, Member since, Joined Fluxer, Join method, Roles with "+n"), the page-size select and page buttons, the loading, indexing, empty and error states; a row's "…" button and right-click open the member menu of Task 27; a click on the name opens the profile.

- [ ] Tests: `toolbar_emits_query_filters_sort`, `table_rows_from_model`, `page_buttons_and_size`, `row_more_opens_member_menu`, `indexing_state_text`, `custom_range_modal_emits_bounds`; goldens `members_page`, `members_page_filtered`, `members_page_indexing`, `members_page_empty`, `members_date_range_modal`.
- [ ] Commit `feat(ui): members page`.

### Task 29: Channel and category settings screen: Overview, duplicate modal

**Closes:** —
**Depends on:** 7, 8, 16, 20

**Files:**
- Create: `crates/fluxer-ui/src/screens/entity_settings/channel/{mod.rs,overview.rs}`, `crates/fluxer-ui/src/screens/main/modals/duplicate_channel.rs`
- Modify: `crates/fluxer-ui/src/screens/entity_settings/mod.rs`, `crates/fluxer-ui/src/app.rs` (the screen while `app.admin.channel_settings` is set), `screens/main/modals/mod.rs`
- Test: `crates/fluxer-ui/tests/channel_settings.rs`, `crates/fluxer-ui/tests/screenshots.rs`

**Interfaces:**
- Produces: the channel settings screen (sidebar: Overview, Permissions, Invites by `channel_tabs`; "Delete channel" / "Delete category" as the danger row); the Overview page for text, announcement, link channels and categories (`CT/ChannelOverviewTab.tsx`, `CT/channel_overview_tab/{ChannelOverviewTopicEditor,SlowmodeControl}.tsx`): name, topic (the multi-line field with its counter), the slowmode stop slider with its value text, the link URL, the announcement switch; the duplicate modal (`ChannelDuplicateModal.tsx`). The voice fields are Task 30's (an empty slot here), the Permissions page Task 31's.

- [ ] Tests: `sidebar_tabs_by_type`, `overview_fields_by_type`, `slowmode_slider_text`, `topic_counter`, `announcement_switch_emits_action`, `category_label_is_category_name`, `bar_saves_and_flashes`, `duplicate_modal_prefilled`; goldens `channel_settings_overview_text`, `channel_settings_overview_category`, `channel_settings_overview_link`, `duplicate_channel_modal`, `announcement_off_confirm`.
- [ ] Commit `feat(ui): channel settings and overview`.

### Task 30: Voice channel Overview and the channel Invites tab

**Closes:** —
**Depends on:** 14, 29

**Files:**
- Create: `crates/fluxer-ui/src/screens/entity_settings/channel/{voice.rs,invites.rs}`
- Modify: `crates/fluxer-ui/src/screens/entity_settings/channel/{mod.rs,overview.rs}`
- Test: `crates/fluxer-ui/tests/channel_settings.rs` (extend), `crates/fluxer-ui/tests/screenshots.rs`

**Interfaces:**
- Produces: the voice section (`CT/channel_overview_tab/{VoiceSettings,RtcRegionSelect}.tsx`): the bitrate slider with its kbps text and the guild's maximum, the participant limit ("No limit" at 0), the searchable region select with "Automatic", the "Advanced" connection limit; a user with only UPDATE_RTC_REGION sees the region alone; the channel Invites tab (`CT/ChannelInvitesTab.tsx`) reusing Task 24's `invite_list` with "Create invite" opening the existing invite modal.

- [ ] Tests: `bitrate_slider_range_by_guild`, `user_limit_zero_is_no_limit`, `region_select_automatic_and_search`, `region_only_view`, `channel_invites_rows_and_create`; goldens `channel_settings_overview_voice`, `channel_settings_voice_region_only`, `channel_settings_invites`.
- [ ] Commit `feat(ui): voice channel overview and channel invites`.

### Task 31: Channel Permissions tab

**Closes:** —
**Depends on:** 17, 26, 29

**Files:**
- Create: `crates/fluxer-ui/src/screens/entity_settings/channel/{permissions.rs,add_override.rs}`
- Modify: `crates/fluxer-ui/src/screens/entity_settings/channel/mod.rs`
- Test: `crates/fluxer-ui/tests/channel_permissions.rs`, `crates/fluxer-ui/tests/screenshots.rs`

**Interfaces:**
- Produces: the Permissions tab (`CT/ChannelPermissionsTab.tsx`, `CT/channel_permissions_tab/{ChannelPermissionsSidebar,PermissionEditorPanel,SyncWithParentBanner,OverwriteContextMenu}.tsx`, `DLG/shared/AddOverridePopout.tsx`): the override list (role colour dots, member avatars, @everyone last), "Add override" with its popout (search, roles, members, "Searching…"), the sync banner with "Sync with category", the editor: search, the set-all header row, groups of rows with Task 8's tri-state buttons through Task 26's `permission_list`, disabled reasons, "Remove override", the row context menu; the view-only state without MANAGE_CHANNELS.

- [ ] Tests: `list_rows_and_selection`, `add_override_popout_search_and_pick`, `tri_state_emits_set`, `set_all_row`, `disabled_reason_tooltip`, `sync_banner_states`, `remove_not_shown_for_everyone`, `view_only_disables_controls`; goldens `channel_permissions`, `channel_permissions_add_override`, `channel_permissions_synced`, `channel_permissions_not_synced`, `channel_permissions_moderator_disabled`, `channel_permissions_voice`.
- [ ] Commit `feat(ui): channel permissions tab`.

### Task 32: Drag to reorder channels and categories in the sidebar

**Closes:** —
**Depends on:** 6, 18

**Files:**
- Modify: `crates/fluxer-ui/src/screens/main/sidebar.rs`
- Test: `crates/fluxer-ui/tests/sidebar_reorder.rs`, `crates/fluxer-ui/tests/channel_types_sidebar.rs` (extend: clicks, collapse and context menus unchanged), `crates/fluxer-ui/tests/screenshots.rs`

**Interfaces:**
- Produces: the channel list drawn through `widgets::reorder` when the core says rows are draggable (otherwise exactly as today): a channel row accepts a drop before and after; a category header accepts a channel onto it and a category before or after; the area above the first category accepts a channel (no category); voice participants' rows are neither draggable nor targets; a drop emits `AdminAction::MoveChannel`; a collapsed category expands after 500 ms of hovering while dragging, if the original does (read `ChannelListContent.tsx`; record the answer).

- [ ] Tests: `not_draggable_without_permission_is_pixel_identical` (the existing sidebar goldens), `drop_before_after_emits_move`, `drop_onto_category`, `drop_in_null_space`, `category_drag_only_among_categories`, `click_and_right_click_still_work`; goldens `sidebar_dragging_channel`, `sidebar_dragging_category`.
- [ ] Commit `feat(ui): drag to reorder channels`.

### Task 33: Identity check, delete community and transfer ownership modals

**Closes:** —
**Depends on:** 19, 23, 27

**Files:**
- Create: `crates/fluxer-ui/src/screens/main/modals/{sudo.rs,transfer_ownership.rs}`
- Modify: `crates/fluxer-ui/src/screens/main/modals/mod.rs`, `screens/main/message_actions/confirm.rs` (`Confirm::{DeleteGuild, TransferOwnership}`), `crates/fluxer-ui/src/app.rs` (the sudo modal above everything, including the settings screens)
- Test: `crates/fluxer-ui/tests/sudo_modal.rs`, `crates/fluxer-ui/tests/screenshots.rs`

**Interfaces:**
- Produces: the verification modal (`feat/auth/components/modals/SudoVerificationModal.tsx`): the password field (masked, never echoed into a model or a log) or the authenticator code field by the core's method, the field error, the submitting state, cancel, the "no supported methods" state; the field's text lives only in the widget's own state and leaves it in `SudoAction::Submit`; "Delete community" (`GuildDeleteModal.tsx`) and "Transfer ownership" (`TransferOwnershipModal.tsx`) with their strings and danger buttons.

- [ ] Tests: `password_field_is_secure_and_not_in_any_model` (the headless model dump is searched for the typed text), `totp_field_when_method_is_totp`, `error_shown_and_field_cleared_on_retry`, `cancel_emits_cancel`, `no_methods_state`, `delete_and_transfer_confirm_strings`, `sudo_modal_is_above_settings_screen`; goldens `sudo_modal_password`, `sudo_modal_totp`, `sudo_modal_error`, `delete_community_modal`, `transfer_ownership_modal`.
- [ ] Commit `feat(ui): identity check, delete community, transfer ownership`.

---

## Phase 4 — Parity and acceptance

### Task 34: Parity list and screenshot suite for server administration

**Closes:** —
**Depends on:** 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33

**Files:**
- Create: `docs/parity/serveradmin.md` (every row of spec §3.1 and every menu row of spec §3.5 and §3.6, with done / later (10) / later (7) / not planned + reason and the screenshot that shows it), `docs/screenshots/<screen>.png` for every golden of this plan
- Modify: `docs/parity/{README.md,dailyuse.md,voice.md,textchat.md,settings.toml}` (spec §10's moves; `settings.toml` only if an owner changes), `docs/screenshots/README.md`, `xtask/src/parity_check.rs` (owners `"1"`–`"10"`, `serveradmin.md` in `FEATURE_LISTS`, `"9"` in `FINISHED`), `crates/fluxer-ui/tests/screenshot_suite.rs` (`SERVERADMIN_SCREENS`: every golden named by Tasks 6–8 and 23–33)

- [ ] Every row has a status; the `dailyuse.md`, `voice.md` and `textchat.md` rows named in spec §10 are moved; the rows deferred to sub-project 10 say `later (10)` with spec §16's reason; #663's rows are checked to be `done` (and fixed if its PR left them); every golden of this plan is in the suite with its reference image; every gap found while writing the list has a `follow-up` issue named in its row; `cargo xtask parity-check` passes; commit `docs(parity): server administration`.

### Task 35: Acceptance

**Closes:** —
**Depends on:** 22, 34

**Files:**
- Create: `docs/acceptance/serveradmin.md`
- Test: `apps/fluxer/tests/serveradmin_acceptance.rs`

- [ ] End-to-end on the devserver `serveradmin` scenario, as the owner: open "Edit channel" from the channel menu, change name, topic and slowmode, save (the PATCH's changed fields asserted) → try to close while dirty (stays, flash) → add an override for Helpers, deny VIEW_CHANNEL to @everyone, save (whole array asserted) → "Sync with category" → drag #general below #random and into another category (one-element positions body asserted, order kept after the bulk event) → the scripted other client reorders (the sidebar follows) → duplicate and delete a channel → Roles: create, rename, colour, grant MANAGE_MESSAGES, drag above Helpers, save (PATCH then positions asserted), duplicate, delete → tick a role on a member from the user menu → nickname, timeout 10 minutes with a reason, remove timeout, kick, ban 1 day with 1 hour of history (bodies asserted) → Bans: details, revoke → Invites: revoke one, pause, enable → Overview: name, idle timeout, hide join messages, flexible names (features list asserted to differ by exactly one name) → Members page: search, role filter, page 2, `indexing_first` → transfer ownership with the scenario password, then delete a second community within 4.5 minutes without a second prompt, then after the token's expiry with a prompt and a wrong password first.
- [ ] The same scenario as `serveradmin_moderator`: roles at or above the user's locked, permission switches the user lacks disabled with their reason, no Overview / Moderation / Invites tabs, no rows for members above the user, a forced request (through a test hook) answered `MISSING_PERMISSIONS` reverts and shows the original's text.
- [ ] The recorded session of the run contains no password, code or sudo token.
- [ ] `docs/acceptance/serveradmin.md`: Charles's live checklist (spec §2 items 1–12, each with steps against an Electron client on the same account, on a throwaway community), the open `question` and `follow-up` issues, known gaps (spec §13, §14), and the contents of sub-project 10 (spec §16).
- [ ] Commit `test: server administration acceptance`.
