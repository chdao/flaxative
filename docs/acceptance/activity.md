# Game activity acceptance (sub-project 12)

The acceptance list of the Game activity spec §2
(`docs/superpowers/specs/2026-11-21-fluxer-native-game-activity-design.md`): what the
automated suite covers, then Charles's checklist in two parts (before or without the server
upgrade; after the deploy), the manual checks collected from the task PRs, what community
testers can try, the known gaps and the open issues. Written by Task 18 of
`docs/superpowers/plans/2026-11-21-game-activity.md` (issue #1126). The feature list, with a
status per row, is `docs/parity/activity.md`.

**Result: not accepted yet.** Everything an agent can check without a real game, Steam,
Windows, a display or the live instance is covered by tests against the fake detector, the
devserver, the fake room, the fake capture and the fake overlay surface, and is green locally.
By rule no agent listed Charles's processes, windows, registry or Steam folders, ran
`game_probe`, started the client or contacted `fluxer.forked.io`. Part A below is the first
run on real machines; Part B needs his instance upgraded to the merged server branch
(`a654f1286`, *spikes §1.5*). Until he has run both, the boxes stay unticked, the PR stays
open and #872 stays open.

## What was tested

- **By an agent, without credentials or devices:** `FLUXER_SCREENSHOT_TESTS=1 cargo xtask ci`
  (fmt, clippy, deny, core isolation, parity, tests, screenshot suite) on Linux. `xtask` sets
  `FLUXER_GAMES_FORBID=1` (with the overlay, camera and notification switches) for every
  cargo step (`xtask/src/main.rs`, `ci_sets_games_forbid`), so `system_games` refuses before a
  back end is opened. Not set: `FLUXER_DESKTOP_TESTS`, `FLUXER_X11_PID_TESTS`,
  `FLUXER_SPIKE_TESTS`; Task 18 ran none of them. Nothing ran against `fluxer.forked.io`, on
  Windows, on a real display, or against a real process list.
- **Private displays:** Tasks 3 and 15 ran their opt-in X11 tests inside displays the same
  command started (`tools/overlay-private-display.sh`: Xvfb, headless sway's XWayland, nested
  KWin's XWayland; PRs #1127 and #1133). Task 18 ran none.
- **Windows:** compiled and linted by the Windows runner only (Task 9 also cross-checked
  `cargo clippy --target x86_64-pc-windows-gnu`; PR #1138). Nothing Windows-specific has ever
  run.
- **Fixtures:** the gateway fixtures of `activities` were checked against the merged server
  (*spikes §1.5*; no `GUESSED` left). The game fixtures of `fixtures/games/` are still
  **guessed** (Task 2's `GUESSED` files) until Charles's `game_probe --fixture` output
  replaces them.

### The end-to-end test

`apps/flaxative/tests/activity_acceptance.rs::the_whole_feature_on_a_server_with_game_activity`
runs the whole client in-process (runtime, store, games thread, voice, capture and overlay
runtimes, gateway and REST over loopback) against the devserver's
`fixtures/scenarios/activity.toml`, with `--record` on. In place of the real parts: the fake
detector (`flaxative_platform::games::fake`) on a games clock that moves only when the test says
(`Runtime::with_games_clock`, `GamesWaker`), the scripted `FakeRoom`, the fake capture back
end (in-app picker, windows with made-up process ids) and the fake overlay surface. The store
runs on the system clock, so the 15 s pace is real time (the test takes about two minutes).
The game is made up ("Example Quest", app id 4242420, process 31337; "Example Quest Deluxe"
added by hand). Every step is asserted on the published snapshots (through the views' own
models: `user_area::own_line`, `status_popout::row_line` / `dm_line` / `friend_line`,
`profile_popout::activity_card`, `voice_participants::channel`,
`screenshare::quick_share_button`, `game_activity::model`, `overlay::visibility::wanted`), on
the op 3s the devserver received and published, and on the recording:

| Step | What is asserted |
|---|---|
| Login, detection off; the games clock moves ten minutes | no games thread, the detector's scan count stays 0; Identify carries no presence (it goes before the settings, as before game activity) and every op 3 carries `activities: []` |
| The notice; "Set up" (as the popout sends it) | shown; Settings → Privacy & safety opens; the notice is answered and gone |
| Detection on | the detector is ready and scans once at once |
| "Example Quest" seen once | after one scan (#1549): the own line ("Example Quest", no note), **one** op 3 `[{type: 0, name, started_at}]` with the custom status as before, no `PATCH /users/@me/settings`, and the devserver publishes the game |
| An hour of scans on the games clock, nothing changing | 360 scans (10 s apart while a game runs), no op 3 |
| Forked's member list | grace: "Playing Example Racer" on the line; hedy: the custom status keeps the line, the icon names "Example Farm"; linus: his custom status alone, unchanged; relay (type 2 only): nothing; the voice rows: the games' names; hedy's profile card with a time, grace's without; the own counter advances with the clock |
| ada's `PRESENCE_UPDATE` (dnd, a custom status and the game without a time) | her member, DM and friends rows agree (custom status and icon); her voice row names the game; no `WARN`/`ERROR` line about presences |
| Another session of the account sends a presence without the key | the published game stays; the client sends no op 3 |
| A custom status set by hand, then cleared | each frame carries the custom status as set **and** the game |
| "Don't show Example Quest" from the own line's menu | an op 3 with `[]` at once; the line says "Only you can see this" |
| Shown again ("Show as activity") | the game is back, paced (no sooner than 15 s after it was last shown) |
| Hide, show, hide within two seconds, then 16 s | exactly one frame on the wire (the clear) and no show |
| Shown again | at once (the pace has passed) |
| "Show how long I've been playing" off, then on | the entry without `started_at`, then with it, each paced |
| Invisible, then online | `[]` at once with `invisible`; the line says "Not shown while you are invisible"; online brings the game back (paced) |
| "Add a game" | candidates asked once; the added game reaches the detector; detected under the typed name; the game started last is shown (the old one cleared, the new one paced) |
| Join Hangout | the stream button for the game |
| Quick share, one window of the game | started on that window without the picker; the gaming profile; the stream audio is the game's process then its executable; the stored stream settings unchanged |
| Quick share, two windows of the game | the picker opens; no capture starts |
| The overlay on "Only while a game is running", the window unfocused | wanted and mapped |
| The gateway dropped without resume | a new Identify whose presence carries the game (its name struck out in the recording); the server publishes it again |
| The games end (one scan) | one op 3 with `[]`; no own line; no stream button; the overlay hidden (`NoGame`) and unmapped |
| The detector panics | detection unavailable (the settings' notice); the call and the client go on |
| Detection off | the games thread ends; no scan after |
| On again with the game; shut down | the game is shown again (paced); after the shutdown the server publishes `[]` (the session's game goes with it) |
| Across the run | every op 3 recorded reached the server; no two frames that show or change the game less than 15 s apart; every custom status is one the user set; the only settings writes are the four status writes, with status fields only; no file under the client's directory (the recording included) and no line of the log at `trace` (the client's crates) names a game, an executable, an app id or a process id |

`nothing_is_sent_to_a_server_without_game_activity` plays `activity_unsupported.toml` with a
capture back end without an in-app picker: the section says "This server does not support game
activity" and its sharing switch is disabled, no notice, the own line says the server does not
support it, the stream button and quick share work (the system's dialog is asked directly),
the overlay rule works; **no frame of the run has the key `activities`**, and the op 3s are
exactly those of a second run on the same scenario with detection off and the same status
steps.

### Nothing touches another process

- `games_modules_name_nothing_that_touches_another_process` greps `flaxative-core/src/games`,
  `flaxative-platform/src/games`, the probe, the settings section and `games_rt.rs` for the
  names of spec §12 (`PROCESS_VM`, `PROCESS_ALL_ACCESS`, `PROCESS_QUERY_INFORMATION` as a
  whole word, `ReadProcessMemory`, `WriteProcessMemory`, `CreateRemoteThread`,
  `SetWindowsHookEx`, `SetWinEventHook`, `TH32CS_SNAPMODULE`, `ptrace`, `process_vm_`,
  `/mem`, `/maps`, `LD_PRELOAD`), and asserts one `OpenProcess` call, with
  `ACCESS = PROCESS_QUERY_LIMITED_INFORMATION` (0x1000).
- `the_ci_forbids_detection_and_the_system_detector_reads_nothing`: `xtask` sets the switch,
  and under it `system_games` is refused with `Forbidden` before a back end is made.

### Fixed in this task

- `--record` wrote the games of every presence into `gateway.jsonl` (#1151): every member of
  an `activities` entry but `type` and `started_at` is now struck out.
- A quick share's audio rule printed the game's process ids and executable in its `Debug`
  (#1149): `AppMatch` prints its kind only, in `flaxative-core` and `flaxative-capture`.
- The own activity menu and the status popout could be open together: opening one closes the
  other.

### What else the suite covers

The tests of the task PRs: the proto reader and writer (#1131), the tracker, privacy filter,
frame and pacing (#1136), the detector trait, readers, fake and forbid switch (#1134), the
Linux back end on fixture trees (#1137), the Windows logic on fixtures (#1138), the devserver
(#1132), the games runtime (#1141), the activity lines and cards (#1139), the settings section
(#1140), quick share (#1142), X11 window process ids (#1133), the stream button (#1143).

## Charles's checklist

Tick a box when it holds; write what you saw when it does not (and open a `bug` issue with
the steps). Turn **"Detect the games I run"** on in Settings → Privacy & safety → Game activity
first; it is off after the update. Nothing here needs the debug build: the nightly is enough,
except for `game_probe`, which runs from a checkout.

### Part A — before (or without) the server upgrade

Against the instance as it is now, or the devserver
(`cargo run -p flaxative -- --devserver activity_unsupported`). The settings say "This server
does not support game activity" until the upgrade; everything else below works the same.

#### KDE Plasma 6, Wayland

Probe (from a checkout; prints only what the feature would use, exits 4 under
`FLUXER_GAMES_FORBID`):

```text
cargo run -p flaxative-platform --example game_probe -- --why        # with a native Steam game running
cargo run -p flaxative-platform --example game_probe -- --why        # with a Proton game running
cargo run -p flaxative-platform --example game_probe -- --watch      # start and quit a game; Ctrl+C
cargo run -p flaxative-platform --example game_probe -- --fixture /tmp/game-fixture-native
cargo run -p flaxative-platform --example game_probe -- --fixture /tmp/game-fixture-proton
```

What it should print: per game the manifest's name, `steam`, how many processes and since
when; with `--why` the matched variable (`SteamAppId`, or `reaper AppId=` when `environ` was
unreadable) and counts of what was skipped ("N processes: n matched, n ignored by the list,
n without a mark"), never the name of a process that did not match; `--watch` prints an appear
and a disappear line within 15 s of each. Read the fixture tree before attaching it to #872
(only allow-listed variables, `~` for the home folder).

- [ ] **(§2.1)** After the update the section is off; with it off, the client's log
      (`FLUXER_LOG=debug`) shows no scan while a game runs.
- [ ] **(§2.2, local half)** A native Steam game shows under your name in your user area
      within about 5 s, with its library name and a running time.
- [ ] **(§2.2, local half)** The same for a Proton game.
- [ ] Flatpak Steam (if you have it): a game is detected (or tell which line `--why` matched).
- [ ] The same game inside a nested gamescope session.
- [ ] Steam alone, its web helpers and a non-Steam shortcut show nothing; the shortcut is
      offered in "Add a game".
- [ ] **(§2.5)** "Don't show <game>" from your own activity line hides it for good and at
      once (the line says "Only you can see this"; it stays hidden after a restart).
- [ ] **(§2.5)** "Add a game": a program that was not detected (a Lutris or Heroic game if
      you have one), added under a name you choose, shows under that name.
- [ ] **(§2.6)** In a voice channel with the game running: "Stream <game>" opens the KDE
      dialog in one click; once you pick the game there it streams with the game's sound
      only. What does a Proton game's audio match do (its stream's
      `application.process.binary`)? ______
- [ ] A Flatpak game's sound (matched by `pipewire.sec.pid`), if you have one.
- [ ] **(§2.7)** The overlay set to "Only while a game is running" appears when the game starts
      (Flaxative's window not focused) and goes when it ends.
- [ ] CPU use of the client while a game runs and nothing changes: near zero. ______ %
- [ ] **(§2.9)** Against the instance before the upgrade: detection, the own line, quick share
      and the overlay rule work; the section says "This server does not support game
      activity"; the own line says so too; `--record` (or the debug build's log) shows no
      `activities` key in any frame.

#### Windows 10/11

Nothing of the Windows back end has ever run. Probe:

```text
cargo run -p flaxative-platform --example game_probe -- --why        # with a Steam game running
cargo run -p flaxative-platform --example game_probe -- --watch      # start and quit the game; Ctrl+C
cargo run -p flaxative-platform --example game_probe -- --fixture %TEMP%\game-fixture-windows
```

What it should print: `RunningAppID` = the game's app id while it runs and 0 after; or, if
the registry values never change, the processes under `steam.exe` that the ancestry rule
would group.

- [ ] Registry: `HKCU\Software\Valve\Steam\RunningAppID` holds the app id (DWORD) while the
      game runs; `Apps\<id>\Running` becomes 1; both return to 0 after. ______
- [ ] **(§2.2, local half)** A Steam game shows in your user area within about 5 s (one scan),
      named from its manifest, and goes within about 10 s after quitting.
- [ ] With the registry values absent (or never changing), the game is still found through the
      parent chain, provided its window is visible.
- [ ] An added game (by `.exe` name) is detected; "Add a game" lists window-owning programs but
      not Steam, its helpers or Explorer.
- [ ] **(§2.6)** "Stream <game>" in one click, with the game's sound, for a windowed, a
      borderless and an exclusive-fullscreen game. Exclusive fullscreen: picture? ______
- [ ] **(§2.7)** The overlay's "Only while a game is running".
- [ ] One game with an anti-cheat you already play (you decide which, and whether), with
      detection on: no complaint (the limited-query handle is opened only in the fallback).
- [ ] CPU stays near zero while a game runs and nothing changes.

#### X11 session (KDE on X11)

- [ ] **(§2.2, local half)** A native and a Proton Steam game are detected as on Wayland.
- [ ] **(§2.6)** "Stream <game>" picks the game's window without the picker, for a native
      game, a Proton game and (if you have one) a Flatpak game; the sound is the game's only.
- [ ] **(§2.7)** The overlay's "Only while a game is running".

### Part B — after the deploy

Spec §15.2: (1) the server branch is merged in the fork (done: `a654f1286`); (2) images are
built from the fork's main; (3) you deploy — the gateway restarts, every client reconnects by
itself, a call may drop; (4) a Flaxative nightly with the feature is installed (a restart; the
client reads the capability at start); (5) this part.

To see that the instance advertises the capability:

```text
curl -s https://fluxer.forked.io/api/.well-known/fluxer | jq .features.presence_activities   # true
```

and in Flaxative, Settings → Privacy & safety → Game activity no longer says "This server does
not support game activity" (restart the client once after the deploy).

You need a second account ("B") on another machine (or a second Flaxative profile) in the same
community and a friend of yours, and the web client.

- [ ] **(§2.2)** Start a Steam game: within about 5 s B sees "Playing <game>" in each place:

| Place (spec §9.1) | Game only | With your custom status |
|---|---|---|
| Member list row (#1413) | [ ] the game's name on its own line, under it the green controller icon and a clock counting up each second (`m:ss`, `h:mm:ss`) | [ ] your custom status keeps its line under your name; the game and the clock under it |
| DM list row (1:1) | [ ] controller icon + "Playing <game>" | [ ] your custom status keeps the line; the icon at the row's end, tooltip "Playing <game>" |
| Friends list row | [ ] | [ ] |
| Profile popout | [ ] the "Playing" card with a running time | [ ] both: custom status and card |
| Profile modal | [ ] | [ ] |
| Voice channel rows | [ ] the game's name under yours | [ ] the same |
| Call tiles (large enough) | [ ] | [ ] |

- [ ] **(§2.3)** B's counter agrees with yours within a few seconds. Difference: ______ s
- [ ] **(§2.3)** Quit the game: it disappears everywhere within about 10 s. Time: ______ s
- [ ] **(§2.4)** A custom status you set by hand and the game are both shown; after the game
      the custom status is untouched.
- [ ] **(§2.4)** Invisible: B sees no activity anywhere; online again: it comes back.
- [ ] **(§2.4)** The web client open on the same account (another device): the activity stays.
- [ ] B in the web client: nothing about the game, and nothing broken.
- [ ] "Stop showing games" and "Don't show <game>": B sees it go at once.
- [ ] **(§2.8)** Kill the client (not quit) while a game runs: B's "Playing …" goes once the
      server has dropped the session. Time: ______ s
- [ ] Windows: your activity seen from the Linux machine.

| Measure | Value | Date |
|---|---|---|
| Appear (game start → B sees it) | | |
| Disappear (game quit → B sees it go) | | |
| After a kill (kill → B sees it go) | | |
| Counter difference, B against you | | |

### Manual checks collected from the task PRs

- **Linux back end (#1137):** a native and a Proton game within one scan (5 s) and gone within one
  after quitting (10 s, #1549); Steam alone, its web helpers and a non-Steam shortcut not shown (the
  shortcut offered in "Add a game"); Flatpak Steam: is a game's `environ` readable from the
  host, and if not does the `reaper` line name it; `game_probe --fixture` replaces the
  guessed trees. *(In Part A, KDE.)*
- **Windows back end (#1138):** the registry values; appear within 5 s and disappear within 10 s,
  named from the manifest; the ancestry fallback; added games and "Add a game"'s list; an
  anti-cheat game and the limited-query handle; CPU near zero. *(In Part A, Windows.)*
- **Quick share (#1142):** a Proton game's stream `application.process.binary`; a Flatpak
  game's sound through `pipewire.sec.pid`; Windows process loopback of the game's tree from
  the matched window. *(In Part A.)*
- **X11 window process ids (#1133):** in an X11 session, a native Steam game and a Flatpak game
  — "Stream <game>" picks the game's window without the picker. *(In Part A, X11.)*

### Answers still owed from the spikes

- **Task 2 (#1109, *spikes §2*):** the probe runs on KDE (native, Proton) and Windows, and
  their fixture trees attached to #872: which variables a Steam game carries, whether Steam's
  helpers carry them, what a non-Steam shortcut carries, the `reaper` line, Flatpak `environ`,
  Windows' registry values and process tree. Until then `fixtures/games/` stays guessed.
- **Task 3 (#1110, *spikes §3.5*):** a Flatpak Steam game and a Proton game streamed with
  quick share on X11 (does the picture start without the picker, is the sound the game's
  only); an exclusive-fullscreen game on Windows. libwebrtc restore tokens stay "later"
  (#1145).

## Community testers (GNOME, Sway/Hyprland, Steam Deck, Lutris/Heroic)

Not Charles's unless he has the machine; the feature list says "not checked" for them.

- **GNOME (Wayland):** detection and the own line as on KDE; "Stream <game>" opens GNOME's
  dialog; the overlay is not available on GNOME (its rule does not apply). Report: detected
  or not, the name shown, the dialog, the sound.
- **Sway / Hyprland:** detection; "Stream <game>" through the wlroots portal (which dialog,
  and whether the sound is the game's); the overlay's "Only while a game is running".
- **Steam Deck (desktop mode):** detection of a Steam game; Game Mode (gamescope session) is
  not a tested target (#1148, and the overlay's #1058).
- **Lutris / Heroic:** these launchers are not detected (#1144); add the game by hand and
  report whether it is then detected under the typed name.

What to report, in an issue or the forum: the desktop and its version, Steam native or
Flatpak, what the own line showed and how fast, and `game_probe --why`'s summary line (counts
only) if you run it. Never attach a process list.

## Known gaps (spec §17, and found since)

- **Nothing was observed on a machine.** Every platform fact is from documentation or
  third-party code; the game fixtures are guessed until the probe runs (Part A).
- **Windows Steam registry values** (`RunningAppID`, `Apps\<id>\Running`): no source found;
  from memory only. The parent-chain fallback is built in.
- **Linux unknowns:** `SteamGameId`; what non-Steam shortcuts carry; whether Steam's helpers
  carry a `SteamAppId`; the shape of a Proton process in `/proc`; Flatpak `environ` from the
  host; the Flatpak and Snap library paths.
- **Nothing is shown to anyone until the deploy**, and nothing to web, Electron and Android
  users after it (#1150). On other Fluxer instances the feature is local only.
- **Clocks:** the time others see is their clock minus the player's `started_at`; a clock more
  than a day fast may get a game refused without any sign (W4).
- **A refused name is invisible to the sender** (moderation): the own line says "shown".
- **The capability is known only at start** (the discovery flag): restart after the deploy.
- **Quick share:** exclusive fullscreen on Windows; the process id PipeWire reports for a
  game in a container or Flatpak; XRes under XWayland; restore tokens (#1145).
- **Anti-cheat** and the limited-query handle: believed harmless, unknowable in advance.
- **Found by this task:** a paced show can be the sixth op 3 within 20 s and is then dropped
  silently by the gateway (the store paced activity frames only, not all op 3s): #1154. A
  clear sent as the sixth was lost the same way (CI run 541, `game_icons_acceptance`), so
  others kept seeing a hidden game. Fixed by #1154: the store counts all its op 3s against
  the gateway's budget (5 per 20 s per connection), holds a frame that does not fit and
  sends the latest when the window frees, and keeps the last slot for removals. The run's
  `room_for` waits stay, now on the store's own count: its steps assert that a frame goes at
  once, which a frame waiting for the window would not; nothing is lost without them.
- **Deviations of the automated run from the plan's wording:** the first Identify carries no
  presence at all (it goes before the settings load, as before game activity), not `[]`;
  "an hour passes" is an hour of the games clock (360 scans), the store's own clock being the
  system's; a shutdown sends no last clearing frame — the server drops the session's game
  with the session, which the test checks on what the devserver publishes; the profile
  card's time is checked to be present and the counter's movement on the own line, since the
  fixtures' start times may lie ahead of the test machine's clock.

## Open questions and follow-ups

- #1150 (question): should the web client draw `activities`? (server fork)
- #1154 (bug): the paced show and the op 3 budget.
- #1144 (follow-up): other launchers (Epic, GOG, Battle.net; Lutris, Heroic, umu; GameMode).
- #1145 (follow-up): "Stream my screen without asking" on Wayland (portal restore token).
- #1146 (follow-up, done): the running game in the local status API (`VoiceStatusPayload::game`, protocol version still 1).
- #1147 (follow-up): game art next to the activity.
- #1148 (follow-up): Steam Deck Game Mode as a tested target.
- #1058 (follow-up): the overlay in a gamescope session / Steam Deck Game Mode.
