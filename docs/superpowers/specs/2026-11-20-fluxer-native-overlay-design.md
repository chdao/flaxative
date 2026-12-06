# Fluxer Native — In-game overlay design (sub-project 11)

Date: 2026-11-20
Status: written by an orchestrator sub-agent under Charles's standing instruction to keep going.
**Not yet reviewed by Charles.** Choices he may want to overrule are listed in §18; none of
them blocks the build.

Inputs: issue #705 and its spike result (comment of 2026-11-18), issue #872, the Desktop shell
design (cited as *Shell §n*; its §14 decided the technique and §18 Q1–Q2 the split and the
process), the spike of Shell Task 5 (#797, PR #843 and its three reviews;
`crates/fluxer-platform/examples/overlay_{x11,layer_shell,windows}.rs`; the "Overlay spike"
section of `crates/fluxer-platform/README.md`), the Camera design and plan (the model for this
document), the program overview, and the code on `origin/textchat` (348eb6b0d).

**There is no parity reference.** The original client has no in-game overlay ("overlay" there
is the task bar icon and in-app layers; Shell §3 row 96). This is a Flaxative addition, so
where other specs say "as the original", this one says what was chosen and why. The look
reuses the client's own voice rows and theme tokens instead of inventing a second style.

A fact marked *(unverified)* could not be confirmed in a primary source or on a machine and is
repeated in §16. Platform facts that were not measured by the spike come from memory of the
platforms' documentation and were not re-read while writing this.

No window was opened to write this document, and no agent may open one on Charles's desktop to
build it (§13).

## 1. Goal

While a Flaxative user is in a voice channel or a DM call and another program — a game — has
the screen, a small panel in a corner shows who is in the call and lights up whoever is
talking, with mute and deafen marks. Windows 10/11 and Linux (KDE Plasma on Wayland first,
wlroots compositors, X11). It never takes input, never takes focus, never touches the game's
process, and costs nothing while nothing changes.

Built here, in priority order:

1. **The model**: which rows the overlay shows and when it is shown at all — pure, in
   `fluxer-core`, from the same voice status snapshot the status API publishes.
2. **The picture**: the rows drawn on the CPU into a bitmap, with the client's fonts, icons
   and colours.
3. **The window**: three back ends behind one trait — Wayland layer-shell, X11
   override-redirect, Windows layered window — each click-through and never focused.
4. **The runtime**: a thread of the client that redraws only when the model changed.
5. **Settings** (Voice & video → Overlay), the **"Toggle voice overlay"** global shortcut,
   and what the settings say on a desktop where the overlay cannot work.
6. **Capture privacy**: excluded from screen captures where the OS allows it; hidden while
   this client shares a whole screen where it does not.

### Non-goals

- **Anything that runs inside the game's process.** No DLL injection, no API hooking, no
  Vulkan or OpenGL layer, no `LD_PRELOAD`. This is a hard rule (§12.1), not a deferral.
- **Exclusive fullscreen on Windows.** A separate window cannot be drawn over it (§4).
- **An interactive overlay**: no buttons, no dragging, no unlock mode (§10, Q8).
- **Game detection**, "show only over games", game activity and quick share (#872; §15).
- **gamescope sessions / Steam Deck Game Mode** (§4, §15).
- macOS.
- Text chat, notifications of messages, or a clock in the overlay.

## 2. Acceptance

Charles's checklist (`docs/acceptance/overlay.md`, written by the last task; §14 lists what
only he can check) has one section for KDE Wayland and one for Windows, and a short one for an
X11 session. In short:

1. Settings → Voice & video → Overlay: the switch, the corner, size, opacity and the other
   controls of §9; "Show a preview" puts the panel in the chosen corner for 10 seconds.
2. In a voice channel with a second client, with a game focused (borderless or fullscreen on
   KDE; borderless or "fullscreen" with fullscreen optimisations on Windows): the panel is
   above the game, lists both users, and the ring of whoever speaks lights within about a
   tenth of a second; mute and deafen marks follow.
3. Clicks and keys in the overlay's area reach the game; the game never loses focus; the
   overlay is not in the task bar, Alt+Tab or the window list.
4. "Toggle voice overlay" hides and shows it from inside the game.
5. Leaving the call removes it; alt-tabbing to Flaxative removes it (with the default "only
   while Flaxative is not focused"); locking the session removes it.
6. Frame rate and frame pacing of the game with the overlay shown, hidden, and in "only
   people speaking" mode are noted; the overlay is acceptable when the shown state costs no
   more than a windowed game costs on that desktop.
7. Windows: a screenshot tool and a Flaxative screen share of the monitor do not contain the
   overlay (with "Show in screen captures" off). Linux: a Flaxative share of a screen hides
   the overlay; a share of the game's window never contains it.

## 3. What is built (inventory)

No original to inventory. The rows below are this sub-project's feature list; the parity task
copies them into `docs/parity/overlay.md` with a status each.

| # | Area | Item | Where |
|---|---|---|---|
| 1 | Content | One row per user of the current call: avatar, display name | §8 |
| 2 | Content | Speaking ring around the avatar | §8 |
| 3 | Content | Self-mute, self-deafen, server-mute and server-deafen marks | §8 |
| 4 | Content | Own row (first), with the own switches before the server echoes them | §8 |
| 5 | Content | Streaming ("LIVE") and camera marks; a switch turns them off | §8, Q7 |
| 6 | Content | "+N more" beyond the row limit; a speaker is always in the visible rows | §8 |
| 7 | Content | "Only people speaking" mode with a linger | §8 |
| 8 | Content | Join / leave notes for 4 s; a switch turns them off | §8, Q6 |
| 9 | Content | "Reconnecting…" while the voice connection is being restored | §8 |
| 10 | Layout | Corner (four), margin 16 px | §9 |
| 11 | Layout | Size: small, medium, large, times the output's scale | §9 |
| 12 | Layout | Opacity 30–100 % | §9 |
| 13 | Layout | Display: automatic or one named output | §9 |
| 14 | When | Only while in a voice channel or DM call | §7 |
| 15 | When | "Only while Flaxative is not focused" (default) or always | §7 |
| 16 | When | Global shortcut "Toggle voice overlay" | §7, §9 |
| 17 | When | Hidden while the session is locked | §7 |
| 18 | Privacy | Excluded from captures (Windows); hidden while this client shares a screen (elsewhere); a switch to show it | §11 |
| 19 | Window | Wayland layer-shell back end | §6.1 |
| 20 | Window | X11 back end (X11 sessions; XWayland fallback on GNOME, labelled experimental) | §6.2 |
| 21 | Window | Windows layered-window back end | §6.3 |
| 22 | Window | "Not available on this desktop" with the reason, in the settings | §6.4, §9 |
| 23 | Settings | Voice & video → Overlay section; "Show a preview" | §9 |
| 24 | Tools | `overlay_probe` example for Charles; `--no-overlay`; a line in `--debug-info` | §13, §14 |

## 4. Platform matrix — what works and what does not

"Above" means the panel is visible on top of the game. Evidence: **spike** = observed by
Shell Task 5 in a private headless session (never on real hardware); **doc** = from
documentation or source, not observed; *(unverified)* = neither.

| Where | Technique | Windowed / borderless game | Fullscreen game | Evidence | Verdict |
|---|---|---|---|---|---|
| **KDE Plasma 6, Wayland** (Charles's desktop; NVIDIA) | layer-shell, overlay layer | above | above, native Wayland and XWayland games | spike (nested KWin 6.8.2, virtual output, no GPU) | **works; first target.** Real-hardware cost unknown: see below |
| Sway, Hyprland, niri, river, labwc, COSMIC | layer-shell | above | above | spike (sway 1.12); doc (the others) | works |
| **GNOME (Mutter), Wayland** | none native: Mutter has no layer-shell and no other protocol for a window above fullscreen. Fallback: the X11 back end through XWayland | *(unverified)* | *(unverified)* | doc (no layer-shell) | **experimental at best.** If Task 2 cannot show it working, the settings say "not available on GNOME" |
| X11 session with a compositor | override-redirect ARGB window, re-raised | above | above; a compositor that unredirects the fullscreen window, or a game that asks to bypass compositing, takes the transparency away *(unverified which do)* | spike (through XWayland only; a real composited X11 session was not tried) | works, with an opaque fallback |
| X11 session without a compositor | the same window, drawn opaque | above with the re-raise | above with the re-raise | spike (Xvfb) | works, opaque square panel |
| gamescope **nested** on a desktop (the game runs in a gamescope window) | the desktop's back end; gamescope is one more window | above | above *(unverified)* | doc | expected to work; not checked |
| **gamescope session / Steam Deck Game Mode** | would need an X11 window on gamescope's own display carrying `GAMESCOPE_EXTERNAL_OVERLAY` | — | — | doc | **does not work in this version**; detected and reported as unavailable (§6.4); deferred (§15) |
| **Windows 10/11**: windowed, borderless | layered topmost click-through window | above | — | compiled only; **never run** | expected to work; Charles's check pending since Shell 5 |
| **Windows**: "fullscreen" with fullscreen optimisations (most DX11/DX12 games; Windows presents them like borderless) | same | — | above *(unverified)* | doc | expected to work |
| **Windows: true exclusive fullscreen** (older DX9 titles, games with fullscreen optimisations disabled, some OpenGL/Vulkan exclusive modes) | none without injection | — | **not shown** | doc | **cannot work, by decision** (§12.1). The settings say so and suggest borderless mode |

**KDE Wayland with NVIDIA, plainly.** The overlay is a small shared-memory surface that KWin
composites; it creates no GPU buffers of its own, so the driver is not involved on the
overlay's side. What nobody has measured: while any surface is above a fullscreen game, the
compositor most likely cannot hand the game's buffer straight to the display (direct scanout;
from KWin's and wlroots' source, not measured), so the game is composited like a windowed
one. Whether that changes frame pacing, variable refresh or tearing on NVIDIA under KWin is
*(unverified)* and is item 6 of the acceptance. The design's answer does not depend on the
result: the surface is unmapped whenever there is nothing to show, and "only people speaking"
mode keeps it unmapped most of the time.

**What Discord does**, for comparison (Shell §14): its rebuilt overlay is a separate window,
Windows only, windowed and borderless only; it does not exist on Linux.

## 5. Architecture

```
fluxer-core::selectors::voice_status ─▶ VoiceStatusPayload ─┐
fluxer-core::overlay  settings, visibility, Presenter ◀─────┘        (pure, no clock, no I/O)
        │ OverlayFrame (rows, notes, layout)            ▲ OverlayEvent (availability, outputs)
        ▼                                               │
apps/fluxer::overlay_rt  (one thread: presenter + clock, avatars, renderer, surface)
        │ fluxer_ui::overlay::render(&OverlayFrame, &avatars, scale) -> OverlayBitmap   (CPU)
        ▼
fluxer-platform::overlay::OverlaySurface  ── layer_shell | x11 | windows | fake
```

### 5.1 `fluxer-core::overlay` (new module)

- `settings` — `OverlaySettings` in `LocalSettings::overlay` (boxed, like the others),
  stored as `[overlay]` in `settings.toml`, loaded value by value; a file from before loads
  the defaults.

  | Field | Values | Default |
  |---|---|---|
  | `enabled` | bool | `false` (Q1) |
  | `corner` | `TopLeft`, `TopRight`, `BottomLeft`, `BottomRight` | `TopLeft` (Q2) |
  | `size` | `Small` (0.85), `Medium` (1.0), `Large` (1.25) | `Medium` |
  | `opacity` | 30–100 (percent, clamped on load) | 85 |
  | `list` | `Everyone`, `SpeakingOnly` | `Everyone` (Q3) |
  | `show_when` | `Unfocused`, `Always` | `Unfocused` (Q4) |
  | `show_self` | bool | `true` |
  | `media_marks` | bool (stream and camera marks) | `true` (Q7) |
  | `join_leave_notes` | bool | `true` (Q6) |
  | `in_captures` | bool ("Show in screen captures") | `false` (Q5) |
  | `output` | `None` (automatic) or an output name | `None` |

- `visibility` — `wanted(app) -> Shown | Hidden(reason)`, a pure rule table (§7).
- `presenter` — `Presenter::update(input, now_ms) -> Presented { frame: Option<OverlayFrame>,
  next_deadline_ms: Option<u64> }`. It owns everything that depends on time (the speaking
  linger, the notes' expiry, the preview's end) and takes the time as an argument:
  `fluxer-core` has no clock. `input` is the `VoiceStatusPayload`, the settings and the
  visibility verdict — nothing else, so the same presenter can later sit in a separate
  process fed by the status API (Shell §18 Q2) without redesign.
- `OverlayFrame { rows: Vec<OverlayRow>, more: u16, notes: Vec<OverlayNote>, banner:
  Option<Banner>, corner, size, opacity }`, `OverlayRow { user_id, name, avatar:
  AvatarRef, speaking, mute: MuteMark, deaf: DeafMark, live, camera, is_self }`,
  `AvatarRef::{Url(String), Default(u8)}` (the default avatar's index is computed here from
  the user id, with the existing `default_avatar_index`). `PartialEq` on all of it: an
  unchanged frame is never drawn again.
- Ports: `UserAction::Overlay(OverlayAction::{Set(OverlaySettingChange), ToggleHidden,
  Preview})`, `CoreEvent::Overlay(OverlayEvent::{Availability(OverlayAvailability),
  Outputs(Vec<OverlayOutput>)})`, `Effect::Overlay(OverlayCommand::Preview)`. State
  `app.overlay { hidden: bool, availability, outputs }`; `hidden` is not stored and resets
  when a call is joined.
- `ShortcutAction::ToggleOverlay` appended to `ShortcutAction::ALL` (Shell §8.1): id
  `overlay_toggle` (new; the original has none), label "Toggle voice overlay", press,
  global-capable, default Ctrl+Shift+O with global on (Q9). It reduces to
  `OverlayAction::ToggleHidden`, which does nothing while the overlay is disabled.

### 5.2 `fluxer-platform::overlay` (new module)

As every platform module (Shell §5.2): a trait, a `system_…()` constructor, a file per back
end, a fake, pure helpers tested on every OS.

```rust
pub trait OverlaySurface: Send {
    /// Shows `bitmap` at `placement`, replacing what was shown. Maps the window if needed.
    fn present(&mut self, bitmap: &OverlayBitmap, placement: &Placement) -> Result<(), OverlayError>;
    /// Unmaps the window. Nothing of it is left on screen or in the compositor's stack.
    fn hide(&mut self) -> Result<(), OverlayError>;
    /// "Show in screen captures": false asks the OS to leave the window out, where it can.
    fn set_capturable(&mut self, capturable: bool) -> CaptureExclusion;
    /// Scale, outputs, transparency lost or regained, the surface lost.
    fn events(&mut self) -> Vec<SurfaceEvent>;
    fn capabilities(&self) -> SurfaceCapabilities;
}
```

- `OverlayBitmap { width, height, scale, pixels }` — RGBA, straight alpha, as the renderer
  returns it; each back end converts to what its API wants (premultiplied BGRA in all three)
  with `overlay::pixels`, a pure, tested function.
- `Placement { corner, margin, output: Option<String> }`; `overlay::geometry::origin(corner,
  margin, output_rect, size) -> (x, y)` pure and table-tested (Wayland needs only the
  anchor; X11 and Windows need the origin).
- `overlay::choose(facts: &DesktopFacts) -> Backend | Unavailable(reason)` — pure, over the
  environment and what the display server announces (§6.4).
- `system_overlay(options) -> Result<Box<dyn OverlaySurface>, Unavailable>`;
  `FakeOverlay` + `FakeOverlayControl` (records every `present` and `hide`, the last bitmap,
  counters `presented()`, `mapped()`; can script scale changes, loss, a compositor leaving).
- **`FLUXER_OVERLAY_FORBID=1`**: `system_overlay` returns `Unavailable(Forbidden)` before
  touching any display. `cargo xtask ci` sets it for everything it runs, as it does
  `FLUXER_CAMERA_FORBID` and `FLUXER_NO_DESKTOP_NOTIFICATIONS`.
- Each back end owns its connection and its thread-side state; none shares winit's
  connection or event loop. A second Wayland or X11 connection in one process is ordinary.

### 5.3 `fluxer-ui`

- `overlay::view(&OverlayFrame, &Avatars) -> Element` and `overlay::render(frame, avatars,
  scale) -> OverlayBitmap`: an ordinary iced view, drawn by iced's **software renderer**
  (`iced_tiny_skia`, already compiled in as the client's fallback renderer) without a
  window — what `testing::Offscreen::tiny_skia()` does today for tests. The offscreen
  renderer moves out of `testing` into a public `offscreen` module (`testing` re-exports
  it), and gains a transparent clear colour and a scale factor. No I/O: pixels in, pixels
  out. Task 1 proves this; its fallback is in §8.3.
- `screens/settings/voice_video/overlay.rs`: the section of §9.

### 5.4 `apps/fluxer::overlay_rt` (new)

One thread, started lazily the first time the overlay is wanted, blocked on a channel between
changes. It holds the presenter, a clock, the avatar map, the renderer and the surface.

- `Runtime` calls `overlay_rt.follow(&app)` after every `App::apply`, next to
  `status.publish(…)`; `follow` sends the payload, the settings and the verdict only when one
  of them changed.
- The thread: `Presenter::update` → frame changed? → `render` → `surface.present`; frame is
  `None` → `surface.hide`. It wakes for a new input, a `SurfaceEvent`, an avatar that
  arrived, or the presenter's next deadline — never on a timer of its own.
- Avatars come from the existing `ImageCache` (the `ImageLoader` the UI already uses),
  requested once per URL, kept decoded at row size (at most 32), default avatars from the
  bundled images. A row whose avatar has not arrived shows the default; its arrival is one
  redraw.
- Failures never reach the client: the thread body runs under `catch_unwind`; a panic or an
  `OverlayError` ends the surface, reports `OverlayAvailability::Failed(reason)` and the
  thread is not restarted until the setting is switched off and on.
- `--devserver` and tests get the fake (as `ShellPlatform::inert`); `--no-overlay` turns the
  runtime off; `--debug-info` gains one line: the back end chosen or the reason for none.

### 5.5 New dependencies

No new package enters `Cargo.lock`. Promoted from the spike's dev-dependencies to normal
dependencies of `fluxer-platform`, at the versions already in the tree: `x11rb` 0.13 features
`shape` and `xfixes` (Linux); `wayland-client` with `wayland-protocols-wlr` 0.3, or
`smithay-client-toolkit` 0.19 without default features as the spike used (Linux; Task 7
picks the smaller); `windows` 0.62 features `Win32_Graphics_Gdi`,
`Win32_System_LibraryLoader` (Windows). `zbus` 6 (in the tree) for the lock state on X11.
`tiny-skia` stays a dev-dependency of the probe's test picture only. Anything else: the task
stops and asks.

## 6. The window, per back end

Common to all three: the window never accepts input or focus, is not listed anywhere a user
switches windows, is created when the overlay is first shown and destroyed when it is hidden
for good (leaving the call, switching the overlay off); between two frames it is only
unmapped. Its size is the bitmap's; it is never larger than its content, so it covers as
little of the game as possible.

### 6.1 Wayland: `zwlr_layer_shell_v1`

As the spike: its own `wl_display` connection, a layer surface on the **overlay** layer,
anchored to the corner with the margin, exclusive zone −1, keyboard interactivity none, an
**empty input region**, one `wl_shm` ARGB8888 buffer per frame, committed only on a new
frame or a configure. No frame callbacks.

- Scale: the surface's preferred buffer scale (`wl_surface.preferred_buffer_scale`, else the
  output's scale), integer. On a fractional desktop the bitmap is drawn at the next integer
  and the compositor scales it down; `wp_fractional_scale_v1` is deferred (§15).
- Output: `Placement::output` names a `wl_output` (`wl_output.name`); automatic passes no
  output and the compositor chooses (KWin: the active output). The outputs' names and
  descriptions are reported for the settings' list.
- Hidden = a null buffer attached and committed (the surface is unmapped and the game can be
  scanned out directly again).
- The compositor closing the surface (`closed`, an output unplugged) is a `SurfaceEvent`;
  the runtime creates a new one at the next frame.
- Lock screen: session-lock surfaces cover every layer by protocol; nothing to do.

### 6.2 X11: override-redirect window

As the spike: a second connection (`x11rb`), an override-redirect window on a 32-bit ARGB
visual, the **input shape emptied through XFixes**, the image put with `PutImage`; re-raised
(`StackMode::Above`) once a second while mapped (a `ConfigureWindow`, not a redraw).

- Transparency needs a compositing manager (the `_NET_WM_CM_Sn` selection has an owner). When
  there is none — or it goes away while a game bypasses compositing — the back end reports
  `transparency: false` and the runtime draws the frame **opaque** (the panel on its solid
  background, square). The selection is watched; regaining it is one redraw.
- Output: RandR monitors by name; automatic is the primary.
- Scale: `Xft.dpi` / 96, read once at creation.
- Lock screen: an override-redirect window can sit above an X11 screen locker. The back end
  therefore watches logind's `LockedHint` of the session (zbus, already in the tree) and
  reports it; the runtime hides the overlay while locked. Where logind does not report it
  the overlay may show over the locker *(unverified per desktop)*; the checklist has the box.
- **Refused under a gamescope session** (§6.4) and when the X server is XWayland of a
  compositor that has layer-shell (the Wayland back end is used instead).
- **GNOME fallback.** On Mutter the same code runs through XWayland. Whether Mutter keeps an
  override-redirect X11 window above a fullscreen game, native or XWayland, and honours the
  empty input shape, is *(unverified)*; Task 2 tries it in a private headless Mutter if one
  is available. Until proven the settings label it "Experimental on GNOME".

### 6.3 Windows: layered window

As the spike: `WS_POPUP` with `WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST |
WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`, per-pixel alpha through a 32-bit DIB and
`UpdateLayeredWindow(ULW_ALPHA)`, on a thread of its own with a message loop; `HWND_TOPMOST`
re-asserted once a second while shown (`SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE`).

- `WS_EX_TRANSPARENT` with `WS_EX_LAYERED` is what makes the window click-through; the
  window procedure also answers `WM_NCHITTEST` with `HTTRANSPARENT` and `WM_MOUSEACTIVATE`
  with `MA_NOACTIVATE`.
- DPI: the thread is per-monitor-v2 aware; the scale is the monitor's
  (`GetDpiForMonitor`), `WM_DPICHANGED` is a `SurfaceEvent`.
- Output: monitors by device name (`EnumDisplayMonitors`, as `displays`); automatic is the
  primary monitor.
- Capture: `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` (§11).
- Fullscreen: nothing is done to get above exclusive fullscreen (§4). The window is not
  activated, so it never minimises a fullscreen game.
- No hook of any kind: no `SetWindowsHookEx`, no `SetWinEventHook`. The one-second timer
  replaces a foreground-change hook on purpose (§12.1).
- Lock screen: the lock screen is another desktop; nothing to do.

### 6.4 Which back end, and "not available"

`overlay::choose`, in this order (no silent fallback chain beyond it; the reason is shown in
the settings):

1. `FLUXER_OVERLAY_FORBID` set → `Forbidden`. `--no-overlay` → `Off`.
2. Windows → the layered window (Windows 10 or later).
3. A gamescope session (`XDG_CURRENT_DESKTOP=gamescope`, or `GAMESCOPE_WAYLAND_DISPLAY` set
   for the client itself) → **unavailable**: "The overlay does not work in a gamescope
   session (Steam Deck Game Mode) yet."
4. `WAYLAND_DISPLAY` set and the compositor announces `zwlr_layer_shell_v1` → layer-shell.
5. `DISPLAY` set → X11; flagged `experimental` when the session is Wayland (GNOME).
6. Otherwise → unavailable: "This desktop offers no way to show a window above a game."

## 7. When it is shown

`overlay::visibility::wanted(app)` — every row is a reducer or table test:

| Condition | Result |
|---|---|
| `enabled` off | hidden |
| no back end (`availability` is not `Ready`) | hidden; the settings say why |
| not in a call (the status snapshot has no channel, or the connection is `disconnected` or still `connecting` for the first time) | hidden |
| `reconnecting` | shown, with the "Reconnecting…" banner over the last known rows |
| `hidden` (the shortcut) | hidden until the shortcut is pressed again or the next call is joined |
| the session is locked (`SessionEvent::Locked`; logind on X11) | hidden |
| `show_when = Unfocused` and Flaxative's window is shown and focused | hidden |
| this client is sharing a **screen**, the back end cannot exclude the window from captures, and `in_captures` is off (§11) | hidden |
| a preview was asked for (§9), within its 10 s | shown with sample rows, whatever the rows above say except "no back end" |
| otherwise | shown |

"Shown" still shows nothing when the frame is empty ("only people speaking" and nobody
speaks): then the window is unmapped.

**Not here: "only while a game is focused".** A program cannot learn which window is focused
or fullscreen on KDE Wayland or GNOME without compositor-specific scripting; Windows, X11 and
wlroots could. A rule that works on some desktops and silently not on Charles's is worse than
none, and the same detection is what #872 needs, so it is built once, there (§15). "Flaxative
is not focused" is the rule that works everywhere; `ShowWhen` is an append-only enum so
`GameFocused` can be added.

The shortcut works wherever the shell's global shortcuts work (Shell §8.3): on KDE Wayland
through the portal, where the key is chosen in System Settings. A client that had already
bound its shortcuts before this action existed must bind again to get it; whether KDE shows
its dialog a second time is *(unverified)*.

## 8. What it shows

### 8.1 Rows

One row per user in the snapshot's order (the local user first, then by display name, then by
id) — the order never changes because someone speaks, so rows do not jump.

```
 ╭──────────────────────────╮
 │ (◉) Ada Lovelace    🎤̸  │   avatar 24 px, 2 px speaking ring, name, marks
 │ ( ) charles         LIVE │
 │ ( ) Grace                │
 │ +3 more                  │
 ╰──────────────────────────╯
```

- The row is the channel sidebar's voice row, reused: the same avatar size (24 px at medium),
  the same name style, the same mute, deafen, camera icons and "LIVE" pill, the same colours
  from the theme tokens (the speaking ring is the token the sidebar rings with; server mute
  and deafen in the danger colour). Nothing is hand-picked.
- Each row sits on a rounded dark pill (the tooltip background token) at the `opacity`
  setting, so the name is readable over any game; rows are 4 px apart; the panel is as wide
  as its widest row, at most 240 px at medium; longer names end in an ellipsis.
- Marks, at most two per row, in this priority: deafened (server, then self) replaces muted;
  muted (server, then self); then, with `media_marks`, "LIVE" for a stream, else the camera
  icon. A user who may not speak shows as muted (as the snapshot already says).
- Speaking is the snapshot's `speaking`: never while the row shows as muted; soundboard
  sounds do not light it.
- At most **10 rows**. Beyond that the last line is "+N more"; a user who speaks and is not
  among the visible rows takes the place of the last visible non-speaking row for as long as
  they speak plus the linger.
- `show_self` off removes the own row (the own marks then show nowhere; that is the
  setting's point).

### 8.2 Modes, notes, banner

- **Only people speaking** (`list = SpeakingOnly`): a row is present while its user speaks
  and for **1500 ms** after, so short pauses do not make rows flicker in and out. Nobody
  speaking → no rows → the window is unmapped.
- **Join / leave notes** (`join_leave_notes`): "Ada joined" / "Ada left" as a row-shaped line
  under the rows for **4 s**, at most three at once. None for the first snapshot of a call
  (everybody "joins" at once), none for the local user, none when more than five users
  change in one snapshot (a reconnect). The overlay follows the store once per batch of its
  loop (the events reduced before a publish), so a burst of separate `VOICE_STATE_UPDATE`s that
  arrive together counts as one snapshot (decided 2026-12-03, #1083). In speaking-only mode a note alone maps the window.
- **Banner**: "Reconnecting…" as the first line while the connection state is
  `reconnecting`.
- Nothing animates. A ring is on or off; a note appears and disappears. There is no fade,
  no pulse, no progress bar — each would be a redraw per frame over the game.

### 8.3 Rendering

Drawn on the CPU, in the client's process, into a bitmap that the window shows.

- **Why not a second iced window.** iced's windows are winit's, and winit has no layer-shell,
  so the first target could not be built that way at all. Where it could (X11, Windows), a
  second iced window brings a second GPU surface and swap chain into a machine whose GPU the
  game is using, and ties the overlay's redraws to the main window's event loop.
- **Why not a separate program.** It would need a second binary in every package and update,
  the status API switched on with a token handed over, and its own avatar cache (Shell §18
  Q2). The presenter takes only the status snapshot, so the move stays possible.
- **Chosen:** the rows are an iced view rendered by iced's software renderer without a
  window (§5.3). It reuses the fonts, text shaping, icons and theme the client already has,
  and the overlay's look is covered by the same kind of golden-image tests as every screen —
  without a GPU.
- **Task 1 proves it** (alpha in the output, use from a second thread beside the wgpu
  renderer, time per frame). **Fallback** if it fails: the same `render` signature
  implemented by hand over `tiny-skia` and `cosmic-text` (both in the tree), drawing the
  pill, the avatar circle, the ring, the name and the icons directly. Nothing outside
  `fluxer_ui::overlay` changes.

### 8.4 Cost budget (each is a test or a checklist line)

- A frame is drawn only when the `OverlayFrame`, the scale, the transparency or an avatar
  changed. Counted by the fake: N identical snapshots → one `present`.
- At most **10 presents per second**: changes inside 100 ms are coalesced; a speaking change
  is on screen within 100 ms of the snapshot.
- Rendering a 10-row frame: under 5 ms at scale 1 and under 15 ms at scale 2, release build,
  on the CI runner (Task 1 measures; the budget is adjusted there if the runner is slower,
  not silently).
- Between changes the thread is blocked; no frame callbacks, no polling. The only periodic
  work is the one-second re-raise on X11 and Windows, which draws nothing.
- Memory: one bitmap (at most 480 × 800 px at scale 2, about 1.5 MiB) and at most 32 decoded
  avatars at row size.
- Nothing to show → the window is unmapped, so the compositor is back to the game alone.

## 9. Settings and the shortcut

**Settings → Voice & video → Overlay**, a third section after "Audio" and "Video"
(`section!("overlay", "Overlay", 11)` in `settings_tabs.rs`), built from the existing
settings rows (switch, pick list, slider):

| Control | Kind | Notes |
|---|---|---|
| "Show a voice overlay over games" | switch | the description says: "A small panel shows who is in your call and who is talking while another app is in front." |
| availability notice | text | only when not `Ready`: the reason of §6.4; "Experimental on GNOME"; on Windows always: "Not shown over games in exclusive fullscreen. Use borderless or windowed mode." |
| "Position" | pick list | four corners |
| "Size" | pick list | Small, Medium, Large |
| "Opacity" | slider | 30–100 % |
| "Display" | pick list | "Automatic" and the outputs the back end reported; hidden when there is one |
| "Show" | pick list | "Everyone in the call", "Only people speaking" |
| "When" | pick list | "Only while Flaxative is not focused", "Whenever I am in a call" |
| "Show myself" | switch | |
| "Show camera and stream marks" | switch | |
| "Show when someone joins or leaves" | switch | |
| "Show in screen captures" | switch | description per platform (§11) |
| "Show a preview" | button | 10 s of the panel with five sample rows (one speaking, one muted, one live) in the chosen corner, on the real desktop — the only way a user sees the placement without a call |
| shortcut hint | text + link | "Toggle with <combo>" / "No shortcut set", linking to Settings → Shortcuts |

Every control but the switch and the preview button is disabled while the overlay is off.
Changes apply at once (the next frame). "Toggle voice overlay" appears on the Shortcuts page
with the other global-capable actions, by being in `ShortcutAction::ALL`.

All strings are new (there is no original text to copy); the task that adds them lists them
in its PR, and they are collected in `docs/parity/overlay.md`.

## 10. Interaction

**None.** The overlay is click-through and keyboard-inert at all times, on every back end.
There is no "unlock to move" mode in this version: an interactive mode needs the window to
take pointer input on demand (on Wayland a second surface state with a non-empty input
region and a way to end it; on Windows dropping `WS_EX_TRANSPARENT` and handling a drag),
plus an on-screen affordance explaining it, on three back ends — roughly doubling the window
code for something used once. The smallest thing that is still good: four corners, three
sizes, and a preview button. Free placement (an x/y offset or a drag mode) is listed in §15.

## 11. Privacy and capture

The overlay shows names and avatars of the people in the call. A capture of the screen it is
on contains it unless the OS leaves it out.

| Platform | What is possible | Default (`in_captures` off) |
|---|---|---|
| Windows 10 2004 or later | `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)`: the window is left out of screenshots and of every capture API (this client's shares, OBS display capture, other chat clients). Works on a layered window drawn with `UpdateLayeredWindow` *(unverified; Task 2 has Charles check it)* | excluded |
| Windows 10 before 2004 | only `WDA_MONITOR`, which paints the window black in captures — not used | not excluded; treated as "cannot exclude" below |
| Wayland | **no protocol** lets a client keep its surface out of a screen capture. A capture of one *window* (the portal's window choice) never contains the overlay, since it is a different surface; a capture of a *monitor* does. KWin has window rules for hiding windows from capture, but nothing a client can set for itself *(unverified)* | see below |
| X11 | none. Window captures do not contain it; screen captures do | see below |

Where the window cannot be excluded, the client hides the overlay itself **while it is
sharing a screen**: the own share's source kind is `Screen`, or `SystemPicker` (the Wayland
portal, where the client is not told whether a monitor or a window was chosen — so it is
treated as a monitor). It stays shown during a share of kind `Window`. With "Show in screen
captures" on, nothing is hidden and nothing is excluded.

Consequence on Charles's desktop (KDE Wayland, where every share goes through the portal):
with the default, the overlay disappears for the length of any Flaxative screen share, even a
window share. Turning "Show in screen captures" on keeps it; it will then be visible to
viewers of monitor shares and not of window shares. The setting's description says exactly
this on Linux. Telling the two apart needs the portal's source type, which the capture path
does not surface today (§15).

**Other programs' captures on Linux** (OBS, another chat client): the client cannot know
about them and cannot hide from them. The description says so: "On Linux, other apps that
record your whole screen will include the overlay."

Also:

- The overlay shows nothing the voice panel does not already show to the same user, and
  nothing about anyone outside the current call.
- No pixels of the overlay, no avatar and no name are logged; logs carry the back end, sizes,
  counts and timings. The bitmap is never written to disk outside golden-image tests, which
  use made-up users.
- When streamer mode ("Streaming privacy", sub-project 7) is built, the overlay follows it;
  until then `in_captures` is the only switch.

## 12. Safety

### 12.1 Anti-cheat: the hard rule

**The overlay is a separate top-level window of Flaxative's own process. Nothing else is
acceptable, now or as a later "improvement":**

- no DLL injection, no code or thread in another process, no `LD_PRELOAD`, no Vulkan implicit
  layer, no OpenGL/DirectX interposition;
- no hooks: no `SetWindowsHookEx`, no `SetWinEventHook`, no detouring, no reading another
  process's memory, no opening a handle to the game's process;
- no drawing into another program's window, no reparenting, no child windows of the game;
- no driver, no elevation, no asking the user to run anything as administrator or root.

(The shell's global shortcuts use a low-level keyboard hook on Windows, decided and bounded
by Shell §8.3 and §12; the overlay adds none and does not depend on it.) A reviewer greps
every overlay PR for `OpenProcess`, `CreateRemoteThread`, `WriteProcessMemory`,
`SetWindowsHookEx`, `SetWinEventHook`, `LD_PRELOAD`, `ptrace` and `process_vm_`; the
acceptance test repeats the grep over the overlay modules.

This is why exclusive fullscreen on Windows is unsupported and stays so. A topmost
transparent window is what Discord's current overlay and the Xbox Game Bar's widgets are;
whether some anti-cheat product nonetheless reacts to *any* topmost window is *(unverified)*
and cannot be tested by agents. The overlay is off by default and one shortcut hides it.

### 12.2 Other

- **No input.** The window has an empty input region (Wayland, X11) or is transparent to hit
  testing (Windows); a test per back end asserts the flag or region that makes it so.
- **No focus.** The window never asks for activation; on Windows it cannot be activated.
- **Never above the lock screen** (§6).
- **Failure isolation.** A fault in the overlay ends the overlay, not the client or the call
  (§5.4).
- **Server data never panics it**: any name (empty, very long, right-to-left, control
  characters, emoji) and any number of participants render; a property test feeds arbitrary
  snapshots to the presenter and the renderer.

## 13. Testing

CI has no display server, no compositor and no GPU; no agent can run Windows code; **and no
agent or CI job may ever connect to Charles's Wayland compositor or X server or open a
window on his desktop.**

| Layer | How |
|---|---|
| Core | Table tests: the visibility table of §7 row by row; settings load/store value by value, clamping, an old file; the presenter with a fake time — linger, note expiry, the first-snapshot rule, the five-changes rule, the row limit and the promoted speaker, `show_self`, the marks' priority, the banner; `ToggleHidden` resets on join; the shortcut registry's exhaustiveness tests. Property tests: any snapshot sequence at any times never panics, never yields more than 10 rows + 3 notes, and always reaches "no deadline" once input stops. |
| UI | Golden images of the overlay content drawn by the software renderer (no GPU, so they also run on the Windows runner): one row, speaking, each mark, long name, right-to-left name, 10 rows + "+3 more", notes, banner, three sizes, opacity 30 and 100, opaque mode, scale 2. A test that the bitmap's background is fully transparent outside the pills. The settings section's model tests and screenshots (wgpu on lavapipe, as every settings page): off, on, unavailable, experimental. |
| Platform, pure | `geometry::origin` per corner, size and output rectangle; `pixels` (straight RGBA → premultiplied BGRA) against known values; `choose` over a table of desktop facts (KDE, sway, GNOME, X11, gamescope session, nested gamescope, Windows, forbidden); the Windows style bits and the X11/Wayland request lists as constants with tests that they contain the click-through and no-focus parts. |
| Platform, fake | The trait's contract on `FakeOverlay`; `system_overlay` under `FLUXER_OVERLAY_FORBID=1` touches nothing (a test with `WAYLAND_DISPLAY` and `DISPLAY` pointing at sockets that would record a connection). |
| Platform, private display (opt-in, never in `cargo xtask ci`) | `FLUXER_OVERLAY_TESTS=1`, **only** inside a display the test run itself started: `Xvfb`, headless `sway`, nested `kwin_wayland --virtual` under `dbus-run-session` with its own `XDG_RUNTIME_DIR`, as the spike did. The harness refuses to run when its `WAYLAND_DISPLAY` / `DISPLAY` equal the ones the shell was started with. Asserts: mapped above a fullscreen client; the input region is empty and a click from a virtual pointer reaches the client below (sway); unmapped after `hide`; no commit between two identical frames. |
| Runtime | `apps/fluxer/tests/overlay_runtime.rs` with the fake surface and a fake clock: one present per changed frame, coalescing, hide on every row of §7, avatars arriving, a surface loss recovered, a panic in the renderer contained, shutdown leaves `mapped() == 0`. |
| Whole app | Devserver `overlay` scenario, in-process (the acceptance task). |
| Windows | Compiled and clippy-clean on the Windows runner; logic behind traits tested everywhere; the window itself checked by Charles with the probe and the checklist. |
| Manual tool | `cargo run -p fluxer-platform --example overlay_probe -- [--corner …] [--seconds N] [--exclude-capture]`: the real back end with a built-in test picture. **Run by Charles only**, or by an agent inside a private display as above. |

Every command an agent runs outside `cargo xtask ci` has `FLUXER_OVERLAY_FORBID=1` and
`FLUXER_NO_DESKTOP_NOTIFICATIONS=1` in its environment and runs under `dbus-run-session`,
except the private-display tests, which unset the forbid switch inside the private session
only.

## 14. Only Charles, on a real machine

Collected into `docs/acceptance/overlay.md` by the last task:

- **KDE Wayland, NVIDIA**: the panel above a native Wayland game and a Proton (XWayland)
  game, fullscreen and borderless; clicks pass through; the game keeps focus; frame rate,
  frame pacing, variable refresh and tearing with the overlay shown / hidden / speaking-only;
  two monitors and the "Display" choice; scale 100 % and a fractional scale; the shortcut
  through the portal, including what KDE asks when the action is new; the lock screen;
  a Flaxative screen share and a window share; a game inside a nested gamescope window.
- **Windows**: everything, since nothing was ever run: the panel over a windowed, a
  borderless and a "fullscreen" DX11/DX12 game; that it is absent (and harmless) over an
  exclusive-fullscreen game; click-through; no focus, no task bar entry, not in Alt+Tab;
  125 %, 150 % and 200 % scaling and two monitors; `WDA_EXCLUDEFROMCAPTURE` against the
  Snipping Tool, a Flaxative monitor share and OBS display capture; HDR on; one game with an
  anti-cheat he already plays (he decides which, and whether).
- **X11 session** (KDE on X11): transparency with compositing on; the opaque fallback when
  a game suspends compositing; the lock screen.
- **Not his to check unless he has the machine**: GNOME, Sway/Hyprland, a Steam Deck — asked
  of community testers through the bug-report forum; the parity list says "not checked".

## 15. Deferred

| Item | To | What it would need |
|---|---|---|
| Game detection and "only over games"; game activity; quick share (#872) | a later sub-project of its own ("Game activity"), shared with #871 | Per-platform detection of the focused or fullscreen window (Windows and X11: direct; wlroots: `zwlr_foreign_toplevel_management_v1`; KDE: a KWin script or a privileged protocol; GNOME: nothing public), Steam's local data, a privacy design, and the server's presence model. None of it is needed to show who is talking. `ShowWhen` takes a new value when it exists. |
| gamescope session / Steam Deck Game Mode | follow-up | An X11 window on gamescope's display with the `GAMESCOPE_EXTERNAL_OVERLAY` atom (as mangoapp), finding that display from inside the session, and a Deck to try it on. |
| Interactive mode, free placement (drag, or x/y offsets) | follow-up | §10. |
| Telling monitor from window shares on Wayland, so the overlay stays during window shares | follow-up | The portal's `source_type` surfaced by `fluxer-capture`. |
| Fractional scale on Wayland | follow-up | `wp_fractional_scale_v1` and `wp_viewporter` in the layer-shell back end. |
| Overlay as a separate program fed by the status API | not planned unless asked (Shell §18 Q2) | A second binary in packages and updates; the presenter is ready for it. |
| Exclusive fullscreen on Windows; a Vulkan/GL layer on Linux | **never** | §12.1. |
| Channel name header, a clock, message notifications, per-user volume from the overlay | not planned | Out of the request; the last needs input. |

## 16. Risks and what could not be verified

- **Nothing was ever seen on real hardware.** The spike ran in headless sessions on virtual
  outputs; Windows code was only compiled. Every "works" of §4 on real hardware is an
  expectation until the checklist.
- **Cost on the game** (direct scanout, VRR, tearing, HDR) on KDE with NVIDIA and on Windows
  (the overlay may move a game out of independent flip into composition): unmeasured.
  Mitigation designed in: unmapped when empty; speaking-only mode.
- **Windows capture exclusion on a layered window** drawn with `UpdateLayeredWindow`:
  believed to work on Windows 10 2004+, not confirmed. If Charles's check in Task 2 fails,
  Windows is treated as "cannot exclude" (hidden while sharing a screen), and a follow-up
  tries a DirectComposition window.
- **Windows fullscreen optimisations**: that a topmost window shows over such games is from
  Microsoft's description, not observed.
- **GNOME**: the XWayland fallback is unproven in both stacking and click-through.
- **X11**: no real composited X11 session was tried (review finding of #843); which
  compositors unredirect under an override-redirect window; `LockedHint` per desktop.
- **Wayland click-through** was set per protocol and never observed with a pointer (review
  finding of #843); Task 2 observes it in a private sway.
- **The portal and a new shortcut**: what KDE does when a bound session asks for one more
  action.
- **KWin's capture rules** and whether they can apply to a layer surface.
- **Anti-cheat** reactions to a topmost window: unknowable in advance.
- **iced's software renderer off the UI thread**, with a transparent background: owned by
  Task 1, with a fallback.
- Not found: any result of Charles running `overlay_windows` (asked in PR #843); the Windows
  rows of `docs/parity/shell.md` still say "not checked (spike compiled only)".

Nothing found in the spike contradicts this design. Two details differ from it on purpose:
the spike's panel was top-right (the default here is top-left, Q2), and the spike drew with
`tiny-skia` directly (here iced's software renderer, which is `tiny-skia` underneath, with
the direct route as the fallback).

## 17. Feature-list plan (in place of parity)

- New `docs/parity/overlay.md`: every row of §3 with done / later + issue / not planned +
  reason; the matrix of §4 with, per cell, "tested by CI", "checked in a private display",
  "checked by hand on <date, machine>" or "not checked"; the new strings; the deferred items
  of §15 each with a `follow-up` issue.
- `docs/parity/shell.md`: row 96 → done (pointing at `overlay.md`); its matrix row removed in
  favour of the new file. `docs/acceptance/shell.md`: the "What sub-project 11 will add"
  section replaced by a pointer.
- `docs/parity/settings.toml`: hand-kept, fork-less entries for the eleven settings of §5.1
  and the shortcut. `xtask parity-check`: `overlay.md` in `FEATURE_LISTS`, `"11"` in
  `FINISHED`.
- The program overview's row 11 is brought up to date; the "Overlay spike" section of
  `crates/fluxer-platform/README.md` and the three spike examples are removed (the probe
  replaces them).

## 18. Open questions for the owner (non-blocking; the recommended answer is what gets built)

- **Q1 — On or off by default.** Recommended: **off**; a panel appearing over every program
  the first time someone joins voice would surprise the other users of the instance.
  Alternative: on for everyone.
- **Q2 — Default corner.** Recommended: **top-left** (where Discord's sat, and clear of most
  games' minimaps and kill feeds). Alternative: top-right, as the spike's picture.
- **Q3 — Everyone or only speakers by default.** Recommended: **everyone in the call**, with
  "only people speaking" one pick away. Alternative: speakers only (less on screen, and the
  cheapest for the game).
- **Q4 — When.** Recommended: **only while Flaxative is not focused**. Alternative: whenever
  in a call (it then also sits over Flaxative's own window).
- **Q5 — Captures.** Recommended: **kept out of captures** — excluded on Windows, hidden
  during a Flaxative screen share on Linux (on KDE Wayland that means during every share;
  §11). Alternative: shown in captures by default, so the overlay stays while you share.
- **Q6 — Join / leave notes.** Recommended: **in, on by default**, 4 seconds. Alternative:
  leave them out of this version.
- **Q7 — Camera and stream marks.** Recommended: **in, on by default**. Alternative: voice
  marks only.
- **Q8 — Moving it.** Recommended: **corners and sizes only, plus the preview button**; no
  unlock-and-drag mode in this version. Alternative: add free placement (about three more
  tasks).
- **Q9 — The shortcut's default.** Recommended: **Ctrl+Shift+O, global**, next to
  Ctrl+Shift+M and D (on KDE Wayland the key is whatever you pick in System Settings).
  Alternative: no default.
- **Q10 — The look.** Recommended: the sidebar's voice rows on dark pills (§8.1), nothing
  new. Alternative: a single panel with a header (channel name), or avatars only without
  names.
- **Q11 — GNOME.** Recommended: ship the XWayland fallback labelled "Experimental on GNOME"
  if Task 2 can show it working in a private session; otherwise say "not available on
  GNOME". Alternative: never offer it there.
- **Q12 — Game features (#872).** Recommended: **not here**; a later sub-project builds game
  detection once, for game activity, quick share and an "only over games" rule.
  Alternative: add "only over fullscreen windows" now for Windows, X11 and wlroots only
  (it would not work on KDE Wayland).
- **Q13 — Your runs.** Recommended: when Task 2 asks, you run `overlay_windows` on Windows
  (about five minutes: is it there, click-through, absent from a screenshot) and
  `overlay_layer_shell` over one real game on KDE (is it there, does the frame rate change);
  and `docs/acceptance/overlay.md` at the end. Neither blocks the build.

## 19. Sources

Issue #705 and its comment of 2026-11-18; #797; PR #843 and its reviews; #872; #837.
Desktop shell design §4, §5, §8, §12–§14, §18 and its sources (wayland.app
`wlr-layer-shell-unstable-v1`; Microsoft's "Demystifying Fullscreen Optimizations";
ValveSoftware/gamescope `steamcompmgr.cpp`; Discord's 2025 overlay posts; trigg/Discover;
overlayed). The native tree at 348eb6b0d: `crates/fluxer-proto/src/status.rs`,
`crates/fluxer-core/src/selectors/voice_status.rs`, `crates/fluxer-core/src/shell/{keybinds,
ports,settings}.rs`, `crates/fluxer-core/src/{ui,settings_tabs}.rs`,
`crates/fluxer-ui/src/testing/offscreen.rs`, `crates/fluxer-platform/examples/overlay_*.rs`
and the README's "Overlay spike", `crates/fluxer-platform/src/{images,displays,notify}`,
`apps/fluxer/src/{runtime,shell_rt}.rs`, `xtask/src/main.rs`, `Cargo.toml` (iced's
`tiny-skia` feature). Windows (`SetWindowDisplayAffinity`, layered windows, DPI awareness),
logind's `LockedHint`, Mutter's stacking of override-redirect windows and KWin's capture
rules are from memory of their documentation and marked *(unverified)* where the design
leans on them.
