# Parity

How close the native client is to the original (Electron) client. The program clones the
original rather than reinterpreting it (program overview, "Decisions"), so every setting
and every piece of the voice, screen-share, text-chat, daily-use, server-administration,
desktop-shell, camera, profile-editing and user-settings UI has a recorded status. Where this client
deliberately differs, for several accounts in one window (sub-project 14), `multi-instance.md`
lists the deviations. The in-game overlay and
game activity, which the original does not have, have feature lists kept the same way
(`overlay.md`, `activity.md`), and so do member cosmetics, banners behind member-list rows
and name fonts of the owner's server fork, which the original never shows
(`member-cosmetics.md`).

| File | What it lists | Statuses |
| --- | --- | --- |
| `settings.toml` | Every setting of the original's settings search index, plus fork additions and sections without a search entry, one `[[setting]]` each | `done`, `planned`, `dropped`, with `owner` (sub-project 1–20) and an optional `note` |
| `voice.md` | Every item of the original's voice UI (Voice research facts §7) and every voice setting (facts §8), feature by feature | `done` (with "Partial:" when something is missing), `later (N)` for sub-project N, `not planned` with a reason |
| `screenshare.md` | Every item of the original's screen-share UI (Screen share spec §3.8, §10) and every screen-share setting (spec §11), feature by feature, with the screenshot test that shows it; the capture devices (Capture card spec §2 inventory, rows 1–8, and its deviations, §10), and the platform matrix of Capture card spec §7 with, per cell, whether it is tested by CI, checked by hand or not checked | as `voice.md`; the matrix is not a status table |
| `textchat.md` | Every item of the original's text-chat UI (Text chat spec §3.2–§3.8) and every channel type (spec §18.2), feature by feature, with the screenshot test that shows it | as `voice.md` |
| `dailyuse.md` | Every item of the Daily use spec §3 (persistence, every context menu row, status, muting, friends and blocking, invites, the quick switcher and every keybind, the voice, chat, profile and notification follow-ups, reporting) the windowed member list of a community (#195, member list ranges spec §12), and the fork addition "unread counts" (the number in place of the rail's pill; unread counts spec §12), with the screenshot test that shows it | as `voice.md` |
| `serveradmin.md` | Every item of the Server administration spec §3.1 inventory (community settings, roles, members, moderation, bans, invites, channel settings, overrides, reordering, delete and transfer, the identity check) and every menu row of its §3.5 and §3.6, with the screenshot test that shows it; what sub-project 10 builds is `later (10)` with the spec §16 reason | as `voice.md` |
| `shell.md` | Every item of the Desktop shell spec §3 inventory (tray, window, autostart, single instance and links, badge and notification settings, global shortcuts and the Keybinds page, companion apps, Windows identity), numbered as there; what spec §15 defers; the deliberate divergences (among them the window title, #760); and the platform matrix of spec §4 with, per cell, whether it is tested by a CI harness, checked by hand (when, on which desktop) or not checked | as `voice.md`; the in-game overlay (row 96) is `done` and points at `overlay.md`; the matrix is not a status table |
| `camera.md` | Every item of the Camera spec §3 inventory (buttons, the camera menu and "Camera preview", devices, settings, publishing and signalling, tiles and layout, errors, the shortcut, sounds, the status API, the "Devices" tab), numbered as there; the native additions (tray row, indication); what spec §15 defers; the deviations of spec §16; and the platform matrix of spec §4 with, per cell, whether it is tested by CI, checked by hand (when, on which machine) or not checked | as `shell.md` (`later (20)`: backgrounds, the PipeWire back end; `later (13)`: pop-outs; the "Devices" tab, row 51, was built by the Capture card plan, #183) |
| `overlay.md` | No original (a Flaxative addition, #705): every item of the Overlay spec §3 inventory (content, layout, when it is shown, privacy, the three window back ends, settings and tools), numbered as there; the runtime and safety rules (§8.4, §12); what spec §15 defers, each with its `follow-up` issue; every new string; and the platform matrix of spec §4 with, per cell, whether it is tested by CI, checked in a private display (headless, never real hardware), checked by hand (when, on which machine) or not checked | as `shell.md` (`later (20)`: gamescope session, free placement, the portal's source type, fractional scale); the matrices are not status tables |
| `profile.md` | Every item of the Profile spec §3 inventory (the tab, the username and its modal, display name, pronouns, avatar, banner, accent colour, bio, the preview, the unsaved-changes bar and guard, the save, the gates, badges, the Account tab), numbered as there; what spec §12 defers; the deviations of spec §13; with the screenshot test that shows each item | as `voice.md` (`later (20)`: per-community profiles, time zone, badges; the Account tab is `done` and itemised in `usersettings.md`) |
| `activity.md` | No original (a Flaxative addition, #872): every item of the Game activity spec §3 inventory (detection, names, the carrier, what is shown, privacy, quick share, the overlay's choice, settings and tools), numbered as there; the runtime, pacing and safety rules (§5.2, §9.4, §12); what spec §16 defers, each `follow-up` with its issue; every new string; the platform matrix of spec §18 (detect, name, one-step share per platform: tested by CI on fixtures, "guessed fixture" while a `GUESSED` file is there, tested in a private display, checked by hand or not checked) and the client × server matrix of spec §15.3 (tested on the devserver or checked on the real instance) | as `overlay.md` (`later (20)`: other launchers, game art, the restore-token share, the status API, the Steam Deck); the matrices are not status tables |
| `usersettings.md` | Every row of the Settings spec §3.2 inventory (the original's user settings, tab by tab: Themes and Appearance, Language, Account with Devices and Authorized apps, Privacy, Accessibility, the Advanced, Chat, Notifications, Shortcuts and Desktop rows that are not `done` in `settings.toml`, the other tabs), numbered as there, with the screenshot test that shows each built row; the deviations of spec §15; every new string of User settings (sub-project 7) with its file; the follow-ups of spec §4.2 (13–20), each with its `follow-up` issue | as `voice.md`; no row is `later (7)` |
| `registration.md` | Every part of the original's registration screen and flow (#1349): the links between sign-in and registration, the fields the instance asks for, the checks, the legal notice, the server's errors, the registration modes, captcha and verification, and what happens after; with the screenshot test that shows each | as `voice.md` |
| `forgot-password.md` | Every part of the original's "Forgot your password?" screens and flows (#1350): the sign-in form's link, the recovery kit's page, the reset link's pages, the email request, the new kit, what a new password does to the sessions and accounts; with the screenshot test that shows each | as `voice.md` |
| `multi-instance.md` | Multiple instances and accounts (sub-project 14, #1278), which the original does not have in this form (one account per window, switched by a reload): the deliberate deviations of the Multi-instance spec §15 and the plan's decisions (one window keeping every account live, the rail groups, the Accounts tab, the labels, the status popout's "Switch accounts", the tray's "Accounts ▸", Themes "This account", players per account), each `done` with "deviation:" and the spec section or plan decision; every new string with its spec section and file; the open follow-ups | as `voice.md`; not read by `parity-check` (its rows repeat, with the same status, rows of `dailyuse.md`, `shell.md`, `usersettings.md` and `settings.toml`, which are) |
| `member-cosmetics.md` | Member cosmetics (sub-project 21, #1450; its plan said 15, the number of voice messages, #1486), which the original does not have (its web client ignores the member object's `cosmetics` key): the deviations (plan Decisions 7, 8 and 9, the Flaxative-only feature, the Dark scrim, the list caps), the feature list with the screenshot test that shows each item and the follow-ups as `later (21)` with their issues, every new string with its spec section and file; and, in sections of their own, the fork additions built on it: personal name banners, flag banners, community tags and preset banners (built-in banners drawn by the client from recipes; preset banners spec §12) | as `overlay.md`; not read by `parity-check` (its one setting, "Show member name styles", is in `settings.toml`, which is) |

## Checks

`cargo xtask parity-check`, part of `cargo xtask ci`, fails when:

- a setting of `settings.toml` has no `id`, `tab`, `status` or `owner`, or an `id` appears
  twice;
- with a fork checkout (`--fork <path>` or `FLUXER_FORK_PATH`), the fork's settings index has
  an id the list lacks;
- a row of `voice.md`, `screenshare.md`, `textchat.md`, `dailyuse.md`, `serveradmin.md`,
  `shell.md`, `camera.md`, `overlay.md`, `profile.md`, `activity.md`, `usersettings.md`,
  `registration.md` or `forgot-password.md` has no status, a
  `later` without its sub-project, a `later` for a sub-project that has built its UI (3, 4, 5, 6, 7, 8,
  9, 11 and 12; what it left undone is `done` with "Partial:" and its follow-up issue, or `later (N)`
  for the follow-up sub-project 13–20 of Settings spec §4.2 that has it), or a `not planned` without a reason (checked when no `--file` is given). A
  table whose header is not `| Area | Original | Status | Native client |` (or, in `overlay.md`
  and `activity.md`, which have no original, `| Area | Item | Status | Native client |`; the check reads the
  `Status` column) is not a status table and is not checked (the platform matrices
  of `shell.md`, `camera.md`, `screenshare.md`, `overlay.md` and `activity.md`).

## Keeping them current

- `cargo xtask extract-parity --fork <fork checkout>` merges new ids from the fork's settings
  index into `settings.toml`. It overwrites everything but `status`, `owner` and `note`, and
  keeps the entries the index does not have.
- A task that builds a setting sets its entry's `status` (and `note` for what is partial) in
  the same PR. A task that builds a voice, screen-share, text-chat, daily-use,
  server-administration, desktop-shell, camera, overlay, profile-editing, game activity or user
  settings item updates its row in `voice.md`, `screenshare.md`, `textchat.md`, `dailyuse.md`,
  `serveradmin.md`, `shell.md`, `camera.md`, `overlay.md`, `profile.md`, `activity.md` or
  `usersettings.md`; a check
  by hand on a desktop, with a camera, with a capture card, over a game or with a real game
  updates its cell of `shell.md`'s, `camera.md`'s, `screenshare.md`'s (capture devices),
  `overlay.md`'s or `activity.md`'s platform matrix, and a check on the real instance its cell of
  `activity.md`'s client × server matrix.
- Something left for later in the current sub-project gets a `follow-up` issue, named in the
  note or row (the open voice gaps are #142; the screen-share, text-chat, daily-use,
  server-administration, desktop-shell, camera, overlay, profile and game activity gaps are
  named in the rows of `screenshare.md`, `textchat.md`, `dailyuse.md`, `serveradmin.md`,
  `shell.md`, `camera.md`, `overlay.md`, `profile.md`, `activity.md` and `usersettings.md`; each
  follow-up sub-project of User settings, 13 to 20, has one issue listing its rows, #1236 to #1243).
