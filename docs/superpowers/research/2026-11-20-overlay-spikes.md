# Overlay spikes

Findings of the spike tasks of the in-game overlay plan
(`docs/superpowers/plans/2026-11-20-overlay.md`), one section per spike task, cited by the plan
and later tasks as *spikes §n*. Each section says what was read or measured, on what, and what
later tasks should build on.

By rule (Overlay plan, Global Constraints) no agent opens a window, a layer surface or a key
grab on the owner's desktop. Nothing in §1 needs a display: iced's software renderer draws
into memory.

## 1. The overlay content through iced's software renderer (Overlay 1, #1019)

**Choice: iced's software renderer** (`iced_tiny_skia` through `iced::Renderer`'s headless
path, as `testing::Offscreen::tiny_skia()` already uses it). It passes all four conditions of
the plan's decision rule. The hand-drawn fallback (`tiny-skia` + `cosmic-text` directly) is
not needed.

Sources read at the versions `Cargo.lock` pins, from the local registry
(`~/.cargo/registry/src/index.crates.io-*/`): `iced_tiny_skia` 0.14.1, `iced_graphics`
0.14.0, `iced_wgpu` 0.14 (its `Headless` impl only), `tiny-skia` 0.11.4. The checks are
`crates/fluxer-ui/tests/overlay_spike.rs`; the measurements are its `#[ignore]`d `spike_*`
tests.

### 1.1 The decision rule, condition by condition

| Condition | Result | Evidence |
|---|---|---|
| (a) alpha 0 outside the pills, partial alpha on rounded corners; straight or premultiplied | **pass; premultiplied RGBA** | Tests `transparent_background_has_zero_alpha` (every pixel outside a pill on `Color::TRANSPARENT` is `[0, 0, 0, 0]`), `rounded_corner_has_partial_alpha` (the arc of a 12 px corner has anti-aliased pixels of alpha 1–254, each with colour ≤ alpha), `output_is_premultiplied_rgba` (half-transparent red reads `[128, 0, 0, 128]`, not `[255, 0, 0, 128]`). From the source: `Headless::screenshot` (`iced_tiny_skia/src/lib.rs:453`) calls `window::compositor::screenshot` (`window/compositor.rs:222`), which draws into a `tiny_skia::PixmapMut` over a `Vec<u32>` and copies each pixel out as bytes R, G, B, A with no division by alpha (`:251-267`). A `PixmapMut` holds premultiplied pixels (`tiny-skia/src/pixmap.rs:440`). iced swaps red and blue when it hands a colour to tiny-skia (`engine.rs:650` `into_color`), so the pixmap's memory is premultiplied B, G, R, A, and the `u32` shifts of the copy turn it back to R, G, B, A on a little-endian machine. The clear colour is written with `BlendMode::Source` over the whole frame first (`lib.rs:67-101`), so `Color::TRANSPARENT` leaves exact zeros. |
| (b) a second software renderer on a spawned thread, in a process that also has a wgpu renderer; how long the font lock is held | **pass** | Test `renders_on_a_second_thread_beside_wgpu`: the wgpu renderer is created and draws on the test thread while a spawned thread creates its own `Offscreen::tiny_skia()` and draws the ten-row panel ten times at the same moment; every frame of the spawned thread equals, byte for byte, the frame drawn on the test thread. The wgpu half ran here (this machine has an adapter) and skips itself where `Offscreen::try_wgpu()` finds none. What is shared: iced's one `FontSystem` behind a global `RwLock` (`iced_graphics/src/text.rs:116`). The software renderer takes its write lock once per text drawn (`iced_tiny_skia/src/text.rs:52, 79, 110, 163`) and layout takes it once per paragraph shaped (`iced_graphics/src/text/paragraph.rs:69, 115, 186`); nothing holds it across a frame. Everything else is per renderer: the tiny-skia `Engine` with its glyph, image and SVG caches is a field of each `Renderer` (`lib.rs:49`, "TODO: Shared engine"). Measured (`spike_font_system_lock_hold`, release): while the overlay thread draws 50 warm frames, another thread taking the write lock in a loop waits 20 ns at the median and **0.8 ms at the longest** (scale 1; 0.43 ms at scale 2). That is the worst the UI thread can be held up by one overlay frame. |
| (c) ten rows (avatar image, name, two icons) under 5 ms at scale 1, under 15 ms at scale 2, release | **pass** | `spike_ten_rows_render_time`, release build, one renderer across frames as the overlay thread will keep it, avatar handles reused (spec §8.4 keeps decoded avatars): median **0.60 ms** at scale 1 (slowest of 50: 0.79 ms), **0.84 ms** at 1.25, **1.55 ms** at scale 2 (slowest 1.87 ms). The first frame of a new renderer costs about **10 ms** at every scale (shaping, glyph and SVG rasterisation, image upload into the caches); later frames reuse the caches. The same panel's ten pills alone (no text, pictures or icons): 0.32 ms. Machine: AMD Ryzen 9 9950X, Linux, not the CI runner (see 1.3). |
| (d) scale factors 1, 1.25, 2 give the expected pixel sizes | **pass** | Test `scale_two_doubles_the_bitmap`: an 80 × 40 logical frame is 80 × 40, 100 × 50 and 160 × 80 device pixels at 1, 1.25 and 2, and a 40 × 20 pill covers exactly 800, 1250 and 3200 opaque pixels. `a_fractional_logical_size_rounds_the_bitmap_up`: 33 × 7 at 1.5 is 50 × 11; 100 × 10 at 1.1 is 110 × 11 (1.1 is not exact in `f32`; the edge is rounded up only past a thousandth of a pixel). Text is laid out in logical pixels and its glyphs rasterised at the scale (`iced_tiny_skia/src/text.rs` `draw` passes `transformation.scale_factor()` to the rasteriser), so scale 2 is sharp, not an upscaled bitmap. |

### 1.2 What was added to `fluxer-ui`

`testing::Offscreen` (existing callers unchanged):

- `Offscreen::try_wgpu() -> Option<Offscreen>`: the wgpu renderer, or `None` without an adapter.
- `Offscreen::render_scaled(view, (width, height), scale, clear) -> RgbaImage`: lays the view out
  in `width × height` logical pixels and draws it at `scale` onto `clear`; the image is
  `ceil(width × scale) × ceil(height × scale)`. `render` and `render_at` are this at scale 1 on
  the theme's background.

### 1.3 For Task 6 and the back ends

- **Pixel format handed to the back ends: premultiplied RGBA8, row-major, no padding**
  (`width × 4` bytes per row), exactly what `render_scaled` returns on the software renderer.
  Wayland `wl_shm` `ARGB8888`, the X11 32-bit ARGB visual under a compositor and Windows
  `UpdateLayeredWindow` with `AC_SRC_ALPHA` all take premultiplied B, G, R, A in memory: each
  back end swaps bytes 0 and 2 of every pixel and does no alpha arithmetic. Opaque mode is
  `render_scaled` with an opaque clear colour; every alpha is then 255.
- **Create the renderer on the overlay thread and keep it.** `Renderer::new()` builds the
  `Offscreen::tiny_skia()` equivalent on the calling thread; it never needs to cross threads
  (whether `iced::Renderer` is `Send` was not checked and does not matter). Keeping it keeps
  the caches: a new renderer per frame would cost the ~10 ms first frame every time.
- **The bitmap "sized to its content"** needs the laid-out size: lay the view out once with
  limits of 240 × (rows × row height) logical pixels (the cap of spec §8.1) and draw at the node's
  size. `Offscreen` does not expose the layout today; Task 6, which moves it to `offscreen.rs`,
  adds that.
- **Font lock.** One overlay frame holds iced's font lock at most ~0.8 ms at a time (here), in
  short pieces, and only when the frame is drawn (spec §8.4: only on change, at most 10 per
  second). No change to iced is needed.
- **Budget.** The spec's budget (5 ms at scale 1, 15 ms at scale 2) is kept: it leaves a factor
  of about 8 over this machine. The Linux runner was not used for the measurement (the gate runs
  ignored tests in a debug build and does not print their output); a runner up to 8× slower than
  this desktop still passes. To measure there:
  `cargo test --release -p fluxer-ui --test overlay_spike spike -- --ignored --nocapture`.
- **Not on the Windows runner.** Spec §13 says the overlay goldens "also run on the Windows
  runner". They cannot as things stand: a test binary that builds `iced::Renderer` links wgpu's
  GL backend and cannot be loaded on the Windows runner (#93, no `opengl32.dll` on Server Core),
  which is why every renderer test in `fluxer-ui` is `#![cfg(not(windows))]`, this spike's
  included. Task 6's `overlay_content.rs` needs the same attribute; the goldens run on Linux only.
  The shipped client is not affected (a desktop Windows has `opengl32.dll`).
- **Goldens can be compared exactly.** The software renderer is deterministic: frames from two
  threads and two renderers are byte-identical on one machine, so Task 6 may compare its goldens
  exactly on the runner that made them (whether tiny-skia's SIMD paths give the same bytes on
  another CPU was not checked).
# In-game overlay spikes (sub-project 11)

Results of the overlay plan's spike tasks (`docs/superpowers/plans/2026-11-20-overlay.md`,
Phase 0), one section per task, cited by the plan and the spec as *spikes §n*. The earlier
spike (Shell 5, #797, PR #843) is in the "Overlay spike" section of
`crates/fluxer-platform/README.md`; nothing it answered is redone here.

## 2. What the first overlay spike left open (Overlay 2, #1020)

Run on 2026-11-20 on Charles's machine, **only inside private displays** started by
`tools/overlay-private-display.sh` (its own `XDG_RUNTIME_DIR`, XDG config and data
directories, D-Bus session bus, with the inherited `WAYLAND_DISPLAY` and `DISPLAY` unset first
and the handed-over display checked against them). Nothing was run against the live session.
Versions: sway 1.12 (wlroots 0.20), KWin 6.8.2, Xvfb (xorg-server), foot 1.28.

### The answers

| # | Question | Result | Evidence |
|---|---|---|---|
| 1 | Wayland click-through, observed with a pointer | **Works** on sway (wlroots): a click inside the overlay reaches the fullscreen client below; the control (same surface, default input region) stops it | observed (private headless sway) |
| 1b | The same on KWin | not checked: KWin offers no `zwlr_virtual_pointer_v1` (the nested KWin advertises none, so the injector cannot click) | — |
| 2 | X11 with a compositing manager: transparency, stacking, compositor exiting while mapped | **not checked**: no `picom`, `xcompmgr` or `compton` installed; `kwin_x11` is installed but does not start (`symbol lookup error: /usr/lib/libkwin-x11.so.6: undefined symbol: _ZN12ScreenLocker7KSldApp4lockE…`, a packaging mismatch on this machine). The opaque fallback was checked without a compositor (below) | observed (Xvfb) for the fallback only |
| 3 | GNOME: `overlay_x11` through Mutter's XWayland above fullscreen clients, click-through | **not checked**: neither `mutter` nor `gnome-shell` is installed | — |
| 4 | Windows: capture exclusion of the layered window, per-monitor-v2 DPI | **pending Charles** (non-blocking): `overlay_windows` now has `--exclude-capture` and per-monitor-v2 awareness; comment on #705 asks him to run it | compiled only (Windows runner) |
| 5 | KDE on his hardware: frame rate, VRR, tearing with the layer surface over a fullscreen game | **pending Charles** (non-blocking): same comment on #705 | — |
| 6a | Direct scanout of a fullscreen game while an overlay-layer surface is mapped | wlroots: **no** (composited). KWin 6.8: the game may stay on a hardware plane as an **underlay** below the composited scene, when the driver offers the planes; otherwise composited | from source (below) |
| 6b | GlobalShortcuts portal: a bound session binds one more shortcut | Allowed by the portal; **KDE prompts once, for the new shortcut only**; the call must repeat the whole list | from source (below) |

### 1. Click-through on Wayland, observed

Set-up (`tools/overlay-private-display.sh sway`, 1280×720, `for_window [app_id="click-target"]
fullscreen enable` in the generated config): `foot --app-id click-target` runs
`tools/overlay-click-check.py target LOG`, which turns on mouse reporting in pixels
(SGR-Pixels, mode 1016) and logs every button event — the fullscreen "game". Then
`overlay_layer_shell` (top-right, 16 px margin: the rectangle x 944–1264, y 16–216), then
`tools/overlay-click-check.py click X Y`, a `zwlr_virtual_pointer_v1` on the seat (Wayland
wire protocol spoken directly, no library): `motion_absolute`, `frame`, left `button`
pressed and released, each followed by `frame` and a `wl_display.sync`.

| Run | Overlay's input region | Click inside (1100, 100) | Click outside (300, 400) |
|---|---|---|---|
| overlay as built | empty (`set_input_region` with an empty region) | **reaches the game**: `press 1 x=1100 y=101`, `release 1 x=1100 y=101` | reaches the game |
| control | default (`--accept-input`: the whole surface) | **does not reach the game** (nothing logged) | reaches the game |

(foot reports y one pixel lower than the injected position in both runs; the click is the
same.) A `grim` screenshot of the private output showed the panel above the fullscreen foot.
So the empty input region is what makes the layer surface click-through, and it is observed,
not only set: the plan continues.

How to repeat (inside the private display only):

```text
OVERLAY_SWAY_CONFIG='for_window [app_id="click-target"] fullscreen enable' \
  tools/overlay-private-display.sh sway -- sh -c '
    foot --app-id click-target python3 -I tools/overlay-click-check.py target /tmp/clicks.log &
    sleep 2; target/debug/examples/overlay_layer_shell --seconds 6 & sleep 1.5
    python3 -I tools/overlay-click-check.py click 1100 100
    python3 -I tools/overlay-click-check.py click 300 400
    sleep 5; cat /tmp/clicks.log'
```

KWin: `overlay_layer_shell` maps on the overlay layer in the nested KWin 6.8.2 as in
Shell 5, but KWin has no `zwlr_virtual_pointer_v1` (its own fake-input protocol is
privileged), so the click is not observed there. The settings may say "works" for
wlroots compositors; KWin's click-through stays "expected" until Charles's run (item 5's
comment asks him to click on it) and goes to Task 14's checklist.

### 2. X11 with a compositing manager

Not checked: no compositing manager can run here (above). What was checked, in plain Xvfb
(no window manager, no compositor), with `glxgears -fullscreen` under the overlay:

- Without a compositor the example says so (`_NET_WM_CM_S0` has no owner) and the
  transparent corners show black (pixel at (945, 17): `#000000`; the panel `#0D0E10`, the
  premultiplied value shown raw).
- **`overlay_x11 --opaque`** (new) composites the panel over its solid background before
  `PutImage`: the corner pixel is then `#111214`, the panel colour, and the panel is a solid
  square, as spec §6.2's fallback describes.
- The pointer at (1100, 100) inside the overlay resolves to the window below
  (`xdotool getmouselocation`), as Shell 5 found.
- `overlay_x11` now watches the `_NET_WM_CM_S<n>` selection (XFixes
  `SelectSelectionInput`) and prints each change while it runs, so a compositor exiting or
  starting while the window is mapped shows. Not exercised (no compositor to stop).

So the X11 rows of the settings stay "expected" for transparency with a compositor; the
opaque fallback is what this spike shows working. Charles's KDE-on-X11 run stays in Task 14's
checklist (spec §14), with "stop compositing (Alt+Shift+F12) while the overlay shows: does it
turn into the opaque square at the next frame".

### 3. GNOME

Not checked (no Mutter). By the plan's fallback, **`choose` returns `Unavailable(Gnome)`** on
a GNOME Wayland session (spec Q11's alternative: "not available on GNOME") instead of
`X11 { experimental }`. A community tester with GNOME can change that later with the same
`mutter` kind of `tools/overlay-private-display.sh`, which is written and exits with status
3 ("not checked") when Mutter is missing.

### 4 and 5. Charles's runs (non-blocking)

`overlay_windows` gains:

- `--exclude-capture`: `SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)` right after
  the window is created, printing the result, `GetLastError` and the affinity read back with
  `GetWindowDisplayAffinity` (`0x11` = excluded).
- Per-monitor-v2 DPI awareness for the process (`SetProcessDpiAwarenessContext` before any
  window; it prints whether it was granted) and the window's DPI (`GetDpiForWindow`). The
  spike's bitmap stays 320×200 physical pixels; the real back end scales the content.

The comment on #705 (https://git.forked.io/charles/fluxer-native/issues/705#issuecomment-9991) asks him for: the panel over a windowed, a borderless
and a "fullscreen" game, with and without `--exclude-capture`, and a screenshot (Win+Shift+S
and Print Screen) each time; on KDE, `overlay_layer_shell --seconds 60` over one real
fullscreen game, noting frame rate, variable refresh and tearing while it is shown and after
it goes, and whether a click on the panel reaches the game. Until he answers, Task 9 is built
on the documented behaviour and the capture exclusion is reported `Unknown` (plan header).

### 6. From source

**wlroots 0.20** (`types/scene/wlr_scene.c` at tag 0.20.0, the version sway 1.12 links here):
`wlr_scene_output_build_state` tries direct scanout only when "there is only one entry in the
render list" — `list_len == 1` at line 2438 (comment at 2432–2435). A mapped overlay surface
on the output is a second entry, so the fullscreen game is composited (one render pass per
frame) while the overlay is mapped, and scanned out directly again once it is unmapped.
(`WLR_SCENE_DISABLE_DIRECT_SCANOUT`, line 198, is the only switch.)

**KWin 6.8.2** (`src/scene/workspacescene.cpp` at tag v6.8.2), `WorkspaceScene::layerCandidates`
(line 391) walks the items top-down with `findOverlayCandidates` (line 293):

- `isCandidate` (line 263) accepts only surfaces with a dmabuf buffer and opacity 1 (and that
  update quickly or are an opaque fullscreen buffer, lines 272–283). The overlay is a
  `wl_shm` surface, so it is never a candidate: its rectangle is added to `occupied` and
  `needsCompositedScene` is set (lines 362–372).
- The game below is a candidate; since it intersects `occupied`, it can only be an
  **underlay**, and only if it is fully opaque (lines 343–349); the composited scene
  (`containerItem`) is then put above it (lines 478–485). If the planes needed exceed
  `maxTotalCount` (what the output's hardware offers), or the game is not opaque, the result
  is the fallback: everything composited (lines 353–360, 462–467).

So on KWin the game can keep a hardware plane under the overlay where the GPU and driver
offer underlays; whether NVIDIA's driver does under KWin 6.8 is not established from source
and is item 5 of Charles's run. On both compositors, unmapping the overlay (spec §6.1:
a null buffer) restores the fullscreen path — which is why the design unmaps whenever there is
nothing to show.

**GlobalShortcuts portal** (xdg-desktop-portal 1.22.1, `src/global-shortcuts.c`;
xdg-desktop-portal-kde 6.8.2, `src/globalshortcuts.cpp`):

- The frontend's `handle_bind_shortcuts` (line 404) checks options, shortcut ids and the
  session (lines 425–451) and passes the call to the back end; nothing refuses a second
  `BindShortcuts` on a session that already bound some.
- KDE's `GlobalShortcutsPortal::BindShortcuts` (line 244) splits the request against what the
  session already has (`session->shortcutDescriptions()`): new ids are the set difference
  (line 277), returning ids the intersection (line 279). With no new id it answers at once,
  no dialog (lines 297–302). With new ids it shows **one dialog listing only the new
  shortcuts** (the returning ones shown as already set; lines 304–312). Rejected: the new
  ones are still registered, with no key, so the user is not asked again and can set a key in
  System Settings; the returning ones stay bound (lines 314–330).
- The session's actions become exactly the shortcuts of the call (`setActions` of new ∪
  returning, lines 299 and 328): **an id left out of a later call is dropped**. So when
  "Toggle voice overlay" (`ShortcutAction::ToggleOverlay`) is added, the client binds the
  whole list as it does today, and an existing KDE user sees one prompt for the new action.

### What the settings may say (decision rule)

| Desktop | Wording |
|---|---|
| sway and other wlroots compositors | works (stacking: Shell 5; click-through: observed here) |
| KDE Plasma Wayland | works for stacking (Shell 5, nested KWin); click-through, cost on the game: expected, Charles's checklist |
| X11 with a compositor | expected (not checked) |
| X11 without a compositor | works, opaque square (Shell 5 stacking with re-raise; opaque fallback here) |
| GNOME Wayland | **not available** (`Unavailable(Gnome)`: not shown working) |
| Windows | expected; capture exclusion `Unknown` until Charles's run |

### Tools for later tasks

- `tools/overlay-private-display.sh <xvfb|kwin-x11|sway|kwin|mutter> -- <command>`: Tasks 7,
  8 and 14 run their opt-in tests through it. Exit 3 = not installed ("not checked"), 4 =
  refused, 5 = did not come up. It exports `SWAYSOCK` for sway and `PRIVATE_DISPLAY_PIDS`.
- `tools/overlay-click-check.py target|click`: the click observation of §1, for Task 7's
  private-display test on sway.
