# Desktop shell acceptance (sub-project 6)

The acceptance list of the Desktop shell spec §2
(`docs/superpowers/specs/2026-11-17-fluxer-native-desktop-shell-design.md`): what the automated
suite covers, the live checklist only Charles can run (one section per desktop), the known
gaps, the open questions and follow-ups, and a pointer to the in-game overlay (sub-project
11). Written by Task 44 of `docs/superpowers/plans/2026-11-17-desktop-shell.md` (issue #836).

**Result: not accepted yet.** Everything an agent can check without a desktop session, a tray
host, a portal, an input device or Windows is covered by tests against fakes, private D-Bus
buses, temporary directories and the devserver, and is green locally. The live checklist
below is Charles's (spec §18 Q12: Windows 11, KDE Wayland and one GNOME machine; community
testers for Sway and Hyprland). Two gaps are known before it starts:

- **Raising a covered window on Wayland does not use the activation token yet (#941).** A
  second launch, a tray click or a notification click reopens a hidden window (that works)
  but does not raise one that is open behind others on KDE, GNOME or wlroots. Item 2's
  "raises the first" and the Task 30 check below fail on Wayland until #941 lands; #55's last
  two boxes wait for it.
- **Keybinds recorded in Settings → Keybinds are not saved across restarts (#925)**, except
  the push-to-talk key (it round-trips through `[voice.settings].ptt_key`). Item 5 works
  within one run; rebind before each run, or use the defaults (Ctrl+Shift+M, Ctrl+Shift+D).

## What was tested

- **Commit:** `origin/shell` at `46c0bdf` (Shell 43 merged) plus this task's branch
  `shell-44-acceptance`.
- **By an agent, without credentials:** `FLUXER_SCREENSHOT_TESTS=1 cargo xtask ci` (fmt,
  clippy, deny, core isolation, parity, tests, screenshot suite) on Linux. Not set:
  `FLUXER_DESKTOP_TESTS`, `FLUXER_X11_TESTS`, `FLUXER_UINPUT_TESTS`. No tray icon, portal
  session, key grab or dialog was opened on a real desktop session, nothing ran on Windows,
  and nothing contacted `fluxer.forked.io`. The opt-in tests the earlier tasks ran in private
  headless sessions are recorded in their PRs and in `docs/parity/shell.md`'s matrix.

### The end-to-end test

`apps/flaxative/tests/shell_acceptance.rs::desktop_shell_end_to_end` runs the whole client
(runtime, store, shell runtime, shortcuts runtime, status API, gateway and REST over loopback)
against the in-process devserver playing `fixtures/scenarios/shell.toml`. Every OS
integration is a fake: `FakeTray`, `FakeBackend` (X11 kind), `FakeBadge`, `FakeAutostart`, a
displays probe with one 1920×1040 display, and the single-instance channel in a temporary
directory. The window is headless: the UI's own window rules (`flaxative_ui::shell::Lifecycle`,
what the daemon runs) take the store's window commands, "open" at the asked placement at once
and send their reports back, so start-minimised, show, hide and quit are the daemon's
decisions, not the test's. The status API is read (`GET /status`) and driven (a WebSocket with
masked client frames) over a real loopback socket, as a companion app does. A `--record`
directory and a `trace` log of the client's crates are kept for the privacy check.

The scenario plays its events at fixed offsets after READY (grace's mention 1.5 s, ada's
#lounge message 2.5 s, hedy's friend request 3.5 s, ada's call 4.5 s); the steps that depend
on them wait for them and read the histories the fakes keep.

| Step | What is asserted |
| --- | --- |
| Start | An earlier run left "Start minimized" on and the window at (140, 90), 1100×720. Launched with `--autostart`: no window opens, also past the start's 3 s tray grace; the tray icon is shown with a model ("Show Flaxative"). |
| Tray "Show Flaxative" | The window opens once, at exactly the restored placement (position and size); the store learns it is shown. The user then leaves the focus to a game (`WindowFocus(false)`). |
| Join Hangout | Connected; the tray gains "Mute microphone", "Deafen" and "Disconnect from Hangout"; the status payload says connected with four participants (ada, grace, hedy and the user). |
| Push-to-talk, unfocused | Push-to-talk mode with a 400 ms release delay; F recorded as a system-wide binding; the X11 back end runs. F pressed through the back end: transmitting; released: muted again, and not before the delay. Back to voice activity. |
| Mute and deafen | Ctrl+Shift+M through the back end mutes, the tray's row toggles back; Ctrl+Shift+D deafens, the tray's row toggles back. After each: the menu label ("Unmute microphone" / "Mute microphone", "Undeafen" / "Deafen") and the payload's `self_mute` / `self_deaf` follow. |
| The mention | The badge goes Count(1) (READY's mention in #general) → Count(2) (grace's) → Count(3) (hedy's request), in that order; the tray model had the dot with "Flaxative - Unread messages: 2", then shows "…: 3"; the window was asked for attention (the mention came while the window was hidden). |
| Read | "Enable unread message badge" turned off; #general read → Count(1); hedy withdraws her request (the server's `RELATIONSHIP_REMOVE`, see #948) → badge `None`, tray dot off, tooltip "Flaxative", while #lounge is still unread: the setting is what hides its dot. Focus back: attention stops. The setting on: the same unread message is a dot; off again: none. |
| Second launch with a link | `start_instance` with `fluxer://invite/lounge` is `Handed` (what `main` exits 0 on); the running client opens the invite's modal for `lounge`. |
| A link naming an instance | `fluxer://invite/forked?instance=…` is handed over and refused: "the link tries to designate an instance" in the log (the kind, not the link); no modal; still logged in to the same instance. |
| Companion control | Control off: the WebSocket's `hello` announces no capabilities and `{"op":"set_mute","value":true}` changes nothing. Control on: the change disconnects the clients; the reconnected `hello` says `"capabilities":["control"]`; `set_mute` mutes; the payload and the tray menu follow. |
| Close | The user moves the window to (260, 150) (the store takes the position), then closes it: hidden (the daemon's `Hide`, not `Quit`), voice still connected, the runtime still running. |
| Tray "Quit Flaxative" | The daemon exits; the runtime shuts down cleanly within the step's limit; the tray icon is removed. `settings.toml` then holds the window at (260, 150), 1100×720, "Start minimized", the control switch on, the badge switch off and the status API on. |
| Privacy | The log and the recording contain no key code of the scripted keys (`KeyF`, `KeyM`, `KeyD`), no quoted key character, neither link (nor its host or path), no status API token and no session token. |

`without_a_tray_start_minimised_opens_and_close_quits` starts the same way with the tray
reporting no host: the window opens at the restored placement although "Start minimized" is
on, and closing it while in voice quits (`Quit`, never `Hide`).

The run takes about 5 s for the first test (most of it the scenario's offsets and the tray
grace) and 2 s for the second.

### What the automated run cannot show

A real tray host, a portal and its dialog, a real hook or XRecord stream on a desktop in use,
a task bar, a Windows install, the window manager's placement, focus stealing rules, and how
a game in the foreground behaves. The per-desktop checklist below covers them; the tests of
each piece (harnesses and opt-in tests) are listed per cell in `docs/parity/shell.md`'s
platform matrix.

## Charles's checklist

Run a nightly built from `shell` (or `cargo run -p flaxative --release` from it). Before each
desktop: Settings → Desktop shows the tray, autostart and system-wide shortcut states; take a
screenshot of it with each section. Tick a box when it passes; for a failure, open a `bug`
issue with the desktop, its version and the step.

The eight items of spec §2, the same on every desktop:

1. Close the window: the client stays in the tray (where there is one), voice keeps running;
   the tray icon brings the window back; "Quit Flaxative" ends it.
2. Start it twice: the second start raises the first and exits with status 0
   (`echo $?` / `$LASTEXITCODE`).
3. Open `fluxer://invite/<code>` (or `flaxative://invite/<code>`) from a browser: the invite
   modal opens in the running client.
4. Turn on "Launch Flaxative at login" and "Start minimized", log out and in: it starts,
   minimised to the tray (where there is one; without a tray the window opens).
5. In a game with the focus: hold the push-to-talk key and talk; toggle mute and deafen; the
   companion payload (`curl "http://127.0.0.1:<port>/status?token=<token>"`, URL in Settings
   → Companion apps) and the tray menu follow.
6. Receive a mention while the window is hidden: the tray shows the dot, the task bar the
   count, the window asks for attention; reading it clears all three.
7. Move and resize the window, quit, start: it is where it was (size only on Wayland).
8. A Stream Dock plugin reads `selfStream` while sharing, and can mute through the API when
   "Let companion apps control your voice" is on (and cannot when it is off).

### Windows 11

- [ ] Items 1–8.
- [ ] Install check (Task 42, #544, #614): on a real install run
      `powershell -NoProfile -ExecutionPolicy Bypass -File packaging\windows\check-install.ps1 -RequireShortcuts`.
      Expected: the Desktop shortcut and `Programs\Flaxative.lnk` both show `Forked.Flaxative`
      and point into `%LocalAppData%\Flaxative`; the uninstall entry is listed; `flaxative` is
      owned by Flaxative; exit code 0. After an update from an older install, note whether
      `Programs\Charles Daoust\Flaxative.lnk` is left behind (the script lists it as "older
      installs"). Pin the client to the task bar and run the script with
      `-ShortcutFile <the pinned .lnk>`: same AUMID (#544).
- Tray (Task 22):
  - [ ] The icon appears in the notification area at 100 %, 150 % and 200 % scaling, sharp.
  - [ ] Monochrome icon: white on a dark task bar, black on a light one; switching Settings →
        Personalisation → Colours (light, dark, custom) while the client runs is followed
        without a restart. "Use colored tray icon" (on by default, #1538) shows the coloured logo;
        off, the monochrome icon is the logo's roll in one colour, legible at 16 px.
  - [ ] The red dot appears with unread messages and goes when read; the tooltip reads
        "Flaxative - Unread messages…".
  - [ ] Left click toggles the window; double click shows it; right click opens the menu at
        the cursor and closes on a click outside.
  - [ ] Each row: Show/Hide Flaxative, Open settings, Status ▸ (the current status checked;
        each row sets it), in voice Mute/Unmute, Deafen/Undeafen, "Disconnect from <channel>"
        (try a channel name with `&`), Update Flaxative now (when ready), Check for updates,
        Copy build info, Restart Flaxative, Quit Flaxative.
  - [ ] The menu updates while closed (join voice, then open it); nothing is lost when the
        state changes while it is open.
  - [ ] Restart Windows Explorer (Task Manager): the icon comes back.
  - [ ] Quit removes the icon (no ghost icon after hovering the notification area).
- Task bar badge, displays and sound state (Task 24):
  - [ ] 1–9 mentions: a red circle with the white digit; 10 or more: "9+"; unread only (with
        "Enable unread message badge"): a white dot; nothing: cleared.
  - [ ] "Use dark taskbar badge" switches to the dark grey circle.
  - [ ] Hide to tray and reopen: the badge comes back.
  - [ ] Restart Explorer: the next badge change shows again.
  - [ ] At 125 %, 150 % and 200 % the overlay is crisp.
  - [ ] A screen reader on the task bar button reads "Unread messages: N".
  - [ ] Focus assist (quiet hours) on, presentation mode on: notification sounds do not
        play; off: they do. A full-screen game does not block them (as the original).
  - [ ] Two monitors (one left of the primary, the task bar on one): the window restores on
        the monitor it was on, inside the work area.
  - [ ] The task bar button flashes for a mention while the window is unfocused, and stops
        when it is focused.
- Global shortcuts (Task 26):
  - [ ] `FLUXER_DESKTOP_TESTS=1 cargo test -p flaxative-platform --lib real_hooks_start_and_stop`.
  - [ ] Push-to-talk bound to a key, and to mouse back / forward, works while another app has
        the focus, in a windowed and in a fullscreen game; other apps still get every key and
        click.
  - [ ] Bound to a non-US layout letter (AZERTY "A"), it follows the layout.
  - [ ] With an elevated window focused, input is not seen (expected; the notice says so).
  - [ ] The hook survives an hour of normal use, and push-to-talk still works after a heavy
        CPU stall (the watchdog reinstalls it).
  - [ ] Lock (Win+L) and sleep while holding push-to-talk: it is released.
- [ ] Autostart: "Launch Flaxative at login" writes the `Run` value `Forked.Flaxative`;
      turning it off in Settings → Apps → Startup shows the switch's "disabled by the system"
      state; turning the switch off removes the value.
- [ ] Single instance and links: `start flaxative://invite/<code>` from `cmd` while running
      opens the modal; with the client not running, it starts and opens it after login.

### KDE Plasma 6 (Wayland)

- [ ] Items 1–8. Item 2: a covered window is not raised until #941 (it is shown when hidden).
      Item 7: size and maximised only (no position on Wayland).
- Tray (Task 21):
  - [ ] `FLUXER_DESKTOP_TESTS=1 cargo test -p flaxative-platform --test tray_session_bus tray_click_round_trip -- --nocapture`,
        then click the icon or a menu row within 60 s. The white glyph has a margin and a red
        dot; the tooltip reads "Flaxative - Unread messages".
  - [ ] In the client: left click toggles the window (closing and reopening it on Wayland);
        the menu has the rows listed under Windows; the menu follows voice state.
- Global shortcuts through the portal (Task 28):
  - [ ] With the default bindings, the portal's dialog lists "Toggle mute" and "Toggle
        deafen" with Ctrl+Shift+M / Ctrl+Shift+D proposed; accept: both work while a game has
        the focus.
  - [ ] Push-to-talk through the portal: hold it and tap another key during the hold (KDE bug
        484525): the hold continues (60 ms release debounce), the release mutes.
  - [ ] Change a trigger in System Settings → Shortcuts: the new trigger works and Settings →
        Keybinds shows it.
  - [ ] Restart `xdg-desktop-portal` (`systemctl --user restart xdg-desktop-portal`) while
        holding push-to-talk: it is released; the shortcuts come back.
  - [ ] Optional, direct input (Task 29): "Use direct input device access" with the user in
        the `input` group: push-to-talk on a mouse side button works; switching to another
        TTY or locking stops reading.
- Activation (Task 30):
  - [ ] A notification click raises a covered window (needs #941; until then expected to
        fail).
- Badge and attention (Task 23):
  - [ ] The task manager entry shows the mention count (Unity LauncherEntry) and the dot for
        unread only; reading clears it.
  - [ ] The task manager entry asks for attention for a mention while unfocused.
  - [ ] Do-not-disturb on: notification sounds do not play; off: they do.
- [ ] Autostart: the switch writes `~/.config/autostart/flaxative.desktop` with a quoted
      path; off removes it. Moving the AppImage shows "stale" and the switch rewrites it.
- [ ] Links: `xdg-open flaxative://invite/<code>` opens the modal; `fluxer://` too when no
      other client owns it (spec §18 Q4).

### X11 (KDE or another desktop on X11)

- [ ] Items 1–8. Item 7 includes the position: check it with two window managers if you
      can (the frame offset is learned from the first move, spec §16).
- [ ] `FLUXER_X11_TESTS=1 cargo test -p flaxative-platform --test shortcuts_x11` (runs a private
      Xvfb; never your display).
- [ ] Global shortcuts (XRecord): push-to-talk, mute and deafen while a game has the focus;
      a mouse side button bound to push-to-talk.
- [ ] Close to tray hides the window rather than closing it; the tray brings it back where it
      was.
- [ ] Badge (LauncherEntry, where the panel supports it) and the urgency hint for a mention.
- [ ] Lock the screen while holding push-to-talk: note whether it stays held (#940 — not
      handled on Linux yet).

### GNOME (Wayland), with the AppIndicator extension

- [ ] Items 1–8 (item 2: as KDE, #941; item 7: size only).
- [ ] The tray icon appears; the menu and the dot as under KDE.
- [ ] GNOME 48 or later: the shortcuts portal's dialog; push-to-talk on a single key without
      modifiers (the original's warning applies with modifiers); note how a held shortcut is
      released (spec §16: not tested).
- [ ] Ubuntu Dock / Dash to Dock shows the count; vanilla GNOME has no badge (expected).
- [ ] With "Do Not Disturb" or banners off: no notification sounds.

### GNOME (Wayland), without the AppIndicator extension

- [ ] Settings → Desktop says there is no tray and why.
- [ ] Closing the window quits (spec §18 Q6).
- [ ] With "Launch Flaxative at login" and "Start minimized" on: at login the window opens
      (nothing would bring a hidden one back).
- [ ] Items 2, 3, 5, 6 (without the tray parts), 7, 8.

### Sway or Hyprland

- [ ] Items 1–8 where they apply; waybar (or another bar with a tray) for the tray items.
- [ ] Sway: Settings → Desktop / "System-wide shortcuts" says there is no portal; with
      "Use direct input device access" (user in `input`), push-to-talk works system-wide;
      without it, only while the window has the focus, and the notice says so.
- [ ] Hyprland: the portal registers the actions and the keys are bound in `hyprland.conf`
      (a `global` bind naming the client's shortcut); push-to-talk release behaviour noted.
- [ ] Plain Sway: autostart needs an `exec` line (the settings say so); with a session that
      supports XDG autostart it starts at login.
- [ ] No task bar badge (expected); the tray dot shows unread state.

## Known gaps (spec §16 and found since)

- Everything for Windows is compiled and linted only (hooks, tray, badge, registry, pipe
  DACL); the checklist above is its first run. The `vpk` flag names come from `vpk pack -H` of
  the pinned version, `StartupApproved` from reading.
- GNOME without the extension has no tray, and no API says whether a registered host shows
  the icon.
- Wayland push-to-talk depends on each compositor's `Deactivated`; GNOME's and Hyprland's
  release behaviour is untested; Sway and COSMIC have no shortcuts portal.
- UIPI and anti-cheat: a medium-integrity hook sees nothing over an elevated window; which
  anti-cheat drivers filter low-level hooks is unknown (spec §18 Q3).
- XRecord under XWayland is refused by design; X11 `Moved` coordinates per window manager
  need a person at a desktop.
- The Unity LauncherEntry signature was checked against Plasma's source, not a specification.
- Raising with the Wayland activation token is built (`flaxative_platform::activation`) but not
  called (#941).
- Held shortcuts are not released on screen lock or suspend on Linux (#940); the Windows hook
  does it.
- Recorded keybinds are not persisted (#925).
- The status API's default avatars and port warning are not wired yet (#889; this task wired
  the control switch and ops, which the acceptance run needed).
- The window's minimum size is 480×480, the original's 800×600 (#939).

## Open questions and follow-ups

- Questions: #837 (the spec's §18 questions; the recommended answers are built — Q12 is this
  checklist).
- Follow-ups of this sub-project: #889 (status API avatars, port warning), #896 (Windows pipe
  owner check), #907 (voice keys from a text input), #916 (keep-awake while hidden), #919 (key
  material in older `Debug` output), #925 (keybinds persistence), #926 (Linux autostart entry
  with `Hidden=true`), #937 (rebinding every command, sub-project 7), #938 (reserved
  actions), #939 (minimum window size), #940 (release holds on lock and suspend on Linux),
  #941 (Wayland activation token), #942 ("New direct message" desktop action), #882 (settings
  file entries lost on save), #754 (updater follow-ups; the instance items are done).
- Bugs: #948 (devserver scripted relationships; fixed, the devserver now keeps them).
- Issues this sub-project closes once the checklist passes: #544 (the AUMID of the shortcuts;
  the Windows install check above). #55 and #614 are already closed; #55's Wayland raise boxes
  depend on #941.

## The in-game overlay (sub-project 11)

Built by sub-project 11 (#705): what it does, its deferrals and its platform matrix are in
`docs/parity/overlay.md`; its acceptance and the owner's checklist (KDE Wayland, Windows, an
X11 session) are `docs/acceptance/overlay.md` (Overlay 14). The `overlay_x11`,
`overlay_layer_shell` and `overlay_windows` spike examples named in #705 are gone:
`cargo run -p flaxative-platform --example overlay_probe` runs the real back end instead.
