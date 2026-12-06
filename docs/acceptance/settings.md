# User settings acceptance (sub-project 7)

The acceptance list of the User settings spec §2
(`docs/superpowers/specs/2026-11-22-fluxer-native-settings-design.md`, items 1–10): what the
automated suite covers, the checklist only Charles can run on the real instance with a web
client open on the same account, the known gaps (spec §16) and the open issues. Written by
Settings 24 of `docs/superpowers/plans/2026-11-22-settings.md` (issue #1194; it also closes
#1101, the Account tab).

**Result: not accepted yet.** Everything an agent can check without an account is covered by
tests against fixtures and the devserver. Every item still needs the checklist below on
`fluxer.forked.io`. Nothing here was run against the live instance, a web or Electron client,
a real desktop, a real keyring, or on Windows.

## What was tested

- **Commit:** `origin/settings` at `09273fef` (Settings 1–22 and the extras merged; Settings 23,
  parity, built at the same time) plus this task.
- **By an agent, without credentials:** the crate's tests of `apps/flaxative` on Linux, under
  `dbus-run-session`, with `FLUXER_GAMES_FORBID`, `FLUXER_OVERLAY_FORBID`,
  `FLUXER_CAMERA_FORBID`, `FLUXER_KWIN_FORBID` and `FLUXER_NO_DESKTOP_NOTIFICATIONS` set. No
  test of this sub-project needs a display, a media server, the session bus or a process list.

### The end-to-end tests

`apps/flaxative/tests/settings_acceptance.rs` runs the whole client (the runtime, the store, the
gateway and REST over loopback, `account_rt`, `settings_rt`, `streamer_rt`, the games and
overlay threads with their fakes) against the in-process devserver. Its scenario,
`settings_acceptance`, is written by the test into a copy of the fixtures: `extends =
"settings"`, with a recovery kit at the start (so the password change has one to end) and game
activity on; the copy's discovery says the instance signs in by username (as the owner's
does), and its `READY` holds a member of the account's settings and a synced-preferences
snapshot with members this client does not know (one at the top level, one inside the
accessibility block).

The settings pages are driven as the window drives them: every click is a
`flaxative_ui::screens::settings::Message` through `apply_local` and `update_with`, and the
screen's `sync` takes each new snapshot. The main window is read through its models
(`screens::main::messages::model`, `rich_text::spans` with `mask_invite_links`, the bar's
`shown`) and the shell's own functions (`app::app_theme`, the theme the next frame draws with;
`app::scale_factor`); its clicks go through `screens::main::update` with the window's `Local`.
The fakes: the keyring is the token file of `Runtime::with_devserver_session`; the desktop's
colour scheme is `flaxative_platform::appearance` on `Source::Fake`, handed to the window's
`Services` by `appearance_rt::hand_to`; a capture program "runs" because the
capture-program detector is the devserver's fake (`StreamerSource::fake`, given with
`Runtime::with_streamer_source` so the test keeps its control) and its control says one runs:
the detector thread's own first look reports it; games are
`flaxative_platform::games::fake`; the overlay surface is the fake one; desktop notifications and
opened links go to recording fakes. Each test starts its own devserver.

| Test | What is asserted |
| --- | --- |
| `appearance_time_accessibility_and_a_refused_write` | **Themes:** Light while synced: one `PATCH /users/@me/settings` whose body is `theme` only, and the next frame is Light. Dark, then the step `other-device-theme`: the window follows to Light with no request. "Sync theme across devices" off and Coal: the local table holds Coal, the next frame is Coal, no PATCH, the account keeps Light. "System": the frame follows the fake desktop's scheme, dark → light → dark, at once and with no PATCH. **Appearance:** Dense, spacing 8, font 18, zoom 125: the message list's display (`message_display`), the rows' text size (`TextDisplay`) and the scale factor follow each before the server answers; the three account changes leave in fewer than three PATCHes (merged), all taken; no request names the zoom. **Language:** Auto is the 12-hour form in the message rows; 24-hour changes a rendered time (no AM/PM). **Accessibility:** saturation 0 and "Always underline links": the next frame is the theme at factor 0, a link's span is underlined. **Advanced:** "Hide blocked messages": mallory's blocked group leaves the list, the other rows stay. **Calls:** the DM header's call button with "Confirm before starting calls" at its default opens the confirmation and sends no `StartCall`; Cancel closes it; with Shift held the call is sent without it. **Refusal:** the step `refuse-next-write`, then a font size change: the server's message is the toast, the font size is back to 18, Dense and the spacing stay. **Unknown members:** after every write, the server's settings still hold the unknown member as the fixture had it, and its snapshot still holds both unknown members byte for byte (and the values the writes asked for). |
| `account_password_swap_and_continued_use` | **Devices:** the fixture's sessions (this device and the others); "Sign out all other devices", its confirm, the identity check: one left. **Change password:** a kit at the start; two different passwords are refused in the modal ("The passwords don't match.") with no identity check and nothing reaching the server (the old token still works); the same password twice: the identity check, "Password changed"; the gateway identifies again and one connection is live; the fake keyring holds a new token; the store still holds the old one and no event it applied carries the new one; the old token is refused by the devserver and the new one taken; the kit status is now "none". **And on, on the new token:** "Create recovery kit": the identity check (with the new password), a key in the modal, the tick and "Done", and the key is gone from the state. "Set up" two-factor: the secret comes from the runtime, a code computed by the test from it at the scenario's time is accepted, ten backup codes; "Turn off" with a backup code; the sudo token is dropped. Authorized apps listed. **Privacy:** "Everyone" off and "Block all incoming calls": their PATCHes are taken; the DM switch for community members asks first (nothing sent before the answer), "Block for all communities" sends one PATCH with `default_guilds_restricted` and every community's id. **Export:** requested (pending), the step `harvest-completes`, the page reopened, "Download export": the link reaches the link opener (`Effect::OpenUrl`) and no event's `Debug`. **Delete my messages:** scope, kinds, communities ("Big" left out), a custom date range typed as the page takes it (from the minute of the user's second message in #general to the minute of the last), confirm: nothing goes out before "Delete messages" (no identity check, no answer, the messages still there); then the identity check; exactly the user's messages in range are gone, in the store (`MESSAGE_DELETE_BULK`) and on the server, and every other message stays; the filter's members are in no log line and no recorded request. |
| `streaming_privacy_masks_everything_and_turn_off_ends_it` | Before: #general's invite links are drawn, the overlay is wanted except for the call ("not in call"), a running game is in the presence frame, a message in #announcements notifies. **On, by detection** ("Turn on automatically…" and the detector's answer): the bar is shown; the four masks are on; Account, Devices and Authorized apps are only the gate; every invite link of #general is drawn as "Invite link masked while sharing" and no code is drawn; the overlay is hidden because of streaming privacy; a presence frame without the game goes out and is the latest; a message in #announcements shows no notification. **"Turn off" on the bar** (`screens::main::Message::TurnOffStreamingPrivacy`): both switches off, the bar gone, the links drawn again, the overlay back to "not in call", the game back in a presence frame, notifications again, the account pages are pages again. **On by hand:** the gate again. |

**The log and the recording.** Each test captures the log of the whole process at trace level
(one subscriber for the test binary, as `account_runtime.rs` does) and reads its `--record`
output (`rest.jsonl`, `gateway.jsonl`), and searches both, as whole words, for every secret its
run used: the first token and the new one, both passwords typed (the new one and the
mismatched one; the demo password only as a password, since it is also the demo login), the
TOTP secret, the code typed, the ten backup codes, the recovery key, every session hash, IP
address, city, region and country of Devices, every passkey's name and id, every authorized
application's name, the export link and its token, the deletion filter's dates as typed and as
sent, and the game's name. None is found. The test also asserts that the filter's members
(`excluded_guild_ids`, `start_date`, `end_date`) appear in no log line and no recorded request;
community ids and names themselves are in every `READY` and cannot be searched for. Every test
checks, on the recording, that consecutive settings writes are at least 450 ms apart and that
every synced-preferences write carries a 64-hex base hash (the account has a stored snapshot
from the start, so from the first write on).

**At which level each step of the plan was driven.** Settings pages: their `Message`s
(`themes`, `appearance`, `language`, `account::AccountMessage`, `security` with its `devices`,
`totp_modal` and `backup_codes_modal` messages, `privacy` with `data_request`,
`accessibility`, `advanced_chat`, `streamer`). The navigation: `Message::SelectTab` and
`Message::Close`, the first opening through `UserAction::OpenSettings`. The identity check:
`SudoAction::Submit` (its modal is the Profile page's, already tested there). The main
window: `screens::main::update` for the call button and the bar's "Turn off"; channels opened
with `UserAction::SelectGuild`/`SelectChannel`; the overlay and game detection switched on
with their store actions (`OverlayAction::Set`, `GamesAction::Set`), whose pages were
accepted by their own sub-projects. "The theme of the next frame" is `app::app_theme` on the
latest snapshot with the scheme the fake reader reported (what the shell's theme function
returns); the shell itself (`TestDaemon`) is not booted, because a binary that builds
`iced::Renderer` cannot be loaded on the Windows runner (#93) and this test should run there.
"A rendered timestamp" is the message row model's time; "the span model" is
`rich_text::spans` of a message's text as the row builds it. The DM call is not started after
the Shift click (no voice server in this run): the test asserts the `StartCall` the window
would send.

Deviations from the plan's order and wording, all in the test's header too:

- **Devices comes before the password change.** A password change ends every other session
  (as the server does, `AuthSession.ts`), so "two sessions" can only be seen before it. The
  fixture lists three (this device and two others).
- **A Dark pick before the other device's step.** The step `other-device-theme` sets Light;
  picked Light just before, the window would not change. The test picks Dark in between, so
  "the UI follows" is a change.
- **The kit status "none" after the password change** needs a kit before it: the test's
  scenario starts with one (`[settings] recovery_kit = true`).
- **"No activity in the next presence frame"** needs a server with game activity and a game
  running: the scenario turns `[activity] presence_activities` on and the games fake runs
  one. The plan's "the overlay model is hidden" is `overlay::visibility::wanted` saying
  `Hidden(Streaming)`, with the overlay switched on over the fake surface.
- **System following the desktop** is not in the plan's walk; it is checked here with the fake
  scheme because Charles's checklist depends on it.

The other suites of this sub-project (Settings 1–22: protocol, API, core rules and the write
queue, devserver routes, the account runtime of `account_runtime.rs`, the UI pages and their
goldens, the light goldens of spec §2 item 2) are listed in their PRs and in
`docs/parity/usersettings.md`.

## Charles's checklist (the real instance)

Run it with Flaxative and a web client open on **the same account in a private browser window**
(so the web client's session is a separate device). Have a second account at hand for item 9.
Keep the log (`--debug-info` and the log file) for item 21. About an hour. The steps that change
how you sign in, or sign other sessions out, are marked **(far-reaching)** and are at the end;
two things are **not to be tried on your real account at all** (item 30).

### First: what your server offers

1. **The password route.** Settings → Account: the "Change password" button shows (not the
   sentence about the email instance). If it is missing, discovery does not say
   `account_identity = "username"`: note what the discovery document
   (`https://fluxer.forked.io/api/.well-known/fluxer`, `features.account_identity`) says. Do not
   press it yet (item 26). Whether `POST /users/@me/password` exists at all shows only when
   the change is tried: a missing route is the server's refusal as text, not a crash.
2. **The theme values.** Settings → Themes: pick "Dark (legacy)", then "System". Each sticks
   (the swatch stays selected after half a second, and the web client follows with its own
   dark or system theme). If one snaps back with a toast, the server does not accept
   `dark_legacy` or `system`: note the toast's text.
3. **The date format.** Settings → Language: pick a date format other than Auto. If the radio
   snaps back to Auto about half a second later (with no error), the server does not store
   `timestamp_format` (the fork's API description lacks it): note it. The time format (12/24
   hour) is a separate member and should stick.

### Looks and display (spec §2 items 1–3)

4. **Themes.** Each of the five base themes repaints the whole window at once, no restart; the
   web client follows within seconds. Change the theme in the web client: Flaxative repaints.
5. **The light theme by eye** (spec §2 item 2). In Light, nothing is unreadable: chat with
   embeds and code blocks, the member list, a context menu, a modal, the voice panel, a call
   with a stream, every settings page, the tray menu, the overlay.
6. **System follows KDE.** Themes → "System". System Settings → Colours & Themes → switch
   Breeze Dark ↔ Breeze Light: Flaxative follows at once, without a restart. The log has no
   line "the settings portal does not answer".
7. **Sync off.** Turn "Sync theme across devices" off and pick Coal: the web client does not
   follow; restart Flaxative: still Coal.
8. **Message display.** Appearance: Dense, the group spacing, the font size and the zoom each
   change the chat at once; the Dense preview looks like the web client's side by side.
   Ctrl +, Ctrl − and Ctrl 0 zoom, and do not resize the window.
9. **Zoom on each monitor and restart.** On each of your monitors (and at a HiDPI scale such
   as 125 % or 150 %): set the zoom to 150 %, resize and move the window, quit, set the zoom
   back to 100 %, restart. The window comes back at the same place and size on screen. Drag
   the zoom slider and let go: the zoom applies on release.
10. **Time.** Language → 24-hour: every time shown changes, including message dividers and
    `<t:…>` timestamps.

### Accessibility and Advanced

11. **KDE's animation speed.** System Settings → General Behaviour → "Animation speed" all the
    way to "Instant". In Flaxative, Accessibility: "Sync reduced motion setting with system" is
    enabled (no sentence) and "Reduce motion" shows on once the window has been focused again.
    Move the slider back: it shows off. With "Reduce motion" on, the update spinner and the
    speaking avatars stop and emoji and GIFs pause; the "keep" switches bring them back.
12. **The focus ring** appears only after pressing Tab while the composer has the focus, and
    goes on the next click.
13. **Calls ask first.** Calls from the DM header, the DM menu, the user menu and the friends
    page ask "Start a voice call?"; Shift held skips it.
14. **DM previews** show only for DMs whose messages were loaded this session (#1229).
15. **Advanced.** "Developer mode" on and off syncs to the web client; with "Send file messages
    in order" on, three quick sends with files in one channel arrive in order; with "Require
    double-click" on, a double click on a voice channel joins.

### Privacy, export, deletion (spec §2 items 7–8)

16. **The page** against the web client's Privacy tab: the wording, and the server's
    normalised flags after a change (change one in Flaxative, reload the web client).
17. **Who may reach you** (with the second account, sharing only a community with you): with
    "Everyone" and "Community members" off it cannot send a friend request; with direct
    messages from community members off ("Block for all communities") it cannot open a DM;
    "Block all incoming calls" makes its call not ring.
18. **Voice activity:** the switch, and the time left before it can change again.
19. **Export.** "Export my data": the status line, which ends in "Download export"; that opens
    the export in your browser.
20. **Images: the real "Save as".** On a picture in chat, "Download" opens the KDE save dialog;
    after saving, "Saved: <name>" shows; cancelling shows nothing. A right click on a picture,
    a GIF, a link preview's image and the viewer's picture opens the menu, and each row does
    what it says. (If no dialog ever appears, the file lands in ~/Downloads with "Saved to
    Downloads: …" and the log has a warning `module="rfd::…"` line saying why.)
21. **The log** (`--debug-info` and the log file, after the whole checklist): no password, code,
    TOTP secret, recovery key, backup code, session id hash, IP address, location, export link,
    passkey name or authorized app's name.

### Streaming privacy (spec §2 item 9)

22. **On by hand.** Appearance → Streaming privacy → "Turn on streaming privacy": the bar
    "Streaming privacy is on." with "Turn off" across the top (compare its look with the web
    client's nagbar); Account, Devices and Authorized apps are the gate; a pasted invite link
    in chat reads "Invite link masked while sharing"; no notification and no sound; the tray
    shows no name; the overlay and the game activity stay quiet. "Turn off": everything is
    back.
23. **On by OBS (Linux).** "Turn on automatically when OBS or XSplit is detected" on, then start
    OBS: streaming privacy turns on within 15 s, and off within 15 s after quitting OBS. (A
    Flatpak build reports that detection is sandboxed instead.)

### Account and security, the safe part

24. **Devices.** Settings → Devices lists the web client's session; note how Flaxative itself
    is described there, and how it is listed under Devices in the web client.
25. **The server's refusals.** Note the exact wording of each refusal you meet (a wrong
    password in the identity check, a wrong two-factor code, a write refused).

### Far-reaching steps — last, and in this order

26. **(far-reaching) Change password.** It signs every other session out (the web client goes
    to its sign-in page) and replaces Flaxative's token in the system keyring. Settings →
    Account → "Change password": the modal, the identity check (your current password), the
    new password twice. Flaxative stays signed in; the web client is signed out; signing in
    there works with the new password only. Restart Flaxative: no sign-in asked (the keyring
    entry was replaced). If the keyring is locked at that moment, the log says the token could
    not be stored and the session goes on; note what the next start does.
27. **(far-reaching) Recovery kit.** "Create recovery kit": the identity check, a key shown
    once; "Copy" pastes it; store it. A new kit replaces the old one (the password change also
    ended the old one: the row said "You don't have a recovery kit yet" after item 26).
28. **(far-reaching) Two-factor.** It changes how you sign in everywhere. **Before you start:**
    have a real authenticator app ready, and be ready to store the ten backup codes somewhere
    safe before closing their window. "Set up": scan the QR code from your monitor with the
    authenticator (at 125 % or 150 % zoom too; typing the setup key by hand also works), type
    its code: ten backup codes. Sign out of the web client and sign in again: it asks for a
    code. Keep it on or "Turn off" with a code (or a backup code): it is your choice; turning
    it off also ends the sudo token.
29. **(far-reaching) "Sign out all other devices"** in Devices: the web client is signed out.
    "Delete my messages" asks for the identity check after "Delete messages": try it **only
    with a filter that matches nothing** (for example a one-minute range in the past, in a
    community where you never wrote).
30. **Not to be tried on your real account:** "Disable account" and "Delete account". Both end
    every session; delete is final. They are covered by the devserver tests only
    (`account_runtime.rs`'s `disable_and_delete_end_like_log_out`).

### Windows (everything the PRs listed)

31. The Windows runner's clippy and build of the new platform code (`flaxative-platform::streamer`
    with `games::windows::open`, `appearance/win32.rs` with its `SAFETY:` comment).
32. **Reduced motion.** Settings → Accessibility → Visual effects → "Animation effects" off:
    after the window regains the focus (within 2 s of the change) Flaxative shows the sync
    switch enabled and "Reduce motion" on; on again: off. "System" in Themes follows Windows'
    app mode, at once, and the System swatch and its tooltip follow too.
33. **OBS.** OBS running (`obs64.exe`) with "Turn on automatically…" on: streaming privacy on
    within 15 s, off within 15 s of quitting. Unverified: OBS started from Steam may be counted
    as the Steam game and not seen.
34. **Zoom and the window** at a display scale other than 100 %: item 9 again (#1230).
35. **Password change and restart** (item 26): the Windows credential store's entry is replaced
    and the next start needs no sign-in.

## Known gaps (spec §16)

- No request was made to any server: every protocol fact is from reading the upstream sync at
  45cc79a94; whether the instance's server has every route named in the spec
  (`POST /users/@me/password`, the recovery kit, `dark_legacy` and `system`, `/harvest/filtered`,
  `bulk-delete-mine`) and stores `timestamp_format` was not checked: items 1–3.
- `features.account_identity` is not in the recorded discovery document; that the instance
  signs in by username is taken from the Profile spec (item 1).
- The field numbers of five synced-preferences members and of the `privacy` block were not
  collected from a real snapshot.
- The gateway after a password change: that the server cuts the old session's connections
  (all of them, with no close frame) and that a new identify with the new token resumes
  cleanly is from reading `AuthSession.ts`; the devserver plays it that way (items 26).
- How Flaxative is listed in other clients' Devices, and whether any account on the instance
  is unclaimed (item 24).
- The light theme's contrast is from the goldens and the palette guard; the eye check is item
  5.
- Rate limits were read, not exercised; the queue's 500 ms spacing is this client's choice.
- The devserver: TOTP codes may be reused within 90 s, passkeys cannot be registered, harvests
  produce no archive, `inaccessible_only` selects nothing, the login route takes the demo
  password after a change; no rate limits.
- Streaming privacy does not mask profile connections, the DM-only search filters or invite
  URLs in plain-text previews (#1244); names are not shortened (D11).
- Older synced-preferences writers (the pickers) send no base hash (#1212).

## Open issues (milestone "User settings", open on 2026-11-22)

Tasks and bugs found while building it:

- #1233 Privacy: "Friends & direct messages" has no section of its own in settings_tabs
- #1232 Account: recovery kit modal always uses the "created" text
- #1231 Security: passkey-only second factor has no backup codes row and no last-passkey warning
- #1230 Windows: window restore may compare physical and logical pixels at a display scale
  other than 100 %
- #1229 DM list previews are missing for DMs not opened this session
- #1228 GIFV playback in core ignores reduced motion and "Stay fully interactive"
- #1226 Advanced: "Copy voice diagnostics" is not built
- #1213 Profile local time: Auto follows the account's locale, not en-US's 12-hour clock
- #1212 Older synced-preferences writers send no base hash and can revert queue writes
- #1244 Streaming privacy: profile connections, DM-only search filters and invite URLs in
  plain-text previews are not masked

Follow-ups, one per split-out sub-project of spec §4.2 (opened for Settings 23):

- #1236 User settings follow-up 13: Pop-out windows
- #1237 User settings follow-up 14: Multiple accounts
- #1238 User settings follow-up 15: Voice messages
- #1239 User settings follow-up 16: Read aloud
- #1240 User settings follow-up 17: Interface language and spellcheck
- #1241 User settings follow-up 18: Theme files and sharing
- #1242 User settings follow-up 19: Keyboard
- #1243 User settings follow-up 20: Parity remainder

This sub-project's own tasks still open: #1193 (Settings 23: Parity), #1194 (this one).
Questions (spec §18): none is open as an issue; the owner approved the recommended answer to
each on 2026-11-22 (Q4: "Turn on automatically" off by default; Q5: the QR code with `qrcode`).
