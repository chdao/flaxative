# Fluxer Native — Server administration design (sub-project 9)

Date: 2026-11-15
Status: written by an orchestrator sub-agent under Charles's standing instruction to keep going
until the native client has parity with the original. **Not yet reviewed by Charles.** Choices
he may want to overrule are listed in §17; none of them blocks the build.

Inputs: program overview, the Daily use design and plan (the model for this document), the code
on `origin/textchat` (6aa9ee8c), `docs/parity/{dailyuse,textchat,voice}.md`, issues #663 and
#640, the open `follow-up`/`parity` issues, and the original at **`~/src/fluxer-soundboard`
(branch `main`, ba98441b4, read-only; the commit `crates/fluxer-proto/spec/SOURCE` names)**.

**Which checkout is "the original".** The brief for this document named `~/src/fluxer`. That
working tree is on the branch `old-main-wip` (652da9098, 2 November), 2 838 commits behind
`main`, and lacks what the instance runs today (soundboard tab, role icons, threads and forums,
`delete_message_seconds`, the guild feature list sent with the guild PATCH). `main` of the same
repository is checked out at `~/src/fluxer-soundboard`, is the commit the vendored OpenAPI
document comes from, and is what the Daily use spec used. **Every parity claim below was
checked against `~/src/fluxer-soundboard` at ba98441b4** (§17 Q2).

Fork paths: `app/` = `fluxer_app/src/`, `feat/` = `fluxer_app/src/features/`,
`AM/` = `fluxer_app/src/features/ui/action_menu/`, `GT/` =
`fluxer_app/src/features/guild/components/modals/guild_tabs/`, `CT/` =
`fluxer_app/src/features/channel/components/modals/channel_tabs/`, `DLG/` =
`fluxer_app/src/features/app/components/dialogs/`, `api/` = `fluxer_api/src/api/`,
`S/` = `packages/schema/src/domains/`, `C/` = `packages/constants/src/`. Line numbers, where
given, are at ba98441b4 and approximate (±2); most claims name the file only, and an
implementer re-reads the file before relying on a value. Strings quoted here are the
original's; where a string is not quoted, the task copies it from the component named.

## 1. Goal

An owner, an administrator or a moderator of a community does not have to open the original
client for the things they do most: run the channel list (edit, delete, duplicate, reorder,
make private, set who may do what), run roles (create, edit, order, give and take), deal with
members (nickname, timeout, kick, ban, unban, find a member), look after invites, and change the
community's own settings, including deleting it or handing it over.

The full inventory (§3) is about twice what one sub-project of Daily use's size holds, so it is
split in two (§17 Q1):

- **Sub-project 9, "Server administration" — this spec.** Structure and people: community
  settings (shell, Overview, Moderation, Roles, Invites, Bans, Delete community), the members
  page, channel and category settings (Overview, Permissions, Invites), delete / duplicate /
  reorder channels, member moderation (nickname, roles, timeout, kick, ban), ownership
  transfer, and the identity check ("sudo") the server asks before the dangerous ones.
- **Sub-project 10, "Server administration: content and records" — listed in §16, specified
  later.** Activity log, emoji / sticker / soundboard tabs, webhooks, forum and thread
  settings, vanity URL, discovery, role icons and hoist order, mature-content fields, splash
  images, per-community profile and privacy, "Delete my messages", template import, the other
  sudo methods.

Built here, in priority order:

1. Channel administration from the sidebar: "Edit channel" / "Edit category" (settings screen:
   Overview, Permissions, Invites), "Delete channel" / "Delete category", "Duplicate channel",
   drag to reorder channels and categories and to move a channel between categories. Creating
   channels and categories is #663, treated as done; this builds on its request, modal and
   proto types.
2. Permission overwrites: add a role or member, allow / inherit / deny per permission, the
   permissions the original shows for each channel type, "Sync with category", remove an
   override; the original's rules about what a non-owner may grant.
3. Roles: the Roles tab (list, create, duplicate, delete, drag to reorder, name, colour, "Show
   this role separately", "Allow mentions for this role", the permission list with search and
   "Clear permissions"), @everyone, and the hierarchy rules that lock roles and switches.
4. Member moderation from the user menu, the voice participant menu and the members page:
   "Change nickname" (own and others'), "Roles ▸" with checkboxes (#640), "Timeout" / "Remove
   timeout", "Kick member", "Ban member" (duration, message history, reason).
5. Community settings: the settings screen opened from "Community settings ▸", Overview (name,
   icon, banner, idle channel and timeout, system channel and join messages, default
   notifications, the two advanced switches), Moderation (verification level, content filter,
   2FA requirement), Invites (list, revoke, pause), Bans (list, search, details, revoke), the
   unsaved-changes bar.
6. The members page (search, role and date filters, sort, pages).
7. Delete community and transfer ownership, with the identity check by password or
   authenticator code.

Not here: everything in §16 (sub-project 10); developer-mode and staff items, favourites,
guild folders, guild preview (7); camera (5); the desktop shell (6).

## 2. Acceptance

Each item is checked against an Electron client logged in to the same community.

1. As a member with MANAGE_CHANNELS: right-click a text channel → "Edit channel"; change its
   name, topic and slowmode, see the unsaved-changes bar, save; Electron shows the change. Try
   to close with unsaved changes: the bar flashes and the screen stays.
2. Edit a voice channel: bitrate, participant limit, region; edit a category's name; turn a
   text channel into an announcement channel and back (with the original's confirm).
3. Delete a channel and a category through their confirms; duplicate a channel (and with Shift,
   without the dialog); Electron shows each.
4. Drag a channel within its category, into another category and out of any category; drag a
   category; the order survives a restart and matches Electron's. A member without
   MANAGE_CHANNELS cannot drag. A reorder made in Electron shows up without a restart.
5. Permissions tab: add an override for a role and for a member, deny VIEW_CHANNEL to
   @everyone, allow it to the role, save: the channel is private in Electron. "Sync with
   category" copies the category's overrides. A non-owner cannot grant a permission they do not
   have and cannot remove their own access; the switch says why.
6. Roles tab: create a role, name and colour it, hoist it, give it MANAGE_MESSAGES, drag it
   above another, save; duplicate it; delete it. A moderator sees the roles at or above their
   own locked. Changing @everyone shows only its colour and permissions.
7. Right-click a member: tick and untick a role in "Roles ▸" (#640), change their nickname,
   time them out for 10 minutes with a reason (their composer shows the timeout barrier in
   Electron), remove the timeout, kick them, ban them for 1 day deleting 1 hour of messages.
   None of these rows shows for a member above the user in the hierarchy.
8. Community settings → Bans: find the ban, open its details, revoke it. Invites: see the
   invites with uses and expiry, revoke one, pause invites and enable them again.
9. Overview: change the name and icon, set the idle channel and timeout, the system channel,
   "Hide join messages", default notifications; Moderation: verification level and content
   filter; all saved with one bar and visible in Electron.
10. Members page: search a member by name, filter by a role and by "past 7 days", sort oldest
    first, go to page 2; the row menu is the member menu.
11. As the owner: transfer ownership to another member (identity check by password, or by
    authenticator code on an account with 2FA); as the new owner in Electron, transfer it back.
    Create a throwaway community and delete it (identity check).
12. Nothing administrative is shown to a member without the permission, and a refused request
    (permission lost meanwhile, hierarchy, limit reached) shows the original's message and
    reverts the optimistic change.

## 3. What the original does (inventory)

Status legend: **In** built by this sub-project; **Done** already built (the task that built
it is named); **10** deferred to sub-project 10 (§16 gives the reason); **7** left to the long
tail; **NP** not planned, with the reason.

### 3.1 Inventory table

| # | Area | Item | Original (file) | Status |
|---|---|---|---|---|
| 1 | Community settings | Full-screen settings, sidebar of tabs filtered by permission and feature, "Delete community" danger item | `feat/guild/components/modals/GuildSettingsModal.tsx`, `feat/user/components/settings_utils/GuildSettingsConstants.ts`, `DLG/components/DesktopGuildSettingsView.tsx`, `DLG/shared/DesktopEntitySettingsView.tsx` | In |
| 2 | Community settings | Unsaved-changes bar (Reset / Save changes, flash on blocked navigation) | `feat/ui/state/UnsavedChanges.ts`, `feat/user/hooks/useUnsavedChangesFlash.ts`, `DLG/shared/UnsavedChangesBannerContent.tsx` | In |
| 3 | Overview | Name, icon (crop ≥ 256², animated only with `ANIMATED_ICON`) | `GT/guild_overview_tab/index.tsx`, `…/sections/BrandingSection.tsx`, `…/fields/GuildIconUploadField.tsx` | In |
| 4 | Overview | Banner (feature `BANNER`, 16:9 ≥ 960×540) and "Detached banner" | `…/fields/GuildBannerUploadField.tsx`, `BrandingSection.tsx` | In |
| 5 | Overview | Invite splash, embed splash, splash card alignment, invite page preview | `…/fields/GuildInviteSplashUploadField.tsx`, `GuildInviteSplashSettingsField.tsx`, `GuildEmbedSplashUploadField.tsx` | 10 |
| 6 | Overview | Idle (AFK) channel and timeout 60/300/900/1800/3600 s | `…/sections/IdleSettingsSection.tsx` | In |
| 7 | Overview | System channel, "Hide join messages" | `…/sections/SystemWelcomeSection.tsx` | In |
| 8 | Overview | Default notifications (All messages / Only mentions; forced for large guilds) | `…/sections/DefaultNotificationsSection.tsx` | In |
| 9 | Overview | "Allow people to preview this community before joining" | `…/sections/GuildVisitsSection.tsx` | 10 |
| 10 | Overview | Advanced: flexible text channel names, hide owner crown | `…/sections/TextChannelNamesSection.tsx`, `OwnerCrownSection.tsx` | In |
| 11 | Moderation | Verification level, content filter | `GT/GuildModerationTab.tsx` | In |
| 12 | Moderation | Mature content switch, content warning and its text | `GT/GuildModerationTab.tsx` | 10 |
| 13 | Moderation | 2FA requirement for moderators (owner only, identity check) | `GT/GuildModerationTab.tsx`, `api/guild/controllers/GuildBaseController.ts` | In |
| 14 | Roles | List, "Create role", delete, duplicate, role context menu | `GT/GuildRolesTab.tsx`, `GT/guild_roles_tab/RoleSidebar.tsx`, `RoleItem.tsx`, `AM/RoleContextMenu.tsx` | In |
| 15 | Roles | Drag to reorder, saved with the bar | `GT/RoleMoveOperation.ts`, `GT/RoleReorderStateMachine.ts`, `feat/guild/utils/GuildRoleOrderUtils.ts` | In |
| 16 | Roles | Editor: name, colour, hoist, mentionable | `GT/guild_roles_tab/RoleEditor.tsx`, `shared.ts` | In |
| 17 | Roles | Permission list (groups, search, "Clear permissions", disabled reasons) | `feat/permissions/utils/PermissionUtils.ts`, `PermissionLabelDescriptors.ts`, `DLG/shared/PermissionComponents.tsx` | In |
| 18 | Roles | Role icon (image or emoji) | `GT/guild_roles_tab/RoleIconField.tsx` | 10 |
| 19 | Roles | Custom hoist order and its reset | `GT/GuildRolesTab.tsx` | 10 |
| 20 | Roles | Dense / comfy and one / two column layout toggles | `feat/permissions/state/PermissionLayout.ts` | 10 |
| 21 | Roles | "Message history threshold" | `feat/messaging/components/modals/MessageHistoryThresholdModal.tsx` | 10 |
| 22 | Community settings | Activity log | `GT/GuildAuditLogTab.tsx` and `GT/GuildAuditLog*.ts(x)` | 10 |
| 23 | Community settings | Emoji tab | `GT/GuildEmojiTab.tsx` | 10 |
| 24 | Community settings | Stickers tab | `GT/GuildStickersTab.tsx` | 10 |
| 25 | Community settings | Soundboard tab | `GT/GuildSoundboardTab.tsx` | 10 |
| 26 | Community settings | Explore (discovery) | `GT/GuildDiscoveryTab.tsx` | 10 |
| 27 | Community settings | Vanity URL | `GT/GuildVanityURLTab.tsx` | 10 |
| 28 | Community settings | Webhooks tab, followed channels | `GT/GuildWebhooksTab.tsx` | 10 |
| 29 | People | Members page (search, filters, sort, pages, row menu) | `feat/channel/components/GuildMembersPage.tsx`, `feat/channel/components/guild_members_page/*` | In |
| 30 | People | Invites tab: list, copy, revoke, pause invites | `GT/GuildInvitesTab.tsx`, `feat/invite/components/InviteListItem.tsx`, `DisableInvitesButton.tsx` | In |
| 31 | People | Bans tab: list, search, details, revoke | `GT/GuildBansTab.tsx`, `AM/BannedUserContextMenu.tsx`, `feat/moderation/components/modals/BanDetailsModal.tsx` | In |
| 32 | Community | Delete community | `feat/guild/components/modals/GuildDeleteModal.tsx` | In |
| 33 | Community | Transfer ownership | `feat/guild/components/modals/TransferOwnershipModal.tsx` | In |
| 34 | Community | Identity check by password or authenticator code | `feat/auth/components/modals/SudoVerificationModal.tsx`, `feat/auth/state/{SudoPrompt.tsx,AuthSudo.ts}`, `feat/platform/transport/RestTransport.ts` | In |
| 35 | Community | Identity check by email code, passkey, SSO | same, `feat/auth/components/modals/SudoSsoReauth.tsx` | 10 |
| 36 | Guild menu | "Community settings ▸" (submenu of the tabs the user may open) | `AM/items/GuildMenuData.tsx`, `feat/guild/components/popouts/GuildHeaderPopout.tsx` | In |
| 37 | Guild menu | Create channel, Create category (and the private-channel step) | `feat/channel/components/modals/{ChannelCreateModal,ChannelCreateAccessStep,CategoryCreateModal}.tsx` | Done (#663) |
| 38 | Guild menu | Privacy settings | `feat/guild/components/modals/GuildPrivacySettingsModal.tsx` | 10 |
| 39 | Guild menu | Edit community profile | `AM/items/GuildMenuData.tsx` | 10 |
| 40 | Guild / channel / DM menus | Delete my messages; the same switch in the leave confirms | `AM/items/{GuildMenuData,ChannelMenuData,DMMenuData}.tsx`, `feat/guild/components/modals/LeaveConfirmModal.tsx` | 10 |
| 41 | Add a community | Import a template | `feat/guild/components/modals/add_guild_modal/TemplateImportForm.tsx` | 10 |
| 42 | Guild rail | Folder settings | `feat/guild/components/modals/GuildFolderSettingsModal.tsx` | 7 |
| 43 | Channel settings | Full-screen settings, tabs by type and permission, delete item in the sidebar | `feat/channel/components/modals/ChannelSettingsModal.tsx`, `feat/user/components/settings_utils/ChannelSettingsConstants.ts`, `feat/channel/utils/ChannelSettingsModalUtils.ts` | In |
| 44 | Channel overview | Name, topic (≤ 1024), slowmode | `CT/ChannelOverviewTab.tsx`, `CT/channel_overview_tab/{ChannelOverviewTopicEditor,SlowmodeControl}.tsx` | In |
| 45 | Channel overview | Announcement channel switch (with the follower confirm) | `CT/ChannelOverviewTab.tsx` | In |
| 46 | Channel overview | Link channel URL | `CT/ChannelOverviewTab.tsx` | In |
| 47 | Channel overview | Voice: bitrate, participant limit, connection limit | `CT/channel_overview_tab/VoiceSettings.tsx` | In |
| 48 | Channel overview | Voice region | `CT/channel_overview_tab/RtcRegionSelect.tsx` | In |
| 49 | Channel overview | P2P switch | `VoiceSettings.tsx` (rollout-gated) | NP: no P2P calls in this client |
| 50 | Channel overview | Mature content section | `CT/channel_overview_tab/MatureContentSection.tsx` | 10 |
| 51 | Channel overview | Thread defaults (auto-archive, thread slowmode) | `feat/threads/components/ThreadDefaultsSection.tsx` | 10 |
| 52 | Channel overview | Forum and media overview (guidelines, require tag, default reaction, sort, layout, hide downloads, post slowmode) | `feat/forum/components/settings/ForumOverviewTab.tsx` | 10 |
| 53 | Channel overview | Forum tags editor | `feat/forum/components/settings/{ForumTagSettings,ForumTagEditModal}.tsx` | 10 |
| 54 | Category settings | Name; Permissions tab | same modal | In |
| 55 | Channel permissions | Overrides editor: add, tri-state, search, remove, set-all row | `CT/ChannelPermissionsTab.tsx`, `CT/channel_permissions_tab/*`, `DLG/shared/{AddOverridePopout,PermissionComponents}.tsx` | In |
| 56 | Channel permissions | "Sync with category" | `CT/channel_permissions_tab/SyncWithParentBanner.tsx` | In |
| 57 | Channel settings | Invites tab (list, create, copy, delete) | `CT/ChannelInvitesTab.tsx` | In |
| 58 | Channel settings | Webhooks tab | `CT/ChannelWebhooksTab.tsx`, `feat/webhook/components/WebhookListItem.tsx` | 10 |
| 59 | Channel menu | Edit channel / Edit category | `AM/items/{ChannelMenuData,CategoryMenuData}.tsx` | In |
| 60 | Channel menu | Delete channel / Delete category | `feat/channel/components/modals/ChannelDeleteModal.tsx`, `feat/channel/utils/ChannelDeleteModalUtils.ts`, `AM/items/CategoryMenuData.tsx` | In |
| 61 | Channel menu | Duplicate channel | `feat/channel/components/modals/ChannelDuplicateModal.tsx` | In |
| 62 | Sidebar | Drag to reorder channels and categories | `app/…/features/app/components/layout/{ChannelItem.tsx,ChannelListContent.tsx}`, `…/layout/utils/ChannelMoveOperation.ts`, `…/layout/dnd/ChannelReorderStateMachine.ts` | In |
| 63 | Member menu | Change nickname (own, others') | `feat/user/components/modals/{ChangeNicknameModal,BaseChangeNicknameModal}.tsx` | In |
| 64 | Member menu | Roles ▸ with checkboxes | `AM/items/GuildMemberMenuItems.tsx` (`ManageRolesMenuItem`) | In (#640) |
| 65 | Member menu | Timeout / Remove timeout | `feat/moderation/components/modals/{TimeoutMemberModal,RemoveTimeoutModal}.tsx`, `TimeoutMemberOptions.ts` | In |
| 66 | Member menu | Kick member | `feat/moderation/components/modals/KickMemberModal.tsx` | In |
| 67 | Member menu | Ban member | `feat/moderation/components/modals/BanMemberModal.tsx`, `feat/moderation/constants/BanDeleteMessageOptions.ts` | In |
| 68 | Voice participant menu | Timeout, Kick, Ban, Change nickname rows | `AM/items/VoiceParticipantMenuData.tsx` | In |
| 69 | Voice participant menu | Community mute / deafen, move, disconnect | same | Done (Daily use 21, 28, 36) |
| 70 | Message menu | Delete others' messages, pin, remove reactions | `feat/channel/components/MessageActionUtils.tsx` | Done (Text chat) |
| 71 | Threads | Archive, lock, edit, delete, pin post | `feat/threads/hooks/useThreadMenuData.tsx` | Done (Text chat 40) |
| 72 | Profile | Add and remove roles from the profile's role list | `feat/guild/components/RoleManagement.tsx` | 10 |
| 73 | Group DM | Change group nickname, make group owner, group invites | `feat/channel/components/modals/{ChangeGroupDMNicknameModal,GroupInvitesModal}.tsx` | 10 |
| 74 | Member menu | Staff controls, Debug user / member / channel / community | `AM/GuildMemberContextMenu.tsx` | 7 |
| 75 | Messages | Bulk delete by a moderator | the endpoint exists (`api/channel/controllers/MessageController.ts`); **the original has no UI for it** | NP: nothing to clone |
| 76 | Reports | Report a user or a community | `feat/moderation/components/report_flow/ReportFlowModal.tsx` | 10 |

Counts: **41 In**, **4 Done**, **27 deferred to 10**, **2 left to 7**, **2 not planned**.

Not in the original at all (looked for, not found): an AutoMod or safety-rules tab,
integrations other than webhooks, a community description in Overview, a list of a role's
members in the role editor, pagination of the ban list, a "private channel" switch in channel
settings (only in the create modal), a video quality field, a moderator bulk-delete UI, a guild
prune endpoint.

### 3.2 The settings screens

- `DesktopEntitySettingsView.tsx` is one layout used for communities and channels: a sidebar
  (category headings, tabs, a danger item at the bottom), the open tab's page, a close button,
  and the unsaved-changes bar. It is the same shape as user settings, which the native client
  already has (`fluxer-ui/src/screens/settings/`).
- Community tabs, in order, with their gate (`GuildSettingsConstants.ts`): Overview
  (MANAGE_GUILD), Roles (MANAGE_ROLES), Moderation (MANAGE_GUILD), Activity log
  (VIEW_AUDIT_LOG); "Expressions": Emoji, Stickers, Soundboard (CREATE_EXPRESSIONS or
  MANAGE_EXPRESSIONS); "Community": Explore (MANAGE_GUILD and discovery enabled on the
  instance), Vanity URL (MANAGE_GUILD and the `VANITY_URL` feature); "Integrations": Webhooks
  (MANAGE_WEBHOOKS); "People": Members (MANAGE_GUILD; closes the settings and opens the members
  page), Invites (MANAGE_GUILD), Bans (BAN_MEMBERS). "Delete community": the owner only, and
  never for the instance's stock community (`feat/guild/utils/GuildCommunityUtils.ts`).
- The menus open the settings when the user has any of MANAGE_GUILD, MANAGE_ROLES,
  VIEW_AUDIT_LOG, MANAGE_WEBHOOKS, MANAGE_EXPRESSIONS, CREATE_EXPRESSIONS, BAN_MEMBERS
  (`GuildMenuData.tsx`); "Community settings ▸" is a submenu with one row per permitted tab.
- Channel tabs (`ChannelSettingsConstants.ts`, `ChannelSettingsModalUtils.ts`): Overview
  (MANAGE_CHANNELS, or UPDATE_RTC_REGION on a voice channel), Permissions (MANAGE_ROLES),
  Invites (MANAGE_CHANNELS), Webhooks (MANAGE_WEBHOOKS). A category has Overview and
  Permissions; a link channel no Webhooks; forum and media no Invites. Sidebar danger item
  "Delete channel" / "Delete category" (MANAGE_CHANNELS).
- Unsaved changes (`UnsavedChanges.ts`): each tab registers `dirty`, `onReset`, `onSave`,
  `isSubmitting`; the bar says "You have unsaved changes." with "Reset" and "Save changes";
  switching tab, closing, or pressing "Delete community" while dirty flashes the bar and does
  nothing else. Forms re-sync from gateway updates while not dirty
  (`fluxer_app/src/lib/forms/RemoteFormReset.ts`).

### 3.3 Community Overview and Moderation

- One save: `PATCH /guilds/{id}` with only the changed fields
  (`feat/guild/utils/guild_tabs/GuildOverviewTabUtils.tsx`, `feat/guild/commands/GuildCommands.ts`).
  Body `GuildUpdateRequest` (`S/guild/GuildRequestSchemas.ts`): `name` 1–100, `icon`, `banner`,
  `splash`, `embed_splash` (data URI or null), `system_channel_id`, `system_channel_flags`
  (`SUPPRESS_JOIN_NOTIFICATIONS = 1 << 0`, `C/GuildConstants.ts`), `afk_channel_id`,
  `afk_timeout` 60–3600, `default_message_notifications` 0/1, `verification_level` 0–3,
  `mfa_level` 0/1, `explicit_content_filter` 0–2, `nsfw`, `content_warning_level`,
  `content_warning_text` ≤ 200, `splash_card_alignment`, `features`, `message_history_cutoff`,
  and the identity-check fields. The answer and `GUILD_UPDATE` carry the whole guild.
- **Feature switches have no endpoint of their own**: the client sends the **complete**
  `features` array; the server refuses a difference outside `INVITES_DISABLED`,
  `TEXT_CHANNEL_FLEXIBLE_NAMES`, `DETACHED_BANNER`, `CLONE_EMOJI_ENABLED`,
  `CLONE_STICKER_ENABLED`, `HIDE_OWNER_CROWN`, `VISITS_ENABLED` with
  `GUILD_FEATURE_NOT_TOGGLEABLE` (`api/guild/services/data/GuildOperationsService.ts`).
- Images: size limit the account's avatar limit, formats per `C/AssetFormatPolicy.ts`; the
  icon goes through the crop modal (`feat/expressions/components/modals/AssetCropModal.tsx`).
- Default notifications are forced to "Only mentions" and disabled for a large guild.
- Moderation: verification level NONE 0 / LOW 1 / MEDIUM 2 / HIGH 3 (NONE disabled for a
  discoverable guild), content filter DISABLED 0 / MEMBERS_WITHOUT_ROLES 1 / ALL_MEMBERS 2,
  2FA requirement NONE 0 / ELEVATED 1 shown to the owner only and disabled until the owner has
  2FA; changing `mfa_level` makes the server ask for the identity check.
- With `mfa_level` ELEVATED, a non-owner without an authenticator gets `TWO_FACTOR_REQUIRED`
  (400) on every moderation permission (`api/guild/services/GuildMfaEnforcement.ts`).

### 3.4 Roles

- Endpoints (`api/guild/controllers/GuildRoleController.ts`, `S/guild/GuildRoleSchemas.ts`):
  `POST /guilds/{id}/roles` `{name, color?, permissions?, icon_source_role_id?}` (the client
  sends `{name: "New role"}`); `PATCH /guilds/{id}/roles/{role}` `{name, color, permissions,
  hoist, mentionable, …}`; `DELETE …/{role}`; `PATCH /guilds/{id}/roles` `[{id, position}]`
  (204). Events `GUILD_ROLE_CREATE {role}`, `GUILD_ROLE_UPDATE {role}`, `GUILD_ROLE_DELETE
  {role_id}`, `GUILD_ROLE_UPDATE_BULK {roles}` (only the roles that changed). Limit 250
  (`MAX_GUILD_ROLES`).
- Duplicate (`AM/RoleContextMenu.tsx`: "Copy role ID", "Duplicate role", "Delete role"):
  create "{name} copy" (cut to 100) with `permissions & the user's permissions`, PATCH hoist and
  mentionable, then reorder it below the source.
- Edits are a `Map<roleId, RoleUpdate>` plus a pending order, saved together by the bar: one
  PATCH per changed role, then the order. Deleting asks a confirm in the editor and none in
  the context menu.
- Permission list (`generatePermissionSpec`, `PermissionUtils.ts`), groups in order —
  community-wide: ADMINISTRATOR, VIEW_AUDIT_LOG, MANAGE_GUILD, MANAGE_ROLES, MANAGE_CHANNELS,
  KICK_MEMBERS, BAN_MEMBERS, CREATE_INSTANT_INVITE, CHANGE_NICKNAME, MANAGE_NICKNAMES,
  CREATE_EXPRESSIONS, MANAGE_EXPRESSIONS, MANAGE_WEBHOOKS; channel access: VIEW_CHANNEL,
  VIEW_CHANNEL_MEMBERS; messages and media: SEND_MESSAGES, SEND_TTS_MESSAGES, MANAGE_MESSAGES,
  PIN_MESSAGES, EMBED_LINKS, ATTACH_FILES, READ_MESSAGE_HISTORY, MENTION_EVERYONE,
  USE_EXTERNAL_EMOJIS, USE_EXTERNAL_STICKERS, ADD_REACTIONS, BYPASS_SLOWMODE, and, where
  threads are active for the guild, CREATE_PUBLIC_THREADS, CREATE_PRIVATE_THREADS,
  SEND_MESSAGES_IN_THREADS, MANAGE_THREADS; moderation: MODERATE_MEMBERS; audio and video:
  CONNECT, SPEAK, STREAM, USE_VAD, PRIORITY_SPEAKER, USE_SOUNDBOARD, USE_EXTERNAL_SOUNDS,
  MUTE_MEMBERS, DEAFEN_MEMBERS, MOVE_MEMBERS, UPDATE_RTC_REGION. Titles and descriptions:
  `PermissionLabelDescriptors.ts`. Thread bits are masked out of what is saved when threads are
  not active.
- Hierarchy (`GuildRolesTab.tsx`, `feat/permissions/hooks/useRoleHierarchy.ts`,
  `PermissionUtils.isRoleHigher`/`getHighestRole`; server
  `api/guild/services/GuildRoleService.ts`): the owner is never restricted; a role is locked
  when the user lacks MANAGE_ROLES or the user's highest role is not above it (higher position
  wins; equal positions: the lower id is higher); @everyone is never locked and never dragged;
  a non-owner cannot grant a permission they do not have, and cannot remove one in a way that
  takes it from themselves (`wouldRemoveOwnPermission`); in a reorder, roles the user cannot
  manage keep their place. The server answers a violation with `MISSING_PERMISSIONS` (403) —
  there is no separate hierarchy code — and a concurrent reorder with the role-order lock's
  `ResourceLockedError` (`GuildRoleService.ts:450-453`): HTTP 423, code `GENERAL_ERROR`,
  `Retry-After: 2`, which the original does not send again (`RESOURCE_LOCKED`, the 429 of
  `RetryingLock.ts`, is a different lock the reorder does not use).
- @everyone: the colour field and the permission list, as the original (`RoleEditor.tsx:162` renders
  the colour outside the `isEveryone` guards, `GuildRoleService.ts:807` saves it); the server ignores
  name, hoist and mentionable for it.

### 3.5 Members, moderation, bans, invites

- Member menu (`AM/GuildMemberContextMenu.tsx`; gating
  `feat/guild/utils/GuildModerationCapabilityUtils.ts`), the rows this sub-project adds, in the
  original's groups: group 2 "Change nickname" (self with CHANGE_NICKNAME and not timed out;
  others with MANAGE_NICKNAMES and `canManageTarget`); group 6 "Transfer ownership" (the user
  is the owner, the target is neither the user nor a bot), "Timeout" / "Remove timeout"
  (MODERATE_MEMBERS, `canManageTarget`, the target is not an administrator), "Kick member"
  (KICK_MEMBERS, `canManageTarget`), "Ban member" (BAN_MEMBERS, `canManageTarget`); group 7
  "Roles ▸": every role but @everyone as a checkbox, enabled with MANAGE_ROLES and
  `canManageRole`, `PUT`/`DELETE /guilds/{g}/members/{u}/roles/{r}` on each click; without
  MANAGE_ROLES the read-only list Daily use built. `canManageTarget`: not oneself, the owner
  manages everyone, nobody manages the owner, otherwise the user's highest role is above the
  target's.
- Change nickname: ≤ 32; `PATCH /guilds/{g}/members/@me {nick}` for oneself, `…/members/{u}
  {nick}` for others; empty clears.
- Timeout (`TimeoutMemberModal.tsx`, `TimeoutMemberOptions.ts`): 60 seconds, 5 minutes, 10
  minutes, 1 hour (default), 1 day, 1 week; reason ≤ 512; `PATCH …/members/{u}
  {communication_disabled_until: ISO, timeout_reason}`; remove: `{communication_disabled_until:
  null}`. Server limit 365 days.
- Kick (`KickMemberModal.tsx`): a confirm, **no reason field**; `DELETE /guilds/{g}/members/{u}`.
- Ban (`BanMemberModal.tsx`): duration Permanent (0), 1 hour, 12 hours, 1 day, 3 days, 5 days,
  1 week, 2 weeks, 1 month (30 days), Custom (60 s – 63 072 000 s); delete message history
  0 / 1 h / 6 h / 12 h / 24 h (default) / 3 d / 7 d; reason ≤ 512; `PUT /guilds/{g}/bans/{u}
  {delete_message_seconds, reason, ban_duration_seconds}`; events `GUILD_BAN_ADD {guild_id,
  user: {id}}` then `GUILD_MEMBER_REMOVE`.
- Reasons travel in the body (`reason`, `timeout_reason`). The server also reads an
  `X-Audit-Log-Reason` header on every route (`api/middleware/AuditLogMiddleware.ts`); the web
  client does not send it for the actions built here (§17 Q8).
- Bans tab: `GET /guilds/{id}/bans` → `[{user, reason, moderator_id, banned_at, expires_at}]`,
  the whole list; client-side search over display name, username, tag and reason; row menu
  "View details" (Reason, Banned on, Banned by) and "Revoke ban" (confirm, `DELETE
  /guilds/{id}/bans/{user}`, event `GUILD_BAN_REMOVE`).
- Invites tab: `GET /guilds/{id}/invites` (MANAGE_GUILD); columns Inviter, Channel, Code, Uses
  (`uses/max_uses`), Created or Expires (a toggle; a countdown); row actions "Copy invite
  link", "Revoke invite" (`DELETE /invites/{code}`; event `INVITE_DELETE {code, channel_id,
  guild_id}`); "Pause invites" toggles the `INVITES_DISABLED` feature through the guild PATCH
  with a confirm. Invites are not created here ("go to a channel and use the invite button").
- Members page: route `/channels/{guild}/members`, in the main area in place of a channel;
  `POST /guilds/{id}/members-search` (`S/guild/GuildMemberSearchSchemas.ts`,
  `api/guild/controllers/GuildMemberSearchController.ts`: any of MANAGE_GUILD, MANAGE_ROLES,
  MANAGE_NICKNAMES, BAN_MEMBERS, MODERATE_MEMBERS, KICK_MEMBERS; invite details only with
  MANAGE_GUILD) with `query` (≤ 100; "Search by username or ID", 300 ms debounce), `limit`
  (page sizes 12 / 25 / 50 / 100, default 25), `offset`, `role_ids` (≤ 10), `joined_at_gte/lte`,
  `sort_by: "joinedAt"`, `sort_order`; answer `{members, page_result_count,
  total_result_count, indexing}` — while `indexing` the page polls every 5 s. Columns Name,
  Member since, Joined Fluxer, Join method, Roles; date filter past 1 hour / 24 hours / 7 days
  / 2 weeks / 3 weeks / 4 weeks / 3 months / Custom range…; up to 7 page buttons; the row's "…"
  and right-click open the member menu.

### 3.6 Channel settings, deletion, duplication

- Overview saves with `PATCH /channels/{id}` (`feat/channel/commands/ChannelCommands.ts`,
  `S/channel/ChannelRequestSchemas.ts`): `name` 1–100 ("Category name" for a category; text
  channel names are normalised unless the guild has `TEXT_CHANNEL_FLEXIBLE_NAMES` — #663 built
  the normalisation), `topic` ≤ 1024, `rate_limit_per_user` 0–21600 with slider stops 0, 5, 10,
  15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 21600 s, `url` (link channel, ≤ 1024),
  `type` 0 ↔ 5 (the announcement switch; turning it off first asks `GET
  /channels/{id}/follower-stats` and confirms), voice: `bitrate` 8 kbps to the guild's maximum
  (96, or 128 / 256 / 384 with the `AUDIO_BITRATE_*` features; `C/GuildConstants.ts`
  `getMaxVoiceChannelBitrate`; default 64; sent in bit/s), `user_limit` 0–99,
  `voice_connection_limit` 1–100 (default 5), `rtc_region` (needs UPDATE_RTC_REGION;
  "Automatic" = null; options from `GET /channels/{id}/rtc-regions`, which `fluxer-api` already
  has). Event `CHANNEL_UPDATE`.
- The topic editor offers emoji, mention and channel autocomplete; the native field is a plain
  multi-line text field (§13).
- Delete (`ChannelDeleteModalUtils.ts`, `CategoryMenuData.tsx`): a confirm with a danger
  button; a category's confirm counts its channels, which are not deleted but lose their
  parent; `DELETE /channels/{id}` (no identity check for a guild channel); event
  `CHANNEL_DELETE`. If the deleted channel is open, the client goes to the guild's first
  channel.
- Duplicate (`ChannelDuplicateModal.tsx`): a name field (1–100) prefilled with the source's;
  `POST /guilds/{id}/channels` with the source's type, parent, url, bitrate, user limit,
  connection limit and all overwrites; Shift on the menu row skips the dialog.
- Invites tab: `GET /channels/{id}/invites`, the same rows as the community's, "Create invite"
  opening the invite modal Daily use built, and the pause switch for MANAGE_GUILD.

### 3.7 Permission overrides

- `ChannelPermissionsTab.tsx`: a list of overrides (roles by position, then members, then
  @everyone last), the selected one's permissions on the right, each Deny / "Neutral (inherit)"
  / Allow (`getPermissionState`, `PermissionComponents.tsx`), a header row that sets all at
  once, a search box, "Remove override" (not for @everyone), right-click "Delete role" /
  "Delete user" (`OverwriteContextMenu.tsx`).
- "Add override" (`AddOverridePopout.tsx`, `AddOverrideMemberSearch.ts`): one search over roles
  (by position, those already present hidden) and members (cached, plus a server search); a new
  override starts with nothing allowed or denied.
- Permissions shown (`generateChannelPermissionSpecs`): every type gets channel access
  (VIEW_CHANNEL, VIEW_CHANNEL_MEMBERS) and channel management (CREATE_INSTANT_INVITE,
  MANAGE_CHANNELS, MANAGE_ROLES, MANAGE_WEBHOOKS); text, announcement and link add messages and
  media (SEND_MESSAGES, MANAGE_MESSAGES, PIN_MESSAGES, EMBED_LINKS, ATTACH_FILES,
  READ_MESSAGE_HISTORY, MENTION_EVERYONE, USE_EXTERNAL_EMOJIS, USE_EXTERNAL_STICKERS,
  ADD_REACTIONS, BYPASS_SLOWMODE; plus the thread bits where threads are active, without
  CREATE_PRIVATE_THREADS on announcement); voice and category add audio and video (CONNECT,
  SPEAK, STREAM, USE_VAD, PRIORITY_SPEAKER, USE_SOUNDBOARD, USE_EXTERNAL_SOUNDS, MUTE_MEMBERS,
  DEAFEN_MEMBERS, MOVE_MEMBERS, UPDATE_RTC_REGION); a category has both groups. Forum and media
  channels have their own relabelled group (sub-project 10; until then they show the common
  groups only).
- Rules: editing needs MANAGE_CHANNELS and MANAGE_ROLES; a non-owner cannot set a bit they do
  not hold in the channel, nor change an override so that they lose a permission themselves.
- Save: **one `PATCH /channels/{id}` with the full `permission_overwrites` array** `[{id,
  type: 0 role | 1 member, allow, deny}]`, an untouched @everyone (0/0) left out
  (`ChannelCommands.updatePermissionOverwrites`). The per-override `PUT`/`DELETE
  /channels/{id}/permissions/{id}` exist on the server and are **not used by the web client**
  (§17 Q5).
- Sync (`SyncWithParentBanner.tsx`): shown when the channel has a category; "synced" means the
  two override sets are equal; "Sync with category" replaces the channel's overrides with the
  category's through the same PATCH.

### 3.8 Reordering channels

- Drag (`ChannelItem.tsx`, react-dnd): only with MANAGE_CHANNELS; a channel can be dropped
  before or after a channel, on a category (its end), or in the space above the first category
  (no parent); a category only among categories. `ChannelMoveOperation.ts` turns a drop into
  `{id, parent_id, preceding_sibling_id, position}`.
- Request (`feat/guild/commands/GuildCommands.ts` `moveChannel`): `PATCH /guilds/{id}/channels`
  with **one** element `[{id, parent_id, preceding_sibling_id, lock_permissions: false,
  position}]`, retried up to 5 times; 204; event `CHANNEL_UPDATE_BULK {channels}`
  (`api/guild/controllers/GuildChannelController.ts`). `lock_permissions` is always false:
  moving a channel into a category does not change its overrides.
- Limits: 500 channels per guild, 50 per category (`C/LimitConstants.ts`).

### 3.9 Delete community, transfer ownership, identity check

- Delete (`GuildDeleteModal.tsx`): a plain confirm ("I changed my mind" / the danger button),
  no name to type; `POST /guilds/{id}/delete` `{}`; event `GUILD_DELETE`.
- Transfer (`TransferOwnershipModal.tsx`): from the member menu; `POST
  /guilds/{id}/transfer-ownership {new_owner_id}`; the answer and `GUILD_UPDATE` carry the new
  `owner_id`.
- Identity check ("sudo"; `RestTransport.ts`, `SudoPrompt.tsx`, `SudoVerificationModal.tsx`,
  `AuthSudo.ts`; server `api/middleware/SudoModeMiddleware.ts`,
  `api/auth/services/SudoVerificationService.ts`, `S/auth/AuthSchemas.ts`
  `SudoVerificationSchema`): the request is sent as is; the server answers 403
  `SUDO_MODE_REQUIRED`; the client opens the verification modal and repeats the request with
  the verification fields merged into its body — `{password}` for an account without 2FA,
  `{mfa_method: "totp", mfa_code}` with an authenticator (also `webauthn` and `email_code`,
  sub-project 10). A wrong answer is a 400 `INVALID_FORM_BODY` whose error path is one of the
  verification fields; the modal shows it and asks again (twice at most, then the request
  fails). A successful answer carries the header `X-Fluxer-Sudo-Mode-JWT`; the client keeps it
  **in memory** for 4.5 minutes and sends it on later requests so they are not asked again.
  Used here by: delete community, transfer ownership, changing `mfa_level`.

## 4. Architecture

Same shape as Daily use: `fluxer-proto` types first with server-shaped fixtures, `fluxer-api`
endpoints, `fluxer-core` decides everything in pure reducers and selectors, `fluxer-ui` draws
models and emits actions, `apps/fluxer` executes effects.

```
fluxer-ui ──UserAction::Admin(..)──▶ fluxer-core::admin::{perms, form, guild, roles, members,
   ▲                                    bans, invites, channel, overwrites, reorder, sudo}
   │                                         │ Effect::Api(ApiRequest::…), Effect::Schedule
   └── &App ◀── CoreEvent::{Gateway, Api} ◀── apps/fluxer (admin_rt: one fluxer-api call each,
                                               the sudo token, the image data URIs)
```

New core module `fluxer-core::admin`, one file per area, one state value `app.admin`:

- `admin::perms` — the rules every other part asks, and nothing else reads roles to decide
  them: `highest_role`, `is_role_higher`, `can_manage_role`, `can_manage_target`,
  `is_role_locked`, `grant_block(app, guild, permission) -> Option<DisabledReason>`,
  `would_remove_own_permission`, `settings_tabs(app, guild) -> Vec<GuildTab>`,
  `channel_tabs(app, channel)`, `moderation_caps(app, guild, user) -> ModerationCaps`, and the
  permission specs (`guild_permission_spec`, `channel_permission_spec(kind)`: groups, titles,
  descriptions).
- `admin::form` — the unsaved-changes machinery shared by every tab: a draft over a server
  value, dirty test, reset, save in flight, re-sync from the gateway while clean, and the
  "flash" request when navigation is blocked.
- `admin::guild` (Overview, Moderation, pause invites, delete, transfer), `admin::roles`,
  `admin::members` (nickname, roles, timeout, kick, ban, the members page), `admin::bans`,
  `admin::invites` (lists and revoke), `admin::channel` (Overview, delete, duplicate),
  `admin::overwrites`, `admin::reorder`, `admin::sudo`.
- `fluxer-core::menus` gains the administration rows (§3 rows 36, 59–61, 63–68) in the
  original's positions; the menus stay pure selectors.

Existing pieces reused, not duplicated: `ApiRequest::{EditChannel, DeleteChannel,
UpdateMemberVoice, CreateChannelInvite, FetchChannelInvites, PatchUserSettings}` and #663's
create-channel request and name normalisation; `chat::Confirm` and the generic confirm modal;
`invites::invite_modal` for "Create invite"; the image pick, check and crop of the group DM icon
and community creation (`chat::dms::check_group_icon`, Daily use 37a) for the icon and banner;
`fluxer_api::voice::rtc_regions`; the settings screen layout of
`fluxer-ui/src/screens/settings/` and its `Choice` rows.

`fluxer-ui` gains `screens/entity_settings/` (the shell and every tab), `screens/main/members_page/`,
the moderation modals, and two widgets: `widgets::reorder` (drag a row of a vertical list to a
gap or onto a row) and `widgets::color_field`. `apps/fluxer` gains `admin_rt.rs`, next to
`dailyuse_rt.rs`, so `runtime.rs` only routes to it.

No new crate; no new dependency expected.

## 5. Protocol (`fluxer-proto`, `fluxer-api`, `fluxer-gateway`)

All shapes from the vendored `spec/openapi.json` (ba98441b4) and the schema files of §3; each
gets a fixture copied from the server source and a `spec_contract` entry.

- `Guild` gains `afk_channel_id`, `afk_timeout`, `system_channel_flags`,
  `default_message_notifications`, `verification_level`, `mfa_level`,
  `explicit_content_filter`, `splash`, and keeps `features` as strings with typed constants
  for the seven toggleable ones; enums with `Unknown` fallbacks.
- `GuildUpdateRequest` (only set fields; nullable ones as `Option<Option<_>>`; `features` whole;
  flattened `SudoVerification`), `GuildDeleteRequest`, `TransferOwnershipRequest {new_owner_id}`
  with `SudoVerification { password, mfa_method, mfa_code }` (the other methods' fields are not
  modelled until sub-project 10).
- Roles: `RoleCreateRequest`, `RoleUpdateRequest`, `RolePosition {id, position}`;
  `GatewayEvent::GuildRoleUpdateBulk { guild_id, roles }` (listed by name only today).
- Channels: `Channel` gains `rtc_region`, `voice_connection_limit`, `url` if #663 did not add
  it; `ChannelUpdateRequest` (the guild-channel fields of §3.6 and `permission_overwrites`;
  the existing `EditChannelRequest` stays the group-DM body), `ChannelPosition {id, position,
  parent_id: Option<Option<_>>, preceding_sibling_id, lock_permissions}`, `FollowerStats`;
  `GatewayEvent::ChannelUpdateBulk { channels }`.
- Members: `MemberUpdateRequest { nick: Option<Option<String>>, roles,
  communication_disabled_until: Option<Option<Timestamp>>, timeout_reason }` (the voice fields
  stay in `MemberVoicePatch`), `BanCreateRequest {delete_message_seconds, reason,
  ban_duration_seconds}`, `GuildBan {user, reason, moderator_id, banned_at, expires_at}`,
  `MemberSearchRequest`, `MemberSearchResponse`, `MemberSearchResult` (join source and invite
  code included); `GatewayEvent::{GuildBanAdd, GuildBanRemove, InviteCreate, InviteDelete}`
  typed.
- Error codes as typed constants: `SUDO_MODE_REQUIRED` (exists), `SUDO_SECOND_FACTOR_REQUIRED`,
  `TWO_FACTOR_REQUIRED`, `MISSING_PERMISSIONS`, `RESOURCE_LOCKED`, `MAX_GUILD_ROLES`,
  `MAX_GUILD_CHANNELS`, `MAX_CATEGORY_CHANNELS`, `USER_IS_NOT_BANNED`,
  `GUILD_FEATURE_NOT_TOGGLEABLE`, `CANNOT_REORDER_EVERYONE_ROLE`,
  `TIMEOUT_CANNOT_EXCEED_365_DAYS`, `MUST_ENABLE_2FA_BEFORE_REQUIRING_FOR_MODS`, `UNKNOWN_ROLE`,
  `UNKNOWN_MEMBER` (`C/ApiErrorCodes.ts`, `C/ValidationErrorCodes.ts`). A locked role reorder
  is not `RESOURCE_LOCKED` but the 423 `GENERAL_ERROR` of §3.4.
- `fluxer-api`: `update_guild`, `delete_guild`, `transfer_ownership`, `create_role`,
  `update_role`, `delete_role`, `update_role_positions`, `update_channel`,
  `update_channel_positions`, `follower_stats`, `update_member`, `update_own_member`,
  `add_member_role`, `remove_member_role`, `kick_member`, `ban_member`, `list_bans`,
  `unban_member`, `search_members`, `list_guild_invites`, `delete_invite`. The client gains one
  capability: a request may carry the sudo token header, and its answer reports the
  `X-Fluxer-Sudo-Mode-JWT` it received; neither is ever logged.
- `fluxer-gateway`: nothing; the new events are data.

## 6. Core

### 6.1 State

```text
app.admin: Admin {
  guild_settings:   Option<GuildSettings { guild_id, tab: GuildTab, overview: Form<OverviewDraft>,
                                           moderation: Form<ModerationDraft>, roles: RolesEditor,
                                           bans: Loadable<Vec<GuildBan>>, invites: Loadable<Vec<InviteMetadata>>,
                                           flash: u32 }>,
  channel_settings: Option<ChannelSettings { channel_id, tab: ChannelTab, overview: Form<ChannelDraft>,
                                             overwrites: OverwritesEditor, invites: Loadable<..>, flash: u32 }>,
  members_page:     Option<MembersPage { guild_id, query, filters, sort, page, size, result: Loadable<..> }>,
  moderation:       Option<ModerationModal::{Nickname, Timeout, RemoveTimeout, Kick, Ban, Transfer, BanDetails}>,
  reorder:          Option<PendingMove>,          // optimistic channel order until the server answers
  sudo:             Sudo { prompt: Option<SudoPrompt { request: ApiRequest, methods, error, attempts }>,
                           token: Option<(SudoToken, expires: Instant)> },
  toast, error
}
```

`Form<T> { server: T, draft: T, saving: bool, errors }`: `dirty() = draft != server`.
`RolesEditor { selected, edits: BTreeMap<RoleId, RoleEdit>, order: Option<Vec<RoleId>>, search }`.
`OverwritesEditor { selected, draft: Vec<PermissionOverwrite>, search, adding: Option<AddOverride> }`.
The sudo password and code are never stored: they pass through one `UserAction` into one
`ApiRequest` and are dropped (§12).

### 6.2 Rules (each a reducer or selector test)

- **Hierarchy**: §3.4's rules, table-tested over (owner, administrator, moderator, member) ×
  (role above, equal position with lower and higher id, below, @everyone) and for targets
  (self, owner, bot, higher, equal, lower, administrator).
- **Tabs**: `settings_tabs` gives exactly the tabs of §3.2 this sub-project builds, in order,
  for the user's permissions; the "Community settings ▸" submenu is that list; the row is
  absent when it is empty. Deferred tabs are omitted, not disabled.
- **Forms**: a field edit changes the draft only; "Save changes" sends only the changed fields
  and marks the form saving; the answer replaces `server` (and the draft, if it was not edited
  meanwhile); a failure keeps the draft and shows the server's message on the bar; "Reset"
  copies `server` to the draft; a gateway update replaces `server`, and the draft too when the
  form is clean; closing, switching tab or opening a danger action while dirty increments
  `flash` and does nothing else.
- **Features**: a switch that is a guild feature sends the guild's whole current `features`
  with the one name added or removed; no other name is ever added or dropped.
- **Roles**: create selects the new role when its `GUILD_ROLE_CREATE` arrives; edits and the
  order save together (one PATCH per changed role, then the order without @everyone and without
  locked roles); a locked role cannot be edited, dragged or dropped across; delete confirms from
  the editor and not from the context menu; `GUILD_ROLE_UPDATE_BULK` and the single events
  update the store for everyone, including a reorder made in another client.
- **Permission switches**: each has a `DisabledReason` or none, by §3.4; thread bits are shown
  and saved only where threads are active for the guild.
- **Member actions**: the rows and their conditions of §3.5; a role checkbox sends its PUT or
  DELETE at once, shows the change optimistically and reverts on failure; nickname, timeout,
  kick and ban open their modal, send on confirm, close on the answer, and show the original's
  failure text otherwise; the member disappears from lists through the gateway event, not the
  answer.
- **Bans and invites**: lists are fetched when their tab opens and updated by `GUILD_BAN_ADD|
  REMOVE` and `INVITE_CREATE|DELETE`; search is the original's client-side match; revoke
  confirms.
- **Members page**: every change of query (after 300 ms), filter, sort, page or size sends one
  search; a stale answer is dropped by its request id; `indexing` schedules a retry in 5 s.
- **Channel forms**: fields by channel type as §3.6; the name is normalised as #663 does;
  bitrate is clamped to the guild's maximum; the announcement switch off asks the follower
  confirm first.
- **Overrides**: tri-state per permission; a new override is 0/0; non-owner restrictions as
  §3.7; save sends the whole array with a 0/0 @everyone left out; "synced" is set equality with
  the category's overrides; "Sync with category" replaces the draft and saves.
- **Reorder**: a drop is turned into the original's one-element positions request; the sidebar
  shows the new order at once (`PendingMove`) and drops it when `CHANNEL_UPDATE_BULK` or a
  failure arrives; a category cannot be dropped inside a category; limits are checked before
  sending; nothing is draggable without MANAGE_CHANNELS.
- **Sudo**: any `ApiResult` failing with `SUDO_MODE_REQUIRED` for a request marked
  sudo-capable opens the prompt holding that request; submitting re-sends it with the
  verification fields; a verification failure shows the field error and asks again, at most
  twice; cancel fails the original action quietly; a token received is kept in memory until
  4.5 minutes later or logout and attached to sudo-capable requests.
- **Delete and transfer**: confirm, then the request through sudo; the guild goes away or
  changes owner through the gateway event; the settings close when the user loses the last
  permission that showed them.

## 7. Permission gating (summary)

| Surface | Shown when |
|---|---|
| "Community settings ▸", the settings screen | any tab of §3.2 is permitted |
| Overview, Moderation, Invites tab, Members page, pause invites | MANAGE_GUILD (2FA requirement: owner) |
| Roles tab | MANAGE_ROLES; each role and switch further by hierarchy |
| Bans tab | BAN_MEMBERS |
| Delete community, Transfer ownership | owner |
| Edit channel / category | MANAGE_CHANNELS (or UPDATE_RTC_REGION on a voice channel) |
| Channel Permissions tab | MANAGE_ROLES to open; MANAGE_CHANNELS and MANAGE_ROLES to edit |
| Channel Invites tab, Delete, Duplicate, drag to reorder | MANAGE_CHANNELS |
| Change nickname | self: CHANGE_NICKNAME and not timed out; others: MANAGE_NICKNAMES + hierarchy |
| Roles ▸ checkboxes | MANAGE_ROLES + `can_manage_role` per role |
| Timeout / Kick / Ban | MODERATE_MEMBERS / KICK_MEMBERS / BAN_MEMBERS + `can_manage_target` (timeout: target not an administrator) |

Permissions are computed from the store as today (`Guilds::guild_permissions`,
`permissions_in`); the server remains the authority, and every refusal reverts and explains.

## 8. UI (`fluxer-ui`)

Cloned from §3; every screen has a screenshot test against the devserver `serveradmin`
scenario and names the fork component and CSS file its dimensions came from.

- `screens/entity_settings/{mod,shell,bar}.rs` — the shared full-screen layout (sidebar,
  page, close, the unsaved-changes bar with its flash), reusing the user settings' navigation
  and row widgets; `guild/{overview,moderation,roles,role_editor,permissions,invites,bans}.rs`;
  `channel/{overview,voice,permissions,invites}.rs`.
- `screens/main/members_page/{mod,toolbar,table}.rs` in the main area.
- `screens/main/modals/{nickname,timeout,kick,ban,ban_details,transfer_ownership,delete_guild,
  delete_channel,duplicate_channel,sudo}.rs`; plain confirms through the generic confirm.
- `screens/main/menus/*` draw the new rows (they come from the core models); the sidebar and
  the roles list use `widgets::reorder`.
- `widgets::reorder` — press and move past a threshold starts a drag; a ghost row follows the
  pointer; a line marks the gap, a highlight a row that accepts a drop; Escape cancels; the
  list scrolls near its edges. `widgets::color_field` — the swatch, the hex field and the
  preset colours of the original's `ColorPickerField`.

## 9. Runtime, devserver

- `apps/fluxer/src/admin_rt.rs`: one `fluxer-api` call per new `ApiRequest`; images read
  through the existing `UploadReader` into data URIs; the sudo token kept by the runtime's API
  client wrapper and reported to the core as "have a token until T" (the core never sees the
  token itself); `--record` redacts the verification fields and the sudo header.
- `fluxer-devserver` `serveradmin` scenario (extends `dailyuse`): the guild "Forked" with the
  user as **owner**, and a second READY (`serveradmin_moderator`) where the user is a moderator
  below an "Admins" role, so hierarchy locks can be shown; five roles; categories with
  overrides (one channel synced, one not); members including one timed out, a bot and one
  above the user; three bans (one temporary); invites; an account flag for 2FA. REST: every
  endpoint of §5 with the server's validation limits and the events of §3, permission and
  hierarchy refusals for the moderator, `SUDO_MODE_REQUIRED` then acceptance of the scenario's
  password or code (wrong ones → the form error) with the token header, `members-search` with
  an `indexing` first answer when asked, the role-order lock's 423 `GENERAL_ERROR`
  (`Retry-After: 2`, §3.4) once on a flagged reorder.

## 10. Parity plan

- New `docs/parity/serveradmin.md`: one row per item of §3.1 and per menu row, with done /
  later (10) / later (7) / not planned + reason and the screenshot that shows it; added to
  `FEATURE_LISTS`; owners grow to `"9"` and `"10"`, `"9"` joins `FINISHED` at the end.
- `docs/parity/dailyuse.md`: the rows "Channel menu | Edit channel, Duplicate channel",
  "Delete channel", "Category menu | Edit category, Delete category", "Guild menu | Community
  settings ▸", "User menu | Change nickname", "Transfer ownership, Timeout / Remove timeout,
  Kick member, Ban member" and "Roles ▸" (#640) become `done`; the rows this spec defers
  ("Privacy settings", "Edit community profile", "Delete my messages", the leave switches,
  "Import Discord template", group DM administration) move from `later (7)` to `later (10)`.
- `docs/parity/voice.md`: "Participant menu | Timeout / remove timeout, Kick, Ban, Change
  nickname" becomes `done`. `docs/parity/textchat.md`: "Forum channel settings" moves to
  `later (10)`.
- `docs/parity/settings.toml` is about user settings and does not change, apart from the
  owner list.

## 11. Testing

| Layer | How |
|---|---|
| Protocol | A fixture per new request, answer and event, shaped like the server; nullable-versus-absent tests for every `Option<Option<_>>`; `spec_contract` against the vendored document; proptests that arbitrary guild, ban and member-search JSON never panics. |
| API | wiremock: each endpoint's method, path and body; the sudo header sent and read; 204 answers; error codes. |
| Core | Reducer and selector tests for every rule of §6.2; table tests for hierarchy, tabs per permission set, menu rows per (permissions × target), permission specs per channel type, disabled reasons; proptests: any sequence of form edits, saves, failures and gateway updates ends at the server's state when clean; any sequence of drops gives a valid order. |
| UI | Headless model tests per screen; goldens (Linux, lavapipe) for every tab, modal and menu, including locked and disabled states; `widgets::reorder` driven by synthetic pointer events. |
| Devserver | The scenario parses with the proto types; each endpoint emits its event; refusals for the moderator. |
| Whole app | Devserver end to end (acceptance task), as owner and as moderator. |
| Live | Charles's checklist (§2) against an Electron client, on a throwaway community. |

## 12. Security and privacy

- The sudo password and authenticator code exist only in the text field, one action and one
  request body; they are not stored in `App`, not persisted, not logged, and redacted from
  `--record`. The sudo token is held in memory by the runtime only, never written to disk, and
  dropped on logout.
- Ban and timeout reasons are user text sent to the server; they are not logged above debug.
- Destructive actions (delete channel, category, role, community; kick; ban; transfer; revoke)
  always confirm where the original confirms, and never on a Shift bypass except "Duplicate
  channel", which the original lets Shift skip.
- The client never hides a refusal: a 403 shows the original's text, so a stale permission in
  the store cannot make an action look done.

## 13. Divergences from the original (deliberate)

- The topic field is a plain multi-line field without emoji, mention and channel autocomplete.
- Forum and media channels open channel settings with Permissions (common groups) and no
  Overview until sub-project 10; their "Edit channel" row is shown only when a tab is available.
- Deferred tabs and fields are omitted, not shown disabled.
- The identity check offers password and authenticator code only; an account that has only a
  passkey gets the original's "no supported methods" text.
- The permission lists have one layout (the original's default), no dense or two-column toggle.

## 14. Risks and what could not be verified

- **Drag and drop does not exist in the client.** iced has no drag-and-drop primitive and the
  sidebar is not built for it; `widgets::reorder` is the largest unknown of the plan and has
  its own task before anything depends on it (§17 Q6 gives the fallback).
- `preceding_sibling_id` and `position` semantics were read from `ChannelMoveOperation.ts` and
  the controller, not observed on the wire; the first reorder task records a real request from
  the fork's own tests or a devtools capture if Charles provides one.
- The colour picker's exact presets and the permission descriptions were not copied into this
  spec; the tasks copy them from `ColorPickerField` and `PermissionLabelDescriptors.ts`.
- How the client learns that threads are active for a guild (the `threads` field of the guild
  payload, `feat/threads/state/ThreadGuilds.ts`) must match what Text chat already does; the
  permission-spec task checks it.
- Hierarchy for a target whose member record is not cached (a message author in a large
  guild): the rows are computed from what the store has; the task fetches the member before
  showing moderation rows if it is missing, as the profile popout already does.
- The members page's server search may report `indexing` for a long time on a fresh instance.
- The stock community check (`GuildCommunityUtils.ts`) depends on instance configuration that
  the native client may not read yet.
- Nothing here was run against the live server; the live checklist needs a throwaway community.

## 15. Issues closed

#640 (member roles from the user menu). #663 is built on, not closed here. Follow-ups this
touches without closing: #558 (the guild's default notification level is now in the model),
#210 (role icons, sub-project 10), #195 (member list windows).

## 16. Sub-project 10 — "Server administration: content and records" (contents)

Deferred from this spec, each with its reason:

| Item (§3.1 row) | Reason for deferral |
|---|---|
| Activity log (22) | Read-only and large: ~45 action types each with its own sentence and change rendering; nobody is blocked without it. |
| Emoji, Stickers, Soundboard tabs (23–25) | Upload, resize and trim pipelines; sounds can already be uploaded from the picker; an owner does this rarely compared with channels and roles. |
| Webhooks tabs and followed channels (28, 58) | Integrations are set up once; needs avatar upload and the channel move. |
| Forum and media overview, tags, thread defaults (51–53) | A family of forum-only fields and a tag editor; depends on the emoji picker in a modal. |
| Vanity URL, Explore (26, 27) | Feature- and instance-gated; unused on a self-hosted instance without discovery. |
| Role icon, custom hoist order, layout toggles, message history threshold (18–21) | Refinements of the Roles tab; role icons also need drawing next to names (#210). |
| Splash images, alignment and invite preview; guild visits (5, 9) | The client has no invite page, splash or preview to show them on (#212, Daily use §17 Q11). |
| Mature content and content warnings (12, 50) | The client has no mature-content gate at all; the fields would set what it cannot honour. |
| Privacy settings, Edit community profile (38, 39) | Per-community member profile and privacy: user-side settings, not administration. |
| Delete my messages and the leave switches (40) | Only needs the identity check built here; small, but not administration of a community. |
| Identity check by email code, passkey, SSO (35) | Email code needs the ticket flow, passkeys a platform authenticator; password and code cover the accounts on the instance. |
| Template import (41), report user / community (76), group DM administration (73), profile role editing (72) | Outside "what an owner does most often". |

## 17. Questions for Charles (non-blocking; the recommended choice is what gets built)

- **Q1 — Split and numbers.** The inventory is 76 items. Recommended: two sub-projects, **9
  "Server administration"** (this spec, 41 items: channels, permissions, roles, members,
  community settings, delete and transfer) and **10 "content and records"** (§16). Alternative:
  one sub-project of about 80 tasks.
- **Q2 — Which checkout is the original.** Recommended: `~/src/fluxer-soundboard` (`main`,
  ba98441b4), as every earlier spec and the vendored OpenAPI document. Alternative:
  `~/src/fluxer` as the brief said — it is on `old-main-wip`, three weeks and 2 838 commits
  behind, and would describe a client the instance no longer serves.
- **Q3 — Identity check methods.** Recommended: password and authenticator code now, the rest
  in 10. Alternative: add email code now (one more request and screen).
- **Q4 — Settings as a full screen.** Recommended: clone the original's full-screen entity
  settings, reusing the user-settings layout. Alternative: a large modal (less code, not what
  the original looks like).
- **Q5 — Saving overrides.** Recommended: one channel PATCH with the whole array, as the web
  client. Alternative: the per-override PUT/DELETE endpoints (smaller requests, different
  audit-log entries from the original's).
- **Q6 — Reordering.** Recommended: real drag and drop in the sidebar and the roles list,
  through one shared widget. Fallback if the widget task fails its spike: "Move up", "Move
  down" and "Move to category ▸" menu rows over the same core move operation, drag and drop
  following in 10.
- **Q7 — Members.** Recommended: the members page in the main area, as the original.
  Alternative: a tab inside community settings.
- **Q8 — Reasons.** Recommended: reasons where the original has a field (ban, timeout), none
  for kick. The server reads an `X-Audit-Log-Reason` header on every route and
  the web client does not send it. Alternative: add an optional reason to kick and role
  changes through that header (useful, not parity).
- **Q9 — Forum channels before sub-project 10.** Recommended: Permissions tab only, Overview
  omitted. Alternative: a minimal Overview (name, guidelines) now.
- **Q10 — 2FA requirement switch.** Recommended: build it (owner only, identity check), since
  it changes what moderators can do; enrolling 2FA itself stays with account settings (7).
  Alternative: leave the switch to 10.
- **Q11 — Topic field.** Recommended: plain multi-line field. Alternative: embed the chat
  composer's editor for autocomplete (a large dependency inside a settings page).
- **Q12 — Live testing.** Recommended: Charles runs §2 on a throwaway community created for the
  purpose; nothing in the build contacts the live server. Alternative: none.
