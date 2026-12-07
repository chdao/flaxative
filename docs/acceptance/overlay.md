# In-game overlay acceptance (sub-project 11)

The acceptance list of the Overlay spec §2
(`docs/superpowers/specs/2026-11-20-fluxer-native-overlay-design.md`): what the automated
suite covers, Charles's checklist (one section each for KDE Wayland, Windows and an X11
session), what community testers can try, the known gaps and the open issues. Written by
Task 14 of `docs/superpowers/plans/2026-11-20-overlay.md` (issue #1032). The feature list,
with a status per row and per desktop, is `docs/parity/overlay.md`.

**Result: not accepted yet.** Everything an agent can check without a display, a GPU, a
game or Windows is covered by tests against the fake surface, the devserver and the fake
room, and is green locally. No overlay window has ever been opened on Charles's desktop by
this work: by rule, no agent opens a window, a layer surface, a tray icon or a key grab on
his session, runs `overlay_probe` there or starts the client. The back ends' first run on
real hardware is Charles's, below. Until he has run it, the boxes stay unticked, the PR stays
open and #705 stays open.

## What was tested

- **By an agent, without credentials or devices:** `FLUXER_SCREENSHOT_TESTS=1 cargo xtask ci`
  (fmt, clippy, deny, core isolation, parity, tests, screenshot suite) on Linux.
  `xtask` sets `FLUXER_OVERLAY_FORBID=1`, `FLUXER_CAMERA_FORBID=1` and
  `FLUXER_NO_DESKTOP_NOTIFICATIONS=1` for every cargo step (`xtask/src/main.rs`,
  `ci_sets_overlay_forbid`). Not set: `FLUXER_OVERLAY_TESTS`, `FLUXER_DESKTOP_TESTS`. Nothing
  was run against `fluxer.forked.io`, on Windows, or on a real display.
- **Private displays:** the opt-in back-end tests ran only inside displays that the same
  command started (`tools/overlay-private-display.sh`). Tasks 7 and 8 ran them: headless
  sway 1.12, nested KWin 6.8.2 and Xvfb (their PRs, #1050 and #1049). Task 14 ran none.
- **Windows:** compiled and linted by the Windows runner only (`cargo clippy -D warnings` and
  the tests, which reach the layered window only through its pure half).

### The end-to-end test

`apps/flaxative/tests/overlay_acceptance.rs::overlay_session_end_to_end` runs the whole client
in-process: runtime, store, overlay runtime, voice runtime, gateway and REST over loopback.
It plays the devserver's `fixtures/scenarios/overlay.toml` (Hangout with 13 made-up members,
a DM with ada, named scripted steps). In place of the real parts it uses the scenario's
scripted `FakeRoom` for LiveKit, the fake screen capture, the fake overlay surface
(`flaxative_platform::overlay::fake`) for a window, a renderer that records each frame it is
asked to draw for iced, and a fake clock that moves only when the test says. No window, no
display, no GPU. Every step is asserted on the published snapshots, on the fake surface's
calls (presents, hides, `set_capturable`, placement) and on the frames drawn:

| Step | What is asserted |
|---|---|
| Login with the overlay off, then a whole call (join, the window unfocused, a member speaks and stops, leave) | the overlay's thread never starts; no present; the surface is never asked for anything |
| Switched on in Settings → Voice & video → Overlay (`page::update`, as the page sends it), outside a call | nothing mapped, no present, no thread |
| "Show a preview" | the thread starts, the fake back end is reported ready; one present of five sample rows in the top-left corner; still mapped at 9 999 ms, unmapped at 10 000 ms |
| Join Hangout with the window focused | nothing mapped (`Hidden(Focused)`) |
| The window loses focus | one present: 10 rows (the own row first, then by name), "+4 more", ada's camera, Grace's LIVE, Hedy deafened (and so not shown muted), Juniper and Kestrel muted, Marlowe server-muted, nobody speaking |
| A member speaks (`ada-speaks`), then stops | one present each, at the same fake millisecond as the snapshot (well within 100 ms); her linger draws nothing in "everyone" mode |
| The fourteenth row speaks (`zephyr-speaks`), then stops | promoted into the visible rows in place of the last quiet row, "+4 more" kept; listed but not ringed for 1 499 ms after stopping; back in place at 1 500 ms |
| One joins (`linus-joins`), one leaves (`linus-leaves`) | a "joined" note, then a "Linus left" note; each goes 4 s after it came, one present each |
| Six change at once (`six-leave`, `six-return`), while the thread is busy with a draw | no note either way; the rows shrink to eight and grow back |
| Own mute, own deafen, both off | the own row's marks follow the local switches (deafened replaces muted) |
| "Only people speaking" | unmapped while nobody speaks; one row while ada speaks; still mapped at 1 499 ms after she stopped, unmapped at 1 500 ms |
| "Toggle voice overlay" (the global shortcut's event) | unmapped, then mapped again with one present |
| Corner, size, opacity, display | exactly one present each; the placement carries the new corner and the new output; the back end's two outputs fill the "Display" list and draw nothing by themselves |
| The session locks, then unlocks | unmapped, then one present |
| A screen share with a back end that cannot keep the window out (`NotSupported`) | unmapped; `set_capturable(false)` was asked; "Show in screen captures" on: mapped, `set_capturable(true)` |
| The same with a back end that keeps it out (`Excluded`) | the availability says `Excluded` once "Show in screen captures" is off again; the last call to the surface is `set_capturable(false)`; stays mapped during the share |
| A window share, `NotSupported` | stays mapped |
| The media connection drops (`connection-drops`), returns | the "Reconnecting…" banner over the last known rows, then gone |
| The surface is lost | unmapped, then a new window with the same frame at the next wake |
| The renderer panics | unmapped; availability `Failed`; the settings section's notice says to turn it off and on; the call goes on; nothing restarts by itself |
| Switched off and on | ready again, mapped |
| The DM call | the rows are exactly the call's participants: the own row first, then ada, who joined the call she made (#1080), nobody of Hangout |
| Leave | nothing mapped; nothing drawn while the clock stands still |
| Back in Hangout, then shut down | one present on joining; after `Handle::shutdown`, nothing mapped and the thread is gone |

Across the run:

- every frame drawn was presented, and no present repeats the frame before it, except after
  a hide, a lost window, a new window or a move to another display;
- at several points the thread is ticked three times without anything changing, and nothing
  is presented;
- the log, at every level but `trace`, contains no display name of the scenario, no avatar URL
  and none of the overlay's texts ("joined", "+4 more", "Reconnecting…");
- `--record` holds only its two tee files (`gateway.jsonl`, `rest.jsonl`) and none of the
  overlay's texts. The tee records the server's traffic, which names the members as the
  server sent them; the overlay adds nothing to it.

The scenario's `connection-drops` and `connection-returns` steps (`kind = "media_connection"`)
are played by the devserver's fake room as a reconnect (`FakeRoomControl::start_reconnect`,
`finish_reconnect`), wired by this task in `apps/flaxative/src/runtime.rs`.

### Nothing touches the desktop or another process

- `overlay_acceptance.rs::system_overlay_connects_to_nothing_under_the_ci_switch`: under
  `FLUXER_OVERLAY_FORBID` (`cargo xtask ci`), `system_overlay` answers
  `Unavailable(Forbidden)` and the overlay runtime with the system's back end reports it and
  starts no thread, with no display connection counted (`display_connections() == 0`).
  `crates/flaxative-platform/tests/overlay_forbid.rs::forbidden_env_connects_to_nothing` does
  the same in a child process whose `WAYLAND_DISPLAY` and `DISPLAY` point at sockets that
  would record a connection.
- `overlay_acceptance.rs::overlay_modules_name_nothing_that_touches_another_process`: the
  overlay modules of `flaxative-core`, `flaxative-platform` (and `overlay_probe`), `flaxative-ui` (the
  content and the settings section) and `apps/flaxative`'s `overlay_rt.rs` name none of
  `OpenProcess`, `CreateRemoteThread`, `WriteProcessMemory`, `SetWindowsHookEx`,
  `SetWinEventHook`, `LD_PRELOAD`, `ptrace`, `process_vm_` (spec §12.1).
- The private-display harness refuses a display equal to the one the shell started with
  (`overlay_forbid.rs::private_display_guard_refuses_inherited_display`).

### What else the suite covers

| Layer | Where |
|---|---|
| Core | `crates/flaxative-core` overlay tests: the settings value by value, clamping, an old file; the visibility table of §7 row by row; the presenter over a fake time (linger, notes, the first snapshot, the five-changes rule, the row limit and the promoted speaker, `show_self`, the marks' priority, the banner); the shortcut registry's exhaustiveness; property tests (never more than 10 rows and 3 notes; always reaches "no deadline") |
| UI | the overlay content's goldens drawn by the software renderer (one row, speaking, each mark, long and right-to-left names, 10 rows and "+3 more", notes, banner, three sizes, opacity, opaque, scale 2); the transparent background; the settings section's model tests and screenshots (off, on, unavailable, experimental) |
| Platform, pure | `geometry`, `pixels`, `choose` over a table of desktops; layer-shell's request list (empty input region, no keyboard); X11's window attributes and empty input shape; Windows' style bits and hit-test answers; DIB layout; the capture exclusion by build |
| Platform, fake and forbid | the trait's contract on `FakeOverlay`; the forbid switch (above); `overlay_probe` refuses under it |
| Runtime | `apps/flaxative/tests/overlay_runtime.rs`: one present per changed frame, coalescing, a speaking change within 100 ms, hides on every row of §7, avatars once, scale and transparency redraws, a lost surface, a renderer panic contained, unavailable once, the preview, shutdown, no names in the log |

## Charles's checklist

Run each section on its own machine. Use the client built from this branch (or the nightly
that has it) and a second account in the same voice channel on another device. The probe
needs no account: it shows a built-in test picture through the real back end.

**What the probe should look like:** a dark, slightly see-through rounded panel about 240 ×
152 logical pixels, 16 px from the chosen corner. It has three blue circles (the first with a
green ring) and three light bars of decreasing length. Without a compositing manager (X11)
it is an opaque dark rectangle with square corners. The probe prints the back end, its
capabilities and every event the surface reports (`Scale`, `Outputs`, `Transparency`,
`Locked`, `Lost`).

Frame rate notes go in the tables. Write the game, its mode (fullscreen, borderless,
windowed), the resolution and the refresh rate.

### KDE Plasma 6, Wayland (NVIDIA)

#### Probe

- [ ] `cargo run -p flaxative-platform --example overlay_probe -- --seconds 60` on the desktop:
      it prints `backend: LayerShell` and the panel shows top-left, 16 px from the edges.
- [ ] `--corner top-right`, `--corner bottom-left`, `--corner bottom-right`: each corner.
- [ ] Over a real fullscreen game, native Wayland and Proton (XWayland): the panel shows
      above it. A click on the panel reaches the game. The game keeps focus.
- [ ] Frame rate, variable refresh and tearing while the panel shows, and after it goes.
- [ ] Display scale 125 % or 150 %: the panel is drawn at that scale (the log's
      `overlay: layer surface mapped` says `viewport=true` and `scale=1.25` or `1.5`) and
      looks as sharp as at 100 %. (#1061)
- [ ] Two monitors: `--output <name>` (the names the probe prints under `Outputs`). Unplug
      that monitor while the panel shows: the probe says the surface was lost and does not
      crash.

#### Spec §2, on KDE Wayland

- [ ] **1.** Settings → Voice & video → Overlay: the switch, Position, Size, Opacity,
      Display (only with two monitors), Show, When, Show myself, Show camera and stream
      marks, Show when someone joins or leaves, Show in screen captures. Every control but
      the switch and "Show a preview" is disabled while the overlay is off. "Show a preview"
      puts five sample rows in the chosen corner for 10 seconds.
- [ ] **2.** In a voice channel with the second account, a game focused (fullscreen, then
      borderless): the panel is above the game and lists both users. The ring of whoever
      speaks lights within about a tenth of a second. Mute and deafen marks follow, your own
      at once.
- [ ] **3.** Clicks and keys over the panel reach the game. The game never loses focus. The
      panel is not in the task bar, the task switcher or the window list.
- [ ] **4.** "Toggle voice overlay" (default Ctrl+Shift+O, global) hides and shows it from
      inside the game. On the first run with the new action, KDE asks once, for that
      shortcut only (spikes §2.6). Note what it asked.
- [ ] **5.** Leaving the call removes it. Alt-tabbing to Flaxative removes it (default "Only
      while Flaxative is not focused"). Locking the session removes it, and it comes back
      after unlocking.
- [ ] **6.** Frame rate and pacing (table below). Acceptable when "shown" costs no more than a
      windowed game costs on this desktop.
- [ ] **7.** A Flaxative screen share hides the panel for the length of the share. On KDE
      every share goes through the portal, so a window share hides it too (#1060). With
      "Show in screen captures" on it stays, and viewers of a monitor share see it.

| Game, mode | Hidden (fps / pacing / VRR / tearing) | Shown | "Only people speaking" (nobody speaking) |
|---|---|---|---|
| | | | |
| | | | |

#### Only on real hardware (spec §14), on KDE Wayland

- [ ] A game inside a nested gamescope window: the panel shows above the gamescope window.
- [ ] Two monitors and the "Display" choice in the settings: the panel moves to the chosen
      monitor.
- [ ] The lock screen covers the panel (KWin's lock screen is above every layer).

### Windows 10/11

Nothing of the Windows back end has ever run. Everything here is a first run.

#### Probe

- [ ] `cargo run -p flaxative-platform --example overlay_probe -- --seconds 60` (or the probe
      from the Windows CI artifacts): it prints `backend: Windows`. The panel shows in each
      `--corner`, 16 px (scaled) from the edges. Its corners are transparent, with no black
      box.
- [ ] Over a windowed, a borderless and a "fullscreen" DX11/DX12 game (fullscreen
      optimisations on): the panel shows above each.
- [ ] Over an exclusive-fullscreen game (an older DX9 title, or fullscreen optimisations
      disabled): the panel is absent and causes no problem. This is by design (spec §12.1);
      the settings say so.
- [ ] Clicks pass through to the game. The game keeps focus and is never minimised.
- [ ] The panel is not in the task bar or Alt+Tab.
- [ ] 125 %, 150 % and 200 % scaling, and two monitors (`--output \\.\DISPLAY2`). The probe
      prints `Scale` and `Outputs` events.
- [ ] `--exclude-capture`: the probe prints the answer. The panel is absent from the Snipping
      Tool (Win+Shift+S), Print Screen, a Flaxative monitor share and OBS display capture,
      while still on screen. **If so**, set `EXCLUSION_CHECKED = true` in
      `crates/flaxative-platform/src/overlay/windows.rs` (#1063). Until then the client reports
      the exclusion as `Unknown` and hides the overlay during every screen share.
- [ ] HDR on: the panel's colours look right and the game is not affected.
- [ ] One game with an anti-cheat you already play (your choice, and whether at all).

#### Spec §2, on Windows

- [ ] **1.** The settings section, as on KDE. The notice "Not shown over games in exclusive
      fullscreen. Use borderless or windowed mode." is always there.
- [ ] **2.** In a voice channel with the second account, a borderless or "fullscreen" game
      focused: the panel is above the game and lists both users. The ring lights within
      about a tenth of a second. Mute and deafen marks follow.
- [ ] **3.** Clicks and keys reach the game. The game never loses focus. The panel is not in
      the task bar or Alt+Tab.
- [ ] **4.** "Toggle voice overlay" (Ctrl+Shift+O) hides and shows it from inside the game.
- [ ] **5.** Leaving the call, Alt+Tab to Flaxative and locking the session each remove it.
- [ ] **5b.** (#1553) With a detected game running and "When" on "Only while a game is
      running": Alt+Tab to a browser hides the panel, back to the game shows it again. The
      log says `overlay: following the front window` once. A game that hangs (Task Manager
      "Not responding") does not stop the panel from following. The same with "When" on
      "Whenever I am in a call" (Alt+Tab to Flaxative hides it there too); with no game
      detected, in that mode, the panel shows over every window as before.
- [ ] **6.** Frame rate and pacing (table below). The overlay may move a game from
      independent flip into composition. Note whether PresentMon or the game's own counter
      shows a change.
- [ ] **7.** With "Show in screen captures" off: a screenshot tool and a Flaxative share of
      the monitor do not contain the panel (only once `EXCLUSION_CHECKED` is set; before
      that the panel hides during the share).

| Game, mode | Hidden (fps / pacing) | Shown | "Only people speaking" (nobody speaking) |
|---|---|---|---|
| | | | |
| | | | |

### X11 session (KDE on X11)

#### Probe

- [ ] `cargo run -p flaxative-platform --example overlay_probe -- --seconds 20`: it prints
      `backend: X11`. With compositing on, the panel has transparent rounded corners.
- [ ] Stop compositing while the panel shows (Alt+Shift+F12): it prints
      `Transparency(false)` and, at the next frame, the panel is an opaque square. Turn
      compositing back on: transparent again.
- [ ] Over a fullscreen game: the panel stays above it (it is raised again once a second).
      Note whether the game or KWin suspends compositing, and what the panel looks like then.
- [ ] A click on the panel reaches the window below.

#### Spec §2, on X11

- [ ] **2.** The panel above a game, both users listed, the ring and the marks.
- [ ] **4.** The shortcut hides and shows it.
- [ ] **5.** Leaving, focusing Flaxative and locking the session remove it. The lock comes
      from logind's `LockedHint`. Note whether the panel disappears at once or only at the
      next change (#1062).
- [ ] **5b.** (#1553) With a detected game running (a Proton game included): switching to
      another window hides the panel, back to the game shows it again, in every "When"
      mode ("Whenever I am in a call" included).
- [ ] **6.** Frame rate shown / hidden / speaking-only:

| Game, mode | Hidden | Shown | "Only people speaking" |
|---|---|---|---|
| | | | |

- [ ] **7.** A Flaxative screen share hides the panel; a window share does not.

### Answers still owed from the spikes (Task 2, #705)

- Windows: the capture exclusion of the layered window and per-monitor-v2 DPI. This was asked
  in the comment on #705 with the old `overlay_windows` example; use `overlay_probe
  --exclude-capture` now (Windows section above).
- KDE: the frame rate, VRR and tearing with the layer surface over a fullscreen game, and
  whether a click on the panel reaches the game. This was asked with the old
  `overlay_layer_shell`; use `overlay_probe --seconds 60` now (KDE section above).
- KWin's click-through was never observed: nested KWin has no virtual pointer. It was
  observed on sway (Task 2, Task 7).

## Community testers (GNOME, Sway/Hyprland, Steam Deck)

Ask through the bug-report forum. Ask for the desktop, its version, the GPU and the output of
`flaxative --debug-info` (its `overlay:` line), and whether the panel showed.

- **GNOME (Wayland):** the settings should say "The overlay is not available on GNOME."
  Report if it says anything else. The XWayland fallback is not offered (#1064).
- **Sway, Hyprland, niri, river, labwc, COSMIC:** "Show a preview", then a call over a
  fullscreen game. Does the panel show above it? Do clicks reach the game? Is a fractional
  scale sharp (#1061)? Does a screen share hide it?
- **X11 without a compositor (i3, Openbox):** the panel is an opaque dark rectangle. Does it
  stay above a fullscreen game?
- **Steam Deck, Game Mode:** the settings should say the overlay does not work in a gamescope
  session (#1058). Desktop Mode is KDE: as the KDE section.
- **A game in a nested gamescope window:** the panel shows above it?

## Known gaps (spec §16, and found since)

- Nothing was ever seen on real hardware. The spikes ran in headless sessions on virtual
  outputs, and the Windows code was only compiled. Every "works" of the platform matrix is an
  expectation until this checklist is done.
- The cost on the game (direct scanout, VRR, tearing, HDR) on KDE with NVIDIA and on Windows
  is unmeasured. The panel is unmapped whenever there is nothing to show, and "only people
  speaking" keeps it unmapped most of the time.
- Windows reports the capture exclusion as `Unknown` until Charles's check (#1063). Until
  then the overlay hides during every screen share on Windows too.
- On Wayland every Flaxative share goes through the portal, so window shares hide the overlay
  as well (#1060).
- On Wayland the window in front is not known, so the panel shows over every window, not
  only the game's; on X11 and Windows it hides while another app is in front. Nowhere is it
  locked to the game's window yet (#1553).
- Fractional scales on Wayland are drawn at the fractional scale where the compositor offers
  `wp_fractional_scale_v1` and `wp_viewporter` (#1061), else at the next integer scale.
- The runtime sees surface events (a scale change, outputs, a loss, an X11 lock) only at its
  next wake (#1062).
- GNOME: not offered; the XWayland fallback was never shown working (#1064).
- gamescope session / Steam Deck Game Mode: not available (#1058).
- No interactive mode: the panel is placed by its corner and the two offsets, not dragged (#1059).
- Avatars are drawn square by the software renderer outside the overlay (#1065).
- "More than five changes, no note" counts per batch of the store's loop (#1083): a burst of
  separate voice state events that arrive together is one change; six members dropping
  further apart than one batch still give notes (at most three).
- Exclusive fullscreen on Windows and any Vulkan or GL layer on Linux: never (spec §12.1).
- Anti-cheat reactions to a topmost window cannot be known in advance.

## Open questions and follow-ups

- `question`: none open for the overlay. The spec's §18 recommended answers were built.
- `follow-up`: #1058 (gamescope session), #1059 (interactive mode), #1060 (portal source
  type), #1061 (fractional scale), #1062 (surface events at the next wake), #1063 (Windows
  exclusion once checked), #1064 (GNOME XWayland fallback), #1083 (the five-changes rule over
  separate events: counted per store batch since).
- `bug`: #1065 (square avatars in the software renderer), #1080 (devserver DM call; fixed).
- #872 (game detection, game activity, quick share) is not touched. `ShowWhen` is
  append-only, so a `GameFocused` value can be added then.
- #705 closes after this checklist.
