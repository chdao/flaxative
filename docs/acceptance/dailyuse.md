# Daily use acceptance (sub-project 8)

The acceptance list of the Daily use spec §2
(`docs/superpowers/specs/2026-11-14-fluxer-native-dailyuse-design.md`, items 1–12): what the
automated suite covers, the live checklist only Charles can run against an Electron client on
the same account, the open follow-ups and bugs, and the known gaps (spec §13, §14). Written by
Daily use 41 of `docs/superpowers/plans/2026-11-14-dailyuse.md` (issue #533).

**Result: not accepted yet.** Everything an agent can check without an account is covered by
tests against fixtures and the devserver and is green locally. Every item needs the live
checklist below (an Electron client next to Flaxative, the live instance, a real notification
daemon and real idle time). The acceptance run found two bugs, both fixed in this task:
a mention that arrives while the client runs never badged its channel (#644), and no
devserver run could show that settings survive a restart (#643). Shortfalls Charles will
meet on the way, each with an issue, are under "Known gaps".

## What was tested

- **Commit:** `origin/dailyuse` at `978a6a97` (every Daily use task merged, and #639) plus this
  task.
- **By an agent, without credentials:** `FLUXER_SCREENSHOT_TESTS=1 FLUXER_LIVEKIT_TESTS=1
  cargo xtask ci` on Linux; the end-to-end test below; a manual-style smoke of
  `flaxative --devserver dailyuse` (below). Not set: `FLUXER_DESKTOP_TESTS` (real clipboard,
  idle probe, notifications; Daily use 27 recorded its own run). Nothing was run against
  `fluxer.forked.io`, against an Electron client, or on Windows in this task.

### The end-to-end test

`apps/flaxative/tests/dailyuse_acceptance.rs::daily_use_session` runs the whole client
(runtime, store, gateway and REST over loopback, the daily-use runtime of Daily use 28)
against the in-process devserver playing `fixtures/scenarios/dailyuse.toml`. It is driven only
by what the views send: the actions of the rows of the core's menus (`menus::channel`,
`menus::user`, `menus::guild`), of the status popout, the friends page, the invite cards, the
quick switcher and the report modal, and the keybinds' `NavAction`s. It checks the published
snapshots (what the views render, through the same selectors), the requests the client sent
(the `--record` REST log: method, path, JSON body, status), the dispatches the devserver
answered with (the `--record` gateway log: the server's own state), the op 3s the devserver
received, and a fake notifier. The settings file lives in a temporary directory
(`Runtime::with_devserver_settings`, #643). One session, in order:

| Step | What is asserted |
| --- | --- |
| Restart | Session 1 opens Forked's `#general`, types a draft, submits the search "release notes", opens `#announcements`, goes to the DM list; once `settings.toml` holds the three, it shuts down. Session 2 (same home, a new devserver): the draft of `#general` is back, the recent search is back, and clicking Forked opens `#announcements`. |
| Mute `#general` for 15 minutes | Its menu's "Mute channel ▸ For 15 minutes": the `PATCH /users/@me/guilds/{Forked}/settings` body carries the **whole** `channel_overrides` map (the four READY overrides unchanged: `#releases` muted, "Quiet corner" muted, "Archive" collapsed, `#gallery` on "Only mentions") plus `#general` with `muted: true`, `mute_config.selected_time_window: 900000` (ms, spec §17 Q10) and an `end_time`; the server's `USER_GUILD_SETTINGS_UPDATE` holds the same map. The menu then shows "Unmute channel" with "Muted until …". |
| No notification, a mention badges | From the DM list, ada posts a plain message and an @mention in the muted `#general`: no notification from it, and its mention count goes up (#644); a message in `#announcements` does notify (the notifier works; the mute kept it quiet). |
| Do not disturb for 1 hour | The status popout's "Do not disturb ▸ For 1 hour": a `PATCH /users/@me/settings` with `status: "dnd"` and no `custom_status`, an op 3 with `dnd` at the server, the own status shows DND; a mention in `#announcements` then shows no notification. |
| Custom status | "🚀 Shipping daily use", clear after 30 minutes: a PATCH with `custom_status {text, emoji_name, expires_at}` and no `status`; the popout shows it. |
| Accept hedy | The friends page's Pending tab (badge 1) has hedy's row with "Accept" on the friend-row surface; it asks first (Task 15's table), the confirm's button sends it, `PUT /users/@me/relationships/{hedy}`; hedy is a friend. |
| Block mallory | Mallory is blocked in READY: her messages of `#general` are folded. Unblocked from Blocked users (confirm): they show. Blocked again from her member menu's "Block" (confirm): `PUT …/relationships/{mallory}` with `type: 2`, answered 200 with the blocked relationship; every message of hers is in a blocked group again, "hey, anyone around?" and "@charlie answer me" as one group of 2. |
| Join through an invite card | Ada posts a `…/invite/lounge` link: the message has one card, which resolves to a guild card "Lounge" with "Join community"; its button joins: Lounge appears and its `#welcome` is selected. |
| Create a community | "Create or join a community ▸ Create", name "Acceptance club" and a PNG icon: the new guild opens, with its icon; the server's `GUILD_CREATE` names the user as owner. Its menu has no "Leave community" (the owner cannot leave: `CANNOT_LEAVE_GUILD_AS_OWNER`, `GuildMenuData.tsx:459`). |
| Leave a community | Lounge's menu "Leave community", confirmed: `DELETE /users/@me/guilds/{Lounge}`; Lounge is gone. |
| Ctrl+K, Alt+↓ ×2, Escape | Ctrl+K, "general": `#general` ranks first and Enter opens it in Forked; Alt+↓ goes to `#announcements`, Alt+↓ again to `#releases` (muted channels are walked); Escape sends its ack (`POST /channels/{releases}/messages/…/ack`) and it is read. |
| Join the full voice channel | "Small room" (`user_limit = 2`, grace and linus in it): the refusal modal "Voice channel full". |
| Community-mute grace | Grace's participant menu (`flaxative-ui`'s `participant_menu::model`) has "Community mute"; its action sends `PATCH /guilds/{Forked}/members/{grace}` with exactly `{"mute": true}`; grace's voice state turns muted. |
| Mark a mention unread | "Mark as unread" on linus's mention: `POST /read-states/ack` with one entry `{channel_id, message_id (the message before), mention_count, manual: true}`, the count being the mentions from there on (`manual_ack`); `#general` is unread again with that many mentions. `mark_mention_unread_with_legacy_ack` repeats it on `dailyuse_legacy_ack.toml`: the bulk ack answers 404, the per-message ack carries the same `manual` and `mention_count`; "Mark as read" on Forked then falls back to one `POST /read-states/ack-bulk` with every channel (#623). |
| Report a message | "Report message" on grace's message: the server's first screen ("Sharing someone's private details" among its options), its checklist, "Email address" ticked, the summary lists it; "Send report": `POST /reports/flows/message/submissions` names the message and the steps (`root_message`, `private_info`, `email`) and copies no message content; the thank-you screen. |
| `PASSIVE_UPDATES` | Big (300 members) is never selected; within the devserver's 30 s passive clock it turns unread, and `PASSIVE_UPDATES` was received. |

The two tests take about 30 s together (the passive clock is real time). Deviations from the
plan's wording: "create a community → leave it" leaves Lounge, joined just before, because the
original does not let the owner leave the community they created (the test asserts that the
menu has no such row); "block mallory" first unblocks her, since the scenario starts with her
blocked; "server-mute a member" takes the participant menu's row (its `update` needs an iced
`Point`, which `apps/flaxative` does not depend on, so the test sends the action the row's
message maps to after checking the row is there).

### Spec §2, item by item

Legend: **met (automated)** = covered by tests against fixtures or the devserver, the live check
is still Charles's; **live** = needs the checklist below; **gap** = a known shortfall with an
issue.

1. **Restart keeps drafts, recent searches, local chat settings, the nudge choice, the last
   channel per community, the switcher's recent channels; old `settings.toml` loads; trusted
   domains sync — met (automated), live for Electron.** The end-to-end test (draft, search,
   last channel); `flaxative-platform/tests/settings_chat.rs`, `flaxative-core/tests/chat_persist.rs`
   (old and new files, Daily use 7), `trusted_domains.rs` (Daily use 22c).
2. **Every right-click menu with the original's items and order, labels never wrap, every
   item works — met (automated) for the item lists and their actions, live for the look.**
   `flaxative-core/tests/menus_channel_guild.rs`, `menus_user_dm.rs` (table tests),
   `flaxative-ui/tests/context_menu.rs` (width), `copy_actions.rs` (#639), the screenshot suite
   (`DAILYUSE_SCREENS`), the end-to-end test (channel mute, member Block, guild Leave).
   Gaps: #636 (participant menu rows), #640 (editing roles), #638 (two copy toasts).
3. **Idle, DND for 1 hour, Invisible; custom status with emoji and "Clear after"; idle after
   10 minutes — met (automated), live.** The end-to-end test (DND PATCH and op 3, custom
   status PATCH); `own_presence.rs`, `dailyuse_runtime.rs::idle_*` (fake probe and window
   input), `fluxer-gateway` presence across resume (Daily use 6). Gaps: #546, #569, #598.
4. **Mutes at every level with expiry, no notifications or dots, mentions still badge, dimmed
   rows, Electron shows the same mutes; "Only mentions" with suppress @everyone; DND silences
   all — met (automated), live for Electron.** The end-to-end test (full override map,
   notification silence, the badge, DND); `notif_settings.rs`, `mute_consumers.rs` (now with
   `live_mention_badges_muted_channel`, #644), `notification_rules.rs` (the decision table).
   Gaps: #558, #559.
5. **Friends page: requests by username, accept, ignore, cancel, remove, block, unblock with
   the original's confirms and Shift; DM welcome buttons; leave group with "Leave silently" —
   met (automated), live.** The end-to-end test (accept, unblock, block, with confirms);
   `social.rs`, `friends_page.rs`, `dailyuse_runtime.rs::relationship_accept_round_trip`.
   Gap: #633.
6. **Invite link → modal, paste into "Join community", create with an icon, invite with
   1 hour / 5 uses and copy, leave through the confirm — met (automated), live.** The
   end-to-end test (card join, create with icon, leave); `invites.rs`, `guild_membership.rs`,
   `flaxative-ui/tests/invites.rs`. Gaps: #632, #604.
7. **Ctrl+K with and without prefixes; Alt/Ctrl navigation keys, Escape, Shift+Escape — met
   (automated), live for "as in Electron".** The end-to-end test (Ctrl+K, Alt+↓, Escape);
   `switcher.rs`, `keynav.rs`, `flaxative-ui/tests/keybinds.rs`. Gaps: #570, #641, #642.
8. **Moderator mute, deafen, move, disconnect; "Voice channel full"; the limit badge; a lone
   tile centred — met (automated), live.** The end-to-end test (refusal, community mute);
   `dailyuse_runtime.rs::server_mute_deafen_move_disconnect_reach_devserver`,
   `voice_moderation.rs`, `voice_refusal.rs`. Gaps: #634, #636.
9. **Mark unread keeps the mention; group DM icon; lightbox delete, favourite, copy, forward;
   blocked groups; a 3-minute audio file with seek; the four new languages highlighted; the
   disabled composer — met (automated), live.** The end-to-end test (manual ack, both ack
   paths; blocked groups); `dailyuse_runtime.rs::group_icon_patch_sent`,
   `copy_image_writes_png`, `apps/flaxative/tests/audio_attachment.rs`, `blocked_messages.rs`,
   `composer_barriers.rs`, the highlight tests of Daily use 10. Gaps: #575, #576, #577, #601,
   #602.
10. **Full profile from the popout; badges, custom status, local time; a failed avatar
    reloads — met (automated), live.** `profile_full.rs`, `flaxative-ui/tests/profile_modal.rs`,
    `profile_popout.rs`, `profile_triggers.rs`,
    the image retry tests of Daily use 9. Gap: #629.
11. **A notification click raises the window on the message (GNOME/KDE, Windows); the
    author's avatar; a large unselected guild turns unread — met (automated) for the
    runtime, live for the desktops.** `dailyuse_runtime.rs::notification_click_raises_and_selects`,
    the end-to-end test (`PASSIVE_UPDATES`), `passive_updates.rs`, `notification_icon.rs`.
    Gaps: #623 (raise on Wayland), spec §14 (Windows AUMID).
12. **Report through the original's screens; block the author from the author menu — met
    (automated), live.** The end-to-end test (the flow, steps, no content), `report_flow.rs`.
    Gap: #635 (polish).

## Manual-style smoke (devserver)

Run by the agent of Daily use 41 on Charles's machine, without touching his desktop: the
debug build of this commit ran as `flaxative --devserver dailyuse` inside a private X server
(Xvfb; the window opened at its default 1280 × 720) so that no window, focus or input of his Wayland session was involved;
clicks and keys were sent with `xdotool` to that server only, and screenshots taken from it.
What was clicked and seen:

1. Start: the DM home, "My friends" on Online (ada, Idle), "Pending 1", the rail with Forked
   (red badge 2), Big ("B") and "+"; Charlie online in the user area.
2. Clicked Forked: the guild opened with **no channel selected** (empty main pane, the member
   list showing only "Moderators — 1") — #645. "Small room" shows its `02 | 02` limit badge.
3. Clicked `#general`: the history, the invite cards rewritten to the devserver ("Unknown
   invite" for `oldparty`, "Weekend plans — Already joined" for `w33kend`), "2 blocked
   messages" and "1 blocked message" rows around linus's highlighted mention, the
   new-messages bar.
4. Right-clicked `#general`: Mark as read, Invite people, Copy channel link, Mute channel ▸,
   Notification settings, Copy channel ID (separators as the original). Hovered "Mute channel":
   the nine durations. Clicked "For 15 minutes": `PATCH …/guilds/{Forked}/settings` 200 with
   all five overrides (`#general`: `selected_time_window` 900000, `end_time` 15 minutes on);
   `#general` and its two threads dimmed. Right-clicked it again: "Unmute channel" with
   "Muted until 11/15/2026, 1:26 PM".
5. Escape, clicked the own avatar: nothing opened; clicked the name: the popout (Charlie,
   "Set a custom status", Online ▸, Copy user ID, Edit profile). Hovered Online ▸: Online,
   Idle, Do not disturb (with its description), Invisible — their icons are white (#648).
   Hovered Do not disturb ▸: "Until I change it" and the eight durations; clicked "For 1 hour":
   `PATCH /users/@me/settings` 200 `{status: dnd, status_resets_at: +1 h, status_resets_to:
   online}`; the red DND dot in the user area and the member list.
6. Keys reached the window only after giving it the X input focus (no window manager in
   Xvfb). Ctrl+K, typed "ann": one row "announcements · Lobby · Forked"; the hover bar of an
   earlier-hovered message was drawn above the switcher's backdrop (#646). Enter:
   `#announcements` with "You can't send messages in this channel." Alt+↓: `#releases`
   (muted, acked on view: `POST …/releases/…/ack` 204); Alt+↓: the `#ideas` forum (acked on
   view). Escape: nothing more to ack.
7. Clicked "Small room", then "Join voice": the modal "Voice channel full — This voice channel
   has reached its user limit. Try again later or join a different channel." Closed it.
8. Scrolled the channel list: Grace H. and Linus under "Small room"; "Quiet corner" (its
   2-minute mute of the scenario expired) and the collapsed "Archive". Right-clicked Grace H.:
   the participant menu (Mention, Message, User volume, Mute, Entrance sound ▸, Mute
   soundboard, Community mute, Community deafen, Disconnect device); the channel list jumped
   back to its top (#647). Clicked "Community mute": `PATCH /guilds/{Forked}/members/{grace}`
   200 `{"mute": true}`, the box ticked.
9. Escape, clicked the DM icon, then "Pending 1": "Incoming friend requests — 1" (Hedy, ✓ and
   ✗) and "Outgoing friend requests — 1" (Nova, ✗); Big now had its unread pill
   (`PASSIVE_UPDATES`). Clicked ✓ on Hedy: "Accept friend request — Accept the friend request
   from Hedy?" with the Shift pro tip; clicked Accept: `PUT …/relationships/{hedy}` 200, the
   Pending badge gone, Hedy in the DM list. The muted group "Weekend plans" is not dimmed in
   the DM list (#633).
10. Stopped the client (SIGTERM): no `ERROR` line and no panic in its log.

Screens of each step are in the agent's scratchpad only (they show fixture data, nothing
private), not committed.

## Live checklist for Charles

Run Flaxative (this build) and the Electron client side by side, logged into the same account
on `fluxer.forked.io`, with a second account (or a friend) for the other side where a step says
so. Tick each step; anything that differs is a `bug` issue with both screenshots.

### 1. Restart (spec §2 item 1)

1. In Flaxative type a draft in a channel, search something in a guild, open a channel of a
   second guild, change two chat settings and dismiss an announcement "Publish" nudge with
   "Don't show again"; open a few channels with Ctrl+K.
2. Quit and start Flaxative: the draft, the recent search (search field's suggestions), the
   last channel of each guild, the chat settings, the dismissed nudge and the switcher's
   "Previous channels" are as before.
3. In Electron trust a new link host ("Always trust"); in Flaxative open a link to it: no
   warning. The other way round with a second host.

### 2. Context menus (spec §2 item 2)

1. Right-click, in both clients: a text channel, a voice channel, a category, a guild icon, a
   member in the list, a message author, a mention, a DM row and a group DM row. Same rows in
   the same order (minus the rows `docs/parity/dailyuse.md` marks later / not planned); no
   label wraps.
2. In Flaxative use each item once: mark read, the mute submenu, notification settings,
   invite, copy link / ID (paste them), profile, mention, message, call, note, the friend
   actions, block, leave, close DM, pin DM, mute DM. Electron agrees after each.

### 3. Status (spec §2 item 3)

1. Set Idle, then Do not disturb "For 1 hour", then Invisible from the user area; Electron
   (other account) sees each. Set DND for 1 hour again and wait: it returns to Online by
   itself.
2. Set a custom status with an emoji and "Clear after: 30 minutes": Electron shows it in the
   member list and the DM list; it disappears after 30 minutes.
3. Leave the computer untouched for 10 minutes: the other side sees Idle; touch it: Online.

### 4. Mutes and notification settings (spec §2 item 4)

1. Mute a channel for 15 minutes, a category "Until I turn it back on", a guild for 1 hour and a
   DM. From the other account post in each: no desktop notification, no unread dot; an
   @mention still shows the red badge; the rows are dimmed. Electron shows the same mutes and
   the same end times (spec §14: `selected_time_window` in ms).
2. Wait 15 minutes: the channel is unmuted by itself, in both clients.
3. Set a guild to "Only mentions" with "Suppress @everyone and @here"; `@everyone` there from
   the other account: no notification.
4. Set DND: no desktop notification at all, even for a DM.

### 5. Friends (spec §2 item 5)

1. Send a request by username (`name` and `name#0000`), accept one, ignore one, cancel one,
   remove a friend, block and unblock someone: each asks the original's confirm where it has
   one, and Shift skips it only where Electron lets Shift skip (Task 15's table). Electron
   agrees after each step.
2. Open a DM with a non-friend: the welcome shows the right friend button. Leave a group DM:
   the confirm has "Leave silently".

### 6. Invites and communities (spec §2 item 6)

1. Click an invite link in a message: the accept modal; join.
2. Paste an invite into "Create or join a community ▸ Join".
3. Create a community with an icon; create an invite with "Expire after 1 hour", "5 uses",
   copy it and open it in Electron (other account).
4. Leave a community through its confirm.

### 7. Quick switcher and keys (spec §2 item 7)

1. Ctrl+K: find a channel, a DM, a user and a guild, with and without the prefixes `#`, `@`,
   `!`, `*`.
2. Alt+↑/↓, Alt+Shift+↑/↓, Ctrl+Alt+↑/↓, Ctrl+Alt+Shift+↑/↓, Ctrl+1…9, Alt+←/→, Escape and
   Shift+Escape: the same targets as Electron (Ctrl+I and Ctrl+U from the composer: #641,
   #642).

### 8. Voice (spec §2 item 8)

1. As a moderator, from the participant menu: community mute, deafen, move and disconnect
   someone; Electron shows each.
2. Join a full voice channel: "Voice channel full". A channel with a user limit shows the
   count badge; alone in a call, the tile is centred.

### 9. Chat follow-ups (spec §2 item 9)

1. "Mark as unread" on a message that mentions you: the badge stays (also in Electron).
2. Change a group DM's icon. From the lightbox: delete, favourite, copy and forward one
   attachment.
3. A blocked user's messages collapse into "{n} blocked messages", which reveal on click.
4. Play a 3-minute audio file and seek; check TypeScript, TOML, Kotlin and Nix code blocks are
   highlighted; open a channel without Send Messages: the disabled composer.

### 10. Profiles (spec §2 item 10)

1. Open the full profile from the popout: Overview, Mutual friends, Mutual communities.
2. The popout shows badges, custom status and local time; break the network briefly while
   avatars load: they reload by themselves.

### 11. Notifications (spec §2 item 11)

1. On GNOME or KDE, and on Windows: click a desktop notification; the window comes up and
   focused on that message; the notification shows the author's avatar.
2. In a large guild (over 250 members) you are not looking at, someone posts: it turns unread.

### 12. Report (spec §2 item 12)

1. Report a message through the screens; the report reaches the instance's moderators.
2. Block its author from the author menu.

## Open questions (label `question`)

None open for Daily use. Every question of spec §17 was built with its recommended answer
(Charles, 2026-11-14: "Proceed with the recommended answers!").

## Open follow-ups and bugs for daily use

- #546 custom status emoji shortcode; #558 guild default notification level; #559 two
  in-flight guild settings writes; #569 a patch answer drops the pending status write; #570
  quick switcher Unread section levels.
- #575, #576, #577 audio attachments (rate per kind, pause/resume, seek before play).
- #598 status popout hover delay; #601 revealed blocked messages shading; #602 thread panel
  composer barriers; #604 invite modal crop/notes/"Copied" reset.
- #623 Daily use 28 follow-ups (bulk ack fallback, docs, raise on Wayland); #629 profile
  spectator rows and modal buttons; #632 invite cards and modal; #633 friends page and DM list
  polish; #634 voice limit badge and refusals; #635 UI polish; #636 participant menu rows; #638
  two copy toasts; #640 editing roles; #641 Ctrl+I; #642 Ctrl+U.
- Found by the smoke of this task: #645 a guild opened from the rail with no remembered
  channel opens none; #646 the message hover bar above the switcher's backdrop; #647 the
  channel list scrolls to the top when a participant menu opens; #648 status menu icons not
  in their colours. #208 (the guild banner does not collapse on scroll) was seen too.
- #362 `DeleteRecentMention` was not wired (inbox "remove mention"); fixed since.
- Fixed by this task: #643 (settings across a devserver restart, test-only opt-in), #644
  (live mentions badge).

## Known gaps

From spec §13 (deliberate): fixed keybinds until sub-project 6; no guild preview or visits
(invites join, "Preview" is later (7)); guild administration rows left out of menus; no
"Delete my messages" in the leave modals (sudo verification, 7); idle on Wayland without the
D-Bus idle APIs falls back to window input; notifications carry Flaxative's identity, not
Fluxer's.

From spec §14 (could not be verified here): `selected_time_window` units (the client sends ms
as Electron does; Electron must show the same mute duration — checklist 4.1); the report flow
screens were checked only against the schema-shaped fixture (unknown outcome types are kept,
the legacy endpoint is the fallback); `PASSIVE_UPDATES` only on the devserver (checklist 11.2);
Windows toast clicks need the Velopack shortcut's AUMID (checklist 11.1); the quick switcher
searches local members only.
