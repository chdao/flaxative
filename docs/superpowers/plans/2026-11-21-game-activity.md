# Fluxer Native Game Activity and Quick Share Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** When a Flaxative user runs a game, the client notices it from process facts alone, shows "Playing <game>" with a live time to the other Flaxative users of the instance — through the `activities` field of presence that the owner's server fork gains (his decision of 2026-11-21: the server first) — and offers "Stream <game>" while the user is in voice; with a settings section (Privacy & safety → Game activity, off by default), a per-game hide list, games added by hand, and the overlay's "Only while a game is running" (#872). Windows 10/11 and Linux. Sub-project 12 of the program. The server change itself, the web client, a fallback carrier for servers without the field, other launchers than Steam, game art and focus-based rules are out (spec §5.3, §15, §16).

**Architecture:** `fluxer-proto` gains `Activity`, `activities` in `Presence` and `PresenceUpdate`, and the capability flag. `fluxer-core` gains `games` (`settings`, `tracker`, `rules`, ports) with `UserAction::Games`, `CoreEvent::Games`, `Effect::Games`, `ShortcutAction::QuickShareGame`, a `TrayAction` and `ShowWhen::GameRunning`; `presence` stores other users' activities and `frame` carries the own one; `session` holds the capability; `voice::stream::golive` gains the quick share. `fluxer-platform` gains `games` (trait `GameDetector`, pure readers, back ends `linux`, `windows`, `fake`). `fluxer-ui` gains the activity lines and cards, the settings section and the stream button. `apps/fluxer` gains `games_rt.rs` (one thread). `fluxer-devserver` accepts and publishes `activities` per session and advertises the flag, switchable per scenario.

**Tech Stack:** as before. No new package in `Cargo.lock`. `windows` features already in the workspace (`Win32_System_Registry`, `Win32_System_Diagnostics_ToolHelp`, `Win32_System_Threading`); `x11rb` gains the feature `res` in `fluxer-capture` (Task 15). The Steam KeyValues reader is written here, not a crate. Any other new crate: the task stops and asks.

**Spec:** `docs/superpowers/specs/2026-11-21-fluxer-native-game-activity-design.md` (cited as *spec §n*, its inventory as *row n*, its list of wire details as *W1–W10*). **There is no original to copy**: the fork has no game activity. The server branch `feature/presence-activities` (clone at `~/src/fluxer-activities`) is read by Tasks 1 and 19 and **never modified**; `~/src/fluxer-soundboard` likewise; `~/src/fluxer` is not used. Spike results go to `docs/superpowers/research/2026-11-21-activity-spikes.md` (*spikes §n*), one section per spike task.

## What waits for the server, and what does not

The server branch is being written while this plan starts. **Nothing but Tasks 1 and 19 reads it, and no task needs it merged, built or deployed**: the carrier is developed and tested against the devserver, which Task 10 teaches the same field.

| | Needs the server branch to exist | Needs it merged by the owner | Needs his instance upgraded |
|---|---|---|---|
| Task 1 (wire format, fixtures) | reads it if it is there; otherwise writes the fixtures from spec §5.1 marked `GUESSED` and goes on | no | no |
| Tasks 2–18, automated parts | no | no | no |
| Task 19 (wire re-check) | yes | **yes** (it compares against what was merged) | no |
| Task 18's checklist, items marked **[server]** (spec §2 items 2–4 and 8 as seen by a second account; spec §14.2) | — | — | **yes** — run by Charles after his deploy (spec §15.2) |
| Closing #872 | — | — | yes: after Charles's checklist |

So waves 1–6 and Task 17 can all be built and merged before the server is. If the owner has not merged the server branch when wave 7 is reached, Task 19 waits and Task 18 waits with it; nothing else does.

## Global Constraints

- Everything in the earlier plans' Global Constraints still applies (toolchain, crate rules of `CLAUDE.md`, attribution lines, no tokens, server data never panics the client, `fluxer-core` has no I/O and no clock, `fluxer-ui` has no I/O path but the sanctioned ones — this plan adds none).
- **No agent and no CI job ever lists Charles's processes, windows, registry or Steam folders, and no agent runs the client.** Concretely: never run `game_probe`; never call `system_games` without `FLUXER_GAMES_FORBID=1`; never read `/proc/<pid>/environ` or `cmdline` of any process but the test's own, never `ps`, `pgrep`, `tasklist`, `wmctrl`, `xprop`, `qdbus org.kde.KWin` or the like to "check"; never open `~/.local/share/Steam`, `~/.steam` or `~/.var/app/com.valvesoftware.Steam`. Every `cargo` command an agent runs outside `cargo xtask ci` has `FLUXER_GAMES_FORBID=1`, `FLUXER_OVERLAY_FORBID=1`, `FLUXER_CAMERA_FORBID=1` and `FLUXER_NO_DESKTOP_NOTIFICATIONS=1` set and runs under `dbus-run-session`. Tests read **fixture trees only**; the Linux back end takes its root path as an argument and no test passes `/proc`.
- **Never contact the live server, and never write in a server tree.** The carrier is tested against the devserver; what the real gateway does is established from the server branch's source, tests and documentation (Tasks 1 and 19), read only: no commit, no branch, no file, no build and no test run in `~/src/fluxer-activities` or `~/src/fluxer-soundboard`. The branch may be mid-work: what is committed (`git show`, `git log`) is the format; uncommitted files may be read (with `GIT_OPTIONAL_LOCKS=0`, so that not even the index is touched) but are reported as "in progress", never as confirmed.
- **The hard rule (spec §12).** Detection reads lists and never touches a process: no hook, no injection, no memory read, no handle beyond `PROCESS_QUERY_LIMITED_INFORMATION` in the one function of Task 9, no `ptrace`, no `/proc/<pid>/mem` or `maps`, no elevation. A task that finds it "needs" more stops and asks. Reviewers grep each PR for `PROCESS_VM`, `PROCESS_ALL_ACCESS`, `PROCESS_QUERY_INFORMATION\b`, `ReadProcessMemory`, `WriteProcessMemory`, `CreateRemoteThread`, `SetWindowsHookEx`, `SetWinEventHook`, `TH32CS_SNAPMODULE`, `ptrace`, `process_vm_`, `/mem`, `/maps`, `LD_PRELOAD`.
- **No game, executable, path, process id, app id or environment value in any log, at any level** (spec §9.4), nor in `Debug` output of the games types; fixtures and goldens use made-up games ("Example Quest", app id 4242420). Only `game_probe` prints names, to its own stdout.
- **Only the display name and the start time leave the machine**, in the `activities` entry of Identify's presence and of gateway op 3 (spec §9.4). No task may put the game into `custom_status` or into `PATCH /users/@me/settings`: the custom-status carrier of the spec's Appendix A is **not built**, not even behind a switch.
- **A server without the capability gets nothing**: no `activities` key at all, so that the frame is byte for byte today's (spec §5.3). The existing presence tests and gateway fixtures must pass untouched.
- **No work while nothing changes**: nothing scans while detection is off; a scan with no new process reads no file but the directory; no timer but the 15-second scan and the one-shot of the pacing rule (spec §5.2) — there is no keep-alive.
- Integration branch is `activity` (cut from `origin/textchat`). Task branches `activity-N-<slug>`, worktrees `~/src/fluxer-native-wt/act-N`, review worktrees `~/src/fluxer-native-wt/act-review-N`, target dir `~/src/fluxer-native-target/<worktree basename>` (deleted when the task is merged). PRs target `activity`; only Charles (or the orchestrator acting for him) merges. Never `git stash`; never merge your own branch.
- Issues: label `task`, milestone `Game activity`, title `Activity N: <name>`. Commits `Refs #<issue>`, PR title `Activity N: <name> (#<issue>)`, body `Closes #<issue>`.
- **Gate commands are slow.** `FLUXER_SCREENSHOT_TESTS=1 cargo xtask ci` takes 10–25 minutes. Run it detached and poll its log; never start a second gate in the same worktree. During development run the crate's own tests. `CARGO_BUILD_JOBS=4` for every cargo call; no stress loops.
- **At most three tasks are built at once** (the waves below). A wave starts when the previous wave is merged and the gate is green on `activity`.
- **Append-only registries** (add at the end; never reorder, rename or reshape): `ShortcutAction::ALL`, `TrayAction::ALL`, `UserAction`, `CoreEvent`, `Effect`, `ShowWhen`, `HiddenBecause`, the `stored()` key lists of the settings, `SettingsTab` sections, the games `Unavailable` reasons, `Source`. Registration files take short additions only and conflicts in them are resolved by keeping both sides: `crates/*/src/lib.rs`, `crates/*/README.md`, `crates/*/Cargo.toml`, `Cargo.toml`, `crates/fluxer-platform/src/games/mod.rs`, `crates/fluxer-ui/tests/screenshots.rs`, `apps/fluxer/src/{lib.rs,runtime.rs}` (one routing arm, one builder method), `apps/fluxer/src/config.rs` (one option), `xtask/src/main.rs` (one env line), `docs/parity/*`.
- **File ownership.** Two tasks of the same wave never modify the same file except the registration files above. A conflict anywhere else: stop and ask the orchestrator.
- **One crate per task**, as `CLAUDE.md`; the tasks that must touch two say so and why (2, 7).
- **Windows code cannot be run by agents.** It must compile and pass clippy on the Windows runner; `unsafe` blocks carry a `SAFETY:` comment; every handle (process, snapshot, registry key, event) is released on every path through RAII wrappers; the PR lists what Charles must check, and Task 18 collects those lists.
- **Fixtures start as guesses.** Until Charles's `game_probe --fixture` output is in the tree, every game fixture made from documentation has a `GUESSED` file beside it saying which source it was made from; the task that receives his output replaces the tree and removes the file. The same holds for the gateway fixtures of the `activities` field until they are recorded from the server branch (Tasks 1 and 19). A feature-list cell backed only by a guessed fixture says so.
- **Strings are new** (no original text exists). A task records the strings it added in its PR; Task 17 collects them.
- Before using a crate or an OS API, read it at the pinned version (docs.rs, `~/.cargo/registry/src/index.crates.io-*/`, the platform's documentation — not memory). If it cannot do what a step needs, stop and open a `question` issue.
- Local gate before pushing: `FLUXER_SCREENSHOT_TESTS=1 cargo xtask ci` (detached, as above).

## Review Focus

1. The hard rule: nothing touches another process; the one `OpenProcess` has limited-query access as a tested constant (every task; the grep; Tasks 9, 18).
2. Nothing but the display name and the start time leaves the machine, and nothing is named in a log — the own frame and other users' presences alike (Tasks 4, 6, 11; the log assertions of Tasks 11 and 18).
3. Off means off: no scan, no thread, no candidates list while "Detect the games I run" is off; `FLUXER_GAMES_FORBID` is honoured before any read and `cargo xtask ci` sets it (Tasks 7, 11).
4. The custom status and the account's settings are never written by this feature; without the capability the frame has no `activities` key and equals today's (Tasks 4, 6, 10).
5. Never while invisible; never for a hidden game; a frame that removes the activity is never delayed (Task 6, row by row).
6. Command budget: frames that show or change an activity at least 15 s apart; no frame while nothing changes (Task 6).
7. Reading is lenient: no shape of `activities` from a server panics or fails a presence; unknown types and members are skipped (Tasks 4, 6).
8. Quick share never starts by itself, never changes the stored stream settings, and falls back to the picker instead of guessing a window (Tasks 14, 16).
9. Registries are append-only and every `ALL` array keeps its exhaustiveness test (Task 5).
10. What the settings say is true: the unavailable reasons, "this server does not support game activity", the Wayland dialog note, "people on the web app don't see it yet" (Tasks 13, 16).
11. The one-line rule of spec §9.1: a custom status keeps the line in other people's rows; no golden image without an activity changes (Task 12).

## Dependency graph and waves

```text
Task  ← depends on (direct)            Task  ← depends on (direct)
1     ← —                              11    ← 6, 7
2     ← —                              12    ← 6
3     ← —                              13    ← 6
4     ← 1                              14    ← 3, 6
5     ← —                              15    ← 3
6     ← 4, 5                           16    ← 12, 14
7     ← 2                              17    ← 8, 9, 11, 13, 15, 16
8     ← 7                              18    ← 10, 17, 19
9     ← 7                              19    ← 4, 6, 10; the server branch merged
10    ← 1
```

The graph has no cycle: every task's dependencies are in earlier waves of the table below. 19 tasks, 3 of them spikes and one a re-check.

| Wave | Tasks | What lands | Server branch |
|---|---|---|---|
| 1 | 1, 2, 5 | the wire format confirmed or guessed, with fixtures; the probe and the game fixture format; the core ports | Task 1 reads it if present |
| 2 | 3, 4, 7 | spike: from a game to its window and its sound. The proto types. The detector trait, readers, fake and forbid switch | — |
| 3 | 6, 8, 10 | core rules, presence store and frame; the Linux back end; the devserver | — |
| 4 | 9, 11, 12 | the Windows back end; the runtime; the activity lines | — |
| 5 | 13, 14, 15 | the settings section; quick share in core; window process ids on X11 | — |
| 6 | 16 | the stream button, tray entry and shortcut in the UI | — |
| 7 | 17, 19 | feature list; the wire re-check | Task 19 needs it **merged** |
| 8 | 18 | acceptance | the checklist's **[server]** items need it **deployed** |

Task 19 may run earlier than wave 7, as soon as its dependencies are merged here and the owner has merged the server branch; it then counts toward that wave's limit of three.

**Spike decisions and fallbacks** (the orchestrator asks Charles when a spike fails; the plan continues as follows):

- Task 1 → the wire format of spec §5.1. The branch absent or without presence tests yet → fixtures from spec §5.1, marked `GUESSED`; Tasks 4, 6 and 10 build on them and Task 19 settles it. The branch present and **different** in a detail of W1–W10 → the note says so and Tasks 4, 6 and 10 follow the branch, not the spec; the spec's §5.1 and §5.5 are corrected in the same PR. `started_at` **still required** (W2; it was in the uncommitted work read on 2026-11-21) → "Show how long I've been playing" is dropped from Tasks 5, 6 and 13, and a game older than six days is sent with its start set to six days before sending; made optional → as spec §5.1. A refused entry keeps the old value (W3; so far it does) → Task 6 sends a clear before a different game; clears instead → one frame. **No capability flag in the branch** (W1; none so far) → the orchestrator asks the owner or the server work for one before Task 6 is merged; the client is not changed to guess. The flag in READY instead of discovery (W1) → Task 4's accessor and Task 6's storage move; nothing else. The branch **abandons** per-session storage or the field itself → **stop and ask**.
- Task 2 → the facts of spec §6.1 and §6.2. Charles's probe runs are **non-blocking**: until they are back, Tasks 8 and 9 are built on guessed fixtures. Linux `environ` not usable → the `reaper` command line is the first source, not the fallback. Windows registry values absent → the parent-chain rule is the first source and the 15-second snapshot runs whenever detection is on.
- Task 3 → what quick share may promise. X11 window → process id not reliable for container games → Task 15 fills the id only where the property and XRes agree, and quick share opens the picker for the rest. PipeWire process ids not matching for container games → the audio rule matches by binary name, then system audio. libwebrtc cannot take a restore token → the follow-up of spec §16 is "not planned" instead of "later".

Existing issues closed by this plan: **#872** (18, after Charles's checklist). **#871** is not touched. Task 17 comments on #705 that the overlay's "only over games" exists.

---

## Phase 0 — Spikes (time-boxed; nothing ships from a failed spike)

### Task 1: The wire format — confirm against the server branch and record fixtures

**Closes:** — **Depends on:** — **Time box:** one day. `fixtures/gateway/` and the research note; no crate source. **Server branch:** read if it exists; not required.

**Question:** does the server branch carry the activity exactly as spec §5.1 assumes, in each detail W1–W10 of spec §5.5?

**To establish, each with file and line at a named commit of `feature/presence-activities` in `~/src/fluxer-activities` (read only), or "branch not available" / "not written yet":**
1. **W1** the capability flag: its name, where it is published (discovery `features`, READY, both), and when it is true.
2. **W2** the member names and types in both directions; the format of `started_at`; whether it may be left out.
3. **W3** the name's limit and unit, its normalisation and moderation, and what a refused entry does to the session's stored value (kept or cleared) and whether anything is answered.
4. **W4** the bounds on `started_at` and what a value outside them does (refuse or clamp).
5. **W5** omitted / `[]` / `null`, in Identify's `presence` and in op 3; what more than one entry does.
6. **W6** every published object that carries the field (`PRESENCE_UPDATE`, bulk, READY, `GUILD_CREATE`, member-list rows), whether it is always present, and how several sessions of one user flatten.
7. **W7** hidden for invisible, offline and profile-restricted users; whether a user's own sessions receive it.
8. **W8** lifetime: across a resume; after a dead connection (how long); across a node drain.
9. **W9** the op 3 limit and what "dropped" means for the stored presence.
10. **W10** what the server keeps while the status is invisible.

**Files:**
- Create: *spikes §1* — a table "W1–W10 × assumed in spec §5.5 / confirmed at file:line of commit <sha> / differs: how / not available", then "what the devserver must imitate" for Task 10 and "what changes in Tasks 4, 6, 13" if anything differs; `fixtures/gateway/presence_update_activity.json`, `presence_update_activity_and_custom_status.json`, `presence_update_activity_unknown.json` (an unknown `type`, extra members, a second entry), `ready_presences_activities.json`, `member_list_update_activities.json`, `op3_presence_activity.json`, `op3_presence_no_activity.json`, `well_known_presence_activities.json` — **copied from the branch's tests or documentation where it has them**, otherwise written from spec §5.1; `fixtures/gateway/ACTIVITIES_GUESSED` listing every file that was not taken from the branch and why
- Modify: the spec's §5.1, §5.5 and status paragraph, when the branch differs from them or confirms them (the "not available" sentence goes when it is no longer true)

- [ ] **Step 0:** `git -C ~/src/fluxer-activities fetch` is **not** run (it writes there); read what is checked in: `git -C ~/src/fluxer-activities log --oneline -20 feature/presence-activities`, then `git show <sha>:<path>` for the gateway's presence modules, its tests, the schema package and `fluxer_docs`. If the directory does not exist, say so and go to Step 2 with guessed fixtures.
- [ ] **Step 1:** the table, the lists and the fixtures; fixtures use made-up games ("Example Quest") and made-up users.
- [ ] **Step 2:** commit `spike(docs): activity wire format and fixtures`; report the verdict per W-item, which fixtures are guessed, and every difference from spec §5.1.

**Must not:** contact the live instance; write, build, test or run anything in a server tree; report uncommitted work as confirmed; put a real game name in a fixture.

### Task 2: Spike — what a running game looks like: `game_probe` and the fixture format

**Closes:** — **Depends on:** — **Time box:** two days. `fluxer-platform` example and `fixtures/games/` (two places: the probe defines the fixture format the readers are tested on).

**Questions** (spec §17; each answered from documentation first, then by Charles's runs):
1. Linux: which variables a Steam game's processes carry (native, Proton), whether Steam's own helpers carry them, what a non-Steam shortcut carries, what the `reaper` line looks like, whether a Flatpak Steam game's `environ` is readable from the host, where the library folders are.
2. The `libraryfolders.vdf` and `appmanifest_*.acf` shapes.
3. Windows: whether `HKCU\Software\Valve\Steam\RunningAppID` and `Apps\<appid>\Running` exist and change when a game starts and stops; what the process tree under `steam.exe` looks like.

**Files:**
- Create: `crates/fluxer-platform/examples/game_probe.rs` (spec §14.1: default, `--why`, `--watch`, `--fixture <dir>`; exits 4 under `FLUXER_GAMES_FORBID`; self-contained — it does not use the back ends, which do not exist yet), `fixtures/games/README.md` (the fixture tree's layout and the allow-list of spec §14.1), `fixtures/games/linux/{native,proton,flatpak,shortcut,no_environ,steam_only}/…` and `fixtures/games/windows/{registry,ancestry,steam_only}.json` made from documentation, each with a `GUESSED` file, *spikes §2*
- Modify: `crates/fluxer-platform/README.md` (the probe)

**Interfaces:**
- Produces: the fixture format Tasks 7–9 read; *spikes §2* with a table "question × documented / guessed / answered by Charles on <date>"; an issue comment on #872 for Charles with the exact commands for KDE (one native and one Proton game) and Windows (one Steam game), what the output means, and how to attach the fixture.

- [ ] **Step 0:** read the documents listed in spec §20 again for the facts used; try Valve's compat-tool interface document and developer wiki once more.
- [ ] **Step 1:** tests of the probe's pure parts on its own fixtures: `fixture_writer_keeps_only_allowed_variables`, `fixture_writer_replaces_home`, `unmatched_processes_are_counted_not_named`, `forbidden_exits_before_reading`.
- [ ] **Step 2:** commit `spike(platform): game probe and fixtures`; post the comment; report.

**Must not:** run the probe (not even "just once to see"); print or write anything about a process that did not match; write a fixture outside the directory given.

### Task 3: Spike — from a game to its window and its sound

**Closes:** — **Depends on:** — **Time box:** two days. `fluxer-capture` tests and the research note only.

**Questions:**
1. X11: for a window of an ordinary client and of a client in another pid namespace, what `_NET_WM_PID` and the XRes extension's client ids give — tried in a private `Xvfb` (`tools/overlay-private-display.sh xvfb`) with a test client started by the test itself, once directly and once under `unshare --pid --fork` or `bwrap --unshare-pid` if available.
2. PipeWire: which process id a stream's node carries (`application.process.id`) for a client in another pid namespace — from PipeWire's source or documentation; not run against the session's PipeWire.
3. libwebrtc at the pinned version: whether its portal screen-cast client accepts a `restore_token` and a `persist_mode` and returns the new token (file and line in the vendored source).
4. Windows, from documentation and the existing code only: what `desktop/win.rs`'s window list gives for a fullscreen game; from which Windows build process-loopback capture exists.

**Decision rule:** in the plan header. Every answer is "observed in a private display", "from source at file:line" or "not answered".

**Files:**
- Create: `crates/fluxer-capture/tests/window_pid_spike.rs` (opt-in, `FLUXER_OVERLAY_TESTS=1`-style guard: runs only inside a display the same command started), *spikes §3*

- [ ] **Step 0–1:** the runs and the note.
- [ ] **Step 2:** commit `spike(capture): game to window and sound`; report.

**Must not:** query the session's own X server, compositor or PipeWire; install packages.

---

## Phase 1 — Interfaces and the protocol

### Task 4: `fluxer-proto` activities in presence, and the capability flag

**Closes:** — **Depends on:** 1 **Server branch:** not needed (Task 1's fixtures, guessed or recorded)

**Files:**
- Create: `crates/fluxer-proto/src/models/activity.rs`
- Modify: `crates/fluxer-proto/src/models/{mod.rs,presence.rs,instance.rs}`, `crates/fluxer-proto/src/gateway/identify.rs` (`PresenceUpdate`), `crates/fluxer-proto/src/lib.rs` (registration), README
- Test: `crates/fluxer-proto/tests/activities.rs`

**Interfaces:**
- Produces: `Activity { kind: ActivityKind, name: String, started_at: Option<Timestamp> }`; `ActivityKind::Playing` (wire `type: 0`, the only kind); `ACTIVITY_NAME_LIMIT = 128` (characters); `ACTIVITY_MAX_AGE` (six days: beyond it the client sends no time, spec §5.1). `Activity::from_json(&Value) -> Option<Self>` and `activities_from_json(&Value) -> Vec<Activity>`: the lenient readers of spec §5.1, written like `CustomStatus::from_json` — anything that is not an array is empty; an entry that is not an object, has no non-empty trimmed `name`, or a `type` other than 0 is skipped; extra members ignored; the name cut to the limit; an unreadable `started_at` is `None`; never fail, never panic. `Activity::playing(name, started_at)` trims and ellipsises the name to the limit and truncates the time to whole seconds. `Serialize` writes `type`, `name`, and `started_at` — an integer of Unix milliseconds (W2) — only when some; the reader takes an integer as milliseconds and tries a string as ISO 8601. `Debug` of `Activity` prints `Activity(<kind>)` and no name.
- `Presence.activities: Vec<Activity>` — `#[serde(default)]`, read through `activities_from_json`, left off when empty on writing. A presence whose `activities` is malformed still parses, with none.
- `PresenceUpdate.activities: Option<Vec<Activity>>` — `None` writes **no key** (`skip_serializing_if`), `Some(vec![])` writes `[]`; read leniently (`null` and `[]` both `Some(vec![])`, absent `None`). Every existing construction site gets `activities: None`, so every existing fixture still matches byte for byte.
- `WellKnown::presence_activities(&self) -> bool` — `features.presence_activities == true` (the name and place Task 1 found; if the flag is in READY, the accessor goes on the READY type instead and this task says so in its report for Task 6).

- [ ] **Step 1: failing tests**: each fixture of Task 1 decodes to what it shows; `missing_key_is_empty`, `null_is_empty`, `not_an_array_is_empty`, `entry_not_an_object_is_skipped`, `nameless_entry_is_skipped`, `blank_name_is_skipped`, `unknown_type_is_skipped`, `extra_members_are_ignored`, `bad_started_at_reads_as_no_time`, `started_at_reads_milliseconds_and_iso`, `started_at_is_written_as_integer_milliseconds`, `long_name_is_cut`, `first_valid_entry_wins`, `malformed_activities_do_not_fail_the_presence`; `update_none_writes_no_key`, `update_empty_writes_empty_array`, `update_entry_without_time_writes_no_started_at`, `update_round_trips`, `existing_op3_fixtures_unchanged`; `playing_trims_and_ellipsises`, `playing_truncates_to_seconds`; the flag true / false / absent / not a boolean; `debug_prints_no_name`; properties `from_json_never_panics` and `presence_with_any_activities_value_parses`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(proto): activities in presence`.

**Must not:** add `deny_unknown_fields` anywhere; make `Presence` fail on a bad `activities`; write `"activities": null`; add an encoder of the game into `CustomStatus`; depend on a clock.

### Task 5: `fluxer-core` games ports: settings, actions, events, the shortcut, the tray entry, `GameRunning`

**Closes:** — **Depends on:** — **Server branch:** not needed

**Files:**
- Create: `crates/fluxer-core/src/games/{mod.rs,settings.rs,ports.rs}`
- Modify: `crates/fluxer-core/src/{lib.rs,app.rs,event.rs,effect.rs,persist.rs,settings_tabs.rs}`, `crates/fluxer-core/src/shell/{ports.rs,keybinds.rs}` (the appended `QuickShareGame`, id `stream_game`, label "Stream the game I'm playing", press, global-capable, no default; the appended `TrayAction::StreamGame`), `crates/fluxer-core/src/overlay/settings.rs` (`ShowWhen::GameRunning => "game_running"`, appended; `stored_enum!` count 3), README
- Test: `crates/fluxer-core/tests/games_settings.rs`

**Interfaces:**
- Produces: `GamesSettings { detect: false, share: true, show_elapsed: true, hidden: Vec<GameKey>, added: Vec<AddedGame>, quick_share: true, quick_share_profile: Gaming, notice_seen: false }` in `LocalSettings::games` (`[games]`, read value by value; an old file loads the defaults); `GameKey::{Steam(u32), Exe(String)}` with its stored text form; `Source::{Steam, Added}`; `SeenGame { key, name, source, pids, started_ms: Option<u64> }` (its `Debug` prints no name); `GamesAvailability::{Ready, Unavailable(Reason)}`; `UserAction::Games(GamesAction::{Set(GamesSettingChange), Hide(GameKey), Unhide(GameKey), Add(AddedGame), Remove(GameKey), OpenAddDialog, DismissNotice})`, `UserAction::QuickShareGame`; `CoreEvent::Games(GamesEvent::{Scan { at_ms, games }, Availability(..), Candidates(Vec<Candidate>)})`; `Effect::Games(GamesCommand::{Watch(bool), SetAdded(Vec<AddedGame>), ListCandidates})`; state `app.games { availability, running: Vec<Running>, session_seen, candidates }` (the reducer stores scans as given; the rules come in Task 6); the section `section!("game-activity", "Game activity", 12)`.
- `visibility::wanted` treats `GameRunning` as `Unfocused` in this task (Task 6 gives it its row), so nothing is half-wired. The workspace must still compile: `fluxer-ui`'s `when_label` in `screens/settings/voice_video/overlay.rs` gets its one new match arm here (a second crate, one line, said here), but the choice is not offered in the list until Task 13.

- [ ] **Step 1: failing tests**: settings round trip value by value, an old file, unknown values; `GameKey` text form round trip and never-panics property; `Debug` of `SeenGame` and `Candidate` contains no name; the exhaustiveness tests of `ShortcutAction::ALL`, `TrayAction::ALL` and the `ShowWhen` stored enum; `Watch(true)` is emitted when `detect` turns on and `Watch(false)` when it turns off; nothing is emitted at start while it is off.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): games ports`.

**Must not:** reorder a registry; give the shortcut a default key; store a history of games; add a setting that chooses between the custom status and the game (there is none: spec §5).

### Task 7: `fluxer-platform` games: the trait, the readers, the fake, the forbid switch

**Closes:** — **Depends on:** 2. Touches `xtask/src/main.rs` by one line (the env switch) — said here because it is a second crate.

**Files:**
- Create: `crates/fluxer-platform/src/games/{mod.rs,fake.rs,ignore.rs}`, `games/steam/{vdf.rs,libraries.rs,manifest.rs}`, `games/proc/{environ.rs,cmdline.rs,starttime.rs}`, `games/ancestry.rs`
- Modify: `crates/fluxer-platform/src/lib.rs`, README, `xtask/src/main.rs` (`GAMES_FORBID_ENV` set to `"1"` in `cargo_command()`, with its test)
- Test: `crates/fluxer-platform/tests/games_readers.rs`

**Interfaces:**
- Produces: `trait GameDetector` (spec §13), the platform's own plain types (`SeenGame`, `Candidate`, `AddedExe`, `GamesCapabilities`, `Unavailable::{Forbidden, Off, Sandboxed, NoProc, Unsupported}`, `GamesError`), `system_games(&GamesOptions) -> Result<Box<dyn GameDetector>, Unavailable>` returning `Unsupported` until Tasks 8 and 9; `FORBID_ENV = "FLUXER_GAMES_FORBID"`, `forbidden()` as the overlay's; `FakeGames` + `FakeGamesControl` behind the feature `fake`.
- Pure readers over the fixtures of Task 2: `vdf::parse(&str) -> Result<Node, VdfError>` (quoted keys and values, nesting, escapes, comments; depth and size bounded); `libraries::folders(steam_root, read_file)`; `manifest::name(app_id, folders, read_file) -> Option<String>`; `environ::steam_app_id(&[u8]) -> Option<u32>` (the variables of spec §6.2, zero rejected); `cmdline::reaper_app_id`, `cmdline::exe_name` (either separator, lower-cased); `starttime`; `ignore::is_ignored(exe)`; `ancestry::descends_from(table, pid, name)` (cycles and missing parents bounded).

- [ ] **Step 1: failing tests**: every fixture case of Task 2 through the readers; property tests `vdf_never_panics`, `environ_never_panics`, `ancestry_terminates_on_cycles`; `forbidden_returns_before_any_read` (a reader that would record an open); the fake's contract; `xtask` sets the switch.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(platform): games detector trait and readers`.

**Must not:** read anything outside a path given by the caller; log a parsed value; add a crate for VDF.

---

## Phase 2 — Rules, back ends, devserver

### Task 6: `fluxer-core` rules: the tracker, the privacy filter, the presence store and frame, the capability, the overlay row

> **Added by the orchestrator, 2026-11-21 (from the merged spikes; overrides the task text where they differ).** Spikes §1 (wire format, confirmed against the server change): `started_at` is OPTIONAL (so "show how long I have been playing" is a real switch: send no `started_at`); a refused value clears on the server, so replacing one game with another is ONE frame, no clear-then-show; the capability is read from discovery and then replaced by every READY (`gateway_features`). Task 5 built `show_elapsed` before this was known: wire it to "omit `started_at`".

**Closes:** — **Depends on:** 4, 5 **Server branch:** not needed

**Files:**
- Create: `crates/fluxer-core/src/games/{tracker.rs,rules.rs}`
- Modify: `crates/fluxer-core/src/presence.rs` (`activity_by_user`, its filling and clearing wherever `custom_by_user` is filled and cleared; `frame`, `refresh`: the own activity and the pacing one-shot), `crates/fluxer-core/src/session.rs` (`presence_activities`, set at discovery beside `presigned_uploads`, false after logout), `crates/fluxer-core/src/games/mod.rs` (the reducer), `crates/fluxer-core/src/overlay/visibility.rs` (the `GameRunning` row, `HiddenBecause::NoGame` appended), README
- Test: `crates/fluxer-core/tests/{games_rules.rs,presence_activity.rs}`

**Interfaces:**
- Produces: `tracker`: scans in, `Running { game: SeenGame, since_ms }` out — in after two consecutive scans, out after two misses, the start from `started_ms` else the first scan that saw it; `rules::current(app) -> Option<&Running>` (the most recently started, hidden ones included); `rules::broadcast(app, now) -> Broadcast::{Show(Activity), Not(Why)}` with `Why::{Unsupported, Off, ShareOff, NoGame, Hidden, Invisible}` (appended-to only), the time left out when `show_elapsed` is off or the game is older than `ACTIVITY_MAX_AGE`; `presence::own_activity(app, now) -> Option<OwnActivityView { name, played_secs, shown: Result<(), Why> }>` (from the tracker, never from the server); `presence::activity_of(app, user_id) -> Option<ActivityView { name, started_at }>` (none for users who show as offline); `presence::elapsed_label(started_at, now) -> String` (`0:42`, `25:07`, `1:25:07`; a start in the future is `0:00`).
- The store: `PresenceState.activity_by_user: HashMap<Snowflake, Activity>` from the `presences` of READY and `GUILD_CREATE`, `PRESENCE_UPDATE`, the bulk update and member-list rows — the first activity of the presence, removed when the presence has none or the user goes offline, emptied where `custom_by_user` is emptied.
- `presence::frame` (spec §5.2): `activities` is `None` when `session.presence_activities` is false — **the frame is then exactly today's**; otherwise `Some([])` or `Some([activity])`. A frame that removes the activity is produced at once; one that shows or changes one no sooner than 15 s after the last frame that did (until then: what was last sent if it is still to be shown, else `[]`; one one-shot through `effects.schedule`, cancelled when no longer wanted). A different game replacing the shown one: a clear, then the paced show (spec §5.2), unless *spikes §1* found for W3 that the server clears on rejection — then one frame. Identify's presence is the same frame. `custom_status` is computed exactly as before.
- `visibility::wanted`: `GameRunning` → `Hidden(NoGame)` unless `rules::current` is some; then as `Unfocused`. With detection off: as `Unfocused`.

- [ ] **Step 1: failing tests**: the tracker's table (in after two, out after two, a one-scan gap bridged, two games, a game seen once never appears); `broadcast` row by row (every `Why`; do not disturb shows; idle and away show; elapsed off sends no time; older than six days sends no time); `frame_has_no_key_when_unsupported` (and the existing presence tests untouched), `frame_is_empty_array_when_nothing_shows`, `frame_carries_the_game`, `custom_status_is_never_changed_by_a_game`, `removal_is_immediate`, `shows_at_least_15s_apart`, `pending_show_dropped_when_hidden_meanwhile`, `replacing_game_follows_the_w3_rule`, `no_frame_while_nothing_changes_for_an_hour`, `refresh_alone_does_not_resend`, `identify_presence_equals_frame`, `invisible_never_carries_it`, `logout_clears_capability_and_store`; the store from each kind of presence object (the fixtures of Task 1), `offline_removes_activity`, `empty_array_removes_activity`, `unknown_type_stores_nothing`; `elapsed_label` table; the overlay row; properties: any event sequence never yields a non-empty `activities` while `broadcast` is `Not`, never yields the key while unsupported, and never alters `custom_status` relative to the same sequence without games.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): game activity rules, presence store and frame`.

**Must not:** emit `ApiRequest::PatchUserSettings` or touch `custom_status` for the activity; add a periodic timer; read a clock; send the key to a server without the capability; delay a removal.

### Task 8: `fluxer-platform` the Linux back end

**Closes:** — **Depends on:** 7

**Files:**
- Create: `crates/fluxer-platform/src/games/linux.rs`
- Modify: `crates/fluxer-platform/src/games/mod.rs` (registration in `system_games`), README
- Test: `crates/fluxer-platform/tests/games_linux.rs`

**Interfaces:**
- Produces: `LinuxGames::new(proc_root, steam_roots, uid)`: `scan` lists `proc_root`, keeps a table keyed by (pid, start time), reads `environ` (at most 64 KiB) and `cmdline` once per new entry of the own uid, groups by Steam app id, names through `manifest::name` (cached per app id until the manifest's mtime changes), matches added games by `exe_name` and `comm`, drops ignored executables and nameless ids; at most 4096 entries per scan, counted beyond. `candidates`: own-uid processes not ignored and not detected, newest first, executable names. `system_games` on Linux: forbidden → sandboxed client (`FLATPAK_ID`, `SNAP`) → `/proc` unreadable → `LinuxGames` over `/proc` and the roots of spec §6.2.

- [ ] **Step 1: failing tests** (fixture roots only): `native_game_detected_and_named`, `proton_game_detected_and_named`, `flatpak_library_found`, `shortcut_without_manifest_is_not_shown_but_is_a_candidate`, `unreadable_environ_falls_back_to_reaper`, `steam_alone_is_not_a_game`, `added_game_matches_by_exe_and_by_windows_path`, `second_scan_reads_no_environ_again` (a counting reader), `pid_reuse_is_a_new_process`, `foreign_uid_is_skipped`, `scan_is_bounded`, `sandboxed_client_is_unavailable`, `nothing_logged_names_a_game` (a captured log).
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(platform): linux game detection`. The PR lists what Charles must check.

**Must not:** open `mem`, `maps`, `fd` or `exe` targets of another process beyond `readlink`; send a signal; pass `/proc` in a test; follow a path out of the given roots.

### Task 10: `fluxer-devserver` `activities` per session, the capability flag, the `activity` scenarios

**Closes:** — **Depends on:** 1 **Server branch:** not needed (it imitates *spikes §1*)

**Files:**
- Modify: `crates/fluxer-devserver/src/presence.rs` (per-session presence parts; the flattening), `crates/fluxer-devserver/src/http.rs` (the flag in the discovery document) and `scenario.rs` (the option and the steps) — one crate; README
- Create: `fixtures/scenarios/activity.toml`, `fixtures/scenarios/activity_unsupported.toml`
- Test: `crates/fluxer-devserver/tests/activity.rs`

**Interfaces:**
- Produces: what *spikes §1* lists under "what the devserver must imitate"; from spec §5.1 until then: `activities` read from Identify's `presence` and from op 3 and held **per session** — key omitted keeps, `[]` and `null` clear; validated (at most one entry, `type` 0, name 1–128 characters, `started_at` within the bounds by the scenario clock; an invalid array does what W3/W4 say); the user's published value is that of the first session that has any; published as `activities` (always an array) in `PRESENCE_UPDATE`, READY's and `GUILD_CREATE`'s presences and member-list rows, `[]` when the user shows as offline or invisible; gone when the session ends; the sixth op 3 inside 20 s dropped. The scenario option `presence_activities = true|false` (default **false**, so every existing scenario is an unmodified server: the key is ignored, the field is not published, discovery has no flag). Scenario steps `other_session_presence` (a second session of the same user sends an op 3 without the key, or with its own activity) and `end_session`.
- `activity.toml` (flag on): members with — a game and a start time; a game without a time; a custom status and a game; a custom status only; an entry of an unknown type with extra members; and a voice channel with two of them. `activity_unsupported.toml`: the same people on a server with the flag off.

- [ ] **Step 1: failing tests**: one per behaviour above, asserting `PresenceWatch::ops()` and `published()`: `omitted_keeps`, `empty_and_null_clear`, `second_session_without_key_changes_nothing`, `second_session_activity_flattens_by_order`, `invalid_array_follows_w3`, `time_out_of_range_follows_w4`, `published_in_each_presence_object`, `invisible_and_offline_publish_empty`, `gone_with_the_session`, `sixth_op3_dropped`, `flag_off_ignores_key_and_publishes_none`, `flag_in_discovery_follows_the_scenario`, `existing_scenarios_publish_what_they_did`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(devserver): presence activities and scenarios`.

**Must not:** change what existing scenarios publish (their tests pass untouched; without the option no presence gains a member); store an activity per user instead of per session.

### Task 9: `fluxer-platform` the Windows back end

**Closes:** — **Depends on:** 7

**Files:**
- Create: `crates/fluxer-platform/src/games/windows.rs`
- Modify: `crates/fluxer-platform/src/games/mod.rs` (registration), `crates/fluxer-platform/Cargo.toml` (features only if one is missing; name it in the PR), README
- Test: `crates/fluxer-platform/tests/games_windows_logic.rs` (runs on every OS over the JSON fixtures)

**Interfaces:**
- Produces: the logic as a pure function `detect(&WindowsFacts) -> Vec<SeenGame>` over `WindowsFacts { registry: SteamRegistry, processes: Vec<(pid, ppid, exe)>, added }` — the registry's running app first, the ancestry rule as fallback, added games by file name — and the thin readers that fill it: the registry values of spec §6.1 with `RegNotifyChangeKeyValue` on an event the detector's `scan` checks without blocking; `CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS)`; one function `image_path(pid)` with `const ACCESS: PROCESS_ACCESS_RIGHTS = PROCESS_QUERY_LIMITED_INFORMATION` used only by `candidates` and by the ancestry fallback, only for process ids owning a visible top-level window, cached, a refusal remembered. `GamesCapabilities { needs_polling }` is false when the registry answers and no game is added.

- [ ] **Step 1: failing tests**: the fixture cases through `detect` (`registry_running_app_named_from_manifest`, `registry_absent_falls_back_to_ancestry`, `steam_alone_is_not_a_game`, `added_game_by_file_name`, `ignored_helpers_dropped`); `access_right_is_limited_query_only` (the constant); `needs_polling` per case.
- [ ] **Step 2–5:** FAIL → implement → PASS on Linux; compiled and clippy-clean on the Windows runner → commit `feat(platform): windows game detection`. The PR lists what Charles must check (the registry values first).

**Must not:** open a process with any other right; take a module or heap snapshot; install a hook; read HKLM or another user's hive; block the scan on the registry event.

---

## Phase 3 — Runtime and UI

### Task 11: `apps/fluxer` the games runtime

**Closes:** — **Depends on:** 6, 7

**Files:**
- Create: `apps/fluxer/src/games_rt.rs`
- Modify: `apps/fluxer/src/{lib.rs,runtime.rs}` (one routing arm for `Effect::Games`, `Runtime::with_games`), `apps/fluxer/src/config.rs` (`--no-games`), the `--debug-info` line, README
- Test: `apps/fluxer/tests/games_runtime.rs`

**Interfaces:**
- Produces: `GamesRuntime` — one thread, started on the first `Watch(true)`, ended on `Watch(false)`; it scans every 15 s (or waits on the detector's change signal when `needs_polling` is false), sends `CoreEvent::Games(Scan)` only when the result differs from the last one sent or a game's presence must be confirmed for the two-scan rule, answers `ListCandidates` once, forwards `SetAdded`; the body under `catch_unwind` → `Availability(Unavailable(Failed))`, not restarted until the switch is turned off and on. `--devserver` and tests get the fake; `--no-games` → `Unavailable(Off)`.

- [ ] **Step 1: failing tests** (fake detector, fake clock): `nothing_starts_while_off`, `scans_every_15s_while_on`, `stops_when_switched_off`, `unchanged_scans_send_nothing_after_confirmation`, `candidates_answered_once_and_not_kept`, `detector_panic_is_contained_and_reported`, `forbidden_reports_unavailable`, `no_game_named_in_the_log` (a whole run with the capture at trace level).
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(app): games runtime`.

**Must not:** start the thread at launch; scan on the UI thread; keep the candidates; use a real detector in any test.

### Task 12: `fluxer-ui` the activity lines and cards

**Closes:** — **Depends on:** 6 **Server branch:** not needed

**Files:**
- Modify: `crates/fluxer-ui/src/screens/main/{status_popout.rs,member_list.rs,user_area.rs,profile_popout.rs,voice_participants.rs}`, `screens/main/dms/mod.rs`, `screens/main/friends/list.rs`, `screens/main/profile_modal/mod.rs`, `screens/main/call/tile.rs`, `crates/fluxer-ui/tests/screenshots.rs` (registration), README
- Test: `crates/fluxer-ui/tests/activity_lines.rs`

**Interfaces:**
- Produces: spec §9.1, place by place, and §9.3:
  - **member list, DM rows (1:1), friends rows** — through `status_popout::line`: no custom status and a game → the controller icon and "Playing <name>" on the line; a custom status and a game → **the custom status line unchanged** plus a small controller icon at the row's trailing edge with the tooltip "Playing <name>"; no game → exactly today's row.
  - **profile popout and modal** — a "Playing" card (controller icon, name, the `elapsed_label` counter when there is a start time) before the voice card; the custom status stays where it is.
  - **sidebar voice rows and call tiles** — a second muted line with the name only; rows and tiles without one keep their height; tiles too small for a second line show none (the size threshold the tile already uses for its label).
  - **own user area** — while a game is detected, the own line takes the place of the custom status line: controller icon, name, live counter, the muted explanation for each `Why` ("Only you can see this", "Not shown while you are invisible", "Only you can see this — this server does not support game activity"), and its menu ("Don't show <game>", "Stop showing games", "Stream <game>" — emitting `UserAction::QuickShareGame`, shown only when Task 14's selector says so; until then never — and "Game activity settings").
  - Counters are redrawn once a second by the clock the call timer already uses, only while a card or the own line is on screen.

- [ ] **Step 1: failing tests**: model tests per place (`member_row_game_only`, `member_row_custom_status_keeps_the_line`, `member_row_icon_tooltip_names_the_game`, `row_without_activity_unchanged`, `dm_and_friends_rows_follow_the_same_rule`, `profile_shows_both`, `card_without_time_shows_name_only`, `voice_row_shows_game_name_only`, `voice_row_height_unchanged_without_activity`, `own_line_replaces_custom_status_line_while_playing`, `own_line_states`, `own_menu_emits_hide_and_stop`, `no_tick_without_a_visible_counter`); screenshots `activity_member_row`, `activity_member_row_with_status`, `activity_dm_row`, `activity_friends_row`, `activity_profile_card`, `activity_profile_card_with_status`, `activity_voice_rows`, `activity_call_tile`, `activity_own_line`, `activity_own_line_not_shown`, `activity_own_line_unsupported`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(ui): game activity lines`. The PR lists every new string and attaches the screenshots.

**Must not:** change any existing golden that has no activity in it; draw a time in list rows; add a redraw timer that runs while no counter is visible; recognise a game from a custom status text.

### Task 13: `fluxer-ui` Settings → Privacy & safety → Game activity, "Add a game", the notice, the overlay's choice

**Closes:** — **Depends on:** 6 **Server branch:** not needed

**Files:**
- Create: `crates/fluxer-ui/src/screens/settings/game_activity.rs`, `crates/fluxer-ui/src/screens/main/modals/add_game.rs`
- Modify: `crates/fluxer-ui/src/screens/settings/mod.rs` (the `Panel` variant and `built()` arm), `screens/settings/voice_video/overlay.rs` (the third "When" choice and its note), `screens/main/status_popout.rs` (the one-time notice), `crates/fluxer-ui/tests/screenshots.rs` (registration), README
- Test: `crates/fluxer-ui/tests/settings_game_activity.rs`

**Interfaces:**
- Produces: the section of spec §9.2 from the existing settings rows, every control emitting `UserAction::Games(..)`; on a server without the capability (`session.presence_activities` false) "Show what I'm playing to others" and "Show how long I've been playing" are disabled under the note "This server does not support game activity. Games are still detected for the stream button and the overlay."; the help text "People using the web app don't see game activity yet."; the "Games" list from `app.games.session_seen`, `hidden` and `added`; "Add a game" opening the dialog, which emits `OpenAddDialog` (→ `ListCandidates`), shows `app.games.candidates` with a filter and a name field, and emits `Add`; the notice of spec §9.2 in the status popout while `notice_seen` is false, `detect` is off and the server has the capability; the overlay's "Only while a game is running" with the note when detection is off.

- [ ] **Step 1: failing tests**: `controls_disabled_while_detect_off`, `each_control_emits_its_change`, `unavailable_shows_reason_and_disables_the_switch`, `games_list_rows_and_switches`, `add_dialog_filters_and_emits_add`, `add_dialog_prefills_name_without_extension`, `notice_shown_once_and_dismissed`, `notice_not_shown_without_the_capability`, `unsupported_server_disables_sharing_and_says_so`, `no_custom_status_choice_exists`, `overlay_when_has_three_choices`, `overlay_note_when_detection_off`; screenshots `settings_game_activity_off`, `_on`, `_unavailable`, `_server_unsupported`, `add_game_dialog`, `game_activity_notice`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(ui): game activity settings`. The PR lists every new string.

**Must not:** add a new kind of settings row; show the candidates anywhere but the dialog; keep them after it closes.

### Task 14: `fluxer-core` quick share

> **Added by the orchestrator, 2026-11-21 (from the merged spikes; overrides the task text where they differ).** Spikes §3: PipeWire `application.process.id` is the client's own pid; Steam's pressure-vessel shares the host pid namespace, so native Steam games match by pid; Flatpak games do not (fall back to binary name, then system audio). Native-protocol clients also carry the host pid in `pipewire.sec.pid`, which `routing.rs` does not read today: use it when present.

**Closes:** — **Depends on:** 3, 6

**Files:**
- Modify: `crates/fluxer-core/src/voice/stream/{golive.rs,params.rs,audio_sources.rs}`, `crates/fluxer-core/src/shell/{keybinds.rs,tray.rs}` (the `press_action` arm; the tray entry in `tray_model`), `crates/fluxer-core/src/games/rules.rs` (`quick_share(app) -> Option<QuickShare { name }>`), README
- Test: `crates/fluxer-core/tests/quick_share.rs`

**Interfaces:**
- Produces: `rules::quick_share` — some when spec §10's conditions hold; `UserAction::QuickShareGame` in `on_golive_action`: with an in-app picker (`capabilities.in_app_picker`), `ListSources { thumbnails: false }`, then on `CaptureEvent::Sources` exactly one `Window` source whose `pid` is among the game's → `start_capture(Source(id))`; none, several, or no pid → the picker opens (`Picking`, Applications); without an in-app picker → `start_capture(SystemPicker)`. In every case the share carries `ShareProfile::Game { pids, exe }` for its lifetime: `EncodeParams` from `StreamingMode::Gaming` and `Motion` when `quick_share_profile` is `Gaming` (stored settings untouched), and `stream_audio_rule` → `AudioMode::Applications` with `AppMatch::Pid` for each process id, then `AppMatch::Binary(exe)` as Task 3 decided, falling back to today's rule when the backend reports `AudioFailed`. The profile ends with the share. The tray entry and the shortcut reduce to the same action and do nothing when `quick_share` is none.

- [ ] **Step 1: failing tests**: `not_offered_outside_voice`, `not_offered_while_live_or_starting`, `not_offered_when_switched_off`, `offered_for_a_hidden_game`, `one_matching_window_starts_without_picker`, `no_match_opens_picker`, `two_matches_open_picker`, `system_picker_backend_goes_straight_to_the_portal`, `gaming_profile_applies_and_stored_settings_are_unchanged`, `current_settings_profile_changes_nothing`, `audio_rule_is_the_games_pids`, `audio_failure_falls_back`, `profile_ends_with_the_share`, `shortcut_and_tray_do_nothing_without_a_game`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): quick share of the running game`.

**Must not:** start a share from anything but the user's action; write `VideoSettings`; pick among several windows.

### Task 15: `fluxer-capture` process ids for X11 window sources

> **Added by the orchestrator, 2026-11-21 (from the merged spikes; overrides the task text where they differ).** Spikes §3: take the process id from XRes `LocalClientPID` (the host pid). `_NET_WM_PID` is the pid inside the game's namespace and is wrong for container games. Where XRes is missing or answers 0, the source has no pid (the picker opens). Do NOT use the plan's "only where the property and XRes agree" rule: it would drop every container game.

**Closes:** — **Depends on:** 3

**Files:**
- Modify: `crates/fluxer-capture/src/desktop/linux.rs`, `crates/fluxer-capture/Cargo.toml` (`x11rb` feature `res`), README
- Test: `crates/fluxer-capture/tests/x11_window_pid.rs` (pure part everywhere; the private-display part opt-in as Task 3's)

**Interfaces:**
- Produces: `CaptureSource.pid` for X11 window sources, by the rule Task 3 chose (the XRes client id when the server offers the extension, else `_NET_WM_PID` only when `WM_CLIENT_MACHINE` is this host; `None` when they disagree or neither exists); the choice as a pure function `window_pid(xres, net_wm_pid, client_machine, host)` with a table test. Wayland and the portal path are untouched.

- [ ] **Step 1: failing tests**: the table (`xres_wins`, `property_alone_on_this_host`, `property_from_another_host_is_none`, `disagreement_is_none`, `zero_is_none`); the opt-in private-`Xvfb` test (a client started by the test gets its real pid).
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(capture): process ids of X11 windows`.

**Must not:** connect to the session's display in any test; change source ids or their order.

### Task 16: `fluxer-ui` the stream button

**Closes:** — **Depends on:** 12, 14

**Files:**
- Modify: `crates/fluxer-ui/src/screens/main/screenshare/mod.rs` (the share button's menu), the voice connection panel's file, `screens/main/user_area.rs` (the own line's menu entry becomes live), `screens/settings/keybinds.rs` only if the new action needs a note, `crates/fluxer-ui/tests/screenshots.rs` (registration), README
- Test: `crates/fluxer-ui/tests/quick_share_button.rs`

**Interfaces:**
- Produces: "Stream <game>" beside the share button in the voice connection panel and as the first entry of the share menu in the call view, present exactly when `rules::quick_share` is some, the name ellipsised, emitting `UserAction::QuickShareGame`; on a backend without an in-app picker its tooltip says "Opens your system's screen sharing dialog"; the same sentence beside the "Stream the game I'm playing" shortcut on the Shortcuts page.

- [ ] **Step 1: failing tests**: `button_only_when_offered`, `button_emits_quick_share`, `long_name_is_ellipsised`, `portal_tooltip_only_without_in_app_picker`, `menu_entry_first`; screenshots `voice_panel_stream_game`, `call_share_menu_stream_game`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(ui): stream the running game`. The PR lists every new string.

**Must not:** move or restyle the existing share button; show the button while a share is live.

---

## Phase 4 — Feature list, wire re-check and acceptance

### Task 17: Feature list for game activity

**Closes:** — **Depends on:** 8, 9, 11, 13, 15, 16 **Server branch:** not needed

**Files:**
- Create: `docs/parity/activity.md` (spec §18), `docs/screenshots/<screen>.png` for every golden of this plan
- Modify: `docs/parity/{README.md,settings.toml,overlay.md}`, `xtask/src/parity_check.rs` (sub-project `"12"` in `OWNERS` and the error text, `activity.md` in `FEATURE_LISTS`, `"12"` in `FINISHED`, its own test's sample row) and the headers that say "1 to 11" (`extract_parity.rs`, `settings.toml`, `settings_tabs.rs`'s owner note), `crates/fluxer-ui/tests/screenshot_suite.rs` (`ACTIVITY_SCREENS`), the program overview (row 12; the overlay row's "game detection (#872)" removed), the crate READMEs' `games` sections

- [ ] Every row of spec §3 has a status; the matrix says per cell "tested by CI on fixtures" (and "guessed fixture" where a `GUESSED` file is still there), "checked by hand on <date, machine>" or "not checked"; a second, small matrix "client × server" copies spec §15.3 and says for each row whether it was tested on the devserver or checked on the real instance; the feature list says in its first paragraph that web, Electron and Android users see no activity and that an unmodified server gets none; every item of spec §16 that is "follow-up" names a `follow-up` issue (other launchers, the restore-token share, the game in the status API, noticing an upgrade without a restart, art, the Deck), and the web client's drawing of activities a `question` issue for Charles (it belongs to the server fork); a comment on #705 says the overlay's "Only while a game is running" exists; `cargo xtask parity-check` passes; commit `docs(parity): game activity`.

**Must not:** mark a cell "checked" that only fixtures covered; open issues for the "not planned" and "never" rows; open an issue in the server's repository.

### Task 19: The wire format re-checked against the merged server branch

**Closes:** — **Depends on:** 4, 6, 10 **Server branch:** **merged by the owner** (the task waits for that and for nothing else; it does not need the deploy)

**Files:**
- Modify: `fixtures/gateway/*activit*.json`, `fixtures/gateway/ACTIVITIES_GUESSED` (removed when nothing is guessed any more), *spikes §1* (a second column: "at the merged commit <sha>"), the spec's §5.1, §5.5 and §15.1; and, **only where the merged server differs from what was built**, the file that owns the difference — `crates/fluxer-proto/src/models/activity.rs`, `crates/fluxer-core/src/presence.rs` or `crates/fluxer-devserver/src/presence.rs` — one crate per commit, each with its test changed first

- [ ] **Step 0:** read the merged commit (read only, as Task 1); repeat W1–W10. If Task 1 already confirmed every item against a commit that is an ancestor of the merge with no later change to the files it cited, this task is the note saying so and the removal of the `GUESSED` file.
- [ ] **Step 1:** replace every guessed fixture by one taken from the server's tests or documentation; run the proto, core and devserver tests against them.
- [ ] **Step 2:** for each difference: the failing test, the fix, in the owning crate. A difference that changes behaviour described in spec §5.2 or §9 (a required `started_at`, no per-session storage, the flag missing): **stop and ask**.
- [ ] **Step 3:** commit `test(proto): activity fixtures from the server` (and one commit per fix); report the table and what changed.

**Must not:** write in the server tree; contact the live instance; change the fixtures to fit the client instead of the server.

### Task 18: Acceptance

> **Added by the orchestrator, 2026-11-21 (found by Task 17).** Two privacy defects must be fixed in this task, each with a test, before the acceptance run is written: **#1151** (`--record` writes game names into `gateway.jsonl`: the recorder must redact the `name` of every activity, in presence the client sends and in presences it receives, as it already redacts `data:` URIs and tokens; the acceptance run asserts no game name of the scenario appears anywhere under the record directory or in any log at trace level) and **#1149** (the audio rule's `Debug` would print process ids: print none). Also file, or fix if it is a few lines, the small gap that the own activity menu and the status popout can be open at the same time (one closes the other).

**Closes:** #872 (after Charles's check, which needs his server upgraded; until then the PR stays open with the boxes unticked) **Depends on:** 10, 17, 19 **Server branch:** the automated part needs nothing; the checklist's **[server]** items need the deploy

**Files:**
- Create: `docs/acceptance/activity.md` · Test: `apps/fluxer/tests/activity_acceptance.rs`

- [ ] End to end on the devserver `activity` scenario (flag on), in-process, with the fake detector, the fake capture back end, the fake room and a fake clock — no process list, no window, no display: login with detection off (the detector's `scan` count stays 0 through ten minutes; Identify's presence and every op 3 carry `activities: []` and are otherwise today's frames) → the notice is shown, "Set up" opens the section → switch detection on (scans start) → the fake reports "Example Quest" once (nothing) and twice (the own line appears with a running counter; **one** op 3 with `activities: [{type: 0, name: "Example Quest", started_at}]`; `custom_status` in it is what it was; `GET` settings on the devserver is unchanged) → **an hour passes with nothing changing: no op 3 at all** → the other members' activities show: the game-only member with "Playing …" on the line in the member list, the DM list and the friends list; the member with a custom status and a game with the status on the line and the icon; both in full in the profile popout, whose counter advances with the clock; the game's name in the voice rows; the member with the unknown activity type shows none and nothing is logged above debug; the ordinary custom status is unchanged → `other_session_presence` without the key (the published activity stays; no op 3 from the client) → set a custom status by hand (the next frame carries it **and** the game) → clear it → "Don't show Example Quest" (an op 3 with `activities: []` in the same turn; the own line says "Only you can see this") → un-hide (the game is back no sooner than 15 s after it was last shown) → hide, un-hide and hide within two seconds (exactly one clear on the wire and no show) → un-hide → switch "Show how long" off (the entry has no `started_at`) and on — if the switch exists (W2) → set invisible (`[]` at once; no activity in any frame) → online → add a game by hand through the dialog (candidates asked once; the added game detected under the typed name) → join the voice channel: the stream button appears → quick share with a capture back end that has an in-app picker and one matching window (started without the picker; gaming parameters; the audio rule is the game's pids; the stored stream settings unchanged) → stop → two matching windows (the picker opens) → a back end without an in-app picker (the system picker is asked directly) → the overlay set to "Only while a game is running": mapped while the game runs and the window is unfocused, unmapped when the game ends → the gateway connection is dropped and re-established (Identify's presence carries the game) → the game ends (two scans; one op 3 with `[]`; the stream button is gone) → the detector is made to panic (the client and the call go on; the settings say unavailable) → switch detection off (the thread ends; `scan` count stops) → shut down with a game running (the last frame sent clears the activity).
- [ ] The same client on `activity_unsupported` (flag off): the settings show "This server does not support game activity" and the sharing switch is disabled; the notice is not shown; with detection on and a game running the own line says so, quick share and the overlay rule work, **no frame of the whole run contains the key `activities`**, and every frame equals the one the same run produces with detection off.
- [ ] Across both runs: no two frames that show or change an activity less than 15 s apart; no frame that removes one sent later than the turn that caused it; no op 3 while nothing changed; no frame's `custom_status` differs from the same run without games; no `PATCH /users/@me/settings` is caused by the feature; the log captured at trace level and the `--record` output contain neither "Example Quest", nor the other members' game names, nor an executable name, nor an app id.
- [ ] `cargo xtask ci` is shown to set `FLUXER_GAMES_FORBID=1`, and a test proves `system_games` reads nothing under it; a test greps the games modules of the three crates and the app for the forbidden names of spec §12, and asserts the single `OpenProcess` call site.
- [ ] `docs/acceptance/activity.md`: what the automated suite covers; then **Charles's checklist**, in two parts. **Part A — before or without the server upgrade**, one section each for **KDE Wayland**, **Windows** and an **X11 session**: the `game_probe` commands and what they should print; spec §2 items 1, 5, 6, 7, 9 and the local half of 2; the items of spec §14.2 that are not marked **[server]**. **Part B — after the deploy** (it opens with spec §15.2's steps and how to see that the instance advertises the capability): spec §2 items 2, 3, 4 and 8 with a second account, every place of spec §9.1 with and without a custom status, the web client open on the same account, the second account in the web client, with a place to write the times (appear, disappear, after a kill) and the counter's difference between the two machines. Then the manual lists collected from the PRs of Tasks 8, 9, 14 and 15 and the answers still owed from Tasks 2 and 3; a short section for community testers (GNOME, Sway/Hyprland, Steam Deck, Lutris/Heroic: what to try and what to report); the known gaps (spec §17); the open `question` and `follow-up` issues.
- [ ] Commit `test: game activity acceptance`.

**Must not:** start the client, a real detector or a real capture; contact the live instance; tick a box on Charles's behalf.
