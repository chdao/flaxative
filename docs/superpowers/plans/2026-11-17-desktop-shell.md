# Fluxer Native Desktop Shell Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Flaxative behaves like a desktop application: tray icon and menu, close and minimise to tray, start minimised, autostart at login, single instance and `fluxer://` links, global voice shortcuts (push-to-talk, push-to-mute, mute, deafen, voice activity, disconnect) on Windows, X11 and Wayland with honest per-desktop behaviour, a Keybinds page, window state restore, task bar badge and attention, the missing notification settings, the status API gaps (#734) and control operations, Windows shortcuts and AUMID (#544, #614), the updater's instance follow-ups (#754). Sub-project 6 of the program. The in-game overlay (#705) is sub-project 11 (spec §14); only its feasibility spike is here.

**Architecture:** `fluxer-core` decides everything in one new module, `shell` (`settings`, `tray`, `window`, `instance`, `links`, `autostart`, `badge`, `keybinds`, `system_shortcuts`). `fluxer-platform` gains one module per concern with one file per OS and a fake each (`tray`, `single_instance`, `desktop_entry`, `autostart`, `badge`, `displays`, `notify::state`, `shortcuts`, `activation`). `fluxer-ui` moves to `iced::daemon`, gains the `WindowHost` boundary and three settings pages. `apps/fluxer` gains `shell_rt.rs` and `shortcuts_rt.rs`. `fluxer-status-api` gains a route and control ops.

**Tech Stack:** as before, plus (each named by its task, `cargo deny` green): `ashpd` 0.14 (portal, zbus 6), `tray-icon` 0.26 (Windows only), `ksni` 0.3 or the client's own StatusNotifierItem (Task 2 decides), `evdev` 0.13, `x11rb` features `record` and `randr`, `wayland-client` / `wayland-protocols` as direct dependencies (Task 4). Any other new crate: the task stops and asks.

**Spec:** `docs/superpowers/specs/2026-11-17-fluxer-native-desktop-shell-design.md` (cited as *spec §n*). It names the original's file for every item. **The original is `~/src/fluxer-soundboard` (branch `main`, ba98441b4)** — not `~/src/fluxer`; read it for exact values and strings, never modify it. Path prefixes as in the spec (`D/`, `DC/`, `N/`, `feat/`, `IPC/`).

## Global Constraints

- Everything in the earlier plans' Global Constraints still applies (toolchain, crate rules of `CLAUDE.md`, attribution lines, no tokens, server data never panics the client, `fluxer-ui` has no I/O path but the sanctioned ones — Task 32 adds `WindowHost` to that list and to `CLAUDE.md`).
- Integration branch is `shell` (cut from `origin/textchat`). Task branches `shell-N-<slug>`, worktrees `~/src/fluxer-native-wt/sh-N`, review worktrees `~/src/fluxer-native-wt/sh-review-N`, target dir `~/src/fluxer-native-target/<worktree basename>` (deleted when the task is merged). PRs target `shell`; only Charles (or the orchestrator acting for him) merges. Never `git stash`; never merge your own branch.
- Issues: label `task`, milestone `Desktop shell`, title `Shell N: <name>`. Commits `Refs #<issue>`, PR title `Shell N: <name> (#<issue>)`, body `Closes #<issue>` plus a `Closes #…` line for every existing issue under the task's **Closes**.
- **Gate commands are slow.** `FLUXER_SCREENSHOT_TESTS=1 cargo xtask ci` takes 10–25 minutes. Run it **detached** (`nohup … > gate.log 2>&1 &`, or the harness's background mode) and **poll** the log or the exit file; never block a foreground call on it, never start a second gate while one runs in the same worktree. During development run the crate's own tests (`cargo test -p <crate> <name>`).
- **Do not saturate the machine.** `CARGO_BUILD_JOBS=4` for every cargo call; no synthetic load, no stress loops, no parallel full builds from one agent; a flaky test is reported with its seed or log, not hammered.
- **At most three tasks are built at once** (the waves below). A wave starts when the previous wave is merged.
- **Two tasks that pass alone can fail to compile together.** The shared registries below are **append-only**: add your entry at the end, never reorder, rename or reformat what is there, never change an existing variant's shape. After a wave's PRs are merged in turn, the orchestrator runs the gate on `shell` before the next wave starts; a task rebases onto `shell` and re-runs its crate's tests before asking for review.
  - Enum `ALL` arrays and their `match`es: `ShortcutAction::ALL`, `ShellSettingKey::ALL`, `TrayAction::ALL`, `ShellTask::ALL`, `NotificationSound::ALL`, `SettingsTab` sections in `fluxer-core/src/settings_tabs.rs`.
  - Enums other tasks extend: `UserAction::Shell(ShellAction)`, `CoreEvent::Shell(ShellEvent)`, `Effect::Shell(ShellCommand)`, `WindowCommand`, `PersistOp`.
  - Registration files: `crates/*/src/lib.rs`, `crates/*/README.md`, `crates/*/Cargo.toml` (one dependency line or feature), `Cargo.toml` (`[workspace.dependencies]`), `deny.toml`, `crates/fluxer-core/src/shell/mod.rs`, `crates/fluxer-platform/src/{tray,shortcuts}/mod.rs`, `crates/fluxer-ui/src/screens/settings/mod.rs`, `crates/fluxer-ui/tests/screenshots.rs`, `apps/fluxer/src/{lib.rs,runtime.rs}` (one routing arm), `apps/fluxer/src/config.rs` (one option), `docs/parity/settings.toml`.
- **Conflicts in READMEs and registration files are resolved by keeping both sides** (both entries, in the order they were merged). A conflict anywhere else means two tasks own the same file: stop and ask the orchestrator.
- **File ownership.** Two tasks of the same wave never modify the same file, except the registration files above, where they take short additions only.
- **One crate per task**, as `CLAUDE.md`; the tasks that must touch two say so and why (2, 4, 6, 32, 36, 42).
- **Every OS integration has four layers** (spec §13): pure logic with unit tests on every OS; a trait with a fake the runtime tests use; a private-bus or temp-dir harness where one exists (model: `crates/fluxer-platform/tests/notify_session_bus.rs`); an opt-in real-desktop test behind an environment variable (`FLUXER_DESKTOP_TESTS`, `FLUXER_X11_TESTS`, `FLUXER_UINPUT_TESTS`), never in `cargo xtask ci`. A task without the first two is not done.
- **Windows code cannot be run by agents.** It must compile and pass clippy on the Windows runner; everything that can be decided without the OS is decided in code shared with Linux and tested there; `unsafe` blocks carry a `SAFETY:` comment; the PR lists what Charles must check by hand, and Task 44 collects those lists.
- **Keys are never logged** (spec §12): no key code, name or text in a log line, error, panic message, `Debug` output, `--record` or `--debug-info`. `KeyCombo` and `ShortcutInput` print `…`. A reviewer greps the diff for `tracing::` near key data.
- **Strings are the original's**, copied from the fork's English source; the spec quotes some and marks the few new ones. A task records the strings it copied in its PR.
- **Ported code** (the fork's `N/windows-input-hook`, `N/linux-input-hook`, `N/linux-evdev`) is AGPL-3.0-or-later like the client; the module header names the source file and commit. The fork crates are never added as dependencies (they are napi addons).
- No test needs a display, a tray host, a GPU, credentials or the live instance. **Never contact the live server.**
- Local gate before pushing: `FLUXER_SCREENSHOT_TESTS=1 cargo xtask ci` (detached, as above).

## Review Focus

1. Nothing a hook sees leaves `fluxer-platform::shortcuts` except matched events and the recorder's one input; no key reaches a log (Tasks 11, 25–29, 34; the log-grep test of Task 34).
2. Hooks never swallow input, run only while a global binding or the recorder needs them, and release every hold on stop, lock and suspend (Tasks 26–29; the proptest of Task 11).
3. Push-to-talk never sticks open: release on back-end loss, on focus loss for in-window holds, on the portal's changed shortcuts; the KDE debounce delays a release by 60 ms and never invents a press (Tasks 11, 28).
4. The single-instance channel accepts only the current user, only well-formed messages of at most 4 KiB, and executes nothing from them (Task 17); links never change the instance and never act without a UI (Task 10).
5. Close, minimise and start decisions are the original's per (settings × tray availability), and without a tray the window is never left unreachable (Tasks 9, 32, 33).
6. Honest capability reporting: every "not available here" is a typed state with the original's string, never a silent no-op (Tasks 8, 12, 16, 37, 38).
7. Registries are append-only and every `ALL` array has its exhaustiveness test (every task that adds a variant).
8. Files the client writes outside its own folders (autostart file, desktop entry, registry values) contain only quoted, computed paths, are idempotent, and are removed by the switch that created them (Tasks 18, 19).
9. Status API control is off by default and does nothing the tray menu cannot (Tasks 15, 31).

## Dependency graph and waves

```text
Task  ← depends on (direct)            Task  ← depends on (direct)
1     ← —                              23    ← 13
2     ← —                              24    ← 13, 23
3     ← —                              25    ← 11
4     ← 1                              26    ← 25
5     ← —                              27    ← 25
6     ← —                              28    ← 3, 18, 25
7     ← 6                              29    ← 25
8     ← 6                              30    ← 4, 32
9     ← 6                              31    ← 15
10    ← 6                              32    ← 1, 9
11    ← 6                              33    ← 7, 8, 10, 13, 16, 17, 18, 19, 21, 22, 23, 24, 32
12    ← 11                             34    ← 12, 26, 27, 28, 29, 33
13    ← 6                              35    ← 11, 32
14    ← 6                              36    ← 7, 35
15    ← 6                              37    ← 12, 36
16    ← 6                              38    ← 8, 9, 16
17    ← 10                             39    ← 13, 14
18    ← —                              40    ← 15
19    ← 16, 18                         41    ← —
20    ← 8                              42    ← 18
21    ← 2, 20                          43    ← 33, 34, 36, 37, 38, 39, 40
22    ← 20                             44    ← 30, 31, 41, 42, 43
```

The graph has no cycle: every task's dependencies have smaller wave numbers in the table below, which is therefore a topological order (checked edge by edge: the largest dependency wave of each task is below its own). 44 tasks, 5 of them spikes.

| Wave | Tasks | What lands |
|---|---|---|
| 1 | 1, 2, 6 | spikes: daemon and window lifecycle, tray on Linux; the core ports |
| 2 | 3, 5, 18 | spikes: Wayland shortcuts portal, overlay technique; the desktop entry and URL scheme |
| 3 | 4, 7, 11 | spike: Wayland activation; settings persistence; keybind model and matcher |
| 4 | 8, 9, 10 | core: tray, window rules, instance messages and links |
| 5 | 13, 16, 25 | core: badge, autostart; platform: shortcut trait, key tables, fake |
| 6 | 12, 14, 15 | core: system-shortcut state machine, notification settings, status payload and control |
| 7 | 17, 19, 20 | platform: single instance, autostart, tray trait and icons |
| 8 | 21, 22, 32 | tray on Linux and Windows; the UI daemon and `WindowHost` |
| 9 | 23, 26, 27 | badge, displays and sound state on Linux; the Windows hook; XRecord |
| 10 | 24, 28, 31 | badge and displays on Windows; the portal back end; status API route and ops |
| 11 | 29, 30, 35 | direct input, Wayland activation, in-window voice keys |
| 12 | 33, 36, 41 | shell runtime, Keybinds page, devserver scenario |
| 13 | 34, 37, 38 | shortcuts runtime, system-wide section, Desktop settings |
| 14 | 39, 40, 42 | Notifications page, companion section, packaging |
| 15 | 43 | parity |
| 16 | 44 | acceptance |

**Spike fallbacks** (the orchestrator asks Charles when a spike fails; the plan continues as follows):

- Task 1 fails → Task 32 keeps `iced::application` with `exit_on_close_request: false`, hides on Windows and X11, and on Wayland minimises instead of hiding; "start minimised" on Wayland starts minimised to the task bar. Tasks 9 and 33 are unchanged (the decision is core's; only what `Hide` does differs).
- Task 2 fails for `ksni` → Task 21 writes the item over zbus 6; fails altogether → Linux has no tray, Tasks 21 and 38 report `Unavailable`, close quits.
- Task 3 fails → Task 28 is dropped; Wayland has direct input (Task 29) or focused-only shortcuts, and Task 37 shows "This desktop doesn't offer system-wide shortcuts. …".
- Task 4 fails → Task 30 is dropped; raising on Wayland is an attention request, or a new window when none is open.
- Task 5 fails on a platform → sub-project 11 starts without that platform and says so; nothing here changes.

Existing issues closed by this plan: **#89** (34), **#734** (15, 31; closed by 31), **#544** and **#614** (42, after Charles's check in 44), **#55** (30 and 44: the last two boxes). **#754**: the instance items by 17 and 33; the rest stays open. **#705** is not closed: Task 5 reports into it.

---

## Phase 0 — Spikes (time-boxed; nothing ships from a failed spike)

### Task 1: Spike — `iced::daemon`, hide / close / reopen, running without a window

**Closes:** — **Depends on:** — **Time box:** two days.

The client is an `iced::application`, which ends when its window closes; a Wayland window cannot be hidden (winit `set_visible` is empty), so close-to-tray needs a process that outlives its window. This is the plan's largest structural unknown.

**Files:**
- Create: `crates/fluxer-ui/examples/daemon_lifecycle.rs`, `crates/fluxer-ui/tests/daemon_lifecycle.rs`
- Modify: README (a "Window lifecycle" section with the findings)

**Interfaces:**
- Produces (as findings and a working example, not product code): an `iced::daemon` with one window that (a) hides and shows with `window::set_mode(Hidden | Windowed)`, (b) closes and reopens with `window::close` / `window::open` keeping the application state, (c) runs with no window while a `Subscription` still delivers messages, (d) opens with `visible`, size, position and `maximized` from saved values, (e) reports `Moved` / `Resized` / maximise changes, (f) hands its raw window handle out through `window::run`.
- The README section answers, per X11 / Wayland (KDE) and from the winit source for Windows: which of (a)–(f) work; what a reopened window loses (scroll, focus, `Local` state the shell keeps in widgets); whether `window::frames()` and the video widget's `redraw_subscription` stop cleanly without a window; whether the wgpu device survives a reopen; how the headless screenshot harness (which does not go through `run`) is affected.

- [ ] **Step 0:** build the example; run it by hand on this machine's Wayland session and under `WAYLAND_DISPLAY=` (X11); record the answers.
- [ ] **Step 1:** tests that need no display (the daemon's `update` driven directly): `close_request_with_hide_keeps_state`, `reopen_uses_saved_placement`, `no_window_still_updates`.
- [ ] **Step 2:** commit `spike(ui): daemon window lifecycle`; report success, or stop and report (fallback above).

### Task 2: Spike — tray on Linux: StatusNotifierItem, host detection, a private-bus harness

**Closes:** — **Depends on:** — **Time box:** two days. Two crates' manifests (`fluxer-platform`, workspace) because it decides a dependency.

**Files:**
- Create: `crates/fluxer-platform/examples/tray_sni.rs`, `crates/fluxer-platform/tests/tray_session_bus.rs` (with its fake `org.kde.StatusNotifierWatcher` and host, modelled on `tests/notify_session_bus.rs`)
- Modify: `crates/fluxer-platform/Cargo.toml`, `Cargo.toml`, `deny.toml` (only if `ksni` is chosen: `Unlicense` for that crate), README

**Interfaces:**
- Decides and records: **`ksni` 0.3** (zbus 5, Unlicense) against **the client's own item over zbus 6** (`org.kde.StatusNotifierItem` + `com.canonical.dbusmenu`: properties `Category`, `Id`, `Title`, `Status`, `IconPixmap`, `ToolTip`, `Menu`; methods `Activate`, `SecondaryActivate`, `ContextMenu`, `ProvideXdgActivationToken`; `GetLayout`, `Event`, `AboutToShow`). Criteria: `cargo deny` green, no GTK, pixmap icons (no icon theme lookup), a menu with radio items, separators and a submenu, updates without flicker, the activation token reaching the client, detection of "no watcher" and "no host", a host that appears later.
- Produces: the harness (reused by Task 21): starts a private `dbus-daemon`, a fake watcher and host; asserts registration, the item's properties, the menu layout, `Activate` and a menu click coming back.
- Findings in the README: behaviour on KDE Plasma 6 (by hand), and from documentation for GNOME with and without the AppIndicator extension and for waybar; what `Activate` does on each.

- [ ] **Step 0:** the example shows an icon with a three-row menu on this machine.
- [ ] **Step 1:** `tray_registers_and_exposes_menu`, `activate_and_menu_click_come_back`, `no_watcher_is_reported`, `no_host_is_reported`, `host_appearing_later_registers`.
- [ ] **Step 2:** commit `spike(platform): tray over StatusNotifierItem`; report the choice.

### Task 3: Spike — Wayland global shortcuts through the portal

**Closes:** — **Depends on:** — **Time box:** two days.

**Files:**
- Create: `crates/fluxer-platform/examples/portal_shortcuts.rs`, `crates/fluxer-platform/tests/portal_shortcuts_bus.rs` (fake `org.freedesktop.portal.Desktop` with `GlobalShortcuts` v1 and v2 and `host.portal.Registry`)
- Modify: `crates/fluxer-platform/Cargo.toml` (`ashpd` 0.14, Linux only, no default features beyond what is needed), `Cargo.toml`, `deny.toml` if needed, README

**Interfaces:**
- Proves with `ashpd`: `Registry.Register("flaxative")` before any other portal call (and what happens without an installed `flaxative.desktop`), `CreateSession`, `ListShortcuts`, `BindShortcuts` with ids `voice_toggle_mute`, `voice_push_to_talk` and a preferred trigger, `Activated` / `Deactivated` as press and release, `ShortcutsChanged`, `ConfigureShortcuts` when version ≥ 2, the session surviving a portal restart or not.
- Records by hand on this machine (KDE Plasma 6 Wayland): the dialog, where the keys are changed, **hold behaviour** — whether `Deactivated` arrives on release, what tapping another key during a hold does (KDE bug 484525), a trigger with modifiers, a mouse button as trigger. From documentation: GNOME 48+, Hyprland (`hyprctl globalshortcuts`), Sway and COSMIC (no portal interface).
- Produces the fake portal harness for Task 28.

- [ ] **Step 0:** the example binds two shortcuts and prints `press <id>` / `release <id>` (ids only, never keys).
- [ ] **Step 1:** `registers_before_first_call`, `bind_then_activated_and_deactivated`, `empty_bind_answer_is_denied`, `shortcuts_changed_reported`, `configure_only_on_v2`, `portal_restart_detected`.
- [ ] **Step 2:** commit `spike(platform): global shortcuts portal`; report, with the measured hold behaviour.

### Task 4: Spike — raising a Wayland window with an activation token

**Closes:** — **Depends on:** 1. **Time box:** one day. Touches `fluxer-ui` (example) and `fluxer-platform` (the call), because the token and the surface meet there.

**Files:**
- Create: `crates/fluxer-platform/examples/wayland_activate.rs`
- Modify: README (findings)

**Interfaces:**
- Proves or refutes: from a window's raw handles (`raw-window-handle` Wayland display and surface, as `window::run` gives them), bind `xdg_activation_v1` on a second queue of the same `wl_display` and call `activate(token, surface)`; with a token from (a) `XDG_ACTIVATION_TOKEN` of a second launch, (b) the notification server's `ActivationToken` signal (does `notify-rust` expose it; if not, a zbus match rule on the bus the notifier uses), (c) SNI `ProvideXdgActivationToken`.
- Records what KDE does with a valid, an expired and no token, and what `window::request_user_attention` and a freshly opened window do instead.

- [ ] **Step 0–1:** the example raises its own minimised or covered window when started a second time; findings written.
- [ ] **Step 2:** commit `spike(platform): Wayland activation`; report.

### Task 5: Spike — overlay technique (for sub-project 11)

**Closes:** — (reports into #705). **Depends on:** — **Time box:** two days.

**Files:**
- Create: `crates/fluxer-platform/examples/{overlay_x11.rs,overlay_layer_shell.rs,overlay_windows.rs}`
- Modify: README (an "Overlay spike" section, removed when sub-project 11 lands)

**Interfaces:**
- Each example shows a fixed 320×200 RGBA bitmap (`tiny-skia`, in the tree) in a corner, click-through, never focused: X11 override-redirect ARGB window with an empty XFixes input shape (`x11rb`); Wayland `zwlr_layer_shell_v1` overlay layer, empty input region, keyboard interactivity none, `wl_shm` buffer (`smithay-client-toolkit`, in the tree through winit — as a dev-dependency only); Windows layered window with `UpdateLayeredWindow` (`windows` crate; compiled, not run).
- Records by hand: above a fullscreen `glxgears` / `vkcube` on X11 and on KDE Wayland (native and XWayland client), with a compositor and without; redraw cost; whether the game keeps direct scanout. From documentation: Sway, Hyprland, GNOME (no layer-shell; does the X11 window through XWayland stay above an XWayland game), gamescope.
- Nothing here is linked into the client.

- [ ] **Step 0–1:** examples and findings; a comment on #705 with the table "technique × what it stayed above".
- [ ] **Step 2:** commit `spike(platform): overlay windows`.

---

## Phase 1 — Core

### Task 6: `fluxer-core` shell ports: settings, actions, events, effects, state skeleton

**Closes:** — **Depends on:** —

Interfaces first: every later task compiles against these and adds behaviour behind them. New variants of `Effect` and `WindowCommand` break the exhaustive matches in `apps/fluxer/src/runtime.rs` and `crates/fluxer-ui/src/app.rs`: this task adds one do-nothing arm to each (the only lines it changes outside `fluxer-core`), which Tasks 32 and 33 replace.

**Files:**
- Create: `crates/fluxer-core/src/shell/{mod.rs,settings.rs,ports.rs}`
- Modify: `crates/fluxer-core/src/{lib.rs,app.rs,event.rs,effect.rs,persist.rs}`, `apps/fluxer/src/runtime.rs` and `crates/fluxer-ui/src/app.rs` (one arm each), README
- Test: `crates/fluxer-core/tests/shell_ports.rs`

**Interfaces:**
- Produces: `ShellSettings` (spec §5.1; defaults `show_tray_icon: true, close_to_tray: true, minimize_to_tray: false, start_minimized: false, remember_window_state: true, colored_tray_icon: false, dark_taskbar_badge: false, autostart: false, unread_badge: true, input_hook: Auto, direct_input: false, portal_consent: Unset, status_api_control: false`), `ShellSettingKey` with `ALL` and `ShellSettings::{stored, apply_stored}` in the style of `VoiceSettings::stored`, `normalize()` (no tray icon → the three tray behaviours off, `DC/DesktopConfig.ts:424-428`); `LocalSettings::shell: Box<ShellSettings>`.
- `ShellAction` (`SetSetting(ShellSettingChange)`, and empty-bodied groups later tasks fill: `Tray(TrayAction)`, `Window(WindowRequest)`, `Link(String)`, `Task(ShellTask)`, `Keybind(KeybindAction)`, `SystemShortcuts(SystemShortcutsAction)`), `ShellEvent` (`TrayAvailability(TrayAvailability)`, `Instance(InstanceMessage)`, `Autostart(AutostartState)`, `Displays(Vec<Rect>)`, `Shortcut(ShortcutEvent)`, `ShortcutInput(ShortcutInput)`, `Backend(BackendStatus)`, `SoundAllowed(bool)`, `Session(SessionEvent::{Locked, Unlocked, Suspending})`), `ShellCommand` (`Tray(TrayModel) | RemoveTray | SetAutostart(bool) | SetBadge(BadgeState) | Shortcuts(ShortcutsCommand) | InstallDesktopEntry | Restart | Quit`), `WindowCommand` gains `Show`, `Hide`, `Close`, `Attention`, `StopAttention`, `Quit`, `Activate(ActivationToken)` — appended; the existing `Raise` keeps its shape.
- The types named above exist with their final field shapes (`TrayModel`, `TrayItem`, `TrayAction`, `TrayAvailability`, `InstanceMessage`, `ShellTask`, `AutostartState`, `BadgeState`, `ShortcutAction`, `KeyCombo`, `ShortcutInput`, `ShortcutEvent`, `BackendKind`, `BackendStatus`, `ActivationToken` — a string newtype whose `Debug` prints `…`); reducers are stubs that change nothing. `App::shell: ShellState`.

- [ ] **Step 1: failing tests**: `defaults_are_the_originals_but_autostart`, `no_tray_icon_turns_tray_behaviours_off`, `stored_round_trip_every_key`, `all_arrays_are_exhaustive` (one per `ALL`), `key_types_debug_print_no_value`, `stub_reducers_change_nothing`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): shell ports`.

### Task 7: `fluxer-platform` settings: `[shell]`, `[keybinds]`, `[notifications]`

**Closes:** — **Depends on:** 6

**Files:**
- Modify: `crates/fluxer-platform/src/settings.rs`, README
- Test: `crates/fluxer-platform/tests/settings_shell.rs`

**Interfaces:**
- Consumes: `ShellSettings::stored`, and (as opaque stored values until Tasks 11 and 14 land) `Keybinds::stored` / `NotificationPrefs::stored` — the task defines the TOML shape (spec §5.4) and reads and writes whatever `stored()` lists, so later tasks add keys without touching this file.
- Produces: tables read value by value (a wrong type costs that value), absent tables → defaults, the existing `[window]` unchanged; the one-time copy of `[voice.settings].ptt_key` into `[keybinds].voice_push_to_talk` when the latter is absent.

- [ ] **Step 1: failing tests**: `file_without_tables_loads_defaults`, `round_trip`, `bad_value_costs_only_itself`, `unknown_keys_ignored`, `previous_version_reads_new_file` (a copy of today's `SettingsFile`), `ptt_key_migrated_once`, `bindings_never_in_debug_or_error`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(platform): shell, keybind and notification settings tables`.

### Task 8: `fluxer-core` tray model and actions

**Closes:** — **Depends on:** 6

**Files:**
- Create: `crates/fluxer-core/src/shell/tray.rs` · Modify: `shell/mod.rs`, README · Test: `crates/fluxer-core/tests/shell_tray.rs`

**Interfaces:**
- Produces: `tray_model(app) -> Option<TrayModel>` (`None`: icon off or `--no-tray`): tooltip (`D/DesktopTray.ts:312-315`), `indicator: bool`, `appearance: Colored | Mono`, and the menu in the original's order (spec §6) with `TrayItem::{Action { label, action, enabled }, Radio { label, action, checked }, Submenu { label, items }, Separator }`; strings from `D/MainI18n.ts:57-117`. `TrayAction::{ToggleWindow, ShowWindow, OpenSettings, SetStatus(UserStatus), ToggleMute, ToggleDeafen, DisconnectVoice, UpdateNow, CheckForUpdates, CopyBuildInfo, Restart, Quit}` reduced to existing actions and `ShellCommand`s. `Effect::Shell(Tray(model))` emitted only when the model changed. `ShellEvent::TrayAvailability` stored; a hidden window with a tray that went away is shown (`D/DesktopTray.ts:594-600`).

- [ ] **Step 1: failing tests**: table `menu_rows_per_state` (logged out, logged in, in voice muted / deafened, in a named channel and a DM call, update ready, hidden window), `status_radio_follows_presence`, `tooltip_per_badge`, `model_emitted_only_on_change`, `every_action_maps`, `tray_lost_while_hidden_shows_window`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): tray model`.

### Task 9: `fluxer-core` window rules: close, minimise, start, placement

**Closes:** — **Depends on:** 6

**Files:**
- Create: `crates/fluxer-core/src/shell/window.rs` · Modify: `shell/mod.rs`, `persist.rs` (`WindowSettings::default` height 800), README · Test: `crates/fluxer-core/tests/shell_window.rs`

**Interfaces:**
- Produces: `on_close_request(app) -> WindowCommand` (`Hide` | `Quit`), `on_minimized(app) -> Option<WindowCommand>`, `opens_at_start(app, launch: &Launch) -> bool` (`--autostart` ∧ start minimised ∧ tray available → false; the tray's availability may arrive later: a 3 s grace, then the window opens), `restore(saved, &[Rect]) -> WindowPlacement { size, position: Option<_>, maximized }` with the original's checks (`D/Window.ts:189-277`: 32 px inset intersection, oversize maximised → centred default, no displays known → size only), `WindowRequest::{Moved, Resized, Maximized(bool), Shown, Hidden}` → a `PersistOp::SaveSettings` 500 ms after the last change (through `Effect::Schedule`) and on close; "Remember size & position" off resets the stored state; `Launch { autostart, reset_window_state, no_tray }`.

- [ ] **Step 1: failing tests**: table `close_and_minimise_decisions` (settings × availability), `start_hidden_only_with_autostart_tray_and_setting`, `start_shows_after_grace_without_tray`, table `restore_per_display_layout` (single, two side by side, a display removed, a 4K scaled, maximised oversize, none known), `save_is_debounced`, `remember_off_resets`, `fullscreen_not_saved`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): window rules`.

### Task 10: `fluxer-core` instance messages, tasks and links

**Closes:** — **Depends on:** 6

**Files:**
- Create: `crates/fluxer-core/src/shell/{instance.rs,links.rs}` · Modify: `shell/mod.rs`, README · Test: `crates/fluxer-core/tests/{shell_links.rs,shell_instance.rs}`

**Interfaces:**
- Produces: `InstanceMessage::{Activate { token }, OpenUrl(String), Task(ShellTask), UpdateRelaunch}` with `encode` / `decode` (JSON, at most 4 KiB, unknown kinds refused), `ShellTask::{OpenSettings}` (`ALL`); what each does in the running client (raise, then the link or task); `links::parse(&str) -> Result<DeepLink, LinkError>` (schemes `fluxer`, `flaxative`; the validation of `D/DeepLinks.ts:15-138`; routes of spec §10.3 from `feat/navigation/utils/DeepLinkUtils.ts:78-124`), `DeepLink::{Invite(code), User(id), Channel { guild, channel, message }, Dms, Settings(SettingsTab), Unknown}` → existing actions; duplicate within 1.5 s dropped; one pending link kept while logged out and run after login; `LinkError` and logs carry the route kind only.

- [ ] **Step 1: failing tests**: table `routes_accepted`, table `rejections` (each forbidden host and query key in every case and separator variant, forbidden characters, over-long, other schemes), `invite_opens_modal_never_joins`, `duplicate_suppressed`, `pending_link_runs_after_login`, `message_codec_round_trip_and_limits`, proptests `arbitrary_link_never_panics`, `arbitrary_message_bytes_never_panic`, `no_url_text_in_debug`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): instance messages and links`.

### Task 11: `fluxer-core` keybinds: actions, combos, matcher, holds

**Closes:** — **Depends on:** 6

**Files:**
- Create: `crates/fluxer-core/src/shell/keybinds.rs` · Modify: `shell/mod.rs`, `crates/fluxer-core/src/voice/{transmit.rs,settings.rs}`, README · Test: `crates/fluxer-core/tests/shell_keybinds.rs`

**Interfaces:**
- Produces: `ShortcutAction` (spec §8.1; `ALL`, `id()` = the original's ids, `label()`, `kind() -> Press | Hold`, `global_capable()`, `default_combos()`), `KeyCombo { code, key, ctrl, alt, shift, meta, mouse_button, modifier_only, both_sides, global }`, `Keybinds { custom: map action → Vec<KeyCombo> }` with `stored` / `apply_stored`, `effective(action)`.
- The matcher as `D/GlobalShortcutMatcher.ts`: `Matcher::feed(&ShortcutInput) -> Vec<ShortcutEvent>` (modifier rule, layout key, modifier-only and both sides committed on release, release keyed on the pressing key, `reset()` releasing everything). `armed(app) -> set` (holds per transmit mode, `feat/app/keybindings/utils/RuntimeKeybinds.ts:29-36`). `conflicts(&Keybinds) -> Vec<(action, action)>` (`combosLooseEqual`).
- Hold sources (`feat/input/state/HoldSources.ts`): `voice::transmit` takes `HoldSource::{Window, Global}` presses for `PushToTalk` and `PushToMute`; the release delay applies when the last push-to-talk source lets go; `PushToMute` → `targetMute = held || self_mute`. `UserAction::PttKey` stays as the window source. `VoiceSettings::ptt_key` reads and writes the first custom `PushToTalk` combo.
- `ShortcutEvent { action, pressed }` → `ToggleSelfMute`, `ToggleSelfDeaf`, `LeaveVoice`, the transmit-mode toggle, the holds; `ShellEvent::Session(Locked | Suspending)` and `Backend(Stopped)` release everything.
- `KeybindAction::{Record(action), Captured(KeyCombo), Clear(action, index), SetGlobal(action, index, bool), ResetDefaults(action), CancelRecord}`.

- [ ] **Step 1: failing tests**: `actions_have_original_ids_and_defaults`, table `matcher_cases` (bare key with modifiers held, exact modifiers, layout key, numpad, mouse buttons, modifier-only, both sides, release after modifier change), `only_mode_holds_armed`, `ptt_release_delay_only_on_last_source`, `push_to_mute_ors_with_self_mute`, `conflicts_found`, `ptt_key_setting_is_first_combo`, `lock_and_backend_stop_release_all`, proptest `any_input_sequence_then_reset_leaves_nothing_held`, `combo_debug_prints_no_key`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): keybind model and matcher`.

### Task 12: `fluxer-core` system-wide shortcut state machine

**Closes:** — **Depends on:** 11

**Files:**
- Create: `crates/fluxer-core/src/shell/system_shortcuts.rs` · Modify: `shell/mod.rs`, README · Test: `crates/fluxer-core/tests/shell_system_shortcuts.rs`

**Interfaces:**
- Produces: `choose_backend(&Env) -> BackendKind` (`D/GlobalShortcutsEngine.ts:376-398`; `Env { os, session: X11 | Wayland | XWayland, desktop: Kde { major } | Gnome | Hyprland | Other, input_hook, direct_input, keyboard_readable, portal: Unknown | Absent | V1 | V2 }`); `ShortcutsCommand::{Start(kind), Stop, SetBindings(Vec<(action, KeyCombo)>), PortalBind, PortalConfigure, Capture(bool)}` — a back end is asked for only while a global binding exists or the recorder is open; the portal machine of `D/LinuxGlobalShortcutsPortal.ts` (consent `Unset | Granted | Declined`; states `NotSetUp, Binding, Bound { triggers }, Declined, Unsupported, Error(kind), Reconnecting`; bind denied on GNOME → declined, elsewhere → unsupported; Plasma 5 → unsupported; auto-configure after the first bind when every trigger is empty and the desktop is not Hyprland; back-off 1/2/5/10/30 s); `panel(app) -> SystemShortcutsPanel` (title, body, buttons, per-action hint, the Hyprland lines, the direct-input switch and its five texts, the GNOME hold warning) and `ptt_notice(app) -> Option<String>` — every string from `feat/user/components/modals/tabs/components/SystemShortcutsSection.tsx` and `keybinds_tab/SystemShortcutRowHint.tsx`; the KDE push-to-talk recommendation (new string, spec §8.3); the Windows elevated-window note (new string).

- [ ] **Step 1: failing tests**: table `backend_per_env`, `no_backend_without_bindings_or_recorder`, table `portal_transitions`, `denied_differs_gnome_and_others`, `plasma5_unsupported`, `autoconfigure_rule`, `backoff_sequence`, table `panel_strings_per_state_and_desktop`, `ptt_notice_per_state`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): system-wide shortcut states`.

### Task 13: `fluxer-core` badge, attention, sound gate

**Closes:** — **Depends on:** 6

**Files:**
- Create: `crates/fluxer-core/src/shell/badge.rs` · Modify: `shell/mod.rs`, `crates/fluxer-core/src/notifications.rs`, README · Test: `crates/fluxer-core/tests/shell_badge.rs`

**Interfaces:**
- Produces: `badge(app) -> BadgeState::{None, Dot, Count(u32)}` (`feat/app/components/AppBadgeCount.ts`: mentions + incoming friend requests; `Dot` only with "Enable unread message badge"); `Effect::Shell(SetBadge)` on change; a notification while the window is unfocused or hidden also emits `WindowCommand::Attention`, focus emits `StopAttention`; `sound_allowed` (from `ShellEvent::SoundAllowed`, true until told) consulted where the store decides a sound plays.

- [ ] **Step 1: failing tests**: table `badge_cases`, `muted_channels_do_not_count` (as the read-state selectors), `badge_emitted_only_on_change`, `attention_on_notification_when_unfocused_or_hidden`, `focus_stops_attention`, `sound_gate_blocks_sounds_not_notifications`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): badge and attention`.

### Task 14: `fluxer-core` notification settings: inactive timeout, mention preference, sounds

**Closes:** — **Depends on:** 6

**Files:**
- Create: `crates/fluxer-core/src/shell/notif_prefs.rs` · Modify: `shell/mod.rs`, `crates/fluxer-core/src/{presence.rs,persist.rs}`, README · Test: `crates/fluxer-core/tests/shell_notif_prefs.rs`

**Interfaces:**
- **Step 0:** list the sounds the client plays today and where their volume is decided (`AudioCommand`, `voice`, `chat`); the list goes into the PR and into `NotificationSound::ALL`.
- Produces: `NotificationPrefs { master_volume: u8 (0–200, default 100), all_disabled: bool, disabled: set<NotificationSound> }` with `stored`; `sound_volume(app, sound) -> Option<f32>` used by every place a notification sound is emitted; `SetAfkTimeout(seconds)` (60–600 in minutes, `notifications_tab/PushSettings.tsx`) and `SetMentionPreference(flags)` (`MentionPreferenceTab.tsx`) as optimistic `PatchUserSettings` with revert; `notifications_page(app) -> NotificationsPageModel` (sections General, Mention preference, Sounds; strings from `notifications_tab/*.tsx`).

- [ ] **Step 1: failing tests**: `master_volume_scales_and_clamps`, `disable_all_and_per_sound`, `afk_timeout_patch_and_revert`, `mention_preference_patch_and_revert`, `page_model_strings`, `stored_round_trip`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): notification preferences`.

### Task 15: `fluxer-core` status payload gaps and companion control

**Closes:** — (#734 is closed by Task 31) **Depends on:** 6

**Files:**
- Modify: `crates/fluxer-core/src/selectors/voice_status.rs`, `crates/fluxer-core/src/shell/mod.rs` (a `companion.rs`), README · Test: `crates/fluxer-core/tests/voice_status.rs` (extended), `shell_companion.rs`

**Interfaces:**
- Produces (#734, against `feat/platform/utils/DesktopVoiceStatusBridge.ts:65-144`): `self_video` / `self_stream` from the local switches; the local participant's `camera_on` / `streaming` from the switches before the echo; `avatar_url` for a default avatar as `AvatarRef::Default(index)` resolved by the server task into a loopback URL (the selector takes the base as a parameter, no I/O).
- `CompanionOp::{SetMute(bool), SetDeaf(bool), ToggleMute, ToggleDeaf, Disconnect}` → the existing actions, only when `ShellSettings::status_api_control`; otherwise ignored; `companion_section(app)` gains the switch "Let companion apps control your voice" (new string) and the port warning "The status API can't start because another program is using port {port}." (`DesktopStatusApiSection.tsx`).

- [ ] **Step 1: failing tests**: `self_stream_follows_local_share`, `local_camera_and_stream_before_echo`, `default_avatar_gets_local_url`, `control_ops_only_when_enabled`, `set_mute_is_idempotent`, `port_warning_shown_when_bind_failed`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): status payload gaps and companion control`.

### Task 16: `fluxer-core` autostart

**Closes:** — **Depends on:** 6

**Files:**
- Create: `crates/fluxer-core/src/shell/autostart.rs` · Modify: `shell/mod.rs`, README · Test: `crates/fluxer-core/tests/shell_autostart.rs`

**Interfaces:**
- Produces: `AutostartState::{Off, On, Stale, DisabledBySystem, Unavailable(AutostartUnavailable::{DevelopmentBuild, NotInstalled})}`; `reconcile(desired, actual) -> Option<ShellCommand>` (on + `Off` or `Stale` → `SetAutostart(true)`; off + `On` → `SetAutostart(false)`; `DisabledBySystem` is left alone and shown); `desktop_model(app) -> DesktopSettingsModel` rows: "Launch Flaxative at login", "Start minimized" (disabled unless autostart and the tray icon are on, `DesktopSettingsTab.tsx:176-199`), "Show tray icon", "Use colored tray icon", "Minimize to tray", "Close to tray", "Remember size & position", "Use dark taskbar badge" (Windows), each with its note when unavailable (spec §6, §7.3).

- [ ] **Step 1: failing tests**: table `reconcile_cases`, `disabled_by_system_not_overwritten`, `start_minimized_needs_autostart_and_tray`, `rows_per_os_and_availability`, `unavailable_reasons_have_text`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): autostart and the Desktop settings model`.

---

## Phase 2 — Platform

### Task 17: `fluxer-platform` single instance

**Closes:** — (#754: the lock and second-instance items) **Depends on:** 10

**Files:**
- Create: `crates/fluxer-platform/src/single_instance/{mod.rs,unix.rs,windows.rs}` · Modify: `lib.rs`, `crates/fluxer-platform/src/update/` (release the update lock before a relaunch; the lock file opened close-on-exec), `Cargo.toml` (tokio `net`), README · Test: `crates/fluxer-platform/tests/single_instance.rs`

**Interfaces:**
- Produces: `acquire(scope: &Path) -> io::Result<Instance>`; `Instance::Primary(InstanceListener)` (`next() -> (InstanceMessage, Reply)`; `Reply::{ok, busy}`; `close()` releases at once) or `Instance::Secondary(InstanceSender)` (`send(&InstanceMessage, timeout) -> SendOutcome::{Ok, Busy, NoAnswer}`); `wait_and_acquire(scope, limit)`; `wait_for_pid_exit(pid, limit)`.
- Unix: `flock` on `<runtime>/flaxative/<scope hash>.lock`, socket beside it; the directory 0700 (created, or refused if owned by someone else or wider), the socket 0600, the peer's uid checked (`SO_PEERCRED`), a stale socket replaced only while holding the lock; without `XDG_RUNTIME_DIR`, the data directory. Windows: mutex `Local\Flaxative-<scope hash>`, pipe `\\.\pipe\flaxative-<user SID>-<scope hash>` created with `first_pipe_instance(true)`, `reject_remote_clients(true)` and a security descriptor for the current user only. Frames: 4-byte length + JSON, at most 4 KiB, one message per connection, 2 s read limit.

- [ ] **Step 1: failing tests** (temp runtime dir; the pipe tests `cfg(windows)`, run by the Windows runner): `first_is_primary_second_is_secondary`, `message_arrives_and_is_answered`, `busy_answer`, `oversize_and_malformed_refused`, `slow_sender_times_out`, `stale_socket_replaced`, `wide_runtime_dir_refused`, `uid_check` (the predicate), `released_on_close_and_on_drop`, `relaunch_waits_for_pid_then_acquires`, `update_lock_not_inherited`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(platform): single instance`.

### Task 18: `fluxer-platform` desktop entry and URL scheme

**Closes:** — **Depends on:** —

**Files:**
- Create: `crates/fluxer-platform/src/desktop_entry/{mod.rs,linux.rs,windows.rs,registry.rs}` · Modify: `lib.rs`, README · Test: `crates/fluxer-platform/tests/desktop_entry.rs`

**Interfaces:**
- Produces: `Launch { executable: PathBuf, appimage: Option<PathBuf>, installed: bool }` (`Launch::detect(&ProcessEnv, &current_exe)`, reusing `update::detect_install`); `desktop_entry::install(&Launch, &XdgDirs) -> Outcome::{Written, UpToDate, Skipped(reason)}` writing `applications/flaxative.desktop` (the packaged file's keys, `Exec="<path>" %U`, `MimeType=x-scheme-handler/flaxative;[x-scheme-handler/fluxer;]`, `Actions=open-settings;` with `Exec … --task open-settings`, a digest comment) and hicolor icons; skipped for development builds, when a system entry exists, when the file was edited by hand, with `FLAXATIVE_DISABLE_DESKTOP_FILE=1` (`D/LinuxDesktopEntry.ts:101-178,305-382`); `scheme_owner(scheme) -> Ours | Other | None` (`xdg-mime query default`), `claim(scheme)`; a path containing a quote, a newline or `%` is refused.
- `registry::Registry` trait (get / set / delete string and binary values under HKCU) with `SystemRegistry` (Windows) and `MemoryRegistry` (tests, every OS); Windows `url_scheme::{owner, register}` under `Software\Classes\<scheme>` (`URL Protocol`, `shell\open\command` = `"<exe>" --url "%1"`).

- [ ] **Step 1: failing tests** (temp `XDG_DATA_HOME`): `writes_entry_with_expected_keys`, `idempotent`, `repairs_stale_exec`, `hand_edited_file_left_alone`, `system_entry_skips`, `odd_paths_refused`, `fluxer_scheme_only_when_free`, `windows_scheme_values` (memory registry), `windows_scheme_not_stolen`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(platform): desktop entry and URL scheme`.

### Task 19: `fluxer-platform` autostart

**Closes:** — **Depends on:** 16, 18 (`Launch` and the `Registry` trait)

**Files:**
- Create: `crates/fluxer-platform/src/autostart/{mod.rs,linux.rs,windows.rs}` · Modify: `lib.rs`, README · Test: `crates/fluxer-platform/tests/autostart.rs`

**Interfaces:**
- Produces: `Autostart` trait `{ state() -> AutostartState, enable(&Launch), disable() }`, `system_autostart()`, `FakeAutostart`. Linux: `$XDG_CONFIG_HOME/autostart/flaxative.desktop` (`D/Autostart.ts:362-381`), state as `:472-483`, `Stale` when the command is gone. Windows: `Run` value `Forked.Flaxative` = `"<stub or exe>" --autostart` (`D/Autostart.ts:117-143`), `StartupApproved\Run` read (first byte 3 → `DisabledBySystem`), never written.

- [ ] **Step 1: failing tests**: `enable_writes_file_and_state_is_on`, `hidden_or_missing_command_is_off_or_stale`, `disable_removes`, `exec_uses_appimage_path`, `development_build_unavailable`, Windows through the memory registry: `run_value_written_with_stub_path`, `startup_approved_disabled_reported`, `disable_deletes_only_our_value`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(platform): autostart`.

### Task 20: `fluxer-platform` tray trait, icons, fake

**Closes:** — **Depends on:** 8

**Files:**
- Create: `crates/fluxer-platform/src/tray/{mod.rs,icon.rs,fake.rs}` · Modify: `lib.rs`, README · Test: `crates/fluxer-platform/tests/tray_icon.rs`

**Interfaces:**
- Produces: `Tray` trait `{ set(&TrayModel) -> Result<(), TrayError>, remove() }`, `TrayEvent::{Activate { token }, ShowRequested, Item(TrayAction), Availability(TrayAvailability)}` delivered to a `TraySink` (`Arc<dyn Fn(TrayEvent) + Send + Sync>`), `system_tray(sink) -> Box<dyn Tray>` (`Unsupported` until Tasks 21 and 22), `FakeTray` recording models and able to emit events; `icon::render(Appearance::{Colored, White, Black}, indicator, size) -> RgbaImage` from the packaged logo (rasterised with the SVG renderer already in the tree), the monochrome cut-out and the dot as `D/TrayIconImage.ts:14-123`, sizes 16, 22, 24, 32, 48, 64.

- [ ] **Step 1: failing tests**: `mono_is_single_colour_with_alpha`, `dot_is_top_right_red_with_gap`, `no_dot_without_indicator`, `sizes_render`, `fake_records_and_emits`, `menu_flattening_keeps_order_and_ids` (the id ↔ `TrayAction` table both back ends use).
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(platform): tray trait and icons`.

### Task 21: `fluxer-platform` tray on Linux (StatusNotifierItem)

**Closes:** — **Depends on:** 2, 20

**Files:**
- Create: `crates/fluxer-platform/src/tray/linux.rs` · Modify: `tray/mod.rs`, `Cargo.toml`, README · Test: `crates/fluxer-platform/tests/tray_session_bus.rs` (Task 2's harness, extended)

**Interfaces:**
- Consumes: Task 2's decision and harness. Produces: the Linux `Tray`: item id `flaxative`, category `Communications`, `IconPixmap` at several sizes, tooltip, the dbusmenu built from `TrayModel` (radio group, submenu, separators), diffed updates; `Activate` → `TrayEvent::Activate` with the token of `ProvideXdgActivationToken` if one came; availability from the watcher's presence and `IsStatusNotifierHostRegistered`, re-registering when the watcher restarts; its own thread and bus connection.

- [ ] **Step 1: failing tests** (private bus): `registers_with_properties`, `menu_layout_matches_model`, `radio_and_submenu`, `update_changes_only_what_changed`, `activate_and_click`, `availability_transitions`, `watcher_restart_reregisters`, `remove_unregisters`; opt-in `FLUXER_DESKTOP_TESTS`: `tray_click_round_trip` (a person clicks within 60 s).
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(platform): tray on Linux`.

### Task 22: `fluxer-platform` tray on Windows

**Closes:** — **Depends on:** 20

**Files:**
- Create: `crates/fluxer-platform/src/tray/windows.rs` · Modify: `tray/mod.rs`, `Cargo.toml` (`tray-icon` 0.26, `cfg(windows)`), `Cargo.toml` (workspace), `deny.toml` if needed, README

**Interfaces:**
- Produces: the Windows `Tray` on a dedicated thread with a message loop (`tray-icon` needs one on its thread); icon appearance `Black` when `AppsUseLightTheme` (read through the `Registry` trait; re-read on `WM_SETTINGCHANGE`), left click → `Activate`, double click → `ShowRequested`, right click → the menu built from `TrayModel`; re-added after an Explorer restart (the crate handles `TaskbarCreated`). Everything decidable without Win32 (menu id table, appearance choice from a registry value) is in `tray/mod.rs` and tested on every OS.

- [ ] **Step 1: failing tests** (every OS): `appearance_from_theme_value`, `menu_ids_stable`; Windows-only compile tests. The PR lists the manual checks (icon, dot, light and dark task bar, each menu row, Explorer restart).
- [ ] **Step 2–5:** FAIL → implement → PASS on both runners → commit `feat(platform): tray on Windows`.

### Task 23: `fluxer-platform` badge, displays and sound state on Linux

**Closes:** — **Depends on:** 13

**Files:**
- Create: `crates/fluxer-platform/src/{badge/{mod.rs,linux.rs,fake.rs},displays/{mod.rs,linux.rs},notify/state_linux.rs}` · Modify: `lib.rs`, `notify/mod.rs`, `Cargo.toml` (`x11rb` `randr`), README · Test: `crates/fluxer-platform/tests/{badge_session_bus.rs,notify_state_bus.rs}`

**Interfaces:**
- Produces: `Badge` trait `{ set(BadgeState) }`, `FakeBadge`, `system_badge(window: Option<WindowRef>)`; Linux: signal `com.canonical.Unity.LauncherEntry.Update("application://flaxative.desktop", { "count": x, "count-visible": b, "urgent": b })` (the signature checked against Plasma's `smartlauncherbackend.cpp` before relying on it; recorded in the README). `displays() -> Vec<Rect>`: RandR work areas on X11, empty on Wayland. `notify::sound_allowed()`: the notification server's `Inhibited` property over zbus (the original shells out to `gdbus`; `D/NotificationState.ts:197-244`), GNOME `org.gnome.desktop.notifications show-banners` through the settings portal when present; true when unknown.

- [ ] **Step 1: failing tests** (private bus): `count_dot_and_none_signals`, `inhibited_true_blocks`, `no_server_allows`, `displays_empty_without_x11`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(platform): launcher badge, displays, notification state (Linux)`.

### Task 24: `fluxer-platform` badge, displays and notification state on Windows

**Closes:** — **Depends on:** 13, 23 (the traits live in Task 23's `badge/mod.rs` and `displays/mod.rs`; this task adds the Windows files)

**Files:**
- Create: `crates/fluxer-platform/src/{badge/{windows.rs,image.rs},displays/windows.rs,notify/state_windows.rs}` · Modify: README · Test: `crates/fluxer-platform/tests/badge_image.rs`

**Interfaces:**
- Produces: `badge::image::render(BadgeState, dark: bool, size) -> RgbaImage` (digits 1–9, "9+", a dot; every OS, pixel-tested); Windows `Badge`: `ITaskbarList3::SetOverlayIcon` on the `HWND` of `WindowRef` with an `HICON` made from the image, cleared with null, re-applied on `reapply()`; `displays()` from `EnumDisplayMonitors` (work areas, in the coordinates winit reports positions in); `sound_allowed()` from `SHQueryUserNotificationState` (`not-present`, `presentation-mode`, `quiet-time` → false; `D/NotificationState.ts:165-175`).

- [ ] **Step 1: failing tests**: `digits_and_dot_render`, `ten_or_more_is_9_plus`, `dark_variant`, table `notification_state_mapping` (pure). Manual list in the PR.
- [ ] **Step 2–5:** FAIL → implement → PASS on both runners → commit `feat(platform): task bar badge, displays, notification state (Windows)`.

### Task 25: `fluxer-platform` shortcut back-end trait, key tables, fake

**Closes:** — **Depends on:** 11

**Files:**
- Create: `crates/fluxer-platform/src/shortcuts/{mod.rs,keys.rs,fake.rs}` · Modify: `lib.rs`, README · Test: `crates/fluxer-platform/tests/shortcut_keys.rs`

**Interfaces:**
- Produces: `ShortcutBackend` trait `{ kind(), start(sink) -> Result<(), BackendError::{Permission, StartFailed, Unsupported}>, set_bindings(&[(ShortcutAction, KeyCombo)]) (the portal's only), capture(bool), stop() }`; `ShortcutSink` receiving `BackendOutput::{Input(ShortcutInput), Event(ShortcutEvent), Status(BackendStatus), Portal(PortalUpdate)}`; `FakeBackend` (scripted inputs); `system_backend(kind) -> Option<Box<dyn ShortcutBackend>>`.
- `keys`: DOM `code` ↔ evdev code, X11 keycode (evdev + 8), Windows scan code (+0xE000 extended) and virtual key; `layout_key`; mouse button numbering (`D/GlobalShortcutKeys.ts:559-616`, `N/linux-evdev/src/keymap.rs`, `N/linux-input-hook/src/{keymap.rs,mouse.rs}`, `N/windows-input-hook/src/{keymap.rs,windows_mouse.rs}`, `IPC/GlobalShortcutKeyNames.ts`); XDG trigger strings for the portal's preferred trigger (`D/GlobalShortcutKeys.ts:642-719`).

- [ ] **Step 1: failing tests**: `every_dom_code_round_trips_per_table`, `extended_scan_codes`, `mouse_buttons_3_and_4`, `layout_key_only_for_printables`, `xdg_trigger_strings` (vectors from the fork's own tests if it has them), `no_trigger_for_mouse_or_modifier_only`, `fake_backend_scripts`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(platform): shortcut back-end trait and key tables`.

### Task 26: `fluxer-platform` shortcuts on Windows (low-level hooks)

**Closes:** — **Depends on:** 25

**Files:**
- Create: `crates/fluxer-platform/src/shortcuts/hook_windows.rs` · Modify: `shortcuts/mod.rs`, `Cargo.toml` (`windows` features), README

**Interfaces:**
- Produces: a port of `N/windows-input-hook/src/lib.rs` without napi: one thread with a message loop, `SetWindowsHookExW(WH_KEYBOARD_LL)` and `WH_MOUSE_LL`, both procedures do nothing but copy the event into a bounded lock-free queue and `CallNextHookEx` (never block, never allocate, never log); modifiers from `GetKeyState` plus the key itself; scan code → `ShortcutInput`; `VK_PACKET` ignored; the watchdog (1 s tick; pointer moved and no event for 5 s → release held inputs, reinstall); one hook per process; `stop()` unhooks and joins; session lock (`WTSRegisterSessionNotification` on the thread's message window) and suspend (`WM_POWERBROADCAST`) → `BackendOutput::Status(Locked | Suspending)`.
- Everything decidable without Win32 (the event → `ShortcutInput` translation, the watchdog's decision, the held-set bookkeeping) is in functions tested on every OS.

- [ ] **Step 1: failing tests** (every OS): `translate_keyboard_events`, `translate_mouse_xbuttons`, `watchdog_decides_reinstall`, `held_set_released_on_reinstall`, `queue_overflow_drops_and_reports_reset`. Manual list in the PR (PTT in a windowed and a fullscreen game, an elevated window, hook survives an hour).
- [ ] **Step 2–5:** FAIL → implement → PASS on both runners → commit `feat(platform): global shortcuts on Windows`.

### Task 27: `fluxer-platform` shortcuts on X11 (XRecord)

**Closes:** — **Depends on:** 25

**Files:**
- Create: `crates/fluxer-platform/src/shortcuts/xrecord.rs` · Modify: `shortcuts/mod.rs`, `Cargo.toml` (`x11rb` `record`), README · Test: `crates/fluxer-platform/tests/shortcuts_x11.rs`

**Interfaces:**
- Produces: a port of `N/linux-input-hook/src/hook.rs`: two connections, a record context over all clients for KeyPress…ButtonRelease, the enable request on a worker thread, keyboard mapping refreshed on `MappingNotify`, modifiers from the event state, releases synthesised when the stream ends, a 2 s start limit; refused unless the session is pure X11 (`env.rs:18-20`) → `Unsupported`. The parsing of record data into `ShortcutInput` is a pure function.

- [ ] **Step 1: failing tests**: `parse_record_data` (captured byte vectors), `xwayland_refused`, `stream_end_releases`; opt-in `FLUXER_X11_TESTS=1` (Xvfb and `xdotool` present): `press_and_release_seen_while_unfocused`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(platform): global shortcuts on X11`.

### Task 28: `fluxer-platform` shortcuts on Wayland (portal)

**Closes:** — **Depends on:** 3, 18, 25

**Files:**
- Create: `crates/fluxer-platform/src/shortcuts/portal.rs` · Modify: `shortcuts/mod.rs`, README · Test: `crates/fluxer-platform/tests/portal_shortcuts_bus.rs` (Task 3's fake, extended)

**Interfaces:**
- Produces: the portal back end with `ashpd`: registers the app id once per connection (after Task 18's entry exists; `unregistered` reported), session with a fixed handle token, `ListShortcuts`, `BindShortcuts` on `ShortcutsCommand::PortalBind` (all global-capable actions, labels, preferred triggers; no timeout on the user's dialog), `ConfigureShortcuts` on v2, `Activated` / `Deactivated` → `BackendOutput::Event`, a repeated `Activated` without `Deactivated` ignored for holds and re-armed after 1.5 s for toggles (`D/LinuxGlobalShortcutsPortal.ts:462-475`), `ShortcutsChanged` → `PortalUpdate::Triggers` and releases, the portal's owner changing → `Reconnecting`; the **hold debounce**: a `Deactivated` of a hold action is delivered 60 ms later unless an `Activated` for it arrives first (KDE bug 484525; the constant named, the reason in the module doc). The state decisions stay in core (Task 12); this file only talks to the bus.

- [ ] **Step 1: failing tests** (private bus): `registers_then_creates_session`, `bind_sends_all_actions_with_triggers`, `activated_deactivated_map_to_events`, `hold_release_debounced_and_cancelled_by_press`, `toggle_rearmed_after_repeat`, `changed_triggers_reported_and_released`, `denied_bind_reported`, `portal_restart_reconnects`, `v1_has_no_configure`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(platform): global shortcuts through the portal`.

### Task 29: `fluxer-platform` shortcuts by direct input (evdev)

**Closes:** — **Depends on:** 25

**Files:**
- Create: `crates/fluxer-platform/src/shortcuts/evdev.rs` · Modify: `shortcuts/mod.rs`, `Cargo.toml` (`evdev` 0.13, Linux), `Cargo.toml`, README · Test: `crates/fluxer-platform/tests/shortcuts_evdev.rs`

**Interfaces:**
- Produces: a port of `N/linux-evdev/src/{linux.rs,logind.rs}`: opens the seat's `/dev/input/event*` read-only, non-blocking, never grabbing; `keyboard_readable() -> bool` (a device with key codes 1..31 can be read); hot-plug by inotify on `/dev/input` (no udev dependency), `EACCES` retried after 500 ms; `SYN_DROPPED` resync; auto-repeat ignored; modifiers from the held keys across devices; delivery only while the logind session is `Active` (zbus 6), everything released when it is not; without logind, no gating (as the original). The event stream → `ShortcutInput` state machine is pure.

- [ ] **Step 1: failing tests**: `state_machine_press_release_repeat`, `syn_dropped_resyncs`, `modifiers_across_devices`, `inactive_session_releases_and_mutes`, `unreadable_reports_permission`; opt-in `FLUXER_UINPUT_TESTS=1`: `virtual_keyboard_seen`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(platform): global shortcuts by direct input`.

### Task 30: `fluxer-platform` Wayland activation

**Closes:** #55 (the Wayland raise; its Windows box is checked in Task 44) **Depends on:** 4, 32

**Files:**
- Create: `crates/fluxer-platform/src/activation.rs` · Modify: `lib.rs`, `notify/linux.rs` (the click's activation token passed to `OnClick`), `Cargo.toml`, README · Test: `crates/fluxer-platform/tests/activation.rs`

**Interfaces:**
- Consumes: Task 4's proven call, Task 32's `WindowHost` / `WindowRef`. Produces: `activate(&WindowRef, &ActivationToken) -> Result<(), ActivationError>` (`xdg_activation_v1` on the window's `wl_surface`; `Unsupported` elsewhere); `Clicked` gains `activation_token`; the tray's token already flows (Task 21).

- [ ] **Step 1: failing tests**: `unsupported_off_wayland`, `token_never_in_debug`, notifications harness: `click_carries_activation_token`; opt-in desktop test `second_launch_raises_window`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(platform): Wayland activation`.

### Task 31: `fluxer-status-api` default avatars, control ops

**Closes:** #734 **Depends on:** 15

**Files:**
- Modify: `crates/fluxer-status-api/src/{server.rs,ws.rs,payload.rs,lib.rs}`, README · Test: `crates/fluxer-status-api/tests/{avatars.rs,control.rs}`

**Interfaces:**
- Produces: `GET /avatars/default/<index>.png?token=…` (same token and origin rules, `image/png`, `Cache-Control: max-age=86400`, 404 for an unknown index; the images handed in by the caller as `Arc<[Bytes]>`, so the crate reads no files); `hello` gains `"capabilities": ["control"]` when `StatusApiConfig::control` is on (`set_control(bool)`); WebSocket ops `set_mute`, `set_deaf` (`"value": bool`), `toggle_mute`, `toggle_deaf`, `disconnect` forwarded as `CompanionOp` through a channel the runtime reads, at most 10 per second per client (more are dropped), ignored while control is off; `StatusApi::bind_error() -> Option<io::ErrorKind>` for the port warning; the stale comment of #734 item 4 removed.

- [ ] **Step 1: failing tests**: `default_avatar_served_with_token_only`, `web_origin_refused_for_avatars`, `hello_capabilities`, `ops_forwarded_when_enabled`, `ops_ignored_when_disabled`, `op_rate_limited`, `unknown_op_ignored`, `bind_error_reported`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(status-api): default avatars and control ops`.

---

## Phase 3 — UI and runtime

### Task 32: `fluxer-ui` daemon, window lifecycle, `WindowHost`

**Closes:** — **Depends on:** 1, 9. Touches `fluxer-ui` and `CLAUDE.md` (the new sanctioned boundary).

**Files:**
- Create: `crates/fluxer-ui/src/shell.rs` (`WindowHost`, `WindowRef`) · Modify: `crates/fluxer-ui/src/app.rs`, `lib.rs`, `CLAUDE.md`, README · Test: `crates/fluxer-ui/tests/window_lifecycle.rs`

**Interfaces:**
- Produces: `run` on `iced::daemon` (Task 1's findings; its fallback if the spike failed): `Shell` holds `Option<window::Id>`; opens the first window from `shell::window::opens_at_start` and `restore`; close requests → `UserAction::Shell(Window(CloseRequested))` and the store's answer (`WindowCommand::{Hide, Close, Show, Raise, Activate(token), Attention, StopAttention, Quit}`) carried out — `Hide` is `set_mode(Hidden)` on Windows and X11, `close` on Wayland; `Show` is the reverse; `Quit` ends the daemon after the runtime's shutdown; `Moved`, `Resized`, maximise, focus and minimise events reported; no `window::oldest()` / `latest()` left.
- `fluxer_ui::shell::WindowHost` trait `{ opened(WindowRef), closed() }` with `WindowRef` wrapping the raw window and display handles; injected by `apps/fluxer` like `Dialogs`; called from `window::run` when a window opens and before it closes. `run` gains the parameter (the `Services` struct, not another positional argument).
- Frame and animation subscriptions stop without a window.

- [ ] **Step 1: failing tests** (the shell's `update` driven with synthetic events and a fake host): `first_window_uses_restored_placement`, `start_hidden_opens_none`, `close_request_follows_store`, `hide_and_show_per_platform` (the platform as a parameter), `reopen_after_close_keeps_app_and_local`, `quit_command_exits`, `window_events_reported`, `host_told_on_open_and_close`, `no_frames_without_window`; the existing headless and screenshot suites unchanged and green.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(ui): daemon shell and window lifecycle`.

### Task 33: `apps/fluxer` shell runtime

**Closes:** — (#754: instance items) **Depends on:** 7, 8, 10, 13, 16, 17, 18, 19, 21, 22, 23, 24, 32

**Files:**
- Create: `apps/fluxer/src/shell_rt.rs` · Modify: `apps/fluxer/src/{main.rs,runtime.rs,config.rs,lib.rs,update_rt.rs,desktop_rt.rs}`, README · Test: `apps/fluxer/tests/shell_runtime.rs`

**Interfaces:**
- Produces: new options `--autostart`, `--url <URL>` (and a bare link argument), `--task <name>`, `--reset-window-state`, `--no-tray`, `--relaunched-from <pid>` (hidden). `main`: after Velopack's hook and the argument parse, **before** logging and settings: `single_instance::acquire` (scope = the data directory; skipped for `--debug-info`, `--help`); a secondary sends its message (`Activate` with `XDG_ACTIVATION_TOKEN`, `OpenUrl`, `Task`) and exits 0; `Busy` / no answer → `wait_and_acquire(10 s)`; `--relaunched-from` waits for the pid first.
- `ShellRuntime` (traits injected, fakes in tests): executes `ShellCommand`s — tray set / remove (events back as `ShellEvent`), `SetAutostart`, `SetBadge` (through the `WindowHost`'s current `WindowRef`), `InstallDesktopEntry` at start, `Restart` (the updater's relaunch path without `--autostart`), `Quit`; feeds the instance listener's messages, `displays()` at start, `sound_allowed()` (polled when a sound is about to play, cached 1 s), autostart state at start and after each change; answers `busy` once shutdown began; releases the instance and update locks before any relaunch.
- Tray "Copy build info" uses the existing `debug_info` and clipboard; "Update now" / "Check for updates" the existing `UpdateCommand`s.

- [ ] **Step 1: failing tests** (devserver, fakes): `second_start_activates_and_exits`, `link_argument_reaches_running_client`, `busy_during_shutdown_then_takeover`, `relaunch_releases_locks_first`, `tray_follows_voice_and_unread`, `tray_actions_run`, `close_to_tray_keeps_voice`, `no_tray_close_quits`, `autostart_reconciled_at_start`, `badge_set_and_cleared`, `start_minimised_only_with_autostart`, `reset_window_state_option`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(app): shell runtime`.

### Task 34: `apps/fluxer` shortcuts runtime

**Closes:** #89 **Depends on:** 12, 26, 27, 28, 29, 33

**Files:**
- Create: `apps/fluxer/src/shortcuts_rt.rs` · Modify: `apps/fluxer/src/{runtime.rs,config.rs,lib.rs,debug_info.rs}`, README · Test: `apps/fluxer/tests/shortcuts_runtime.rs`

**Interfaces:**
- Produces: `--input-hook <auto|off|evdev|native>`; builds `Env` (session type, desktop from `XDG_CURRENT_DESKTOP` / `KDE_SESSION_VERSION`, `keyboard_readable`, portal presence and version) and reports it; executes `ShortcutsCommand`s against `system_backend(kind)` (a `FakeBackend` in tests); back-end outputs → `ShellEvent::{ShortcutInput, Shortcut, Backend, Session}`; the recorder's capture session (60 s limit, one input forwarded, then closed); `/dev/input` re-probed while direct input is wanted and unreadable (`D/GlobalShortcutsEngine.ts:625-651`); `--debug-info` prints the back end and its status, never a binding.

- [ ] **Step 1: failing tests**: `backend_started_only_with_global_binding`, `stopped_when_last_binding_cleared`, `ptt_hold_through_fake_backend_unmutes_and_remutes_after_delay`, `toggle_mute_while_unfocused`, `backend_failure_reported_and_in_window_keys_still_work`, `capture_session_forwards_one_input_and_times_out`, `lock_releases_holds`, `log_contains_no_key` (a sentence typed through the fake back end at `trace`; the log and the `--record` file are grepped for every code and character), `debug_info_has_no_bindings`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(app): global shortcuts runtime`.

### Task 35: `fluxer-ui` in-window voice keys from the bindings

**Closes:** — **Depends on:** 11, 32 (both change `app.rs`)

**Files:**
- Modify: `crates/fluxer-ui/src/{keybinds.rs,app.rs}`, README · Test: `crates/fluxer-ui/tests/keybinds_voice.rs`

**Interfaces:**
- Produces: the window feeds key and mouse-button events (as `ShortcutInput`, from iced's physical key codes through one table) to the core matcher for the ten actions when the window is focused and the action is not being delivered by a back end; the fixed `is_ptt_key` path is replaced by it; `AnswerCall` / `DeclineCall` only while a call rings (Escape keeps its ladder otherwise), `ToggleSoundboard` and `ToggleCompactCallView` only in voice; holds released on focus loss (`KeybindManager.ts:889-893`); typing rules as the table's `Typing` (a bare-letter push-to-talk key does not fire while a text input is focused, as today).

- [ ] **Step 1: failing tests**: `ctrl_shift_m_and_d_toggle`, `ctrl_enter_answers_and_escape_declines_only_while_ringing`, `soundboard_and_compact_only_in_voice`, `custom_binding_replaces_default`, `ptt_hold_and_focus_loss_release`, `bare_key_not_while_typing`, `mouse_side_button_binding`, `not_double_fired_when_backend_active`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(ui): voice keys from the keybind model`.

### Task 36: `fluxer-ui` Settings → Keybinds

**Closes:** — **Depends on:** 7, 35

**Files:**
- Create: `crates/fluxer-ui/src/screens/settings/keybinds.rs`, `crates/fluxer-ui/src/widgets/keybind_recorder.rs` · Modify: `screens/settings/mod.rs`, `widgets/mod.rs`, `crates/fluxer-core/src/settings_tabs.rs` (sections; a one-line registration, the reason this task names core), `tests/screenshots.rs`, README · Test: `crates/fluxer-ui/tests/settings_keybinds.rs`

**Interfaces:**
- Produces: the page (`feat/user/components/modals/tabs/keybinds_tab/*`): "Custom shortcuts" — a row per action with its combos as key caps, the recorder (focus-trapping, "Press a key or mouse button to bind. Escape cancels.", modifier-only committed on release, mouse buttons 1, 3, 4), clear, add, "Conflicts with {label}", the "Global shortcut" switch for global-capable actions (hidden on the portal back end, `CustomKeybindRow.tsx:77`); "Default shortcuts" — the fixed table of `keybinds.rs` grouped as the original, read-only; Ctrl+/ and Ctrl+Shift+H open the page. The Voice & video push-to-talk field shows the same binding.

- [ ] **Step 1: failing tests**: model tests `rows_per_action`, `recording_captures_and_cancels`, `conflict_shown`, `global_switch_hidden_on_portal`, `shortcut_opens_page`; goldens `settings_keybinds`, `settings_keybinds_recording`, `settings_keybinds_conflict`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(ui): Keybinds settings`.

### Task 37: `fluxer-ui` "System-wide shortcuts" and push-to-talk notices

**Closes:** — **Depends on:** 12, 36

**Files:**
- Create: `crates/fluxer-ui/src/screens/settings/system_shortcuts.rs` · Modify: `screens/settings/{keybinds.rs,voice_video/processing.rs}`, `tests/screenshots.rs`, README · Test: `crates/fluxer-ui/tests/settings_system_shortcuts.rs`

**Interfaces:**
- Produces: the section drawn from `system_shortcuts::panel` (Linux; on Windows one line with the back end's state and the elevated-window note): "Set up", "Waiting for your desktop…", "Check again", "Change in system settings", per-action "System-wide: {trigger}" / "not assigned" hints, the Hyprland config lines with a copy button, "Use direct input device access" with its texts, the GNOME hold warning, the KDE push-to-talk recommendation; `ptt_notice` under the push-to-talk controls in Voice & video.

- [ ] **Step 1: failing tests**: one model test per panel state; goldens `system_shortcuts_not_set_up`, `system_shortcuts_bound_kde`, `system_shortcuts_hyprland`, `system_shortcuts_unsupported`, `system_shortcuts_direct_input`, `voice_ptt_notice`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(ui): system-wide shortcuts section`.

### Task 38: `fluxer-ui` Settings → Desktop

**Closes:** — **Depends on:** 8, 9, 16

**Files:**
- Create: `crates/fluxer-ui/src/screens/settings/desktop.rs` · Modify: `screens/settings/mod.rs`, `tests/screenshots.rs`, README · Test: `crates/fluxer-ui/tests/settings_desktop.rs`

**Interfaces:**
- Produces: the page from `autostart::desktop_model` (`DesktopSettingsTab.tsx`): the rows of Task 16 in the original's order and sections, disabled rows with their reasons ("Your desktop has no system tray. On GNOME, install the AppIndicator extension.", "Turned off in Windows settings.", "Only available for an installed build."), above the existing Companion apps section and the Updates rows, which stay where they are.

- [ ] **Step 1: failing tests**: `rows_and_states_per_model`, `start_minimized_disabled_without_autostart_or_tray`, `toggle_emits_setting_change`; goldens `settings_desktop`, `settings_desktop_no_tray`, `settings_desktop_windows`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(ui): Desktop settings`.

### Task 39: `fluxer-ui` Settings → Notifications

**Closes:** — **Depends on:** 13, 14

**Files:**
- Modify: `crates/fluxer-ui/src/screens/settings/notifications.rs`, `tests/screenshots.rs`, README · Test: `crates/fluxer-ui/tests/settings_notifications.rs`

**Interfaces:**
- Produces: the page from `notif_prefs::notifications_page`: General ("Enable desktop notifications", "Enable unread message badge", "Push notification inactive timeout" 1–10 minutes), Mention preference (three radios), Sounds ("Master volume" slider 0–200, "Disable all notification sounds", a switch per sound with a preview button); labels from `notifications_tab/*.tsx`.

- [ ] **Step 1: failing tests**: `sections_and_rows`, `slider_and_switches_emit`, `timeout_choices`; goldens `settings_notifications`, `settings_notifications_sounds_disabled`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(ui): Notifications settings`.

### Task 40: `fluxer-ui` Companion apps: control switch, port warning

**Closes:** — **Depends on:** 15

**Files:**
- Modify: `crates/fluxer-ui/src/screens/settings/companion_apps.rs`, `tests/screenshots.rs`, README · Test: `crates/fluxer-ui/tests/settings_companion.rs`

- [ ] **Step 1: failing tests**: `control_switch_shown_and_emits`, `port_warning_shown`; goldens `settings_companion_control`, `settings_companion_port_in_use`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(ui): companion control switch and port warning`.

### Task 41: `fluxer-devserver` `shell` scenario

**Closes:** — **Depends on:** —

**Files:**
- Create: `crates/fluxer-devserver/src/scenarios/shell.rs` (or the crate's scenario layout) · Modify: its registration, README · Test: `crates/fluxer-devserver/tests/shell_scenario.rs`

**Interfaces:**
- Produces: scenario `shell`: an account in two communities and a DM; a voice channel with three others, one speaking on a script; a scripted mention, an unread message, an incoming friend request and an incoming call at fixed offsets; an invite code that resolves (for the link test); the user-settings patch endpoint accepting `afk_timeout` and `mention_flags`. Fixtures shaped like the server (checked against `crates/fluxer-proto/spec/openapi.json`).

- [ ] **Step 1: failing tests**: `scenario_parses_with_proto_types`, `scripted_events_arrive_in_order`, `invite_resolves`, `settings_patch_echoes`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(devserver): shell scenario`.

### Task 42: Packaging: Windows shortcuts and checks, desktop file

**Closes:** #544, #614 (once Charles has run the check in Task 44; the PR says `Refs`, Task 44's PR says `Closes`) **Depends on:** 18. Touches `xtask` and `packaging/`.

**Files:**
- Create: `packaging/windows/check-install.ps1` · Modify: `xtask/src/package/velopack.rs` (`--shortcuts Desktop,StartMenuRoot`; the flag names checked against `vpk pack -h` of the pinned version), `packaging/linux/flaxative.desktop` (`MimeType`, `Actions`, kept identical in keys to what Task 18 writes: a test compares them), `xtask/src/package.rs` tests, `docs/` release notes if any

**Interfaces:**
- Produces: the installer's shortcuts on the Desktop and in the Start menu, both with `Forked.Flaxative`; `check-install.ps1` prints, for an installed client: each shortcut's target and `System.AppUserModel.ID`, the uninstall entry, the `Run` value, the `flaxative` and `fluxer` scheme owners, the install folder — and exits non-zero when a shortcut's AUMID differs; the Windows release workflow runs it after its install smoke test where that exists.

- [ ] **Step 1: failing tests**: `vpk_args_have_both_shortcuts_and_aumid`, `packaged_desktop_file_matches_written_one`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `build: Windows shortcuts, install check, desktop file`.

---

## Phase 4 — Parity and acceptance

### Task 43: Parity list for the desktop shell

**Closes:** — **Depends on:** 33, 34, 36, 37, 38, 39, 40

**Files:**
- Create: `docs/parity/shell.md` (every row of spec §3 with done / later (7) / later (11) / not planned + reason; the matrix of spec §4 with, per cell, "tested by CI harness", "checked by hand on <date, desktop>" or "not checked"), `docs/screenshots/<screen>.png` for every golden of this plan
- Modify: `docs/parity/{README.md,settings.toml,voice.md,dailyuse.md}` (spec §17's changes; the README's "Desktop shell" notes move into `shell.md`), `xtask/src/parity_check.rs` (`shell.md` in `FEATURE_LISTS`, owner `"11"`, `"6"` in `FINISHED`), `crates/fluxer-ui/tests/screenshot_suite.rs` (`SHELL_SCREENS`), the program overview (sub-project 11 "In-game overlay" added to the table)

- [ ] Every row has a status; the `later (6)` rows of `voice.md` and `dailyuse.md` are `done` or moved per spec §15 with their reason; every "Partial:" names a `follow-up` issue (rebinding all commands, reserved actions, anything a task left); `cargo xtask parity-check` passes; commit `docs(parity): desktop shell`.

### Task 44: Acceptance

**Closes:** #544, #614, #55 (after Charles's checks; until then the PR stays open with the boxes unticked) **Depends on:** 30, 31, 41, 42, 43

**Files:**
- Create: `docs/acceptance/shell.md` · Test: `apps/fluxer/tests/shell_acceptance.rs`

- [ ] End to end on the devserver `shell` scenario with the fake tray, back end, badge, autostart and instance channel: start with `--autostart` and start-minimised (no window; tray model present) → tray "Show" opens the window at the restored placement → join voice (tray gains the voice rows; the status payload has the participants) → hold push-to-talk through the fake back end while "unfocused" (unmuted, then muted after the release delay) → toggle mute and deafen by shortcut and from the tray (the payload and the menu labels follow) → the scripted mention (badge `Count(1)`, tray dot, tooltip, attention) → read it (all cleared) → the unread message with the badge setting off (no dot) → a second start with `fluxer://invite/<code>` (the invite modal opens; the second process exits 0) → a link with an `instance` query key (refused, logged as a kind) → a companion `set_mute` with control off (ignored) and on (muted) → close the window (hidden, voice continues) → tray "Quit" (clean shutdown; window placement and settings written).
- [ ] The same run with the tray reported unavailable: close quits; start-minimised opens the window.
- [ ] The log and the recorded session of the run contain no key code or character of the scripted keys, no link text, no token.
- [ ] `docs/acceptance/shell.md`: Charles's checklist, one section each for **Windows 11**, **KDE Plasma 6 Wayland**, **X11**, **GNOME Wayland with and without the AppIndicator extension**, **Sway or Hyprland** — spec §2 items 1–8 with steps, the manual lists collected from the PRs of Tasks 21–30 and 42, `check-install.ps1`, the known gaps (spec §16), the open `question` and `follow-up` issues, and what sub-project 11 will add.
- [ ] Commit `test: desktop shell acceptance`.
