# Server administration parity

Where the native client stands on every item of the original client that the Server
administration sub-project (9) covers (Server administration spec §3 "What the original does",
built as spec §8 "UI"), at the end of its UI work (Server administration plan, Task 34): every
row of the inventory (spec §3.1, numbered as there) and every menu row of spec §3.5 and §3.6.
What spec §16 defers is sub-project 10, "Server administration: content and records".
`docs/parity/dailyuse.md`, `docs/parity/voice.md` and `docs/parity/textchat.md` keep their own
rows of the same menus, moved as spec §10 says.

Status is one of:

- `done`: built; the last column names the native module and its screenshot test, and after
  "Partial:" what of the original is still missing, with its `follow-up` issue.
- `later (N)`: built by sub-project N of the program overview (10 =
  Server administration: content and records, with spec §16's reason; 13–20 = the follow-ups of User settings, Settings spec §4.2, with 20 = the parity remainder). Deferred tabs, fields
  and rows are omitted, not shown disabled (spec §13).
- `not planned`: will not be built; the last column says why.

`cargo xtask parity-check` (part of `cargo xtask ci`) checks this table as it checks the
others: every row has a status, a `later` names its sub-project, a `not planned` gives a
reason, and no row is left `later (9)` now that sub-project 9 has built its UI.
`crates/flaxative-ui/tests/screenshot_suite.rs` checks that every server-administration
screenshot (`SERVERADMIN_SCREENS`) is named here. Fork paths as in the spec (`feat/` =
`fluxer_app/src/features/`, `GT/` = `…/guild/components/modals/guild_tabs/`, `CT/` =
`…/channel/components/modals/channel_tabs/`, `DLG/` = `…/app/components/dialogs/`, `AM/` =
`…/ui/action_menu/`); native paths under `crates/flaxative-ui/src/` unless they name another
crate; screenshots are the golden images of `crates/flaxative-ui/tests/screenshots.rs`, with a
reference copy in `docs/screenshots/`. Every decision about roles and hierarchy is
`flaxative-core/src/admin/perms.rs`'s; the store's side of each screen is in
`flaxative-core/src/admin/`, the runtime's in `apps/flaxative/src/admin_rt.rs`.

## Shared pieces

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Settings screen | Full-screen entity settings: sidebar with the entity's name, tab rows, headings and a danger row; page at most 740 px wide; close button and Escape (`DLG/shared/DesktopEntitySettingsView.tsx`) | done | `screens/entity_settings/shell.rs` (Server admin 7); screenshot `entity_settings_shell` |
| Unsaved-changes bar | "You have unsaved changes.", Reset, Save changes in the header; a blocked navigation flashes it red for 300 ms (`DLG/shared/UnsavedChangesBannerContent.tsx`, `feat/user/hooks/useUnsavedChangesFlash.ts`) | done | `screens/entity_settings/bar.rs`, `flaxative-core/src/admin/form.rs` (Server admin 7, 11); screenshots `entity_settings_bar`, `entity_settings_bar_error`. The 250 ms swap between title and bar and the 200 ms colour fade (#777) |
| Reorder | Drag a row: threshold, ghost row, gap line, drop onto a row, Escape cancels, scroll near the edges (`ChannelReorderStateMachine.ts`, `RoleReorderStateMachine.ts`) | done | `widgets/reorder.rs` (Server admin 6, spec §17 Q6: real drag and drop); screenshots `reorder_dragging_gap`, `reorder_dragging_onto` |
| Form widgets | `ColorPickerField` (swatch, hex field, presets), tri-state Deny / Neutral / Allow buttons, the slowmode stop slider, form rows | done | `widgets/color_field.rs`, `widgets/tri_state.rs`, `widgets/slider.rs` (`stops`), `widgets/form.rs` (Server admin 8); screenshots `color_field`, `tri_state_buttons`, `stop_slider`, `form_rows` |

## Inventory (spec §3.1)

### Community settings, Overview and Moderation (rows 1–13, 22–28)

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Community settings | (1) Full-screen settings, sidebar of tabs filtered by permission and feature, "Delete community" danger item (`GuildSettingsModal.tsx`, `GuildSettingsConstants.ts`) | done | `screens/entity_settings/guild/mod.rs`, `flaxative-core/src/admin/perms.rs` `settings_tabs` (Server admin 9b, 23): Overview, Roles, Moderation, then "People" with Members (a link to the members page), Invites, Bans; tabs of sub-project 10 omitted; screenshots `guild_settings_overview`, `guild_settings_overview_moderator` (no danger row). "Delete community" never for the instance's stock community (#725) |
| Community settings | (2) Unsaved-changes bar (Reset / Save changes, flash on blocked navigation) | done | as "Unsaved-changes bar" above; a gateway update re-syncs a clean form and never overwrites a dirty one (`admin/form.rs`); screenshot `guild_settings_overview_dirty` |
| Overview | (3) Name, icon (crop ≥ 256², animated only with `ANIMATED_ICON`) (`GT/guild_overview_tab/…/BrandingSection.tsx`, `GuildIconUploadField.tsx`) | done | `screens/entity_settings/guild/overview.rs`, `flaxative-core/src/admin/guild.rs` (Server admin 11, 23); the round crop of Daily use 37a; screenshot `guild_settings_overview`. "Upload icon" and "Upload banner" open the source picker ("Change icon", "Change banner", `AssetSourceModal.tsx`) with "Upload a file" and its hint; an animated picture the community may use is confirmed first, as it cannot be cropped (#748). Where the community may use animated pictures (and the instance has GIFs) the source picker has the GIF provider's card (#1568): "Choose a GIF" hosts the GIF picker (`GifPickerSelectModal.tsx`, 31.125 rem, its previews loaded and playing as the expression picker's); the picked GIF's `gif`/`tinygif`/`nanogif` file is downloaded from the media host only (`ImageLoader::download`, within the field's limit, nothing kept), kept as a file (`LocalFiles::keep_downloaded`) and read as a picked file, so the animated-picture confirmation follows; a GIF that cannot be had says "That image is invalid. Try another one." (tests `crates/flaxative-ui/tests/guild_settings_overview_gif.rs`, `crates/flaxative-platform/tests/media_downloads.rs`). A server refusal naming fields shows under the name, icon or banner (`OverviewErrors`, #749) |
| Overview | (4) Banner (feature `BANNER`, 16:9 ≥ 960×540) and "Detached banner" (`GuildBannerUploadField.tsx`) | done | `guild/overview.rs`; screenshot `guild_settings_overview`. A still banner goes through "Crop banner" (16:9, the "Height" slider down to 32:9, at most 2048×1152; the shared crop step's rectangle, #747); an animated one goes as picked |
| Overview | (5) Invite splash, embed splash, splash card alignment, invite page preview (`GuildInviteSplashUploadField.tsx`, `GuildEmbedSplashUploadField.tsx`) | later (10) | the upload fields are not built; the splashes themselves show where the original shows them (the invite card's embed splash and the accept modal's splash, #632; the URLs of `media_urls::guild_splash` / `guild_embed_splash`, #212) |
| Overview | (6) Idle (AFK) channel and timeout 60 / 300 / 900 / 1800 / 3600 s (`IdleSettingsSection.tsx`) | done | `guild/overview.rs`; screenshot `guild_settings_overview` |
| Overview | (7) System channel, "Hide join messages" (`SystemWelcomeSection.tsx`) | done | `guild/overview.rs`; screenshot `guild_settings_overview` |
| Overview | (8) Default notifications (All messages / Only mentions; forced for large guilds) (`DefaultNotificationsSection.tsx`) | done | `guild/overview.rs` with the large-community notice; screenshot `guild_settings_overview` |
| Overview | (9) "Allow people to preview this community before joining" (`GuildVisitsSection.tsx`) | later (10) | no guild preview in this client (spec §16) |
| Overview | (10) Advanced: flexible text channel names, hide owner crown (`TextChannelNamesSection.tsx`, `OwnerCrownSection.tsx`) | done | `guild/overview.rs`, the folded "Advanced" section; `features` sent whole with exactly one name added or removed (`admin/guild.rs`); screenshot `guild_settings_overview` |
| Moderation | (11) Verification level, content filter (`GT/GuildModerationTab.tsx`) | done | `screens/entity_settings/guild/moderation.rs` (Server admin 11, 24); screenshot `guild_settings_moderation`. The helper texts are the email sign-in ones (the client does not know `usesUsernameSignIn`) |
| Moderation | (12) Mature content switch, content warning and its text | later (10) | the client has no mature-content gate; the fields would set what it cannot honour (spec §16) |
| Moderation | (13) 2FA requirement for moderators (owner only, identity check) | done | `guild/moderation.rs`, the identity check of row 34 (spec §17 Q10); screenshots `guild_settings_moderation`, `sudo_modal_totp` |
| Community settings | (22) Activity log (`GT/GuildAuditLogTab.tsx`) | later (10) | read-only and large: about 45 action types each with its own sentence (spec §16) |
| Community settings | (23) Emoji tab (`GT/GuildEmojiTab.tsx`) | later (10) | upload, resize and trim pipelines (spec §16) |
| Community settings | (24) Stickers tab (`GT/GuildStickersTab.tsx`) | later (10) | upload, resize and trim pipelines (spec §16) |
| Community settings | (25) Soundboard tab (`GT/GuildSoundboardTab.tsx`) | done | `screens/entity_settings/guild/soundboard.rs`, `flaxative-core/src/voice/soundboard.rs` (`guild_soundboard_tab`, `UserAction::LoadGuildSounds`; #1573): with `CREATE_EXPRESSIONS` or `MANAGE_EXPRESSIONS` on an instance with the soundboard; the search, "Sound slots", "Upload sound", the limits and the drop zone (with `CREATE_EXPRESSIONS`), each sound's preview, edit and delete (with its confirmation and the alert of a refused deletion), the no-slots alert, the empty, loading, failed and no-results states. Its dialogs are the soundboard popout's: the upload dialog asks for the name, volume and emoji before the trimmer (the original trims first); screenshots `guild_settings_soundboard`, `light_guild_settings_soundboard`, `guild_settings_soundboard_empty`, `guild_settings_soundboard_delete` |
| Community settings | (26) Explore (discovery) (`GT/GuildDiscoveryTab.tsx`) | later (10) | feature- and instance-gated, unused without discovery (spec §16) |
| Community settings | (27) Vanity URL (`GT/GuildVanityURLTab.tsx`) | later (10) | feature- and instance-gated (spec §16) |
| Community settings | (28) Webhooks tab, followed channels (`GT/GuildWebhooksTab.tsx`) | later (10) | integrations are set up once; needs avatar upload and the channel move (spec §16) |

### Roles (rows 14–21)

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Roles | (14) List, "Create role", delete, duplicate, role context menu (`GT/GuildRolesTab.tsx`, `RoleSidebar.tsx`, `RoleItem.tsx`, `AM/RoleContextMenu.tsx`) | done | `screens/entity_settings/guild/roles.rs`, `flaxative-core/src/admin/roles.rs` (Server admin 12, 25): the list in the sidebar with "Back to settings", locks on the roles the user may not manage (`admin/perms.rs`); screenshots `roles_tab`, `roles_tab_everyone`, `roles_tab_moderator_locked`, `role_context_menu` |
| Roles | (15) Drag to reorder, saved with the bar (`GT/RoleMoveOperation.ts`, `GuildRoleOrderUtils.ts`) | done | `guild/roles.rs` over `widgets/reorder.rs`, `admin/roles.rs` (the positions without @everyone and locked roles, after the PATCHes); screenshot `roles_tab_dragging`. A locked reorder is answered 423 `GENERAL_ERROR` (#722) |
| Roles | (16) Editor: name, colour, hoist, mentionable (`GT/guild_roles_tab/RoleEditor.tsx`) | done | `screens/entity_settings/guild/role_editor.rs` with `widgets/color_field.rs`; screenshots `roles_tab`, `roles_tab_everyone` (@everyone keeps its colour field, as the original: #746) |
| Roles | (17) Permission list: groups, search, "Clear permissions", disabled reasons (`PermissionUtils.ts`, `PermissionLabelDescriptors.ts`, `DLG/shared/PermissionComponents.tsx`) | done | `screens/entity_settings/permission_list.rs`, `flaxative-core/src/admin/perm_spec.rs`, `admin/perms.rs` (Server admin 10, 26); screenshots `role_permissions`, `role_permissions_search`, `role_permissions_moderator_disabled` |
| Roles | (18) Role icon, image or emoji (`RoleIconField.tsx`) | later (10) | a refinement of the Roles tab; icons also need drawing next to names (spec §16; #210) |
| Roles | (19) Custom hoist order and its reset | later (10) | a refinement of the Roles tab (spec §16) |
| Roles | (20) Dense / comfy and one / two column layout toggles (`PermissionLayout.ts`) | later (10) | the original's default layout only (spec §13, §16) |
| Roles | (21) "Message history threshold" (`MessageHistoryThresholdModal.tsx`) | later (10) | a refinement of the Roles tab (spec §16) |

### People, community (rows 29–42)

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| People | (29) Members page: search, filters, sort, pages, row menu (`GuildMembersPage.tsx`, `guild_members_page/*`) | done | `screens/main/members_page/` in the main area (spec §17 Q7), `flaxative-core/src/admin/members.rs` (Server admin 15, 28): 300 ms debounce, role and date filters, page sizes 12 / 25 / 50 / 100, up to 7 page buttons, polling while indexing, the member menu on "…" and right click; screenshots `members_page`, `members_page_filtered`, `members_page_indexing`, `members_page_empty`, `members_date_range_modal`. "…" opens a page-number field, the table scrolls sideways when narrow, the progress bar slides (#777). "Custom date range" takes its dates with the date and time picker (`widgets/date_time_picker.rs`: the calendar popover and its "Time" field, #1548) |
| People | (30) Invites tab: list, copy, revoke, pause invites (`GT/GuildInvitesTab.tsx`, `InviteListItem.tsx`, `DisableInvitesButton.tsx`) | done | `screens/entity_settings/guild/invites.rs`, `screens/entity_settings/invite_list.rs`, `flaxative-core/src/admin/invites.rs` (Server admin 14, 24); screenshots `guild_settings_invites`, `guild_settings_invites_paused` |
| People | (31) Bans tab: list, search, details, revoke (`GT/GuildBansTab.tsx`, `AM/BannedUserContextMenu.tsx`, `BanDetailsModal.tsx`) | done | `screens/entity_settings/guild/bans.rs`, `screens/main/modals/ban_details.rs`, `flaxative-core/src/admin/bans.rs` (Server admin 14, 24); screenshots `guild_settings_bans`, `ban_details_modal` |
| Community | (32) Delete community (`GuildDeleteModal.tsx`) | done | `flaxative-core/src/admin/guild.rs`, the delete modal of Server admin 33 behind the identity check; screenshot `delete_community_modal`. Never for the instance's stock community (`session.stock_community`, #725) |
| Community | (33) Transfer ownership (`TransferOwnershipModal.tsx`) | done | `screens/main/modals/transfer_ownership.rs` (Server admin 19, 33); screenshot `transfer_ownership_modal` |
| Community | (34) Identity check by password or authenticator code (`SudoVerificationModal.tsx`, `AuthSudo.ts`, `RestTransport.ts`) | done | `screens/main/modals/sudo.rs`, `flaxative-core/src/admin/sudo.rs`, the token in `apps/flaxative/src/admin_rt.rs` only (Server admin 4, 19, 22, 33; spec §12); screenshots `sudo_modal_password`, `sudo_modal_totp`, `sudo_modal_error` |
| Community | (35) Identity check by email code, passkey, SSO (`SudoSsoReauth.tsx`) | later (10) | email code needs the ticket flow, passkeys a platform authenticator (spec §16, §17 Q3); an account with neither password nor code gets the original's "No verification methods available" |
| Guild menu | (36) "Community settings ▸", submenu of the tabs the user may open (`AM/items/GuildMenuData.tsx`) | done | `flaxative-core/src/menus/guild.rs` (Server admin 20, 27); screenshot `guild_menu_settings_submenu` |
| Guild menu | (37) Create channel, Create category, and the private-channel step (`ChannelCreateModal.tsx`, `ChannelCreateAccessStep.tsx`, `CategoryCreateModal.tsx`) | done | `flaxative-core/src/channel_create.rs`, `screens/main/modals/channel_create.rs` (#663); screenshots in `dailyuse.md`. The "Private channel" switch and its "Add members or roles" step (#776) |
| Guild menu | (38) Privacy settings (`GuildPrivacySettingsModal.tsx`) | later (10) | per-community member privacy: a user-side setting (spec §16) |
| Guild menu | (39) Edit community profile | done | on every server (Community profiles 7, 12; #1092): Settings → Profile with that community as the scope (`UserAction::OpenCommunityProfile`); on a server with member cosmetics their sheet first, whose "Edit in Profile settings" leads there. The page is `docs/parity/profile.md`, "The community profile" |
| Guild / channel / DM menus | (40) Delete my messages; the same switch in the leave confirms (`LeaveConfirmModal.tsx`) | later (10) | needs the identity check built here; not administration of a community (spec §16) |
| Add a community | (41) Import a template (`TemplateImportForm.tsx`) | done | #1533 (Charles 2026-12-01, "Lets do the link then"); itemised in `dailyuse.md` ("Add a community") |
| Guild rail | (42) Folder settings (`GuildFolderSettingsModal.tsx`) | later (20) | guild folders (Settings spec D11); the parity remainder (Settings spec §4.2, #1243) |

### Channel settings (rows 43–62)

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Channel settings | (43) Full-screen settings, tabs by type and permission, delete item in the sidebar (`ChannelSettingsModal.tsx`, `ChannelSettingsConstants.ts`) | done | `screens/entity_settings/channel/mod.rs`, `flaxative-core/src/admin/channel.rs`, `admin/perms.rs` `channel_tabs` (Server admin 16, 29); forum and media channels get Overview, Permissions and Invites, as the original's `getAvailableTabs`; screenshots `channel_settings_overview_text`, `channel_settings_overview_category`, `channel_settings_overview_forum` |
| Channel overview | (44) Name, topic (≤ 1024), slowmode (`CT/ChannelOverviewTab.tsx`, `ChannelOverviewTopicEditor.tsx`, `SlowmodeControl.tsx`) | done | `screens/entity_settings/channel/overview.rs`, #663's name normalisation; screenshots `channel_settings_overview_text`, `stop_slider`. The topic is a plain multi-line field (spec §13, §17 Q11). Partial: the slowmode slider snaps to its stops (#716) |
| Channel overview | (45) Announcement channel switch, with the follower confirm | done | `channel/overview.rs` (`GET /channels/{id}/follower-stats` before turning it off); screenshot `announcement_off_confirm` |
| Channel overview | (46) Link channel URL | done | `channel/overview.rs`; screenshot `channel_settings_overview_link` |
| Channel overview | (47) Voice: bitrate, participant limit, connection limit (`VoiceSettings.tsx`) | done | `screens/entity_settings/channel/voice.rs` (Server admin 30); screenshot `channel_settings_overview_voice` |
| Channel overview | (48) Voice region (`RtcRegionSelect.tsx`) | done | `channel/voice.rs` with UPDATE_RTC_REGION, regions from `fluxer_api::voice::rtc_regions`; screenshot `channel_settings_voice_region_only`. Each region's flag; the search matches names and ids (#777) |
| Channel overview | (49) P2P switch (rollout-gated) | not planned | no P2P calls in this client |
| Channel overview | (50) Mature content section (`MatureContentSection.tsx`; now `AgeRestrictionSection.tsx` and `ContentWarningSection.tsx`) | done | forum and media channels: "Age restriction" (same as the category or the community, 18+, not 18+: `nsfw_override`) and "Content warning" (the inherited warning quoted, the switch, "Warning text" ≤ 200: `content_warning_level`, `content_warning_text`) in `channel/overview.rs`, `flaxative-core/src/admin/forum_settings.rs`; screenshots `channel_settings_overview_forum`, `channel_settings_overview_media`. Partial: text, voice and category Overviews do not have them yet (the model takes them as they are, `has_safety`); the client still shows no 18+ gate or content warning when a channel is opened (spec §16) |
| Channel overview | (51) Thread defaults: auto-archive, thread slowmode (`ThreadDefaultsSection.tsx`) | done | forum and media channels where threads are active: "Default hide after inactivity" (1 hour, 24 hours, 3 days, 1 week) and "Default thread slowmode" (the slowmode stops), `default_auto_archive_duration` and `default_thread_rate_limit_per_user`; screenshot `channel_settings_overview_forum`. Partial: text and announcement channels' (where the original shows them too) are not built |
| Channel overview | (52) Forum and media overview: guidelines, require tag, default reaction, sort, layout, hide downloads, post slowmode (`ForumOverviewTab.tsx`) | done | `channel/overview.rs`, `flaxative-core/src/admin/forum_settings.rs`: the name, "Post guidelines" (the topic, ≤ 4096); where threads are active "Require people to select tags when posting" (`REQUIRE_TAG`), "Default reaction" (the emoji button opens the picker's pick-one mode with the forum's emoji, "Remove" sends `null`), "Default sort order", "Default layout" (forum) or "Hide media download options" (media, `HIDE_MEDIA_DOWNLOAD_OPTIONS`), the thread defaults (row 51); "Slowmode for creating posts"; then rows 50's sections. One PATCH with the changed fields, the flags whole with the bits the client does not model kept; screenshots `channel_settings_overview_forum`, `channel_settings_overview_media` |
| Channel overview | (53) Forum tags editor (`ForumTagSettings.tsx`, `ForumTagEditModal.tsx`) | done | the list (emoji, name, the moderated lock, the pencil), "Add tag" (up to 20), and `channel/tag_editor.rs`: "Tag name" (≤ 50), "Emoji" (picker, "Remove"), "Only moderators can use this tag"; "Save" and "Delete tag" send at once (`POST`/`PUT`/`DELETE /channels/{id}/tags`, `fluxer_api::channels_admin`), a refusal toasts "Couldn't save the tag: …"; screenshots `channel_settings_overview_forum`, `channel_settings_tag_editor` |
| Category settings | (54) Name; Permissions tab | done | `channel/overview.rs` ("Category name"), `channel/permissions.rs`; screenshot `channel_settings_overview_category` |
| Channel permissions | (55) Overrides editor: add, tri-state, search, remove, set-all row (`CT/ChannelPermissionsTab.tsx`, `DLG/shared/AddOverridePopout.tsx`) | done | `screens/entity_settings/channel/permissions.rs`, `channel/add_override.rs`, `flaxative-core/src/admin/overwrites.rs` (Server admin 17, 31): one PATCH with the whole array (spec §17 Q5); screenshots `channel_permissions`, `channel_permissions_add_override`, `channel_permissions_moderator_disabled`, `channel_permissions_voice`. Partial: "Set all" also skips the bits the user may not remove from themselves (#774) |
| Channel permissions | (56) "Sync with category" (`SyncWithParentBanner.tsx`) | done | `channel/permissions.rs`; screenshots `channel_permissions_synced`, `channel_permissions_not_synced` |
| Channel settings | (57) Invites tab: list, create, copy, delete (`CT/ChannelInvitesTab.tsx`) | done | `screens/entity_settings/channel/invites.rs`, the shared `invite_list.rs`, "Create invite" opens Daily use's invite modal; forum and media channels have the tab too; screenshot `channel_settings_invites` |
| Channel settings | (58) Webhooks tab (`CT/ChannelWebhooksTab.tsx`) | later (10) | integrations are set up once; needs avatar upload (spec §16) |
| Channel menu | (59) Edit channel / Edit category (`AM/items/ChannelMenuData.tsx`, `CategoryMenuData.tsx`) | done | `flaxative-core/src/menus/channel.rs` (Server admin 20, 27); screenshots `channel_menu_admin`, `category_menu_admin` |
| Channel menu | (60) Delete channel / Delete category (`ChannelDeleteModal.tsx`, `ChannelDeleteModalUtils.ts`) | done | the generic confirm with its danger button; a category's confirm counts its channels; an open deleted channel goes to the guild's first channel; screenshots `delete_channel_confirm`, `delete_category_confirm` |
| Channel menu | (61) Duplicate channel (`ChannelDuplicateModal.tsx`) | done | `screens/main/modals/duplicate_channel.rs`; Shift on the row skips the dialog; screenshot `duplicate_channel_modal` |
| Sidebar | (62) Drag to reorder channels and categories (`ChannelItem.tsx`, `ChannelMoveOperation.ts`, `ChannelReorderStateMachine.ts`) | done | `screens/main/sidebar.rs` over `widgets/reorder.rs`, `flaxative-core/src/admin/reorder.rs` (Server admin 18, 32): the one-element positions body, the optimistic order dropped on `CHANNEL_UPDATE_BULK` or a failure; screenshots `sidebar_dragging_channel`, `sidebar_dragging_category` |

### Members and moderation (rows 63–76)

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Member menu | (63) Change nickname, one's own and others' (`ChangeNicknameModal.tsx`, `BaseChangeNicknameModal.tsx`) | done | `screens/main/modals/nickname.rs`, `flaxative-core/src/admin/members.rs` (Server admin 13, 27); screenshot `nickname_modal` |
| Member menu | (64) Roles ▸ with checkboxes (`ManageRolesMenuItem`) | done | `flaxative-core/src/menus/user.rs`, `admin/members.rs` `roles_menu` (#640, closed by Server admin 27); screenshot `member_menu_roles_checkboxes` |
| Member menu | (65) Timeout / Remove timeout (`TimeoutMemberModal.tsx`, `RemoveTimeoutModal.tsx`, `TimeoutMemberOptions.ts`) | done | `screens/main/modals/timeout.rs`; screenshot `timeout_modal`. A refusal shows above the buttons, not in a modal over this one |
| Member menu | (66) Kick member, a confirm without a reason (`KickMemberModal.tsx`) | done | the generic confirm (spec §17 Q8); screenshot `kick_confirm` |
| Member menu | (67) Ban member (`BanMemberModal.tsx`, `BanDeleteMessageOptions.ts`) | done | `screens/main/modals/ban.rs`; screenshot `ban_modal`. A refusal shows above the buttons, not in a modal over this one |
| Voice participant menu | (68) Timeout, Kick, Ban, Change nickname rows (`AM/items/VoiceParticipantMenuData.tsx`) | done | `screens/main/participant_menu.rs` from `menus::user::{change_nickname, moderation_rows}` (Server admin 27); the rows as screenshot `member_menu_moderation` |
| Voice participant menu | (69) Community mute / deafen, move, disconnect | done | Daily use 21, 28, 36; rows in `voice.md` |
| Message menu | (70) Delete others' messages, pin, remove reactions (`MessageActionUtils.tsx`) | done | Text chat; rows in `textchat.md` |
| Threads | (71) Archive, lock, edit, delete, pin post (`useThreadMenuData.tsx`) | done | Text chat 40; rows in `textchat.md` |
| Profile | (72) Add and remove roles from the profile's role list (`RoleManagement.tsx`) | later (10) | outside "what an owner does most often"; the member menu's Roles ▸ does it (spec §16) |
| Group DM | (73) Change group nickname, make group owner, group invites (`ChangeGroupDMNicknameModal.tsx`, `GroupInvitesModal.tsx`) | later (10) | group administration (spec §16) |
| Member menu | (74) Staff controls, Debug user / member / channel / community (`AM/GuildMemberContextMenu.tsx`) | later (20) | staff tools; developer mode itself is built (Settings 20); the parity remainder (Settings spec §4.2, #1243). Partial: the "Debug …" rows and dialogs are built (`flaxative-core/src/record_debug.rs`, `dailyuse.md` (c)–(f), #1243) |
| Messages | (75) Bulk delete by a moderator | not planned | the endpoint exists but the original has no UI for it: nothing to clone |
| Reports | (76) Report a user or a community (`ReportFlowModal.tsx`) | later (10) | outside "what an owner does most often"; reporting a message is built (Daily use 39) (spec §16) |

## Menu rows (spec §3.5, §3.6)

Each menu is a `flaxative_core::menus::MenuModel`, its rows in the original's groups and order,
each shown only with its permission (spec §7); the table tests are in `flaxative-core` (Server
admin 20).

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Guild menu | "Community settings ▸": Overview, Roles, Moderation, Members, Invites, Bans, each with its permission (`GuildMenuData.tsx`) | done | `menus/guild.rs`; screenshot `guild_menu_settings_submenu` |
| Channel menu | "Edit channel" (a tab to open: MANAGE_CHANNELS, or UPDATE_RTC_REGION on a voice channel), "Duplicate channel" (MANAGE_CHANNELS, a type the create request takes) in their own group after the notification rows (`ChannelMenuData.tsx`) | done | `menus/channel.rs`; screenshot `channel_menu_admin` |
| Channel menu | "Delete channel" (MANAGE_CHANNELS, red) in the last group | done | `menus/channel.rs`; screenshots `channel_menu_admin`, `delete_channel_confirm` |
| Category menu | "Edit category", "Delete category" (MANAGE_CHANNELS) in one group before the copy row (`CategoryMenuData.tsx`) | done | `menus/channel.rs`; screenshots `category_menu_admin`, `delete_category_confirm` |
| Member menu | "Change nickname" leading group 2: oneself with CHANGE_NICKNAME and not timed out, others with MANAGE_NICKNAMES and `canManageTarget` | done | `menus/user.rs` `change_nickname`; screenshot `member_menu_moderation` |
| Member menu | "Transfer ownership" (the owner; not oneself, not a bot) | done | `menus/user.rs` `moderation_rows`; screenshot `member_menu_moderation` |
| Member menu | "Timeout" / "Remove timeout" (MODERATE_MEMBERS, `canManageTarget`, the target not an administrator) | done | `menus/user.rs`; screenshot `member_menu_moderation` |
| Member menu | "Kick member" (KICK_MEMBERS, `canManageTarget`) | done | `menus/user.rs`; screenshots `member_menu_moderation`, `kick_confirm` |
| Member menu | "Ban member" (BAN_MEMBERS, `canManageTarget`) | done | `menus/user.rs`; screenshots `member_menu_moderation`, `ban_modal` |
| Member menu | "Roles ▸": every role but @everyone as a checkbox with MANAGE_ROLES and `canManageRole`; the read-only list without it | done | `admin/members.rs` `roles_menu`; screenshots `member_menu_roles_checkboxes`, `member_menu_moderator` (read-only, in `dailyuse.md`) |
| Voice participant menu | "Change nickname", "Timeout" / "Remove timeout", "Kick member", "Ban member" | done | `screens/main/participant_menu.rs` with the member menu's builders |
| Members page | Row "…" and right click: the member menu of the community | done | `admin/members.rs` `row_menu`; screenshot `members_page` |
| Role menu | "Copy role ID"; "Duplicate role" (MANAGE_ROLES); "Delete role" for a role the user may manage, not @everyone (`AM/RoleContextMenu.tsx`) | done | `admin/roles.rs` `context_menu`; screenshot `role_context_menu` |
| Banned user menu | "View details"; "Revoke ban" in red, with its confirm (`AM/BannedUserContextMenu.tsx`) | done | `admin/bans.rs` `row_menu`; screenshots `guild_settings_bans`, `ban_details_modal` |
| Override menu | "Copy role ID" for a role (@everyone too), "Copy user ID" for a member; "Delete role" / "Delete user" with MANAGE_CHANNELS and MANAGE_ROLES, never for @everyone (`OverwriteContextMenu.tsx`) | done | `admin/overwrites.rs` `row_menu`; screenshot `channel_permissions` (#777) |
