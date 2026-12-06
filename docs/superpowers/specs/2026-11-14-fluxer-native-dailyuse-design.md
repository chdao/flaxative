# Fluxer Native — Daily use design (sub-project 8)

Date: 2026-11-14
Status: written by an orchestrator sub-agent under Charles's standing instruction to keep going
until the native client has parity with the original. **Not yet reviewed by Charles.** Choices
he may want to overrule are listed in §17; none of them blocks the build. Revised 2026-11-14
after a review: op 12 and profile types reuse what exists, the report flow follows the server
schema, confirms follow the original per action, navigation is persisted, blocked messages
collapse, and the hide-muted default is the synced user setting.

Inputs: program overview, the Foundation, Voice, Screen share and Text chat designs, the code on
`origin/textchat` (c24495a), the open-issue triage of 2026-11-14
(`~/src/fluxer-native-wt/triage-report.md`), `docs/parity/*`, and the fork at
`~/src/fluxer-soundboard` (ba98441b4, read-only; the commit `crates/fluxer-proto/spec/SOURCE`
names).

Fork paths: `app/` = `fluxer_app/src/`, `feat/` = `fluxer_app/src/features/`,
`AM/` = `fluxer_app/src/features/ui/action_menu/`, `api/` = `fluxer_api/src/api/`,
`S/` = `packages/schema/src/domains/`, `C/` = `packages/constants/src/`,
`gw/` = `fluxer_gateway/src/`, `desk/` = `fluxer_desktop/src/`. Line numbers are at ba98441b4
and approximate (±2); an implementer re-reads the file before relying on a value.

## 1. Goal

The things a person who uses the client every day notices first when they compare it with the
Electron app, after Text chat: they can right-click anything, set their status, silence a noisy
channel or server, manage friends and blocks, follow and create invite links, join or create a
server, leave one, jump around with the keyboard, and the rough edges the triage listed as
medium/high impact are gone.

Built here, in the order of priority the orchestrator gave:

1. `settings.toml` keeps the `[chat]` section: drafts, local chat settings, recent searches
   (#371, #315), and trusted link domains follow the original (synced, §3.1).
2. Right-click menus for channels, voice channels, categories, guild icons, users/members
   (guild and non-guild), DM and group DM rows (#129), item by item as the original; the menu
   card sized `max-content` between 13 rem and 21.5 rem (#367, #443).
3. The status picker in the user area (Online, Idle, Do not disturb, Invisible, each with an
   optional expiry) and the custom status editor (text, emoji, "Clear after"), synced as the
   original, idle detection, and custom status shown where the original shows it.
4. Muting channels, categories, guilds and DMs (durations), the per-guild "Notification
   settings" modal (level, suppress @everyone/roles, overrides), with notifications, unread
   dots, guild pills and mention counts honouring them; "Hide muted channels"; do-not-disturb
   silencing notifications.
5. The friends page (Online, All, Pending, Add friend), accept / ignore / cancel / remove /
   block / unblock with the original's confirms, friend nicknames, the Blocked users list,
   the DM welcome friend buttons and the leave-group confirm (#383).
6. Invites: invite links in messages (card and click), the invite accept modal, "Create or join
   a community" on the guild rail (create and join), creating invites (expiry, max uses,
   temporary membership, send to friends), leaving a community with confirm.
7. The quick switcher (Ctrl+K) and the original's navigation keybinds (§3.7).
8. Voice: server mute/deafen/move/disconnect actually sent (#134), gateway error frames turned
   into the original's refusal modals (#108), the voice user-limit badge and the "Voice channel
   full" pre-check (#107), the single-tile call layout (#428).
9. Chat follow-ups: "Mark as unread" keeps the mention count (#303), group DM icon change
   (#317, #372, #397), attachment Delete / Favorite / Copy image / Forward (#376), audio
   attachments of any length with position, seek and rate (#364, #378, #352), the missing
   highlight languages (#293), composer edge cases (#400: barriers, placeholders, typing while
   editing, draft echo race).
10. Profiles: the full profile modal (#216), the popout's badges, custom status, voice
    activity, local time (#217), more triggers and the right-click user menu (#218), image
    load retry (#209).
11. Notifications: clicking raises the window, the desktop-entry hint, the Windows
    AppUserModelID on toasts (#55), the author's avatar as icon (#54), `PASSIVE_UPDATES` for
    large unselected guilds (#196).
12. "Report message" (server-driven report flow) and "Block" from the author's menu.

Not here (sub-project in brackets): camera (5); the desktop shell — tray, autostart, global
push-to-talk, the Keybinds settings page and rebinding (6); the remaining settings pages, guild
and channel settings, guild administration from menus (Edit/Create/Duplicate/Delete channel or
category, Community settings, roles, kick, ban, timeout, transfer ownership, nicknames of
others), channel favourites, developer-mode debug items, "Delete my messages", template import,
guild visits/preview, light theme (7); the stream black-screen bug (being fixed elsewhere).
Every omitted menu item is listed in §3.2 with where it goes, so the parity list has a row for
each.

## 2. Acceptance

1. Restart the client: unsent drafts, recent searches, every local chat setting, the
   announcement nudge choice, the last channel of each community and the recent channels of
   the quick switcher are still there; a `settings.toml` from before this sub-project
   loads unchanged; trusted domains added in Electron are trusted in the native client and
   the other way round.
2. Right-click a text channel, a voice channel, a category, a guild icon, a member in the list,
   a message author, a mention, a DM row and a group DM row: each menu has the original's items
   in the original's order (minus §3.2's omitted rows), long labels never wrap, and every
   item works (mark read, mute submenu, notification settings, invite, copy link/ID, profile,
   mention, message, call, note, friend actions, block, leave, close DM, pin DM, mute DM).
3. Set Idle, Do not disturb (for 1 hour) and Invisible from the user area; an Electron client
   sees each, and the 1-hour DND returns to Online by itself. Set a custom status with an emoji
   and "Clear after: 30 minutes"; Electron shows it in the member list and DM list and it
   disappears after 30 minutes. Leave the client idle for 10 minutes: others see Idle.
4. Mute a channel for 15 minutes, a category until turned back on, a guild for 1 hour and a DM:
   no desktop notifications or unread dots from them (mentions still badge), the rows are
   dimmed, mutes expire on time, and Electron shows the same mutes. Set a guild to "Only
   mentions" with "Suppress @everyone and @here": an `@everyone` there no longer notifies.
   DND silences every desktop notification.
5. Friends page: send a request by username, accept, ignore and cancel requests, remove a
   friend, block and unblock — each with the original's confirm where it has one, and Shift
   skipping it where the original lets Shift skip it (§3.5); Electron agrees at every step. The DM welcome shows the right friend button; leaving a group asks the
   original's confirm with "Leave silently".
6. Click an invite link in a message and join through the modal; paste an invite into "Join
   community"; create a community with an icon; create an invite with 1 hour / 5 uses and
   copy its link; leave a community through its confirm.
7. Ctrl+K finds a channel, a DM, a user and a guild with and without prefixes; Alt+↑/↓,
   Alt+Shift+↑/↓, Ctrl+Alt+↑/↓, Ctrl+Alt+Shift+↑/↓, Ctrl+1…9, Alt+←/→, Escape and Shift+Escape
   behave as in Electron.
8. As a moderator, server-mute, deafen, move and disconnect someone from the participant menu;
   joining a full voice channel shows "Voice channel full"; a channel with a user limit shows
   the count badge; alone in a call, the tile is centred.
9. "Mark as unread" on a message that mentions you keeps the mention badge; change a group DM
   icon; delete, favourite, copy and forward one attachment from the lightbox; a blocked user's
   messages collapse into "{n} blocked messages"; play a 3-minute
   audio file and seek in it; a TypeScript, TOML, Kotlin and Nix block are highlighted; a
   channel without SEND_MESSAGES shows the original's disabled composer.
10. Open the full profile from the popout (Overview, Mutual friends, Mutual communities), see
    badges, custom status and local time in the popout; a failed avatar reloads by itself.
11. Clicking a notification raises and focuses the window on that message, on GNOME/KDE and
    Windows; the notification shows the author's avatar; a large unselected guild turns unread
    when someone posts there.
12. Report a message through the original's report screens; block its author from the author
    menu.

## 3. What the original does

### 3.1 `[chat]` persistence and trusted domains

- Drafts (`feat/messaging/state/MessagingDrafts.ts`): `drafts: Record<channelId, string>` plus
  mention segments, account-scoped, no expiry, empty content deletes the draft; the composer
  flushes 400 ms after the last edit and on unload (`useTextareaDraftAndTyping.ts:130-160`).
- Recent searches (`feat/search/state/SearchHistory.ts`): `entriesByChannel: Record<scope,
  {query, hints?, ts}[]>`, 10 kept, 5 shown, a repeated query moves to the front; scope key is
  the **guild id** for guild channels and the channel id for DMs/groups
  (`feat/channel/state/ChannelSearch.ts:169-179`). The native client keeps one global list
  of 10 (`chat/settings.rs:143`), which is a divergence fixed here.
- Search UTC offset (#315): the original parses dates in the local time zone.
- **Trusted domains are synced**, not local: `user_settings.trusted_domains` (strings
  1–253 chars, ≤1000, `"*"` = trust everything; `S/user/UserRequestSchemas.ts:383-386`),
  written with `PATCH /users/@me/settings`; built-in trusted hosts: fluxer.app, fluxer.com,
  fluxer.dev, fluxerstatus.com (and their `*.`), fluxer.gg, fluxer.gift, the instance's
  endpoint hosts (`feat/trusted_domain/state/TrustedDomain.ts`). The native client stores them
  locally in `LocalChatSettings::trusted_domains` today; §17 Q2.
- Navigation (`feat/navigation/state/SelectedChannel.ts:30,55`): the original persists
  `selectedChannelIds` (the last channel per community, and per DM list) and
  `recentlyVisitedChannels` (≤ 20, the quick switcher's "Previous channels"); kept in a
  `[navigation]` table here (§7).
- Native today (#371): `fluxer-platform/src/settings.rs:220-242` `SettingsFile` has no `chat`
  table, so `LocalSettings::chat` is lost on every restart (and there is no older `[chat]` shape
  to migrate).

### 3.2 Context menus (`AM/`)

Shared rules: a menu is a list of groups, each followed by one separator; empty groups are
dropped and separators never lead, trail or double (`AM/MenuGroup.tsx:22-23`,
`ContextMenu.module.css:244-253`). Card: `min-width: min(13rem, 100vw − 1.5rem)`,
`max-width: min(21.5rem, 100vw − 1.5rem, --available-width)`, **`width: max-content`**,
padding .375rem, radius .5rem, 1 px border, shadow `0 .5rem 1rem rgb(0 0 0/.24)`
(`ContextMenu.module.css:18-43`); submenus the same (`:351-369`); item labels `nowrap` with an
ellipsis, hints wrap at 20 rem; opens 4 px from the cursor, submenus 10 px, 12 px edge padding
(`ContextMenu.tsx:66-68`). Native: fixed `WIDTH = 208.0` and wrapping labels
(`widgets/context_menu.rs:30,371`) — #367, #443.

**Mute submenu** (`AM/items/MuteTargetMenuItem.tsx`, `feat/channel/components/MuteOptions.ts`,
`feat/app/config/TimeWindowPresets.ts:82-139`): "For 15 minutes", "For 30 minutes", "For 1
hour", "For 3 hours", "For 4 hours", "For 8 hours", "For 24 hours", "For 3 days", "Until I turn
it back on"; clicking the parent row itself mutes indefinitely (`ContextMenu.tsx:485-497`).
Writes `{muted: true, mute_config: {selected_time_window: <ms>, end_time: <ISO>}}` or
`mute_config: null` (indefinite). When already muted the submenu is replaced by one
"Unmute …" row with the hint "Muted until {datetime}" or "Muted". Parent labels: "Mute
channel", "Mute category", "Mute community", "Mute @{name}" (DM), "Mute {groupName}".

Legend for the tables: **B** built here; **O** omitted, built by the sub-project named.

**(a) Text channel row** (`AM/ChannelContextMenu.tsx:26-89`, data `AM/items/ChannelMenuData.tsx:429-632`):

| Group | Item | Condition | Action | |
|---|---|---|---|---|
| 1 | Mark as read | unread when opened | ack channel | B |
| 1 | Add to favorites / Remove from favorites | favourites shown | local favourites | O (7) |
| 2 | Invite people | can invite, not a forum | invite modal (§3.6) | B |
| 2 | Follow channel | announcement, can follow | follow modal (exists, Text chat 48) | B |
| 2 | Open link / Copy link | link channels | | B |
| 2 | Copy channel link | always | toast "Channel link copied" | B |
| 3 | Mute channel ▸ / Unmute channel | not previewing | §3.4 | B |
| 3 | Notification settings | not previewing | guild notification modal | B |
| 4 | Show new posts as unread (checkbox) | forum | | O (7) |
| 5 | Edit channel, Duplicate channel | MANAGE_CHANNELS | channel settings | O (7) |
| 6 | Debug channel, Reset mature content agreement state | developer mode | | O (7) |
| 6 | Copy channel ID | **always** | toast "Channel ID copied" | B |
| 7 | Delete channel | MANAGE_CHANNELS | confirm "Delete channel" | O (7) |
| 7 | Delete my messages | text/voice/forum | | O (7) |

**(b) Voice channel row**: as (a), with a first group "Open chat" (opens the voice channel's
text chat without joining — B) and "Start P2P call" (rollout-gated — O, not planned: no P2P).

**(c) Category header** (`AM/CategoryContextMenu.tsx:19-42`, `CategoryMenuData.tsx:263-339`):
"Mark as read" (always shown, disabled when nothing in it is unread; acks every child — B);
"Collapse category" / "Expand category", "Collapse all categories" / "Expand all categories"
(B); "Edit category", "Delete category" (O 7); "Reset mature…", "Debug channel" (O 7);
"Copy category ID" (B, always); last group "Mute category ▸" / "Unmute category" (B).

**(d) Guild icon** (`AM/GuildContextMenu.tsx:22-50`, `GuildMenuData.tsx:314-497`; the guild
header uses the same menu): "Mark as read" (if unread; bulk ack — B); "Invite members" (B);
"Community settings ▸" (O 7); "Create channel", "Create category" (O 7); "Notification
settings" (B); "Privacy settings" (O 7); "Edit community profile" (O 7); "Hide muted channels"
checkbox (B); "Delete my messages" (O 7); "Leave community" (not owner — B, §3.6); "Debug
community", "Reset mature…" (O 7); "Copy community ID" (B); last "Mute community ▸" /
"Unmute community" (B). While previewing a guild: "Join", "Stop previewing" (O 7, no preview).

**(e) User / member** — in a guild `AM/GuildMemberContextMenu.tsx:77-375`, otherwise
`AM/UserContextMenu.tsx` (same skeleton); opened from the member list
(`MemberListItem.tsx:117`), message author avatar and name and user mentions
(`PreloadableUserPopout.tsx:113-135`, which passes the message so "Report message" can show),
voice participants (the existing participant menu keeps its own items):

| Group | Item | Condition | |
|---|---|---|---|
| 1 | View profile | | B |
| 1 | Mention | channel context with SEND_MESSAGES; inserts into composer | B |
| 1 | Message (or "Open DM" + confirm if blocked) | not self | B |
| 1 | Start voice call | not self, not bot, no call with them | B |
| 1 | Add note | not self; opens profile with the note focused | B |
| 1 | Change friend nickname | friend | B |
| 2 | Change nickname | self with CHANGE_NICKNAME, or MANAGE_NICKNAMES + hierarchy | O (7) |
| 2 | Invite to community ▸ (guild names the user is not in) | not self, not bot | B |
| 2 | Add friend / Friend request sent / Remove friend / Accept friend request + Ignore friend request | by relationship, not self/bot | B |
| 3 | Report message (danger) | opened from a message, `canReportMessage` | B |
| 3 | Block / Unblock (danger) | not self, not system | B |
| 4–5 | Staff controls; Remove from thread | | O (7) / exists in thread menu |
| 6 | Transfer ownership, Timeout / Remove timeout, Kick member, Ban member | permissions + hierarchy | O (7) |
| 7 | Roles ▸ | MANAGE_ROLES: checkboxes; else read-only list | B read-only list; editing O (7) |
| 8 | Debug user, Debug member | developer mode | O (7) |
| 8 | Copy user ID | **always** | B |

Group DM context adds "Change group nickname" (self) and, for the owner, "Remove from group",
"Make group owner" (danger) — B for "Remove from group" (exists in Text chat's DM member list,
moved here), the rest O (7). System users get only "View profile" and "Copy user ID".

**(f) DM rows** (`direct_message/DMListItem.tsx:304-324`, `AM/DMContextMenu.tsx`,
`AM/GroupDMContextMenu.tsx:108-131`, data `AM/items/DMMenuData.tsx:468-702`).
1:1 DM: "Mark as read"; favourites (O 7); "View profile", "Voice call", "Add note", "Change
friend nickname"; "Pin DM" / "Unpin DM" (`/users/@me/channels/{id}/pin`, PUT/DELETE — B);
"Invite to community ▸", relationship item ("Remove friend" is danger here), "Block" /
"Unblock"; "Delete my messages" (O 7), "Close DM" (confirm "Close your DM with
{displayName}? You can reopen it anytime." / "Close DM"); developer items (O 7); "Copy user
ID", "Copy channel ID"; last "Mute @{name} ▸" / "Unmute @{name}".
Group DM: "Mark as read"; favourites (O); "Edit group", "Invites" (owner; group invites modal —
O 7), "Pin group DM" / "Unpin group DM"; "Delete my messages" (O), "Leave group" (§3.5);
"Debug channel" (O); "Copy channel ID"; last "Mute {groupName} ▸" / "Unmute {groupName}".

**(g) Message menu**: "Report message" (danger) is the last item of the danger group, after
Remove reactions / Remove all reactions / Delete (`AM/MessageContextMenu.tsx:616-640`), shown
when `canReportMessage` (`feat/channel/components/MessageActionUtils.tsx:114-128`: state SENT, not own, author not
system, not a crosspost with a deleted source, type DEFAULT or REPLY). **There is no Block in
the message menu**; Block is in the author's user menu (e).

### 3.3 Status and custom status

- Popout `feat/app/components/floating/UserAreaPopout.tsx`: rows in `STATUS_ORDER = [ONLINE,
  IDLE, DND, INVISIBLE]` (L77) labelled "Online", "Idle", "Do not disturb", "Invisible"
  (`feat/app/constants/AppConstants.ts:32-63`); descriptions only for DND ("You won't receive
  notifications on desktop") and Invisible ("You'll appear offline") (L90-95); a 14 px
  `StatusIndicator` in `--brand-primary-fill` (L137-142). Every status but Online has a caret
  opening an expiry submenu (hover 200 ms, right-start, offset 8): "Until I change it", "For 15
  minutes", "For 30 minutes", "For 1 hour", "For 3 hours", "For 4 hours", "For 8 hours", "For
  24 hours", "For 3 days"; clicking the row sets it with no expiry. The popout also has "Set a
  custom status" (Smiley icon), "Edit profile", "Copy user ID", "Switch accounts", "Copy build
  info", "Copy voice diagnostics" (§17 Q9 for the last three).
- Status write (`feat/user/state/StatusExpiry.ts`): `PATCH /users/@me/settings` with
  `{status, status_resets_at: null, status_resets_to: null}` or, with a duration,
  `{status, status_resets_at: ISO(now+d), status_resets_to: "online"}`; the client runs a timer
  and at `status_resets_at` PATCHes `{status: resets_to, status_resets_at: null,
  status_resets_to: null}` itself (L109-139).
- Custom status modal `feat/user/components/modals/CustomStatusModal.tsx`: title "Set your
  status", text placeholder "What's happening?", max 128, emoji button ("Choose an emoji" /
  "Change emoji"), "Clear custom status" (resets the draft), select "Clear after": "Don't
  clear", "15 minutes", "30 minutes", "1 hour", "3 hours", "4 hours", "8 hours", "24 hours",
  "3 days", finite ones suffixed " (today at 14:30)" ("{dayLabel} at {timeString}"); default
  24 hours; submit "Update my status". Payload (`feat/user/state/CustomStatus.ts:84-94`):
  `custom_status: {text, expires_at, emoji_id}` or `{text, expires_at, emoji_name}` (Unicode
  with skin tone), or `null`. Server rules (`S/user/UserRequestSchemas.ts:242-269`): text
  1–128, `emoji_name` one emoji ≤32, dropped when `emoji_id` is set, `expires_at` in the
  future; response adds `emoji_animated`.
- Gateway op 3 (`feat/gateway/transport/GatewaySocket.ts:573-601`): `{status, afk, mobile,
  custom_status}` (`custom_status` = `{text, expires_at, emoji_id, emoji_name,
  emoji_animated}`), no `since`; resent in full on resume. Today the native client identifies
  with `presence: None` (`fluxer-gateway/src/machine.rs:325`) and never sends op 3.
- Idle (`feat/ui/state/Idle.ts`): 10 minutes without input (desktop also asks the OS idle
  time); the effective status becomes `idle` only when the chosen one is `online`; `afk` true
  after `user_settings.afk_timeout` (default 600 s, 60–600). Until settings load, presence
  is `invisible`.
- Expired custom status: hidden by the client at `expires_at` (timer), cleared by the gateway
  (`gw/utils/custom_status_expiry.erl`); the client sends nothing.
- Shown in: user area (`UserArea.tsx:108,296`), member list rows, DM rows, friend rows, profile
  popout and modal.
- Colours (`color-system.css:55-58`): online `hsl(152,72%,40%)`, idle `hsl(45,93%,50%)`, dnd
  `hsl(0,84%,60%)`, offline `hsl(218,11%,65%)`; invisible draws as offline. The native theme
  already generates these tokens.

### 3.4 Muting and notification settings

- Model (`S/user/UserRequestSchemas.ts:449-497`, `UserResponseSchemas.ts:447-486`):
  `UserGuildSettings { guild_id: null|id, message_notifications, muted, mute_config:
  {end_time?, selected_time_window} | null, mobile_push, suppress_everyone, suppress_roles,
  hide_muted_channels, unread_badges?, channel_overrides: {channel_id: {collapsed,
  message_notifications, muted, mute_config, unread_badges?, flags?}}, version }`. Levels
  (`C/NotificationConstants.ts`): NULL −1, ALL_MESSAGES 0, ONLY_MENTIONS 1, NO_MESSAGES 2,
  INHERIT 3. Client defaults: guild ALL_MESSAGES, `mobile_push` true, channel override
  INHERIT (`feat/user/state/UserGuildSettings.ts:67-87`). `selected_time_window` is sent in
  **milliseconds**; the request schema only says "Selected mute duration"
  (`UserRequestSchemas.ts:452`), the response schema says seconds (`UserResponseSchemas.ts:450`,
  Int32 — 3 days in ms, 259 200 000, still fits) (§17 Q10).
- Endpoints (`api/user/controllers/UserAccountController.ts:866-918`): `PATCH
  /users/@me/guilds/{guild_id}/settings`, and `/users/@me/guilds/@me/settings` for DMs (a DM
  mute is `channel_overrides[dm_channel_id]` in the `@me` scope). Scalars are partial;
  **`channel_overrides` replaces the whole map** (send the full map; `null` clears)
  (`UserAccountSettingsService.ts:300-375`). Rate limit 30 / 10 s. The server dispatches
  `USER_GUILD_SETTINGS_UPDATE` with the full object; READY has `user_guild_settings: [...]`
  (`api/rpc/RpcService.ts:1128-1154`). The client batches writes for 3 s unless immediate
  (`UserGuildSettingsCommands.ts:101-123`; menu mutes are immediate).
- Expiry: local timers flip a mute to `{muted: false, mute_config: null}` at `end_time`; expired
  mutes are dropped on load; a missing `end_time` is indefinite (`UserGuildSettings.ts:99-108,
  254-311`).
- "Notification settings" modal (`feat/guild/components/modals/GuildNotificationSettingsModal.tsx`):
  title "Notification settings"; switch "Mute {guildName}" ("Muting a community hides its unread
  badge and prevents notifications from appearing"; sends `{muted}` only); "Community
  notification settings" radio "All messages" / "Only mentions" / "Nothing"; "Unread badges"
  (only with the advanced unread-badge option — O 7); switches "Suppress @everyone and @here",
  "Suppress all role mentions"; reply mention preference (saved through the member profile —
  O 7); "Mobile push notifications" (stored, B — it is synced and Android reads it);
  "Notification overrides": picker "Select a channel or category", table columns "Channel or
  category", "All", "Mentions", "Nothing", "Mute", "No category" for uncategorised rows,
  "Remove override"; a new override is `{message_notifications: INHERIT, muted: false}`.
- Consumers:
  - Channel row (`ChannelUnreadState.ts`): a muted channel shows no unread dot (the
    accessibility "faded" option is O 7), mention badges still show; muted rows at opacity 0.5,
    `--text-tertiary-muted` (`ChannelItem.module.css:175,272`).
  - Guild pill (`GuildReadStateContributionMachine.ts:20-31`): channels muted at any level
    don't count for unread; mentions still add. Guild icon not dimmed; its tooltip adds a filled
    BellSlash and "Muted" / "Muted until {datetime}" (`GuildListItemTooltip.tsx:216-229`).
  - Hide muted channels (`ChannelListVisibility.ts`, `ChannelListContent.tsx:381-500`): muted
    channels and categories hidden unless selected, connected or with a visible unread; an
    all-hidden category is hidden. Per guild (`hide_muted_channels`, client default false). The
    "Hide muted channels by default" setting is the **synced**
    `user_settings.default_hide_muted_channels` (`S/user/UserRequestSchemas.ts:387`): the
    server copies it into a new guild's settings on join
    (`api/guild/services/member/GuildMemberOperationsService.ts:683`), and changing it asks
    whether to apply it to every community (`AdvancedChatControls.tsx:650-710`). The native
    client stores it locally (`chat/settings.rs:90`); it becomes the synced value (§17 Q8).
  - Desktop notifications (`feat/ui/state/Notification.ts:187-256`): none for one's own
    messages, a blocked author, while DND, or for a message flagged `SUPPRESS_NOTIFICATIONS`
    (`1 << 12`, `:232`); threads use thread levels — a muted thread never, a joined thread its
    thread-member level, an unjoined one its new-post level else ONLY_MENTIONS (`:188-195`);
    other channels: blocked by a mute at any level and by an effective NO_MESSAGES, ALL_MESSAGES
    notifies, ONLY_MENTIONS needs a mention; `@everyone`/role mentions filtered by
    `suppress_everyone`/`suppress_roles` (`MessageUtils.ts:19,38`); a DM counts as a mention
    unless muted.
  - Native today: `fluxer-core/src/notifications.rs:15` ignores all of it.

### 3.5 Relationships and the friends page

- Types (`C/UserConstants.ts:382`): FRIEND 1, BLOCKED 2, INCOMING_REQUEST 3, OUTGOING_REQUEST 4.
- Endpoints (`api/user/controllers/UserRelationshipController.ts`,
  `feat/relationship/commands/RelationshipCommands.ts`): `GET /users/@me/relationships`;
  `POST /users/@me/relationships` `{username, discriminator}` (by tag); `POST
  /users/@me/relationships/{id}` `{}` (known user); `PUT …/{id}` no body = accept, `{type: 2}` =
  block; `DELETE …/{id}` = remove, ignore, cancel, unblock (204); `PATCH …/{id}` `{nickname:
  string(0..256)|null}` (friends only). `RelationshipResponse` (`S/user/UserResponseSchemas.ts:492`)
  adds `share_voice_activity`, `friend_shares_voice_activity`. Events `RELATIONSHIP_ADD|UPDATE`
  (full object), `RELATIONSHIP_REMOVE {id}` — already typed (Text chat 2).
- Friends page (`feat/channel/components/direct_message/DMFriendsView.tsx`): header "My friends";
  **four tabs: "Online" (default), "All", "Pending" (badge = incoming count, when > 0), "Add
  friend" (primary style)** — the original has **no Blocked tab**; blocked users are the
  "Blocked users" section of Settings → Account (`BlockedUsersTab.tsx`). Search field on every
  tab but Add ("Search online friends", "Search friends", "Search pending requests"),
  case-insensitive substring over `"{nickname} {username}"`. Sections `{title} — {count}`:
  "Online", "All friends"; Pending: "Incoming friend requests", then "Outgoing friend
  requests"; sorted by display name. An Active Now sidebar on the right (§17 Q7).
- Empty states: "This friends list needs more power" / "Where we're going, we need more
  friends."; "Your friends are stuck in another timeline" / "When they come online, they'll
  appear right here."; "No friends match that search" / "Try another name or check your
  spelling."; "No pending requests" / "Pending friend requests show up here."; "No pending
  requests match that search" / "Try a different name.".
- Rows (`FriendListItem.tsx`): 36 px avatar with status, name, tag, subtext = custom status,
  else "Incoming friend request" / "Friend request sent" / the status label. Friend:
  "Send message", "More" (Start voice call, Start video call; Remove friend). Incoming:
  "Accept", "Ignore". Outgoing: "Cancel". Click opens the profile; right-click the user menu.
- Confirms (`feat/relationship/utils/RelationshipActionUtils.tsx`, `FriendListItem.tsx:120-180`):
  "Accept friend request" / "Accept the friend request from {userName}?" / "Accept";
  "Ignore friend request" / "Ignore the friend request from {displayName}?" / "Ignore";
  "Cancel friend request" / "Cancel your friend request to {displayName}?" / "Cancel friend
  request"; "Remove friend" / "Remove {userName} from your friends?" / "Remove friend";
  "Block user" / "Block {userName}? They won't be able to message or friend you." / "Block";
  "Unblock user" / "Unblock {userName}?" / "Unblock". Toasts "Friend request sent".
  **Shift does not skip every confirm** — only where the caller passes `bypassConfirm`
  (`shouldBypassRelationshipConfirmation`), per action and surface:

  | Action | Surface | Confirm | Shift skips |
  |---|---|---|---|
  | Send friend request | any | no | — |
  | Accept | friend row, DM welcome, menus, DM list | yes | yes |
  | Ignore / Cancel | friend row (`FriendListItem.tsx:120-167`) | yes | no |
  | Ignore / Cancel | DM welcome, menus (`RelationshipActionUtils.ignoreFriendRequest`/`cancelFriendRequest`) | no, acts at once | — |
  | Remove friend | DM welcome, menus | yes | yes |
  | Block / Unblock | menus, DM list (`useDMListItemHandlers.tsx:280-335`) | yes | yes |
  | Message a blocked user ("Open DM") | menus (`MessageUserMenuItem.tsx:40-60`) | yes | no |
  | Close DM | DM menu (`CloseDMConfirmation.tsx`) | yes | no |
  | Leave group / Leave community | menus | yes (modal with switches) | no |
  | Delete attachment | viewer, hover bar (`useDeleteAttachment.tsx:33`) | yes | yes |

  Error strings by API code (L121-147): "They're not accepting friend requests right now.",
  "Unblock them first to send a friend request.", "You can't send a friend request to
  yourself.", "You're already friends with this user.", "Finish signing up to send friend
  requests.", "Confirm your email before sending friend requests.", "Friend requests are turned
  off on this instance.", default "Couldn't send the friend request. Try again.".
- Add friend (`AddFriendView.tsx`, `AddFriendForm.tsx`): "Add friend", "You can add friends with
  their username.", placeholder `Username#0000` (or `Username` on unique-username instances,
  `feat/app/config/I18nDisplayConstants.ts:39-40`), button "Send request"; split on `#`, missing
  discriminator → `"0000"`, must match `^\d{4}$` else "No user found with that username."; success
  "Friend request sent"; `DISCRIMINATOR_REQUIRED` → "Enter a valid username (Username#0000)." /
  "Enter a valid username.".
- Friend nicknames: "Change friend nickname" modal (`ChangeFriendNicknameModal.tsx`), "Clear
  nickname", "Nickname must not exceed 32 characters"; shown in place of the global name
  except where a guild/group nick wins (`feat/user/utils/NicknameUtils.ts:85,120`).
- Blocked users (Settings → Account, `BlockedUsersTab.tsx`): "Blocked users", empty "No
  blocked users" / "You haven't blocked anyone yet.", rows with "Unblock" and a more menu (View
  profile, Copy username, Copy user ID).
- Blocked effects: a blocked author's messages never count as mentions
  (`ReadStateMentionMachine.ts`); the DM composer is replaced by "You have blocked {username}.
  Unblock them to send messages." with [Unblock] (`barriers/BarrierComponents.tsx`); "Message"
  becomes "Open DM" with a confirm.
- DM welcome (`DMWelcomeSection.tsx:130-205`): none → "Send friend request" (no confirm);
  incoming → "Accept" (confirm) + "Ignore" (immediate); outgoing → "Cancel friend request"
  (immediate); friend → "Remove friend" (confirm); blocked → no button; hidden for bots. Also
  "{n} mutual communities" with up to 3 icons.
- Leave group (`feat/guild/hooks/useLeaveGroup.tsx`, `feat/guild/components/modals/LeaveConfirmModal.tsx`):
  title and button "Leave group", "Leave this group? You won't see its messages anymore.",
  switches "Leave silently" ("Skip the system leave notice — nobody gets pinged.") and "Delete
  my messages" ("Wipe every message you've sent here on the way out. Can't be undone."),
  "Cancel"; `DELETE /channels/{id}?silent=true&delete_messages=true` (flags only when true);
  toast "Left group". The "Delete my messages" switch is in the shared `LeaveConfirmModal`, so
  the community leave has it too; with it the server requires sudo verification for both
  (`api/channel/controllers/ChannelController.ts:221`, `api/guild/controllers/GuildBaseController.ts:128`),
  so it is O 7 in both modals (§13, §17 Q11); the request still accepts the flag.

### 3.6 Invites and guild membership

- Recognition (`feat/messaging/utils/CodeLinkUtils.ts:17-61`, `feat/invite/utils/InviteUtils.ts`):
  bases = host+path of the instance discovery `endpoints.invite`
  (`S/instance/InstanceSchemas.ts:170`), the official `fluxer.app/invite`, `fluxer.gg`, … bases
  on non-self-hosted builds, and `{webapp host}/invite`; regex
  `(?:https?://)?(?:<host>(?:/#)?<path>)/([a-zA-Z0-9-]{2,32})(?![a-zA-Z0-9-])`, case-insensitive;
  `<…>`-wrapped links skipped; ≤10 distinct codes per message, one card each, under the message.
- Invite card (`feat/channel/components/InviteEmbed.tsx`): guild: splash, icon, name, badge,
  "{n} online", "{n} members"; button "Join community" / "Go to community" / "Invites
  disabled" (+ raid or paused notice) / "Preview" (visits — joins instead here, §17 Q11); group DM: 48 px inviter avatar,
  name or "Unnamed group", "{n} members", "Join group" / "Already joined"; error "Unknown
  invite" / "Try asking for a new invite." / "Invite unavailable"; loading skeleton. The card
  button joins directly (no modal); a click on the link text opens the modal.
- Accept modal (`feat/invite/components/modals/InviteAcceptModal.tsx`, `feat/auth/flow/InviteHeader.tsx`):
  "You've been invited to join", name, counts, 80 px icon; group: "You've been invited to join a
  group DM by"; buttons "Join community" / "Join group DM" / "Go to community" / "Invites
  paused"; "This community is for adults only."; "Invite not found" / "This invite may have
  expired or been deleted.".
- Flow (`feat/invite/commands/InviteCommands.tsx:219-289`): `GET /invites/{code}` (no auth) →
  group DM: `POST`, open `/channels/@me/{id}`; already member: open; otherwise `POST
  /invites/{code}` `{}` and select `invite.channel` (guild root for a category or link
  channel). Errors (L110-183): "Couldn't join community" / "Try again in a moment"; "You're
  banned" / "You are banned from this community and cannot join."; "Your IP is banned" / …;
  "Gateway connection required" / "Temporary invites need a live connection. Check yours and
  try again."; dedicated modals for invites disabled, max members, max guilds.
  `InviteResponse` (`S/invite/InviteSchemas.ts:42-91`): `{code, type, inviter?, expires_at?,
  temporary, guild?, channel, member_count, presence_count?}`; metadata adds `created_at, uses,
  max_uses, max_age`.
- Add a community (`sidebar_nav/AddGuildButton.tsx`, `AddGuildModal.tsx`, `add_guild_modal/*`):
  rail button tooltip "Create or join a community" (right-click: "Create community", "Join
  community"); modal titles "Add a community" / "Create a community" / "Join a community";
  landing "Create a new community or join an existing one." with tiles "Create community",
  "Join community", "Import Discord template" (O 7). Create: "Create a community for you and
  your friends to chat.", "Community icon" ("Upload icon" / "Change icon", "Remove icon"; crop;
  static only: "Animated icons are not supported when creating a new community. Use a static
  image."; "Icon file is too large. Choose a file smaller than {size}."), "Community name"
  1–100, guidelines note, "Back" / "Create community"; `POST /guilds {name, icon?}`
  (`S/guild/GuildRequestSchemas.ts:52`) → open `system_channel_id`. Join: "Enter the invite
  link to join a community.", "Invite link" (≤100), "Back" / "Join community"; code extracted
  by the same regex, else the raw text.
- Create invite (`feat/invite/components/modals/InviteModal.tsx`): opened from "Invite people"
  (channel) / "Invite members" (guild; selected channel if invitable, else the first invitable
  text channel); title "Invite friends to {guildName}", "Recipients will be taken to
  #channel"; "Search friends" list with per-row "Invite" → "Sent" (DMs the link); "Or send an
  invite link to a friend:", read-only link + copy, "This invite link never expires." /
  "Your invite link expires in {n} days/hours/…", "Edit invite link". Settings view "Invite
  link settings": "Expire after" Never 0, 30 minutes 1800, 1 hour 3600, 6 hours 21600, 12 hours
  43200, 1 day 86400, **7 days 604800 (default)**, "Custom…" (0–604800 s); "Max number of
  uses" No limit 0 (default), 1, 5, 10, 25, 50, 100 uses, "Custom…" (0–100); "Temporary
  membership" ("Members are removed when offline unless given a role."); "Cancel" / "Create
  new link". An invite `{max_age: 604800, max_uses: 0, temporary: false}` is created when the
  modal opens: `POST /channels/{id}/invites`. URL = `{endpoints.invite}/{code}`.
- Leave community (`useLeaveGuild.tsx`): "Leave community", "Leave this community? You won't
  see its messages anymore.", switch "Delete my messages" (needs sudo verification — O 7, §17
  Q11), "Cancel" / "Leave community"; `DELETE /users/@me/guilds/{id}`; toast "Left
  community"; error "Failed to leave community" / "Couldn't leave right now. Try again in a
  moment."; hidden for the owner (`GuildMenuData.tsx:459`; server `CANNOT_LEAVE_GUILD_AS_OWNER`).

### 3.7 Quick switcher and keyboard navigation

- Quick switcher (`feat/search/state/QuickSwitcher.tsx`, `QuickSwitcherResultGenerators.ts`,
  `components/quick_switcher/QuickSwitcherModal.tsx` + css): prefixes `@` users (in a guild:
  friends + members of it, header "Searching friends and members of {name}"), `@@` all users,
  `#` text channels, `!` voice channels, `*` communities; headers "Searching text channels",
  "Searching voice channels", "Searching communities", "Searching all users". A channel or
  message URL gives "Go to message"/"Open link" first.
- Empty query: "Previous channels" (from the persisted `recentlyVisitedChannels`, §3.1;
  current excluded), "Mentions" (channels
  with mentions, newest first), "Unread channels" (current guild, visible, not muted, unread,
  ALL_MESSAGES); previous capped at 3 when others exist, 7 otherwise; the first 3 previous are
  removed from the other sections.
- Query: users (not self), group DMs, text channels, communities (not current), settings pages
  (§17 Q12); ≤5 per category, 100 when only one category matches; dedup by `type|id`; score
  (`feat/search/utils/SearchTextMatching.ts:41-47`): exact 10, prefix 7, substring 5, every
  word 3, fuzzy 1, then a confusables/diacritics fallback; channel listings (a `#`/`!` prefix
  with no text) score text channels 7, voice channels in a text listing 6, plus 3 for a recently
  used channel capped at 10 (7) (`QuickSwitcherResultGenerators.ts:84-90,410-416`); ties for
  users alphabetical.
  Prefix with empty text: `@` recent authors in the channel; `#`/`!` channels of the current
  guild (or all); `*` all guilds. `@` with text also fetches guild members after 300 ms ("Searching
  for people..."; native: the existing member search, if any, else local only — §17 Q12).
- Keys: ↑/↓ and Ctrl+N/Ctrl+P (wrap, skip headers), Enter, Escape. Strings: placeholder "Search
  for channels, people, or communities", empty "No matches found" / "Try a different name or use
  @ / # / ! / * prefixes to filter results.", footer "Start searches with `@` `#` `!` `*` to
  narrow down results.". Layout: centred, max-width 36 rem, radius .75 rem, scroller 20 rem, rows
  2.25 rem, title .8125 rem/600, section header .6875 rem/600 tertiary, icons 1.25 rem, avatars
  1.5 rem, meta ≤10 rem.
- Keybind defaults (`feat/input/state/InputKeybind.ts:268-920`, semantics
  `feat/app/keybindings/KeybindManager.ts:296-425`, `keybind_manager/handlers/defaultHandlers.ts:314-446`),
  fixed, not rebindable (rebinding is the Keybinds page, 6). Every row is built here unless its
  last column says "later":

| Keys | Action | Semantics |
|---|---|---|
| Ctrl+K | Toggle quick switcher | |
| Ctrl+Alt+↑/↓ | Switch between communities | slots [DMs, …guild order], wraps; opens the guild's last channel, else its first non-category non-link channel |
| Alt+↑/↓ | Switch between channels | guild: per category group text then voice, categories and links skipped, muted **not** skipped, collapsed ignored, wraps; not found → first/last. DMs: [home, …DMs sorted] |
| Alt+Shift+↑/↓ | Jump between unread channels | current guild only, same order filtered by unread, wraps |
| Ctrl+Alt+Shift+↑/↓ | Jump between unread channels with mentions | same, mention count > 0 |
| Alt+←/→ | Back / forward through channel history | |
| Ctrl+Alt+→ | Toggle between last community and DMs | |
| Ctrl+Tab / Ctrl+Shift+Tab | Next / previous community or DMs | as Ctrl+Alt+↑/↓ |
| Ctrl+1 … Ctrl+9 | DMs, then the first … eighth community | |
| Ctrl+Shift+N | Create or join a community | add-guild modal |
| Escape | Mark channel as read | only when the channel is unread and no composer affordance is open |
| Shift+Escape | Mark community as read | acks every unread channel and thread of the guild |
| Ctrl+P / Ctrl+I | Toggle pins / inbox | (native already has the popouts) |
| Ctrl+U | Toggle the member list | |
| Ctrl+Shift+T | Start a group DM | friend picker |
| Ctrl+Shift+L | Copy channel link | |
| Ctrl+, | Open settings | |
| Ctrl+F | Search messages | focus the search bar |
| Ctrl+Alt+Shift+V | Jump to the current call | selects the connected voice channel (`InputKeybind.ts:443-445`) |
| Ctrl+Shift+E | Mark the top inbox channel as read | acks the first channel of the inbox's unread list |
| PageUp / PageDown | Scroll chat up / down | one page of the message list |
| Shift+PageUp | Jump to the oldest unread message | the existing jump to a message |
| Tab | Focus the text area | only when no text input has focus |
| Ctrl+Shift+U | Upload a file | the composer's existing file picker |
| Ctrl+M | Toggle saved media | the expression picker on its saved-media tab |
| Shift+F10 | Open the context menu of the focused item | later (6): no keyboard focus on rows before message keyboard mode |

  Message-focused keyboard mode (E, R, P, F, +, Alt+Enter…), Ctrl+Shift+M/D (global mute/deafen),
  Ctrl+Shift+B (soundboard), Ctrl+Shift+V (compact call view), Ctrl+Alt+V (voice message),
  Ctrl+Enter / Escape on an incoming call, Ctrl+Shift+H and Ctrl+/ (shortcut list), zoom, theme
  and custom-CSS keys and drag-and-drop keys are left to 6/7 (§17 Q13); each has a `later` row in
  the parity list.

### 3.8 Voice follow-ups

- Moderation (`feat/member/commands/GuildMemberCommands.ts:35,66`): `PATCH
  /guilds/{gid}/members/{uid}` with `{mute}`, `{deaf}`, `{channel_id, connection_id?}` or
  `{channel_id: null, connection_id}`. The core already emits `ApiRequest::UpdateMemberVoice`
  (`voice/moderation.rs`); the runtime answers 501 (#134). Failure modal
  (`VoiceMemberModerationFailedModal.tsx:13-62`): MISSING_PERMISSIONS "You can't do that" /
  "You don't have permission to do this to this member."; USER_NOT_IN_VOICE "They left the call"
  / "This member isn't connected to voice anymore."; UNKNOWN_MEMBER "Member not found" / "This
  member is no longer in the community. Refresh and try again.".
- Gateway error frames (`gw/gateway/gateway_handler_dispatch.erl:125-132`,
  `gateway_errors.erl:94-175`): `{"op":12,"d":{"code":"VOICE_CHANNEL_FULL","message":"…"}}`;
  codes `VOICE_PERMISSION_DENIED`, `VOICE_MEMBER_TIMED_OUT`, `VOICE_CHANNEL_FULL`,
  `VOICE_CONNECTION_LIMIT_REACHED`, `VOICE_UNCLAIMED_ACCOUNT`,
  `VOICE_ACCOUNT_VERIFICATION_REQUIRED`, `VOICE_CAMERA_USER_LIMIT`, `VOICE_E2EE_REQUIRED`,
  `VOICE_P2P_*`, `VOICE_UPDATE_RATE_LIMITED`, not-found/validation codes. Client
  (`MediaEngineFacadeStateMachine.ts:395-497`, `MediaEngineFacade.ts:2625-2698`):
  VOICE_CHANNEL_FULL → modal "Voice channel full" / "This voice channel has reached its user limit.
  Try again later or join a different channel." (`VoiceChannelFullModal.tsx`); timed out →
  "Something went wrong" / "You can't join while you're timed out."; connection limit →
  "You've reached this voice channel's connection limit."; not found → "This voice channel is no
  longer available."; permission denied → abort silently. Native: the typed frame already exists
  (`fluxer_proto::gateway::GatewayError`, `GatewayErrorCode`, `gateway/voice.rs:405,444,528`),
  the core already fails a join on `CoreEvent::GatewayError` with `VoiceFailure::Gateway(code)`
  (`fluxer-core/src/event.rs:57`, `voice/connection.rs:95-99,622-661`) and the devserver already
  sends refusals (`fluxer-devserver/src/gateway.rs:324`), but the gateway machine only logs op 12
  (`fluxer-gateway/src/machine.rs:283-285`), so nothing reaches the core and a refusal is a 15 s
  timeout (#108); there are no refusal modals.
- User limit: `channel.user_limit` 0–99, 0/absent = none (`C/LimitConstants.ts:15-16`); badge
  `VoiceChannelUserCount.tsx`: two cells, current and limit, `minimumIntegerDigits: 2` ("03",
  "10"), 1 rem tall, .75 rem/500, count cell 1.75 rem, limit cell 1.25 rem on
  `--background-modifier-selected` with a .3125 rem diagonal notch; shown when `user_limit > 0`
  and the row isn't hovered. Pre-check before joining (`VoiceChannelConnector.tsx:55-63`):
  other connections ≥ limit → the same "Voice channel full" modal, no request. Native: the
  model and badge are UI code (`fluxer-ui/src/screens/main/voice_participants.rs:290-302`,
  `UserCount` in `u32`) and `user_limit()` returns `None`.
- One tile (`VoiceGridLayout.module.css:81-97`, `[data-tile-count='1']`): 16:9, width
  `min(available width, available height × 16/9)`, centred both ways; padding sides 12 px (8 at
  ≤759 px, 6 at ≤419 px), top/bottom 14 px (10 at ≤519 px, 8 at ≤359 px); no max size (#428).

### 3.9 Chat follow-ups

- Mark as unread (`feat/read_state/commands/ReadStateCommands.ts:19-68`): acks the message
  before the target (or `target − 1 ms` snowflake if it is the first cached); `mention_count` =
  cached messages after the ack that `shouldMentionFor` (`ReadStateMentionMachine.ts`: blocked
  author no; user mention; @everyone unless suppressed or a thread the user is not in; a role of
  the user unless suppressed; an unmuted private channel always). Request `POST
  /read-states/ack {read_states: [{channel_id, message_id, mention_count, manual: true}]}`
  (1–100; `S/channel/ChannelRequestSchemas.ts:440-452`), falling back on 404/405 to `POST
  /channels/{c}/messages/{m}/ack {manual: true, mention_count}` (`ReadStates.ts:369-384,
  935-996`). Native sends `{"manual": true}` only (#303).
- Group DM icon (`EditGroupModal.tsx`, `useEditGroupForm.tsx`): static formats only (png,
  jpeg, webp, avif, heic, heif, jxl, svg), ≤ `avatar_max_size` (10 MiB fallback), crop 256–1024
  round, "Skip" sends the original; `PATCH /channels/{id} {name, icon: dataURL|null}`;
  "Group updated"; errors "Icon file is too large", "Unsupported icon format", "Animated icons
  are not supported", "Invalid image". The core already builds `EditGroupDmIcon`; the runtime
  answers 501 (#317).
- Attachment actions: Delete (`useDeleteAttachment.tsx`, `DELETE
  /channels/{c}/messages/{m}/attachments/{a}`; confirm "Delete attachment" / "Are you sure you
  want to delete this attachment? This action cannot be undone and will remove the attachment
  from this message."; author only; setting `showMediaDeleteButton`; Shift skips); Favorite
  (`useMediaFavorite.tsx:88-128`: favourited → `DELETE /users/@me/memes/{id}` "Removed from saved
  media"; else "Add to saved media" modal (name, alt text, tags; Save/Cancel) → `POST
  /channels/{c}/messages/{m}/memes {attachment_id | embed_index, name, alt_text?, tags?}` "Added
  to saved media"); Copy image (`MediaMenuData.tsx:415-505`: proxy `format=png`, proxy,
  original, converted to PNG; "Copying image...", "Image copied to clipboard", fallback copies
  the URL); Forward one item (`MediaViewerModal.tsx:462-493`: `message_reference {…,
  attachment_ids: [id] | embed_indices: [i], type: 1}`, comment as a follow-up message).
  Viewer labels (`MediaControls.tsx:167-375`): "Copy media to clipboard", "Download media",
  "Delete attachment", "Forward media", "Reply to message".
- Audio player (`InlineAudioPlayer.tsx`): name, `size · M:SS`, progress bar (←/→ ±5 %), time
  `M:SS / M:SS` (`H:MM:SS` over an hour), volume, favourite, rate button cycling `[1, 1.5, 2,
  0.75]` ("1.5x", tooltip "Playback speed: {rate}"); no length cap for ordinary audio. Voice
  messages: 32 bars from `waveform`, remaining time while playing, rates `[0.75, 1, 1.5, 2]`.
  Native: the 30 s / 20 MiB clip caps stop longer files (`fluxer-audio/src/clip.rs:26-29`), no
  seek/rate (`message_content/audio.rs:7`), stop sets gain 0 (#352).
- Highlight languages: the original uses arborium with the alias map of
  `feat/code_highlighting/utils/ArboriumHighlighting.ts:16-132`; the native build fell back to
  syntect and leaves dockerfile, ini, kotlin, nix, powershell, swift, toml, tsx, typescript, zig
  plain (`rich_text/highlight.rs:180-189`, #293).
- Composer (`ChannelTextarea.tsx`, `LexicalChannelTextareaContent.tsx:155-187,988-999`,
  `barriers/BarrierComponents.tsx`): disabled without SEND_MESSAGES or while timed out, with the
  placeholder "You can't send messages in this channel."; barriers replacing the composer —
  blocked DM ("You have blocked {username}. Unblock them to send messages." + Unblock), timeout
  ("You're timed out. Messaging, reactions, and voice are paused until the timeout expires." +
  M:SS), account/member age gates, "Messaging is temporarily paused in this community.", system
  DM ("System announcements from {productName} staff. You can't reply here."), announcement
  without SEND_MESSAGES ("Follow to get these announcements in a channel you choose." — built in
  Text chat 48); threads: locked barrier, archived notice. Typing
  (`RollingComposerTypingGate.ts:15-37`): none while editing, for `+:emoji:`, `/…`, `s/a/b`;
  empty text sends stop. Native gaps: `ComposerOptions::default()` everywhere
  (`composer/mod.rs:646,1298`), draft echo race, typing while editing (#400).

### 3.10 Profiles and images

- Full modal (`feat/user/components/modals/UserProfileModal.tsx`, `user_profile_modal/ProfileBody.tsx:106-125`,
  `ProfileContent.tsx:35-69`): tabs "Overview", "Mutual friends ({n})" (not bots), "Mutual
  communities ({n})" / "Mutual groups ({n})" / "Mutual places ({n})" (empty "No mutual
  communities found."); Overview: voice activity, local time, member since, roles, connections
  (cards), "Note" ("Click to add a note"); avatar 120 px.
- Popout (`UserProfilePopout.tsx:261-420`, 300 × 520, banner 105, avatar 80): banner + avatar
  (click → full profile), badges (tooltips, links; `UserProfileBadges.tsx`), name/username/
  pronouns (click → full profile), custom status, voice activity, bio + "View full profile",
  local time, member since, roles, connections (compact), footer "Message" / "Open DM" /
  "Edit profile" (self).
- Local time (`UserProfileShared.tsx:213-262`): `profile.timezone_offset` minutes east of UTC;
  `now + offset` formatted 12/24 h by locale, every 30 s; "Local time", "Same time as you",
  "{duration} ahead of you", "{duration} behind you". Member since: "{productName} member since"
  or, in a guild, "Member since" with the account and join dates.
- Triggers (`PreloadableUserPopout.tsx`): message avatar and name, reply preview author,
  mention, member list item, voice participant, avatar stacks, stream spectators; Shift+click
  inserts a mention; hover preloads; right-click opens the user menu (§3.2 e).
- Image retry (`feat/messaging/utils/ImageCacheUtils.ts:37-43,177-232,323-450`,
  `useImageRecovery.ts`, `BaseAvatar.tsx:163`): 30 s load timeout; up to 2 retries per cycle at
  `min(d + 2·d·random, 10 s)` from d = 1 s; after a failed cycle a cooldown of
  `min(60 s, 2 s × 2^(cycles−1))`; the fallback shows meanwhile; woken by network online and
  window focus (≤ once per 15 s). Native: no retry (`fluxer-ui/src/images.rs`, #209).

### 3.11 Notifications

- Click (`desk/main/NotificationsIpc.ts:175-183`): restore if minimised, `show()`, `focus()`,
  then navigate to `channelMessage(guild, channel, message)`.
- Icon (`feat/notification/utils/NotificationIconURL.ts`): the guild-member avatar, else the user
  avatar, else the default avatar, PNG at 128 px.
- Identity (`desk/common/DesktopIdentity.ts`, `desk/main/Bootstrap.ts:51-52`,
  `electron-builder.config.cjs:411-423`): Windows AppUserModelID `Fluxer.Fluxer` with a toast
  activator CLSID; Linux desktop entry `app.fluxer.FluxerDesktop`, hints `desktop-entry`,
  `category: im`, `urgency: normal`, a default action. The native client uses its own identity
  (`fluxer-platform/src/lib.rs:51-57`, `APP_ID`, `WINDOWS_APP_USER_MODEL_ID`) — Flaxative is a
  different app, not a drop-in for Fluxer's entry (§17 Q6).
- `PASSIVE_UPDATES` (`gw/guild/guild_passive_sync.erl`): every 30 s, for guilds with > 250
  members that the session has not marked active: `{guild_id, channels: {channel_id:
  last_message_id}, voice_states?: [...]}` with only changed, viewable channels; a guild
  becomes active with op 14 `{subscriptions: {gid: {active: true, sync: true}}}`
  (`GatewayGuildSubscriptionSynchronizer.ts:43-50`); passive sessions still get MESSAGE_CREATE
  that mentions the user. The client raises `last_message_id` (unread dot) and passes voice
  states on (`feat/guild/events/PassiveUpdates.ts`). Native: only listed (#196).

### 3.12 Report message

- Server-driven flow (`feat/moderation/commands/ReportFlowCommands.ts`,
  `api/report/ReportController.ts:33,61`, `S/report/ReportFlowSchemas.ts:66-149`,
  `api/report/flows/ReportFlowScreens.ts:89+`): `GET /reports/flows/message?surface=in_app&locale=`
  returns `{target_type, surface, revision_hash, locale, start_screen_id, guidelines_url, screens,
  notices}` (`:110-125`). A screen is `{id, title, subtitle, urgent, options, options_heading,
  checklist, next_screen_id}` — there is no per-screen kind: an info screen has
  `next_screen_id` and a Next button instead of options, a checklist screen has `checklist
  {items: [{id, label, description}], min_checked, outcome}`. Each option is `{id, label,
  outcome}` with `outcome {type: screen | submit | end | link, screen_id, reason, notice_id, url}`
  (`:66-81`): `screen` goes to another screen, `submit` shows the summary then files the report,
  `end` finishes without a report (showing notice `notice_id`, or the thank-you screen when
  null), `link` opens a page. Notices are top-level `{id, title, body}`. The client walks from
  `start_screen_id` and submits `POST /reports/flows/message/submissions {channel_id, message_id,
  revision_hash, locale?, steps: [{screen_id, option_id?, item_ids?}]}` (1–16 steps, 1–32 item
  ids, `locale` optional; `:129-149`); "Check your report", "Send report", "Report sent", the
  thank-you screen offers "Block {name}". A legacy `POST /reports/message {channel_id,
  message_id, category}` exists.

## 4. Architecture

Same shape as Text chat: `fluxer-proto` types first (with server-shaped fixtures), `fluxer-api`
endpoints, `fluxer-core` decides everything in pure reducers and selectors, `fluxer-ui` draws
models and emits actions, `apps/fluxer` executes effects.

```
fluxer-ui ──UserAction──▶ fluxer-core::{notif_settings, presence, social, invites, menus, switcher, keynav, …}
   ▲                                     │ Effect::{Api, SendGateway, Schedule, Persist, Notify, Clipboard, Window}
   │                                     ▼
   └── &App ◀── CoreEvent::{Gateway, Api, Timer, Idle} ◀── apps/fluxer (runtime, idle probe, notifications)
```

New core modules (each its own file and state, wired into `App::apply`):

- `fluxer-core::notif_settings` — `UserGuildSettings` by guild (and `@me`), effective mute and
  level for any channel (`is_muted(app, channel)`, `muted_until`, `level(app, channel)`,
  `suppresses(app, message)`), mute writes (immediate) and modal writes (3 s debounce),
  expiry timers. Every consumer (read state, sidebar, guild rail, notifications, quick switcher,
  keyboard navigation) asks it; none reads the raw settings.
- `fluxer-core::presence` grows the user's own status: chosen status, `status_resets_at`,
  custom status, idle/afk from `CoreEvent::Idle(IdleState)`, the op 3 frame to send when it
  changes (the gateway machine, not the core, keeps it for identify and re-sends it on resume).
- `fluxer-core::social` — relationships (moved from `chat::dms`, which keeps reading them
  through it), friend actions and which of them confirm (through the existing store confirm,
  `chat::Confirm`), the friends page model, blocked users.
- `fluxer-core::invites` — invite code detection in content, an invite cache (code →
  `Loading | Resolved(InviteResponse) | Failed(reason)`), accept flow, create flow, add-guild
  flow, leave guild / leave group.
- `fluxer-core::menus` — pure selectors that build each context menu as a `MenuModel { groups:
  Vec<Vec<MenuItem>> }` with `MenuItem { id: MenuItemId, label, kind: Action | Toggle(bool) |
  Submenu(Vec<MenuItem>) | Disabled, danger, hint }` and the `UserAction` each sends. The UI turns
  a `MenuModel` into `widgets::context_menu::Item`s; the item lists are tested in core, the
  drawing in UI.
- `fluxer-core::switcher` — quick switcher query parsing, result generation and scoring, and the
  recent channel visits (persisted, §7); Alt+←/→ use a separate back/forward history.
- `fluxer-core::keynav` — the navigation keybind actions (`UserAction::Navigate(NavAction)`).
- `fluxer-core::report` — the report flow state machine over the server's screens.
- `fluxer-core::profiles` grows the full profile (mutuals, note, timezone).

`fluxer-gateway` delivers op 12 as the existing `fluxer_proto::gateway::GatewayError` (typed
`GatewayErrorCode`), which the runtime turns into the existing `CoreEvent::GatewayError` (#108);
no new event type.
`fluxer-platform` gains the idle probe (`idle::system_idle() -> Option<Duration>`), the
notification click → window raise path and toast identities. `fluxer-ui` gains a keybinding
layer (a table from key chords to `UserAction`s, in `app.rs`'s `window_event`), the modals and
menus, and image retry. `fluxer-audio`/`apps/fluxer` route audio attachments through the
FFmpeg media player of Text chat 64–68 instead of the 30 s clip cache.

No new crate. New dependencies: none expected; the idle probe uses `windows` (already in the
graph) `GetLastInputInfo` and on Linux the `org.freedesktop.ScreenSaver.GetSessionIdleTime` /
`org.gnome.Mutter.IdleMonitor` D-Bus methods through `zbus` (already in the graph). Extra
syntect grammars (#293) are `.sublime-syntax` files vendored under `fluxer-ui/assets/syntaxes/`
with their licences.

## 5. Protocol (`fluxer-proto`, `fluxer-api`, `fluxer-gateway`)

- `models::guild_settings`: `UserGuildSettings`, `ChannelOverride`, `MuteConfig {end_time:
  Option<Timestamp>, selected_time_window: i64}`, `MessageNotifications::{Null, AllMessages,
  OnlyMentions, NoMessages, Inherit, Unknown(i8)}`, `UserGuildSettingsPatch` (only set fields;
  `channel_overrides: Option<Option<BTreeMap<..>>>` so the whole map or `null` is sent);
  `ReadyPayload.user_guild_settings`; `GatewayEvent::UserGuildSettingsUpdate`.
- Presence: `CustomStatus {text, expires_at, emoji_id, emoji_name, emoji_animated}` typed
  (replacing `Value` in `Presence`, `PresenceUpdate`, member-list rows; unknown shapes → `None`,
  never an error); `UserSettings::{status(), status_resets_at(), status_resets_to(),
  custom_status(), afk_timeout(), trusted_domains(), default_hide_muted_channels(),
  developer_mode()}`; `UserSettingsPatch` gains `status`, `status_resets_at`,
  `status_resets_to` (nullable: `Option<Option<_>>`), `custom_status`, `trusted_domains`,
  `default_hide_muted_channels`.
- `GatewayEvent::PassiveUpdates {guild_id, channels: BTreeMap<Snowflake, Snowflake>,
  voice_states: Vec<VoiceState>}`; `Channel.user_limit: Option<u16>` (#107);
  `UserSettings::default_hide_muted_channels()`. Op 12 needs no new type: `GatewayError {code:
  GatewayErrorCode, message}` exists (`gateway/voice.rs:405,528`).
- Relationships: `FriendRequestByTag {username, discriminator}`, `RelationshipPut {type}`,
  `RelationshipNickname {nickname}`; `Relationship` gains the two voice-activity flags.
- Invites: `InviteResponse` (`InviteType::{Guild, GroupDm, Unknown}`, `GuildPartial` with
  `splash`, `icon`, `features`, `visits_enabled`), `InviteMetadata`, `ChannelInviteCreate
  {max_age, max_uses, temporary, unique}`; `GuildCreateRequest {name, icon}`; `LeaveGuildQuery
  {delete_messages}`, `LeaveGroupQuery {silent, delete_messages}`; `WellKnown.endpoints.invite`.
- Read state: `ReadStatesAck {read_states: Vec<ReadStateAckEntry {channel_id, message_id,
  mention_count, manual}>}`; `AckRequest` gains `mention_count`.
- Report, as §3.12: `ReportFlow {target_type, surface, revision_hash, locale, start_screen_id,
  guidelines_url, screens, notices}`, `ReportScreen {id, title, subtitle, urgent, options:
  Vec<ReportOption {id, label, outcome}>, options_heading, checklist: Option<ReportChecklist
  {items, min_checked, outcome}>, next_screen_id}`, `ReportOutcome {type: Screen | Submit | End |
  Link | Unknown(String), screen_id, reason, notice_id, url}`, `ReportNotice {id, title, body}`,
  `ReportSubmission {channel_id, message_id, revision_hash, locale?, steps: [{screen_id,
  option_id?, item_ids?}]}` (kept permissive: an unknown outcome type is `Unknown` and ends the
  flow with the legacy report).
- Profiles: `UserProfile` already has `profile_badges`, `mutual_friends`, `mutual_guilds`,
  `timezone_offset` and the `UserProfileQuery` with `with_mutual_friends`/`with_mutual_guilds`
  (`models/profile.rs:59,72,79,86,167-171`; `fluxer-api` `user_profile`, `users.rs:20`); added:
  typed `connected_accounts` (`S/connection/ConnectionSchemas.ts:27-39`, untyped today at
  `profile.rs:82`) and notes, which are not in the profile answer: `GET /users/@me/notes`,
  `GET`/`PUT /users/@me/notes/{id}`, `USER_NOTE_UPDATE`.
- Member voice moderation: `MemberVoicePatch {mute?, deaf?, channel_id?: nullable,
  connection_id?}` for `PATCH /guilds/{gid}/members/{uid}` (`S/guild/GuildRequestSchemas.ts:157-166`; #134).
- Forward one attachment: `MessageReferenceRequest.attachment_ids`, `embed_indices` (#298 part).
- `fluxer-api`: every endpoint of §3 (each named in the plan's API tasks).
- `fluxer-gateway`: op 12 → the existing `GatewayError`, delivered to the runtime, which turns it
  into `CoreEvent::GatewayError`; presence as the original's `GatewaySocket.ts:573-601,1010,1114`:
  the machine remembers the last op 3 the core sent through `Effect::SendGateway`; while
  disconnected an op 3 is only remembered (not sent, not queued); IDENTIFY carries it as
  `presence`; after `RESUMED` it is re-sent once (`resendPresence`).

## 6. Core

### 6.1 State

```text
app.notif_settings: NotifSettings { by_guild: HashMap<GuildKey(Guild|Me), UserGuildSettings>,
                                    pending: debounced patches, timers: mute end times }
app.presence.me: OwnPresence { chosen: UserStatus, resets_at, custom: Option<CustomStatus>,
                               idle: bool, afk: bool, last_sent: Option<PresenceUpdate> }
app.social: Social { relationships, friends_tab, search, add_friend: AddFriendState }
app.chat.confirm: Option<chat::Confirm>   (existing; gains relationship, close DM, open blocked
                                           DM, leave group/guild, delete attachment variants)
app.invites: Invites { cache: HashMap<code, InviteState>, modal: Option<InviteModal>,
                       create: Option<CreateInvite>, add_guild: Option<AddGuild> }
app.switcher: Switcher { open, query, results, selected,
                         recent_visits: Vec<ChannelVisit> (≤ 20, persisted) }
app.ui.last_channel_per_guild (existing, now persisted), app.nav.history (back/forward)
app.report: Option<ReportFlowState>
app.chat.settings: LocalChatSettings { …, recent_searches: BTreeMap<Scope, Vec<RecentSearch>> }
```

### 6.2 Rules (each a reducer or selector test)

- **Mute state**: effective mute of a channel = its override muted (and not expired) or its
  parent category's override or the guild muted; DMs use the `@me` overrides. Level = channel
  override unless INHERIT/NULL, else the category's, else the guild's, default ALL_MESSAGES.
  A mute write sets `{muted, mute_config}` immediately and keeps the rest; overrides are sent
  as the full map; an answer or `USER_GUILD_SETTINGS_UPDATE` replaces the guild's settings; an
  expiry timer at `end_time` unmutes locally (and the original writes nothing back, so neither
  does the native client). A failed write reverts and shows the original's error toast.
- **Unread and badges**: a muted channel is not unread for the sidebar dot and the guild pill,
  its mentions still count; `hide_muted_channels` hides muted channels and all-hidden
  categories unless selected/connected/visibly unread; a guild without a settings entry uses
  `user_settings.default_hide_muted_channels`.
- **Mentions**: `mentions_me(app, message)` per the original's machine (blocked author no; user
  mention; @everyone unless suppressed or a thread not joined; a role of mine unless suppressed;
  unmuted DM). Used by notifications, `mention_count` on manual ack, the quick switcher.
- **Notifications**: none for a blocked author, while DND, for a `SUPPRESS_NOTIFICATIONS`
  message, while muted at any level, at NO_MESSAGES; ONLY_MENTIONS requires `mentions_me`;
  threads use the thread-member level (joined) or the new-post level else ONLY_MENTIONS
  (unjoined); carries `icon: AvatarRef` (#54).
- **Status**: `SetStatus { status, duration }` → PATCH and op 3; the expiry timer resets to
  online; `SetCustomStatus { text, emoji, clear_after }` → PATCH; an expired custom status is
  `None` in every selector; idle (from `CoreEvent::Idle`) makes the sent status `idle` only if
  the chosen one is online; `afk` after `afk_timeout`; op 3 sent whenever the computed presence
  changes, never twice the same (keeping it across identify and resume is the gateway
  machine's job, §5).
- **Friends**: tabs, search, sections and sorting as §3.5; each action confirms, and Shift skips
  the confirm, exactly as §3.5's table says for its surface; add by tag parses as the original
  and maps API error codes to the strings.
- **Invites**: `invite_codes(content, endpoints) -> Vec<String>` (≤10, deduped, `<…>` skipped);
  `ResolveInvite(code)` once per code; accept flow as §3.6; create opens with the default invite
  then "Create new link" replaces it; "Invite" to a friend sends the link in their DM.
- **Menus**: each menu builder returns exactly §3.2's built items, in order, with conditions;
  the mute submenu and the Unmute row; "Copy … ID" always.
- **Quick switcher**: §3.7's sections, prefixes, limits, scoring and wraparound.
- **Keyboard navigation**: §3.7's table, including wrap and not-found rules.
- **Voice**: a `GatewayError` while joining already ends the join with
  `VoiceFailure::Gateway(code)`; the code maps to the original's modals (channel full, timed out,
  connection limit, unavailable, other; permission denied cleared silently); joining a channel
  at its limit refuses locally with the "Voice channel full" modal; `UpdateMemberVoice` failures
  map to the three modal kinds.
- **Report**: start at `start_screen_id`, follow option and checklist outcomes (screen, submit,
  end, link), Next on info screens, back, submit with `revision_hash` and steps, end notices,
  "Block {name}" on the thank-you screen.
- **Blocked messages**: consecutive messages from blocked users collapse into one
  "{count} blocked messages" row that reveals them on click (§12).

## 7. Persistence (`fluxer-platform::settings`)

`[chat]` table (#371): `drafts` (`{channel_id = "text"}`), `recent_searches` (`[[chat.recent_searches.<scope>]] query, ts`),
`hide_crosspost_nudge`, and `[chat.settings]` read value by value like `[voice.settings]`
(`ChatSettings::stored()` / `from_stored()`, one bad value never costs the file). Trusted
domains move to the synced setting (§17 Q2): the local `trusted_domains` list, if any, is merged
into the account's list once (PATCH) and then dropped from the file. A file from before this
sub-project loads with defaults; a file written by this version loads in the previous one
(unknown table ignored — checked by a test against the previous `SettingsFile`).

`[navigation]` table, as the original persists `SelectedChannel`
(`feat/navigation/state/SelectedChannel.ts:30,55`): `selected_channels` (guild id or `@me` →
channel id; the store's `last_channel_per_guild`) and `recent_visits` (`{channel_id, guild_id,
ts}`, newest first, ≤ 20; the quick switcher's "Previous channels"), read value by value like the
other tables. The back/forward history (Alt+←/→) is not persisted.

## 8. UI (`fluxer-ui`)

Cloned from §3; every screen has a screenshot test against the devserver `dailyuse` scenario and
names the fork component and CSS file its dimensions came from. Strings are the original's.

- `widgets::context_menu`: `max-content` width between 13 rem and 21.5 rem measured from the
  widest row (label + icon + hint/caret), labels never wrap (ellipsis past the max), hint rows,
  disabled items, submenus whose trigger also acts on click (#367, #443). All existing menus
  (message, thread, participant, stream, PiP, notes, plus) inherit it.
- `screens/main/menus/{channel,category,guild,user,dm}.rs` — right-click handlers on
  `sidebar.rs`, `guild_rail.rs`, `member_list.rs`, `dms/mod.rs`, message author/avatar and
  mentions (`message_row.rs`, `rich_text` mention spans).
- `screens/main/modals/{notification_settings,leave,invite,invite_accept,add_guild,custom_status,report,voice_refusal,add_saved_media,friend_nickname}.rs`;
  the new confirms are drawn by the existing confirm modal
  (`screens/main/message_actions/confirm.rs`), generalised, not by a second one.
- `screens/main/user_area.rs` + `status_popout.rs`.
- `screens/main/friends/{mod,list,add}.rs`, `screens/settings/blocked_users.rs`.
- The blocked-message group row in the message list; "Trust all external links" and the synced
  "Hide muted channels by default" in `screens/settings/advanced_chat.rs`.
- `screens/main/quick_switcher.rs`; `app.rs` keybinding table.
- `screens/main/profile_modal/*`, `profile_popout.rs` additions.
- `widgets/message_content/invite.rs` (invite card).
- `images.rs` retry.

## 9. Runtime, devserver, packaging

- `apps/fluxer`: executes every new `ApiRequest` (and `UpdateMemberVoice` #134,
  `EditGroupDmIcon` #317, `ReadStatesAck` with fallback); feeds `CoreEvent::Idle` from the idle
  probe (every 15 s); a notification click raises the window (iced `window::gain_focus` /
  `window::minimize(false)` through the UI's runtime channel) and selects the message; the
  author avatar is fetched (PNG 128) through the image cache and handed to the notifier; audio
  attachments play through `media_rt`.
- `fluxer-platform`: Linux notifications get the `desktop-entry` hint (`APP_ID`) and
  `urgency`; Windows toasts use the AUMID (with the shortcut Velopack installs; verify its
  AUMID property); idle probe.
- `fluxer-devserver` `dailyuse` scenario (on top of `textchat`): READY with
  `user_guild_settings` (a muted channel, a muted category with expiry, overrides), a 300-member
  guild "Big" not selected that scripts `PASSIVE_UPDATES`, relationships of all four types, a
  voice channel with `user_limit = 2` already holding two users (op 12 VOICE_CHANNEL_FULL on
  join), a channel without SEND_MESSAGES, invite codes in messages (a valid one, an expired one,
  a group DM one); REST: user guild settings (echoing `USER_GUILD_SETTINGS_UPDATE`), settings
  PATCH of status/custom_status (echoing `PRESENCE_UPDATE` to a second scripted session view and
  `USER_SETTINGS_UPDATE`), op 3 accepted and recorded, relationships (all verbs, error codes for
  `#9999`), invites (GET/POST/create/list), `POST /guilds` (creates a guild and sends
  `GUILD_CREATE`), leave guild/group, member PATCH (moves/disconnects echo voice states),
  `read-states/ack` (and a flag answering 404 to test the fallback), report flow screens and
  submission, profiles with mutuals/badges/timezone, notes, attachment delete, memes.

## 10. Settings parity

`docs/parity/settings.toml` gets owner `"8"` (the parity check's owner list grows to 1–8) and
these move from 7 to 8 with `done` (or `planned` + note): notification entries that are per
guild/channel, `notifications-afk-timeout` (read for afk; the setting UI stays 7),
`chat-settings-hide-muted-channels` (now honoured), `privacy-safety-*` friend-request entries if
any (verify), `blocked-users` section. A new `docs/parity/dailyuse.md` lists every item of §3
(each menu row of §3.2 included) with done / later (N) / not planned + reason. `textchat.md`
rows "Context menu | Report message" and "Link | Invite URLs open the invite modal" and "DMs |
Friends page" become `done`; `voice.md` rows "Participant menu | Add / Remove / Accept / Ignore
friend, Block / Unblock" and "View profile" become `done`.

## 11. Testing

| Layer | How |
|---|---|
| Protocol | A fixture per new event and endpoint, shaped like the server (§3 paths in the fixture README); `CustomStatus` and `UserGuildSettings` tolerate missing and null fields; spec_contract against the vendored OpenAPI. |
| API | wiremock: user guild settings (full overrides map, `@me`), relationships (each verb, error codes), invites, create guild, leave with query flags, read-states ack 404 fallback, report flow, profile with mutuals. |
| Gateway | op 12 frame → `GatewayError`; presence re-sent after resume. |
| Core | Reducer and selector tests for every rule of §6.2; table tests: menus item lists per (channel kind × permissions × state), mute inheritance × expiry, notification decision table (DND × mute × level × suppress × mention kind), quick switcher ranking, keyboard navigation wraps; proptest: any interleaving of mute writes and `USER_GUILD_SETTINGS_UPDATE` ends at the server's state. |
| UI | Headless model tests; screenshot tests per screen (Linux); context menu width tests (short and long labels, never wraps). |
| Whole app | Devserver end to end (acceptance task). |
| Live | Charles's checklist (§2) against an Electron client. |

## 12. Security and privacy

- Invite codes and invite URLs are not secrets but are not logged at info level; `--record`
  keeps them (they are in message content anyway).
- Report submissions carry only ids and the chosen options; no message content is copied.
- The idle probe reads only an idle duration; nothing about other applications.
- Blocking is honoured locally once the server confirms it. The original collapses consecutive
  messages from blocked users into a "{count} blocked messages" row that reveals them on click
  (`feat/channel/components/BlockedMessageGroups.tsx:30`,
  `feat/messaging/utils/MessageGroupingUtils.ts:97-104,170-200`); built here (core selector in
  Daily use 22b, UI in 37b). The advanced "Hide messages from blocked users"
  (`docs/parity/settings.toml:272`), which drops them entirely, stays later (7).

## 13. Divergences from the original (deliberate)

- Keybinds are fixed (no rebinding, no keyboard mode for messages) until sub-project 6.
- No guild preview/visits: "Preview" and visit flows join instead (§17 Q11).
- Guild administration items are omitted from menus (7), not shown disabled — as the earlier
  sub-projects did for later rows.
- "Delete my messages" (the switch of both leave modals, and the menu items) is omitted: with it
  the server requires sudo verification (7).
- Idle detection on Wayland compositors without the D-Bus idle APIs falls back to window input
  activity (§17 Q4).
- Notification identity is Flaxative's, not Fluxer's (§17 Q6).

## 14. Risks and what could not be verified

- `selected_time_window` units: the client sends ms; the request schema does not name a unit,
  the response schema says seconds (§3.4); the native client copies the client (§17 Q10).
  Electron must show the same mute duration — in the live checklist.
- The server's report flow screens are data; their shape is the schema's
  (`S/report/ReportFlowSchemas.ts:66-149`) but was not checked against a live answer — unknown
  outcome types are kept and the legacy endpoint is the fallback.
- `PASSIVE_UPDATES` needs a guild over 250 members; only the devserver exercises it.
- Windows toast clicks need the AUMID on the Start-menu shortcut Velopack creates; if it differs,
  clicks may not reach the app (checked on Windows hardware, like #204).
- The quick switcher's `@` server member fetch: the native client has no member search request
  yet; local results only unless the task finds the endpoint (§17 Q12).

## 15. Issues closed

Numbers are Daily use plan tasks (as revised 2026-11-14: Task 3 merged into 2; 11, 16, 22, 26,
34, 37 split into lettered parts). #371, #315 (7); #129 (17, 18, 29, 31; closed by 40), #367,
#443 (8); #303 (22a); #317, #372, #397 (22a, 28, 37a); #376 (22a, 37a); #364, #378, #352 (25,
37a); #293 (10); #400 (22b, 37b); #216, #217, #218 (2, 23, 38); #209 (9); #55, #54 (24, 27;
closed by 28); #196 (24); #134 (5, 28); #108 (6, 21, 36); #107 (1, 21, 36); #428 (36); #383
(15, 33); #476 (voice participant Mention/Message, reusing the user menu's items, 31); #417
("Trust all external links", the synced `"*"`, 22c and 37c).

## 16. Parity rows moved

See §10. Every row of §3.2 marked O gets a `later (7)` row (or `later (6)` / `not planned`) in
`docs/parity/dailyuse.md`, so the parity list keeps one row per omitted item.

## 17. Questions for Charles (non-blocking; recommended choice is what gets built)

- **Q1 — Sub-project number.** "Daily use" is sub-project **8**, built before Camera (5),
  Desktop shell (6) and the long tail (7); parity owner `"8"` is added to the check.
  Alternative: fold it into 7 and renumber nothing (the parity rows would not show what moved).
- **Q2 — Trusted domains synced.** The original keeps them in `user_settings.trusted_domains`;
  the native client stores them locally. Recommended: read and write the synced list (merge the
  local list into it once), so trusting a host in one client trusts it in both. Alternative: keep
  local only.
- **Q3 — Recent searches scope.** Recommended: per guild (DMs per channel), 10 kept, 5 shown,
  as the original. Alternative: keep the native global list.
- **Q4 — Idle detection.** Recommended: OS idle time on Windows (`GetLastInputInfo`) and on Linux
  through `org.gnome.Mutter.IdleMonitor` / `org.freedesktop.ScreenSaver.GetSessionIdleTime`
  where the session offers them; else input in the client's own windows (recorded by the UI's
  `window_event`, read by the runtime — plan Task 28). Alternative: window input only (simpler;
  shows Idle while you work in another app).
- **Q5 — Audio attachments through FFmpeg.** Play every audio attachment through the media
  player of Text chat 64–68 (no length cap, seek, rate), keeping the clip cache for the
  soundboard only. Alternative: raise the clip caps (still no seek, memory grows).
- **Q6 — Notification identity.** Use Flaxative's own desktop entry and AUMID (it is a
  separate app). Alternative: reuse Fluxer's (`app.fluxer.FluxerDesktop`, `Fluxer.Fluxer`),
  which would merge both apps' notifications in the OS settings.
- **Q7 — Friends page "Active now" sidebar.** Leave it out (it lists friends' voice activity
  and games; the native client has no activities). Alternative: show friends in voice only.
- **Q8 — Hide muted channels.** *Decided in review (parity):* per guild as the original
  (`user_guild_settings.hide_muted_channels`, from the guild menu checkbox); "Hide muted channels
  by default" is the synced `user_settings.default_hide_muted_channels`
  (`S/user/UserRequestSchemas.ts:387`), which replaces the native local
  `hide_muted_channels_by_default` (`chat/settings.rs:90`); the earlier idea of using the local
  setting as the default was not what the original does.
- **Q9 — User area popout extras.** Build "Edit profile" (opens Settings → Profile placeholder),
  "Copy user ID"; leave out "Switch accounts", "Copy build info", "Copy voice diagnostics" (7).
- **Q10 — Mute duration units.** Send `selected_time_window` in milliseconds as the original
  client does (the request schema names no unit; the response schema says seconds; Int32 holds
  3 days in ms). Alternative: seconds per the response schema (Electron would then show a wrong
  duration).
- **Q11 — Guild visits / preview and "Delete my messages".** Not built here; invites with visits
  enabled join directly (the card says "Join community" where the original says "Preview";
  plan Task 16a), and the "Delete my messages" switch of both leave modals is left out (sudo
  verification). Alternative: build sudo verification now.
- **Q12 — Quick switcher scope.** Build users, group DMs, text and voice channels, guilds and
  links; leave out "virtual guilds", settings pages and the server-side member fetch (local
  members only). Alternative: add settings-page results now (needs the settings search index).
- **Q13 — Keybinds beyond navigation.** Build the navigation and chat keybinds of §3.7 now with
  fixed defaults; leave message keyboard mode, global mute/deafen, zoom and the shortcut list to
  6/7. Alternative: build the keybind registry and rebinding page now.
- **Q14 — Report flow fidelity.** Render the server's screens generically (no hard-coded
  categories), falling back to the legacy `POST /reports/message` with "other" if the flow
  answer cannot be parsed. Alternative: only the legacy endpoint with a fixed category list.
