# Text chat acceptance (sub-project 4)

The acceptance list of the Text chat spec §2
(`docs/superpowers/specs/2026-11-12-fluxer-native-textchat-design.md`, items 1–13; item 13 is
the channel types of §18): what the automated suite covers, the live checklist only Charles
can run against an Electron client, the open questions and follow-ups, and the known gaps.
Written by Task 35 of `docs/superpowers/plans/2026-11-12-textchat.md` (issue #285).

**Result: not accepted yet.** Everything an agent can check without an account is covered by
tests against fixtures and the devserver and is green locally. Items 1–11 and 13 need the
live instance and an Electron client (the checklist below); item 12 needs the remote runners.
Known shortfalls Charles will meet on the way, each with an issue: the chat settings and
drafts are not written to `settings.toml` and are lost on restart (#371); a group DM's icon
cannot be changed (#397, #317); the pending sticker is sent but not drawn above the input row
(#374); in-window video is Text chat 63–68 (#407, #408) and plays only once those land.

## What was tested

- **Commit:** `origin/textchat` at `9bee62e` with the reviewed branches
  `textchat-34-parity-screenshots` (`c365893`) and `textchat-42-app-channel-types-runtime`
  (`185d186`) merged in (`88f9b4d`), plus this task.
- **By an agent, without credentials:** `FLUXER_SCREENSHOT_TESTS=1 cargo xtask ci` (fmt,
  clippy, deny, core isolation, parity, tests, screenshot suite) on Linux. Not set:
  `FLUXER_DESKTOP_TESTS` (real clipboard and file dialogs; Text chat 7 recorded its own run in
  `docs/superpowers/research/2026-11-12-textchat-spikes.md`), `FLUXER_LIVEKIT_TESTS`. Nothing
  was run against `fluxer.forked.io`, against an Electron client, or on Windows in this task.

### The end-to-end test

`apps/flaxative/tests/textchat_acceptance.rs::textchat_session_end_to_end` runs the whole client
(runtime, store, upload runtime, gateway and REST over loopback) against the in-process
devserver playing `fixtures/scenarios/textchat.toml`, driven only by the `UserAction`s the
views send. It checks the published snapshots (what the views render, through the same
selectors), the requests the client sent (the `--record` REST log: method, path, JSON body,
status), the gateway dispatches it received (the `--record` gateway log) and the devserver's
own state read back over REST. Links go to a fake `LinkOpener`
(`Desktop::with_link_opener`, added by this task) instead of a browser. One session, in order:

| Step | What is asserted |
| --- | --- |
| Login, open `#general` | `#general` (unread in READY) is not acked while the list has not reported its bottom; `ViewportAtBottom` sends exactly one `POST …/messages/{id}/ack` for `#general`; the same report again and a focus event send no second one. |
| Mention and emoji through autocomplete, send | `@ad` opens the popup, the first entry inserts `@ada ` with a mention span; `:smile:` is typed; `:blobw` opens the popup and inserts `:blobwave: `. The `POST /channels/{id}/messages` body's `content` is `hi <@ada's id> 😄 <:blobwave:id>`, with a nonce; the message is confirmed, the composer empty, the server lists ada among its mentions. |
| Reply with the mention off | `StartReply` then the "@ On" toggle off: the body has `message_reference.message_id` and `allowed_mentions.replied_user: false`; the message comes back as a reply (type 19). |
| Edit with Up | `EditLastMessage` opens the inline edit of that reply; the `PATCH /channels/{id}/messages/{id}` body has the new content; the store shows it with an edited time. |
| Two files, multipart | A 3 MiB and a 1 KB file: progress counts both files' bytes, `Done` under the same nonce, the tray's bar goes; the message names both files in order, and the server serves back the exact bytes. |
| React; the burst converges | The user's 🚀 and the scenario's `reaction-burst` (ada, grace and linus in one `MESSAGE_REACTION_ADD_MANY`, the shape of `gw/` for a session identified with `DEBOUNCE_MESSAGE_REACTIONS`) end at 4 with "me", whatever their order, and stay there (no double count of the echo or the burst); the server counts 4 too. |
| Pin | `PinMessage` (confirmed): the message is pinned and the type 6 system message referencing it arrives; `CHANNEL_PINS_UPDATE`, `MESSAGE_UPDATE` and `MESSAGE_CREATE` were all received; the server's pins list it. |
| Search, jump | "release": the store shows indexing, then results (all contain "release"); jumping to the oldest hit loads it and highlights it (the jump's highlight timer is set). |
| A thread | `OpenThread` shows "Release checklist" in the panel with its messages; a post in it goes out to the thread's channel and is confirmed. |
| A group DM | `CreateDm` with ada and linus: `POST /users/@me/channels` with both; the new group DM arrives and is selected, with both recipients. |
| `#ideas` | The posts come with the op 14 `THREAD_LIST_SYNC` (≥ 23 active); the post list's first thread search answers 202 (the view shows "Indexing"), then the list is ready. |
| Gallery, a tag | Grid layout; the "Feature" tag selected: every post shown carries it. |
| Search the forum | "old" with the tag: every result's name contains "old" and carries the tag; the recorded thread searches are one 202, then 200s, with the name in the query. |
| A thread never announced | An archived post found by that search, in neither READY nor the sync, opens in the panel with its messages. |
| A post with an image | The composer with a title, the "Bug" tag, a PNG and text: the post is created (multipart), opens in the panel; its starter has the post's id, the text and the image, whose bytes the server serves back. |
| The private thread | "Moderators only" (type 12) opens in full view with its messages. |
| Publish, follow | `Crosspost` (confirmed): the `…/crosspost` request, the message flagged published; `FollowChannel` into `#general`: `webhook_channel_id` is `#general`, and the follow system message (type 12) arrives there. |
| The "Docs" link channel | Its sidebar row opens its link (`row_click`); the warning names the host and nothing opens; "Visit site" with "Always trust": the link opens and the host is trusted; the next click opens at once. |
| Personal notes | A note is posted and confirmed; the purge (confirmed) empties the channel in the store, and the server holds no notes. |

`presigned_upload_end_to_end` repeats the two-file upload on `textchat_presigned.toml`: the
same progress, completion and byte-exact files; the send is JSON whose attachments name
their `upload_filename`; and no upload-URL exchange reaches the recording. Each takes about
10 s; three runs in a row were green. Two races met while writing it were in the test (the
applied-event queue is read before the store reduces the event; the tray's bar is waited for
on the snapshot) and one in the plan's wording: the first 202 of `#ideas` belongs to the
post list's own thread search, made when the forum opens, so the later name search answers
200.

### Spec §2, item by item

Legend: **met (automated)** = every part is covered by tests against fixtures or the
devserver, the live check is still Charles's; **live** = needs the checklist below; **gap** =
a known shortfall with an issue.

1. **Send, edit (inline, Up), reply with and without mention, delete, in a guild channel and a
   DM; Electron sees what it would see from Electron — live.** Automated: the end-to-end test
   (send, reply with the mention off, edit with Up); `flaxative-core/tests/chat_composer.rs`
   (sends, replies, inline edit, Up, `@everyone` confirm, limits, slowmode),
   `chat_actions.rs` (delete with and without confirm), `fluxer-api/tests/messages.rs`.
2. **Mentions, `@everyone` confirm, channels, custom emoji through autocomplete, `:smile:` and
   `:)`, the wire form — met (automated), live for Electron's rendering.** The end-to-end test
   (user mention, `:smile:`, custom emoji through autocomplete, the body on the wire);
   `chat_autocomplete.rs`, `chat_content.rs` (the wire-form table tests, code spans untouched,
   UTF-16 length), `chat_composer.rs`.
3. **Attachments: "+", drag and drop, paste, spoiler, alt text, progress, the limits' modals;
   multipart and presigned — met (automated) for the uploads, live for the desktop paths.**
   The end-to-end test (two files with progress, both upload paths, byte-exact);
   `apps/flaxative/tests/textchat_runtime.rs` (cancel, record mode leaks no URL or path),
   `chat_uploads.rs`, `fluxer-api/tests/uploads.rs`, `flaxative-ui/tests/uploads.rs`. The real
   dialog, clipboard and Wayland drag and drop run only with `FLUXER_DESKTOP_TESTS=1` (spikes).
   Follow-ups: #335, #336, #355, #365, #416.
4. **Electron's messages render like Electron — live (side-by-side).** The screenshot suite
   (`crates/flaxative-ui/tests/screenshots.rs`, `screenshot_suite.rs`, the rows of
   `docs/parity/textchat.md`); `chat_content.rs` and the fuzz-style tables of Text chat 23.
   Video plays in the window only after #407/#408; until then a poster with Play.
5. **Reactions everywhere, live counts including `MESSAGE_REACTION_ADD_MANY`, tooltip and
   reactors — met (automated), live for the look.** The end-to-end test (convergence with
   the burst); `chat_reactions.rs` (`own_echo_not_double_counted`,
   `others_add_many_applies_each`, `failure_reverts`, the property test),
   `textchat_runtime.rs::react_round_trip_through_gateway`. Tooltip names for
   history-loaded messages (#337): the tooltip fetches the first three reactors when it
   opens (`chat_reactions.rs::tooltip_fetches_the_first_three_reactors`,
   `flaxative-ui/tests/reaction_tooltip.rs`).
6. **Expression picker; frequently used emoji and favourite GIFs the same as Electron's —
   live.** `fluxer-proto/tests/prefs.rs` (`prefs_round_trip_is_byte_identical`,
   `prefs_changing_each_picker_field_touches_only_its_field`,
   `prefs_unknown_field_numbers_survive`), `chat_expressions.rs`
   (`prefs_written_debounced_1500ms`, `prefs_write_preserves_unparsed_fields`,
   `prefs_from_other_client_replace_local`), `flaxative-ui/tests/expression_picker.rs`,
   `gif_picker.rs`. The live round trip against Electron's own encoder is checklist step 6
   (spec §16). Follow-ups: #308/#348 (base hash and conflict), #370, #373, #374, #414.
7. **Pins, search (filters, results, jump, "Indexing"), bookmarks and mentions — met
   (automated), live for the look.** The end-to-end test (pin's three events, indexing then
   results, jump highlight); `chat_pins.rs`, `chat_search.rs`,
   `textchat_runtime.rs::search_indexing_then_results`, `flaxative-ui/tests/search.rs`,
   `pins_inbox.rs`. Follow-ups: #315, #353, #362, #395, #477.
8. **Threads: chip, side panel, post, create from a message — met (automated), live.** The
   end-to-end test (panel, post); `chat_threads.rs`, `flaxative-ui/tests/threads.rs`,
   `thread_view.rs`. Follow-ups: #392, #478.
9. **DMs and group DMs — met (automated) but the icon, live.** The end-to-end test (group DM
   from two friends); `chat_dms.rs`, `flaxative-ui/tests/dms.rs`. The icon change is not wired
   (#397, #317, #372); #383, #207, #423.
10. **Ack once the newest message is visible; divider, bar, "Jump to present", highlight —
    met (automated), live.** The end-to-end test (no ack before the bottom, exactly one
    after; highlight); `chat_navigation.rs`, `flaxative-ui/tests/message_list_polish.rs`. This is
    #60's fix (Text chat 16 and 33); #60 can be closed once checklist step 10 passes. #303,
    #418.
11. **"Chat settings" and Advanced chat controls exist, persist, have parity entries — met
    (automated) for the controls and the synced ones; gap for local persistence (#371).**
    `chat_settings.rs`, `flaxative-ui/tests/settings_chat.rs`, `docs/parity/settings.toml`
    (`cargo xtask parity-check`). #318, #417.
12. **`cargo xtask ci` green on both runners; everything above exercised against the
    devserver `textchat` scenario — open for the runners.** Local Linux run green; the remote
    runs are the integrator's.
13. **Every channel type of §18 — met (automated), live.** The end-to-end test (forum list
    after the sync, gallery, tags, search, a post with an image opening with its starter, an
    archived post known only from a search, the private thread, publish and follow, the link
    warning, personal notes); `apps/flaxative/tests/channel_types_runtime.rs`,
    `chat_forums.rs`, `chat_channel_kinds.rs`, `chat_announcements.rs`,
    `chat_thread_admin.rs`, and the Phase 5 screenshots. Follow-ups: #454, #479.

## Live checklist for Charles

Needs: a build of this branch (`cargo xtask package --target linux`, or `cargo run --release
-p flaxative`), the account on `fluxer.forked.io`, and the Electron app signed in on a second
account in the same guild ("the Electron side"). Where a step says "the same account in
Electron", sign the Electron app into Charles's own account instead (on another machine or
after the native client has quit, so both are not typing at once). Take a screenshot pair
(native left, Electron right) wherever a step says "compare". Note the native log
(`~/.local/state/flaxative/logs/`) around anything that goes wrong; it holds no tokens,
upload URLs or file paths.

### 1. Send, edit, reply, delete (spec §2 item 1)

1. Native, in a guild text channel: send `hello from native`. Electron sees it at once, with
   the right author, avatar and time; no "(edited)".
2. Native: press Up on the empty composer, change it to `hello from native, edited`, Enter.
   Electron shows the new text and "(edited)".
3. Native: hover an Electron message, Reply (the "@ On" toggle on), send `reply on`. Electron:
   the reply preview names the original and the Electron account gets a mention.
4. Native: Shift-click Reply (or turn "@ On" off), send `reply off`. Electron: the reply
   preview shows, but no mention badge or ping.
5. Native: delete `reply off` (confirm), then Shift-delete `reply on` (no confirm). Both
   disappear in Electron.
6. Repeat 1–5 in a DM with the Electron account. Electron must see nothing it would not see
   from another Electron client.

### 2. Mentions, emoji, the wire form (spec §2 item 2)

1. Native: type `@` and pick the Electron user, `@` and pick a mentionable role, `#` and pick
   a channel, `:` and pick a custom emoji of the guild, then type `:smile: :)` and send.
2. Electron renders a user mention, a role mention, a channel link, the custom emoji image,
   😄 and 🙂, exactly as if Electron had sent them. The message's raw content (edit it in
   Electron and look at the source, or fetch it over the API) is `<@id>`, `<@&id>`, `<#id>`,
   `<:name:id>` and the Unicode characters.
3. Native: type `@everyone hi` in a channel where the account may mention everyone; the
   original's confirm opens; Cancel keeps the draft; send again and confirm. Electron shows
   the `@everyone` highlight.
4. Inside backticks, `` `:smile: @everyone` `` is sent untouched.

### 3. Attachments and uploads (spec §2 item 3)

1. Native: "+" → Upload a file: pick two images and a PDF. The tray shows three cards; mark
   one image as spoiler, give the other alt text ("Edit" → description), send with a caption.
   The progress bar moves; Electron shows the mosaic with the spoiler cover and the alt text
   (hover / lightbox), and the PDF as a file card.
2. Drag a file from the file manager onto the window: the drop overlay appears, the file
   lands in the tray. (On Wayland, see the spikes' drag-and-drop note if nothing happens.)
3. Copy an image (a screenshot) and paste it into the composer: it lands as `image.png`.
   Paste text longer than the message limit: it becomes `message.txt`.
4. Try a file over the instance's size limit and more files than the count limit: the
   original's refusal modals (same titles and text as Electron).
5. Cancel a large upload while it runs: nothing is sent; Electron sees nothing.
6. On an instance with presigned uploads (if one is available; the devserver's
   `textchat_presigned` covers it otherwise), repeat 1.

### 4. Rendering of Electron's messages (spec §2 item 4)

Compare, side by side, a channel holding (send them from Electron): 1 to 10 images (the
mosaic of each count), a video, an audio clip, a file, a spoiler, alt text, an expired
attachment, link embeds (an article, an image, a GIF/GIFV from the GIF picker, a YouTube
link, a Bluesky post), both kinds of sticker, a forward, a reply, a reply whose original was
deleted, a pin system message, a join message. Sizes, gaps, corner radii, colours and fonts
match; videos and GIFVs play in the window (spec §19).

### 5. Reactions (spec §2 item 5)

1. Native: react from the hover bar, from the full picker, by clicking an existing pill, and
   from the context menu; remove one again by clicking its pill. Electron follows each.
2. Electron (second account) and, if possible, a third client react to the same message
   within a second: the native counts and "me" state settle on the same numbers as Electron
   (this is the batched `MESSAGE_REACTION_ADD_MANY`).
3. Hover a pill: the tooltip names who reacted; "View reactions" lists them per emoji.

### 6. Expression picker and synced preferences (spec §2 item 6)

1. Before starting the native client, note in Electron (Charles's account): the "Frequently
   used" emoji row, the favourite emoji, the favourite GIFs, the skin tone, and two or three
   other preferences that live in the same synced blob (for example the soundboard
   favourites and a sticker/GIF picker tab choice).
2. Native: open the picker. GIFs (search, trending, favourites), Media (saved media),
   Stickers, Emojis (search, categories, skin tone) all work. "Frequently used" and the
   favourite GIFs are the same as Electron's.
3. Native: use two emoji a few times, favourite one emoji and one GIF, change the skin tone.
   Wait two seconds (writes are debounced 1.5 s).
4. Electron (same account, reload): the frequently used row, the favourites and the skin
   tone show the native changes, **and every preference noted in 1 that was not touched is
   unchanged** (nothing clobbered).
5. Electron: favourite another GIF. Native (restart): it is there.

### 7. Pins, search, inbox (spec §2 item 7)

1. Native: pin a message (the original's confirm); Electron shows the pin system message and
   the message in its pins popout. Native pins popout lists it; unpin from there.
2. Native: search `from:` the Electron user plus a word, with `has:image` and `in:` filters;
   the results panel lists the hits; the first search of a fresh scope may say "Indexing".
   Click "Jump": the channel scrolls to the message and highlights it for two seconds.
3. Inbox: bookmark a message (it shows under Bookmarks), and see recent mentions (the
   mention from step 1.3 above).

### 8. Threads (spec §2 item 8)

1. Native: on a message with a thread, click the thread chip: the thread opens in the side
   panel with its messages; post in it; Electron sees the post in the thread.
2. Native: create a thread from a message ("Create thread"), post its first message; Electron
   sees the thread and the system message.

### 9. DMs and group DMs (spec §2 item 9)

1. Native: open a DM from a profile popout ("Message"); the DM list and header look like
   Electron's.
2. Native: "New group DM" → the friend picker → two friends → create. Rename it, change its
   icon (known gap: #397/#317, the icon change is not wired yet), add a friend, remove one.
   Electron (as one of the members) sees each change and the system messages.
3. Native: close the DM, leave the group. They leave the list.

### 10. Read state and the message list (spec §2 item 10)

1. Electron (second account): send three messages in a channel. Native, with another
   channel open: the channel is unread. Open it scrolled up away from the newest: it is
   **not** acked (Electron on Charles's account, or the unread badge after a native restart,
   still shows it unread). Scroll to the bottom with the window focused: it is acked once.
2. The "NEW" divider sits above the first unread message; the new-messages bar says
   "{n} new since {time}"; "Mark as read" clears both.
3. Jump to an old message (search or a reply preview): "You're viewing older messages" /
   "Jump to present" shows; clicking it returns to the newest.

### 11. Chat settings (spec §2 item 11)

1. Settings → Chat settings (Display, Input, Links) and Advanced → chat: every row of
   `docs/parity/settings.toml` marked `done` for owner 4 is there and works. Change a synced
   one (for example "Show link previews"); Electron (same account, reload) shows it changed.
2. Restart native: the local ones kept their value (known gap: #371, chat settings and drafts
   are not written to `settings.toml` yet).

Item 12 (CI on both runners) is the integrator's.

### 13. Channel types (spec §2 item 13, §18)

1. Sidebar: every row has the original's icon (text, announcement, forum, media, voice,
   link, threads, the personal notes at the top of the DM list). Compare.
2. Forum: open a forum channel. Its posts list as in Electron (the same posts, order, tags,
   reaction counts, unread counts); switch sort (latest activity / creation date), layout
   (list / gallery), filter by a tag, search a word (the first search may say the index is
   being built). Each change looks like Electron's.
3. Native: create a post with a title, two tags and an image. It opens in the panel with its
   starter. **Electron sees the post with the same title, tags and image.**
4. Electron: create a post. Native sees it appear, opens it, sees its starter and replies.
5. Open threads from every entry point: the sidebar thread row, the thread chip, the thread
   system message ("started a thread"), a search result inside a thread, a pasted thread link,
   a forum card, an archived post (from the forum's search or "Load older"), and a private
   thread you were added to. **Each shows its messages**, never an empty view.
6. Media channel: the gallery of pictures and clips; posts require a picture or clip; a channel
   with "hide media download options" shows no download.
7. Announcement channel: publish one of your messages (confirm), see the "Published" state;
   follow the channel into another channel of a guild you manage: Electron shows the
   follow system message there and receives the next published message.
8. Link channel: click it; the external-link warning names the host; "Always trust" and
   visit; click again: it opens at once.
9. Personal notes: post a note, then "Purge personal notes" (confirm); the channel empties,
   also in Electron.

## Open questions (label `question`)

- #286 Text chat: seven non-blocking design questions (spec §17; the recommended choice of
  each was built)
- #423 Which cap should "remove the cap" remove? (Task 32 group DM limit)

## Open follow-ups and bugs for text chat

Follow-ups (label `follow-up`):

- Composer and uploads: #335, #336, #347, #355, #365, #400, #416
- Synced preferences and expressions: #308, #348, #370, #373, #374, #414
- Messages, embeds and media: #298, #319, #337, #352, #364, #376, #377, #378, #381, #382, #475
- Search, pins, inbox, read state: #303, #315, #353, #362, #395, #418, #477
- Threads, DMs and channel types: #207, #317, #372, #383, #392, #397, #454, #478, #479
- Settings and links: #318, #417
- Runtime and wiring: #307, #363, #420, #425, #427
- Highlighting and right-to-left emoji: #293, #295

Bugs (label `bug`) that touch text chat: #371 (chat settings and drafts lost on restart),
#451 (personal notes' composer placeholder reads "Message #"), #419 (a placeholder wider than
the box is clipped), #367 (long context-menu labels wrap over the next row), #455 (group DM
golden images older than the Text chat 30 header), #60 (fixed by Text chat 16 and 33, open
until Charles checks step 10).

Foundation and voice issues that also touch text chat: #93 (no `opengl32.dll` on the Windows
runner, so renderer tests are skipped there), #129 (context menus, built for messages by Text
chat 29), #209 (image retry; attachments use the same loader), #211 (avatars in the typing
bar, reply previews and autocomplete), #30 (enum values above 65535).

## Known gaps

- **Chat settings and drafts last only for the session** (#371): `LocalSettings::chat` is not
  written to `settings.toml`. Synced settings go to the server and survive.
- **Group DM icon** (#397, #317, #372): `EditGroupDmIcon` is not executed by the runtime.
- **In-window video** (spec §19) is Text chat 63–68; until #407 and #408 merge, videos and
  GIFVs show their poster.
- **Synced preferences**: the codec is tested byte for byte on fixtures and hand-encoded
  bytes; it has never round-tripped against Electron's own encoder on a live account
  (checklist step 6). The base hash and the conflict answer are not handled (#308, #348).
- **Search on the fork instance**: whether the search backends are enabled and how long
  indexing takes was never checked live (spec §16, §18.7); the forum's archived fallback is
  built and tested with `textchat_no_thread_search.toml`.
- **Desktop paths**: real file dialogs, clipboard images and Wayland drag and drop are tested
  only with `FLUXER_DESKTOP_TESTS=1` on a desktop session, never in CI; pasted clipboard
  images do not reach the runtime yet (#365).
- **Deliberate divergences** (spec §15, §18.7): coloured text instead of atomic pills in the
  composer, no floating formatting toolbar, YouTube as a poster with "Open in new tab",
  Bluesky as a rich card, no mature-media gate (spoiler cover instead, #382), no sequential
  file sends, no invite modal for link channels, forum and media channel settings in
  sub-project 7. Each has a row in `docs/parity/textchat.md`.
