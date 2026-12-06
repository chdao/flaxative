# Server administration acceptance (sub-project 9)

The acceptance list of the Server administration spec §2
(`docs/superpowers/specs/2026-11-15-fluxer-native-serveradmin-design.md`, items 1–12): what the
automated suite covers, the live checklist only Charles can run against an Electron client on
the same account, the open questions and follow-ups, the known gaps (spec §13, §14) and what
sub-project 10 takes (spec §16). Written by Server administration 35 of
`docs/superpowers/plans/2026-11-15-serveradmin.md` (issue #703).

**Result: not accepted yet.** Everything an agent can check without an account is covered by
tests against fixtures and the devserver and is green locally. Every item still needs the live
checklist below (an Electron client next to Flaxative, the live instance, a throwaway
community). Nothing here was run against `fluxer.forked.io`.

## What was tested

- **Commit:** `origin/serveradmin` at `b4b44c26` (every Server administration task 1–33
  merged) plus the reviewed branch of Task 34 (`serveradmin-34-parity-screenshots`) plus this
  task.
- **By an agent, without credentials:** `FLUXER_SCREENSHOT_TESTS=1 cargo xtask ci` on Linux;
  the end-to-end tests below. Not set: `FLUXER_DESKTOP_TESTS` and `FLUXER_LIVEKIT_TESTS` (no
  test of this sub-project needs a display or a media server). Nothing was run against an
  Electron client or on Windows in this task.

### The end-to-end tests

`apps/flaxative/tests/serveradmin_acceptance.rs` runs the whole client (runtime, store, gateway
and REST over loopback, the administration runtime of Server administration 22) against the
in-process devserver. It is driven only by what the views send: the actions of the rows of the
core's menus (`menus::channel`, `menus::user`), of the settings screens (`AdminAction::Form`,
`Role`, `Overwrite`, `Bans`, `Invites`, `MembersPage`), of the moderation modals, the store's
confirms and the identity-check modal. It checks the published snapshots (what the views
render, through the same selectors), the requests the devserver accepted (method, path, JSON
body, and the sudo token each carried), the `--record` REST log, and the runtime's sudo token
holder (on a clock the test moves, `Runtime::with_sudo_tokens`). Every test records its
session and checks that the recording holds no typed password (the wrong one or the accepted
one), no sudo token, and that every `password` and `mfa_code` field in it is `<redacted>`.

The steps are split by area, one runtime each, so that each stays within the scenario's
scripted "other client" timeline (it starts moving roles and channels 90 s after `READY`); the
ten tests take about 6 s together.

| Test | What is asserted |
| --- | --- |
| `channels_as_owner` | "Edit channel" from `#general`'s menu; name, topic and slowmode: one `PATCH /channels/{id}` with exactly `{name, topic, rate_limit_per_user}`. Closing while dirty flashes the bar and the screen stays. Permissions: an override for Helpers (SEND_MESSAGES allowed) and VIEW_CHANNEL denied to @everyone, saved: one PATCH whose body is only `permission_overwrites`, the whole draft, READY's overrides carried along, permissions as decimal strings. "Sync with category": one PATCH with Lobby's overrides, after which `#general` and Lobby hold the same set. Drag `#general` below `#announcements`, then into "Quiet corner": each a one-element `PATCH /guilds/{id}/channels` (`id`, `parent_id`, `preceding_sibling_id`), the pending order dropped on `CHANNEL_UPDATE_BULK` and the new place kept. The scripted other client swaps `#general` and `#announcements`: the store follows. Duplicate `#off-topic` (the create request of #663, `name` and `parent_id`), then delete the copy through its confirm. |
| `roles_as_owner` | "Create role": `POST …/roles {"name": "New role"}`, the new role selected. Name "Testers", colour, MANAGE_MESSAGES, dragged above Helpers, saved with one bar: the role PATCH first (`name`, `color`, `permissions`), then `PATCH …/roles` with @everyone left out and the role above Helpers. Duplicate: "Testers copy" with the colour. Delete through its confirm. |
| `members_as_owner` | From the user menu of a member of the member list: "Roles ▸" ticks Helpers (`PUT …/members/{id}/roles/{role}`) and unticks it (#640). "Change nickname": `{"nick": "Lin"}`. "Timeout" for 10 minutes with a reason: `communication_disabled_until` 10 minutes ahead and `timeout_reason`. "Remove timeout" through its confirm: `{"communication_disabled_until": null}`. "Kick" through its confirm: `DELETE …/members/{id}`, the member leaves the store. "Ban" for 1 day deleting 1 hour: `{"delete_message_seconds": 3600, "reason", "ban_duration_seconds": 86400}`. |
| `bans_and_invites_as_owner` | Bans: the three bans; a ban's details; revoke: `DELETE …/bans/{id}`, the list shrinks. Invites: the live invites; revoke one: `DELETE /invites/{code}`; pause and enable: each a guild PATCH whose `features` is the guild's whole list with exactly `INVITES_DISABLED` added, then the original list. |
| `overview_as_owner` | Name, idle timeout 30 minutes, "Hide join messages" off, flexible channel names on, saved with one bar: one `PATCH /guilds/{id}` with exactly `name`, `afk_timeout`, `system_channel_flags` and `features`, the features differing from the guild's by exactly `TEXT_CHANNEL_FLEXIBLE_NAMES`. |
| `members_page_as_owner` | The server answers `indexing: true` first; the page asks again and shows the 40 members. Page 2: `offset 25`. Filter by Helpers: back to page 1 with `role_ids`. Search "linus" after the debounce: one member. The row menu has the member menu's administration rows. |
| `identity_check_as_owner` | On `serveradmin_acceptance` (Forked plus "Throwaway" and "Scratch", empty communities the user owns). "Transfer ownership" to grace from her user menu: refused with `SUDO_MODE_REQUIRED`, the "Verify it's you" modal asks for the password, the request goes out again unchanged plus `password`, grace owns Forked, the runtime holds a token. Four minutes later "Delete community" on Throwaway (with its confirm): no prompt, the body is `{}` and the held token was sent. After the token's 4.5 minutes, deleting Scratch asks again; a wrong password shows "Invalid password." under the field; the right one deletes it, without the expired token. |
| `identity_check_with_an_authenticator` | On `serveradmin_acceptance_2fa` (the same, with an authenticator on the account: READY's user has `mfa_enabled`). Deleting Throwaway asks for the "Authenticator code" ("6-digit code"); a wrong code shows "Invalid MFA code." under the field; the right one deletes it, the body `{"mfa_method": "totp", "mfa_code": …}`, and the runtime holds a token (#792). |
| `logout_drops_the_sudo_token` | A token held by the real runtime is gone as soon as the user logs out; after logging in again (well within 4.5 minutes) a delete is asked again and no token is sent. |
| `moderator_sees_the_hierarchy` | On `serveradmin_moderator`: community settings without Overview, Moderation or Invites; Admins and Moderators locked, Helpers and Members not; in Helpers' editor, MANAGE_GUILD is disabled with "You cannot grant a permission you don't have" and KICK_MEMBERS is not; no administration row in grace's menu (she is above the user) but Kick in linus's. A forced request no row offers (giving linus Admins) is refused `MISSING_PERMISSIONS` by the devserver: linus's roles are back as they were and the error reads "You don't have the permissions required to perform this action." |

Deviations from the plan's wording, all in the test's header too: the steps are separate tests
(see above); "drag #general below #random" uses `#announcements`, since the scenario has no
`#random`; "delete a second community" needed a community the user owns besides Forked, so the
test runs on a new scenario, `serveradmin_acceptance.toml`, which adds two; the moderator's
"forced request through a test hook" is the `ToggleRole` action sent directly, the way a stale
menu would send it. The runtime gained one test hook, `Runtime::with_sudo_tokens`
(doc-hidden), so the 4.5 minutes are not waited for in real time and the token holder can be
asked after a logout.

### Spec §2, item by item

Legend: **met (automated)** = covered by tests against fixtures or the devserver, the live check
is still Charles's; **live** = needs the checklist below; **gap** = a known shortfall with an
issue.

1. **Edit a text channel's name, topic and slowmode; the bar; close while dirty flashes — met
   (automated), live for Electron.** `channels_as_owner`; `flaxative-core/tests/admin_channel.rs`,
   `admin_form.rs` (the unsaved-changes proptest), `flaxative-ui/tests/channel_settings.rs`,
   `entity_settings_shell.rs`. Gap: #716 (slowmode slider snapping).
2. **Voice channel bitrate, limit, region; a category's name; announcement on and off — met
   (automated), live.** `flaxative-core/tests/admin_channel.rs` (voice fields, the region list,
   the announcement confirm), `fluxer-api/tests/channels_admin.rs`,
   `apps/flaxative/tests/admin_runtime.rs::channel_edit_and_overwrites_round_trip` (regions),
   the channel settings goldens. Gap: #777 (region select).
3. **Delete a channel and a category; duplicate (Shift skips the dialog) — met (automated),
   live.** `channels_as_owner` (duplicate, delete); `flaxative-core/tests/admin_channel.rs`,
   `menus_admin.rs` (`with_shift`).
4. **Drag channels and categories; the order survives a restart; no drag without
   MANAGE_CHANNELS; a reorder elsewhere shows up — met (automated), live for the drag itself
   and for "matches Electron's".** `channels_as_owner` (two drops, the other client);
   `flaxative-core/tests/admin_reorder.rs` (any sequence of drops gives a valid order),
   `flaxative-ui/tests/sidebar_reorder.rs`, `reorder.rs` (synthetic pointer events). The restart
   is the server's order in `READY`; it is not exercised end to end here.
5. **Overrides for a role and a member, @everyone denied VIEW_CHANNEL, "Sync with category",
   the non-owner limits with their reason — met (automated), live.** `channels_as_owner`;
   `flaxative-core/tests/admin_overwrites.rs`, `admin_perm_spec.rs`,
   `flaxative-ui/tests/channel_permissions.rs`. Gaps: #774 ("Set all" stricter), #776 (create
   channel's private switch).
6. **Roles: create, name, colour, hoist, MANAGE_MESSAGES, drag above another, save,
   duplicate, delete; locked roles for a moderator; @everyone shows only its colour and permissions (#746) — met
   (automated), live.** `roles_as_owner`, `moderator_sees_the_hierarchy`;
   `flaxative-core/tests/admin_roles.rs`, `admin_perms.rs` (the hierarchy table),
   `flaxative-ui/tests/roles_tab.rs`. Gaps: #746 (@everyone colour), #722 (the lock's code).
7. **Member menu: roles (#640), nickname, timeout 10 minutes with a reason, remove timeout,
   kick, ban 1 day / 1 hour; no rows for a member above — met (automated), live for the
   composer barrier in Electron.** `members_as_owner`, `moderator_sees_the_hierarchy`;
   `flaxative-core/tests/admin_members.rs`, `menus_admin.rs`,
   `flaxative-ui/tests/moderation_modals.rs`, `menus_admin.rs`.
8. **Bans: find, details, revoke; Invites: uses and expiry, revoke, pause and enable — met
   (automated), live.** `bans_and_invites_as_owner`;
   `flaxative-core/tests/admin_bans_invites.rs`, `flaxative-ui/tests/guild_settings.rs`,
   `invites.rs`.
9. **Overview and Moderation saved with one bar — met (automated), live.**
   `overview_as_owner`; `admin_runtime.rs::guild_overview_save_round_trip`,
   `icon_sent_as_data_uri`; `flaxative-core/tests/admin_guild.rs`. Gaps: #747 (banner crop),
   #748 (animated images, GIF source), #749 (per-field errors).
10. **Members page: search, role and "past 7 days" filters, oldest first, page 2, the row
    menu — met (automated), live.** `members_page_as_owner`;
    `flaxative-core/tests/admin_members_page.rs` (date filters, sort), `flaxative-ui/tests/
    members_page.rs`. Gap: #777.
11. **Transfer ownership with the identity check (password, or code with 2FA); delete a
    throwaway community — met (automated), live.** `identity_check_as_owner`,
    `identity_check_with_an_authenticator`, `logout_drops_the_sudo_token`; `admin_runtime.rs` (the code path with 2FA, the 4.5
    minutes, `--record`), `flaxative-core/tests/admin_sudo.rs` (at most two re-prompts),
    `fluxer-api/tests/sudo.rs`, `flaxative-ui/tests/sudo_modal.rs`. Gap: #724.
12. **Nothing administrative without the permission; a refusal shows the original's message
    and reverts — met (automated), live.** `moderator_sees_the_hierarchy`;
    `flaxative-core/tests/menus_admin.rs` (rows per permission set and target),
    `admin_guild.rs` (tabs per permission set), `admin_members.rs`, `admin_roles.rs`
    (refusals revert). Gap: #723 (devserver role checks after a role change).

## Charles's live checklist

On `fluxer.forked.io`, with Flaxative and the Electron client logged in to the **same
account** side by side, on a **throwaway community** created for the purpose (never a real
one). Create it in Electron ("Create a community"), with a second account (or a friend) as a
member, two text channels in a category, a voice channel, a second category, and a role
"Helpers". Each step: do it in Flaxative, then look in Electron.

1. **Edit a channel.** Right-click a text channel → "Edit channel". Change its name, topic and
   slowmode: the unsaved-changes bar appears. Press Escape: the bar flashes, the screen stays.
   "Save changes". Electron shows the new name, topic and slowmode.
2. **Voice and category.** Edit the voice channel: bitrate, user limit, region; save. Edit the
   category's name. On a text channel turn "Announcement channel" on, save, then off (the
   original's confirm appears); Electron shows each.
3. **Delete and duplicate.** Duplicate a channel from its menu (the dialog), and again with
   Shift held (no dialog). Delete one copy and an empty category through their confirms.
   Electron shows each.
4. **Drag.** Drag a channel within its category, into the other category, and out of any
   category; drag a category. Restart Flaxative: the order is the same, and matches Electron's.
   Reorder something in Electron: Flaxative follows without a restart. With the second account
   (no Manage channels) nothing drags.
5. **Overrides.** On a channel's Permissions tab: add an override for Helpers and one for the
   second account; deny View channel to @everyone; allow it to Helpers; save. In Electron the
   channel is private (only Helpers and the owner see it). "Sync with category" copies the
   category's overrides. As a non-owner with Manage roles (give the second account a role
   below yours), a switch for a permission you lack is disabled and says why.
6. **Roles.** Community settings → Roles: create a role, name it, colour it, hoist it, give
   it Manage messages, drag it above Helpers, save; duplicate it; delete it. Electron shows
   each. Select @everyone: only its colour and permissions (#746).
7. **Moderate a member.** Right-click the second account: tick and untick a role under
   "Roles ▸"; change their nickname; time them out for 10 minutes with a reason (their
   composer in Electron shows the timeout barrier); remove the timeout; kick them; invite
   them back and ban them for 1 day deleting 1 hour of messages. With a member above you
   (as a moderator), none of these rows shows.
8. **Bans and invites.** Community settings → Bans: find the ban, open its details, revoke
   it. Invites: the uses and expiry match Electron's; revoke one; pause invites (Electron says
   invites are paused), enable them again.
9. **Overview and Moderation.** Change the name and icon, set the idle channel and timeout,
   the system channel, "Hide join messages", default notifications; Moderation: verification
   level and content filter; one "Save changes"; Electron shows all of it.
10. **Members page.** Open the members page: search the second account by name, filter by a
    role and by "past 7 days", sort oldest first, go to page 2 (on a community with enough
    members, or set 12 rows per page); the row menu is the member menu.
11. **Identity check.** Transfer ownership to the second account (the password, or the
    authenticator code on an account with 2FA); as the new owner in Electron, transfer it
    back. Create another throwaway community and delete it (the identity check again; within
    4.5 minutes of the first it is not asked again). Log out and in: it is asked again.
12. **Permissions and refusals.** Log in as the second account (no administrative
    permissions): no administration row or tab anywhere. Then, with a role that has Manage
    roles, have the owner remove that permission in Electron while Flaxative still shows the
    Roles tab, and try a change: the original's message, and the change reverts.

## Open questions and follow-ups

- **Questions for Charles:** #704 (spec §17, Q1–Q8, the recommended answers are what was
  built; non-blocking).
- **Follow-ups of this sub-project:** #716 (slowmode slider stops), #722 (a locked role
  reorder is 423 `GENERAL_ERROR`; the spec and plan to correct), #723 (devserver member
  lists and chat/voice checks after a role change), #724 (`is_sudo_verification_failure` by
  field path), #725 (hide "Delete community" for the instance's stock community), #746
  (@everyone colour), #747 (banner crop), #748 (animated images, GIF source), #749
  (per-field Overview errors), #774 ("Set all" stricter than the original), #776 (create
  channel's "Private channel" switch), #777 (small gaps of the members page, region select,
  unsaved bar and override menu).
- **Bugs met while building it:** #766 and #767 (the merge of tasks 27 and 29 did not
  compile; repaired by `50180b28`).

## Known gaps

From spec §13 (deliberate divergences):

- The topic field is a plain multi-line field, without emoji, mention and channel
  autocomplete.
- Forum and media channels open channel settings with Permissions (common groups) and no
  Overview until sub-project 10; their "Edit channel" row shows only when a tab is available.
- Deferred tabs and fields are omitted, not shown disabled.
- The identity check offers the password and the authenticator code only; an account with
  only a passkey gets the original's "no supported methods" text.
- The permission lists have one layout (the original's default), no dense or two-column
  toggle.

From spec §14 (risks, what could not be verified):

- Drag and drop is new in this client (`widgets::reorder`); it is tested with synthetic
  pointer events, not by hand on every platform.
- `preceding_sibling_id` and `position` were read from `ChannelMoveOperation.ts` and the
  controller, not observed on the wire against the live server (item 4 of the checklist
  checks it).
- The colour presets and permission descriptions were copied from `ColorPickerField` and
  `PermissionLabelDescriptors.ts`; compare them by eye (items 5, 6).
- Hierarchy for a member the store has not cached: the rows are computed from what the store
  has; the moderation modals fetch the member first.
- The members page may report "indexing" for a long time on a fresh instance.
- The stock community check depends on instance configuration the client does not read yet
  (#725).
- Nothing was run against the live server.

## Sub-project 10 — "content and records"

Deferred from this sub-project (spec §16), each `later (10)` in `docs/parity/serveradmin.md`:
the activity log; the Emoji, Stickers and Soundboard tabs; webhooks and followed channels;
forum and media overview, tags and thread defaults; vanity URL and Explore; role icons, custom
hoist order, layout toggles and the message history threshold; splash images, alignment, the
invite preview and guild visits; mature content and content warnings; privacy settings and
"Edit community profile"; "Delete my messages" and the leave switches; the identity check by
e-mail code, passkey and SSO; template import, reporting a user or a community, group DM
administration and profile role editing.
