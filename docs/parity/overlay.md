# In-game overlay feature list

Where the native client stands on the in-game voice overlay (#705) at the end of sub-project
11: every row of the Overlay spec's inventory (§3, numbered as there, in the Area column),
the runtime and safety rules the spec adds (§8.4, §12), what spec §15 defers, the strings the
overlay added, and every cell of its platform matrix (§4).

**There is no original.** The Electron client has no in-game overlay ("overlay" there is the
task bar icon and in-app layers; Desktop shell spec §3 row 96, `docs/parity/shell.md`). So this
is a feature list rather than a parity list: the second column is the item as the spec asks
for it, not a file of the fork.

Status is one of:

- `done`: built; the last column names the native module and the test or golden that shows it,
  and after "Partial:" what is still missing, with its `follow-up` issue.
- `later (N)`: built by sub-project N of the program overview (20 = the parity remainder of
  User settings, Settings spec §4.2, which takes the program's remaining follow-ups), with its `follow-up` issue.
- `not planned`: will not be built in this program as it stands; the last column says why.

`cargo xtask parity-check` (part of `cargo xtask ci`) checks the tables with a `Status` column
as it checks the other lists, and no row of any list may be `later (11)` now that sub-project
11 has built its UI. The platform matrix is not a status table and is not checked.
`crates/flaxative-ui/tests/screenshot_suite.rs` checks that every overlay golden is named here:
the settings screens (`OVERLAY_SCREENS`) as `` `<name>` `` and the overlay's own content
(`OVERLAY_CONTENT_SCREENS`, `fixtures/golden/overlay/`) as `` `overlay/<name>` ``.

Native paths: `core/overlay/` = `crates/flaxative-core/src/overlay/`, `platform/overlay/` =
`crates/flaxative-platform/src/overlay/`, `ui/overlay.rs` = `crates/flaxative-ui/src/overlay.rs`,
`settings/overlay.rs` = `crates/flaxative-ui/src/screens/settings/voice_video/overlay.rs`,
`overlay_rt` = `apps/flaxative/src/overlay_rt.rs`. Numbers in brackets are the Overlay plan's
tasks (`docs/superpowers/plans/2026-11-20-overlay.md`). The content goldens are drawn by iced's
software renderer (`tests/overlay_content.rs`, premultiplied RGBA, Linux and Windows) with a
reference copy in `docs/screenshots/overlay-<name>.png` (straight alpha, for viewing); the
settings goldens are those of `tests/screenshots.rs` with their copy in `docs/screenshots/`.
Every user in them is made up.

## Content

| Area | Item | Status | Native client |
| --- | --- | --- | --- |
| Content (1) | One row per user of the current call: avatar, display name | done | `core/overlay/presenter.rs` from the status snapshot (`selectors::voice_status`, 4), drawn by `ui/overlay.rs` as the sidebar's voice row on a pill (6); goldens `overlay/one_row`, `overlay/long_name_ellipsis` (ellipsis), `overlay/rtl_name` (right-to-left); a row whose avatar has not arrived shows the default avatar (`missing_avatar_draws_the_default`) |
| Content (2) | Speaking ring around the avatar | done | the sidebar's ring token (6); golden `overlay/speaking`; never while muted (`muted_never_speaks`, 4) |
| Content (3) | Self-mute, self-deafen, server-mute and server-deafen marks | done | `MuteMark`, `DeafMark`, deafened replaces muted, server before self (`deaf_replaces_mute`, `server_marks_win`, 4); goldens `overlay/mark_muted`, `overlay/mark_server_muted`, `overlay/mark_deafened`, `overlay/mark_server_deafened` |
| Content (4) | Own row first, with the own switches before the server echoes them | done | the snapshot's order and the local connection's switches (`selectors::voice_status`); `rows_keep_snapshot_order_when_someone_speaks` (4) |
| Content (5) | Streaming ("LIVE") and camera marks; a switch turns them off | done | `live_beats_camera`, `media_marks_off_hides_both` (4); goldens `overlay/mark_live`, `overlay/mark_camera`; "Show camera and stream marks" (11) |
| Content (6) | "+N more" beyond the row limit; a speaker is always in the visible rows | done | `MAX_ROWS` 10, `eleventh_user_becomes_plus_one`, `hidden_speaker_takes_the_last_quiet_row` (4); golden `overlay/ten_rows_plus_three` |
| Content (7) | "Only people speaking" mode with a linger | done | `LINGER_MS` 1500, `speaking_only_lingers_1500ms_then_empties`; nobody speaking gives no frame and the window is unmapped (`empty_frame_is_none`, 4, 10) |
| Content (8) | Join / leave notes for 4 s; a switch turns them off | done | `NOTE_MS` 4000, at most three, none on a call's first snapshot, for self, or when more than five change (`first_snapshot_makes_no_notes`, `six_changes_at_once_make_no_notes`, 4); golden `overlay/notes`; "Show when someone joins or leaves" (11) |
| Content (9) | "Reconnecting…" while the voice connection is being restored | done | `Banner::Reconnecting` over the last rows (`banner_while_reconnecting`, 4); golden `overlay/banner` |

## Layout

| Area | Item | Status | Native client |
| --- | --- | --- | --- |
| Layout (10) | Corner (four), margin 16 px | done | `OverlayCorner`, `Placement::new` (16 px), `geometry::origin` (`origin_per_corner_and_margin`, 5), the anchor on Wayland (`anchor_and_margin_per_corner`, 7); right-hand corners align the pills right (golden `overlay/corner_right`, 6) |
| Layout (11) | Size: small, medium, large, times the output's scale | done | `OverlaySize::scale()` 0.85 / 1.0 / 1.25 (3), the renderer draws at size × output scale (6); goldens `overlay/size_small`, `overlay/size_medium`, `overlay/size_large`, `overlay/scale_two`; on a fractional Wayland desktop (125 %, 150 %) the panel is drawn at the compositor's fractional scale and shown through a viewport (`wp_fractional_scale_v1`, `wp_viewporter`; `viewport_layout_keeps_the_bitmap_and_rounds_the_logical_size`, `fractional_desktop_draws_at_its_scale` on sway at 150 %, #1061) |
| Layout (12) | Opacity 30–100 % | done | clamped on load and in the settings (3, 11); goldens `overlay/opacity_30`, `overlay/opacity_100`; the opaque fallback without a compositor, golden `overlay/opaque` |
| Layout | Free placement: "Horizontal offset" and "Vertical offset", 0–1000 px beyond the margin | done | `OverlaySettings::{offset_x, offset_y}` (appended keys, clamped: `offsets_are_clamped`), `Placement::offset` and `margins()`, `geometry::origin` per axis (`offsets_move_the_panel_and_keep_it_on_the_output`), the layer surface's margins cut to the output (`offsets_are_margins_and_fit_the_output`), one present per change (`offset_change_moves_the_panel`); two sliders after "Opacity" (`each_control_emits_its_change`, #1059). Partial: no drag, see Deferred |
| Layout (13) | Display: automatic or one named output | done | `SurfaceEvent::Outputs` → `app.overlay.outputs` (10); Wayland `wl_output.name` (7), X11 RandR monitors (8), Windows GDI device names (9); "Display", hidden with one output (11, golden `settings_overlay_on`) |

## When it is shown

| Area | Item | Status | Native client |
| --- | --- | --- | --- |
| When (14) | Only while in a voice channel or DM call | done | `visibility::wanted` → `Hidden(NotInCall)`; `reconnecting` stays shown (`not_in_a_call_hides`, `reconnecting_is_shown`, 4); the window is let go of when the call is left (`hides_on_leave_lock_focus_and_toggle`, 10) |
| When (15) | "Only while Flaxative is not focused" (default) or always | done | `ShowWhen::{Unfocused, Always}` (`focused_window_hides_only_when_unfocused_is_asked`, 4); "When" (11). Game activity added a third choice, "Only while a game is running" (below, Deferred; `docs/parity/activity.md` row 19) |
| When | Only over the game: with a game detected, hidden while another app's window is in front, in every "When" mode ("Whenever I am in a call" included, where Flaxative's own window counts as another app's) | done | `HiddenBecause::GameNotInFront` (appended) from `OverlayEvent::FrontWindow`, the process of the window in front (`shown_only_while_the_game_is_in_front`); X11: `_NET_ACTIVE_WINDOW`'s owner by X-Resource or `_NET_WM_PID` (`front_window_is_followed`, Xvfb); Windows: `GetForegroundWindow` every 500 ms on the overlay's thread, no event hook (compiled and linted only); reported once per change and forgotten with the surface (`front_window_is_reported_to_the_store`). Partial: on Wayland (KDE, sway) the front window is not known, so it still shows over every window; the panel is not yet locked to the game's window (Windows owner window, X11 / XWayland transient-for, a KWin script for KDE) (#1553) |
| When (16) | Global shortcut "Toggle voice overlay" | done | `ShortcutAction::ToggleOverlay`, id `overlay_toggle`, Ctrl+Shift+O, global (3); hides until pressed again or the next call (`toggled_hidden_until_pressed_again_or_next_call`, 4); on the Shortcuts page (goldens `system_shortcuts_*`, redrawn by 3). On KDE a client that bound its shortcuts before asks once more, for the new action only (spikes §2, 6b) |
| When (17) | Hidden while the session is locked | done | `app.overlay.locked` from `SessionEvent::Locked` (`locked_session_hides`, 4); X11: logind's `LockedHint` (`platform/overlay/lock_linux.rs`, 8); Wayland and Windows: the lock screen covers it by design. The lock watch wakes the runtime (`OverlaySurface::set_wake`, #1062) |

## Privacy and window

| Area | Item | Status | Native client |
| --- | --- | --- | --- |
| Privacy (18) | Excluded from captures (Windows); hidden while this client shares a screen (elsewhere); a switch to show it | done | `set_capturable` per back end, `Hidden(SharingScreen)` for a `Screen` or `SystemPicker` share unless `Excluded` or "Show in screen captures" (`screen_share_hides_unless_excluded_or_allowed`, `window_share_does_not_hide`, 4; `screen_share_hides_when_not_excluded`, 10). Partial: Windows sets `WDA_EXCLUDEFROMCAPTURE` but reports `Unknown` until checked, so it hides during a share too (#1063); on Wayland every share is `SystemPicker`, so window shares hide it as well (#1060) |
| Window (19) | Wayland layer-shell back end | done | `platform/overlay/layer_shell.rs` (7): overlay layer, empty input region, no keyboard, no frame callbacks, a null buffer when hidden |
| Window (20) | X11 back end (X11 sessions; XWayland fallback on GNOME, labelled experimental) | done | `platform/overlay/x11.rs` (8): override-redirect ARGB window, XFixes-emptied input shape, re-raised once a second, opaque without a compositor; the experimental label for a Wayland desktop without layer-shell (golden `settings_overlay_experimental`). Partial: on GNOME it is not offered, `Unavailable(Gnome)`, because the XWayland fallback could not be shown working (spikes §2.3, #1064) |
| Window (21) | Windows layered-window back end | done | `platform/overlay/windows.rs` (9): `WS_EX_LAYERED`, `WS_EX_TRANSPARENT`, `WS_EX_TOPMOST`, `WS_EX_NOACTIVATE` and `WS_EX_TOOLWINDOW`, `HTTRANSPARENT`, `MA_NOACTIVATE`, `UpdateLayeredWindow`, per-monitor-v2 DPI; compiled and linted on the Windows runner, never run (the owner's checklist, `docs/acceptance/overlay.md`) |
| Window (22) | "Not available on this desktop" with the reason, in the settings | done | `overlay::choose` (`choose_table`, 5), `Unavailable::sentence` (3); golden `settings_overlay_unavailable` (11); `Failed` says "The overlay stopped after an error: … Turn it off and on again to retry." (10, 11) |

## Settings and tools

| Area | Item | Status | Native client |
| --- | --- | --- | --- |
| Settings (23) | Voice & video → Overlay section; "Show a preview" | done | `settings/overlay.rs` (11), the third section after "Audio" and "Video"; every control but the switch and the preview disabled while off; the preview is 10 s of five sample rows on the real desktop (`preview_shows_samples_for_10s_even_outside_a_call`, 4; `preview_shows_then_hides_after_10s`, 10); goldens `settings_overlay_off`, `settings_overlay_on`; the thirteen settings are in `settings.toml` (the offsets appended by #1059) (`voice-video-overlay-*`) |
| Tools (24) | `overlay_probe` example for Charles; `--no-overlay`; a line in `--debug-info` | done | `crates/flaxative-platform/examples/overlay_probe.rs` (5; `--corner`, `--seconds`, `--exclude-capture`, `--output`; refuses under `FLUXER_OVERLAY_FORBID`); `--no-overlay` → `Unavailable(Off)` (`no_overlay_option`, 10); `--debug-info`'s `overlay:` line (`debug_info_names_the_overlay_back_end`, 10). The Shell 5 spike examples are gone (7, 8, 9) |

## Runtime and safety (spec §5.4, §8.4, §12)

| Area | Item | Status | Native client |
| --- | --- | --- | --- |
| Runtime | One thread, started only when first wanted, drawing only a changed frame, at most 10 presents a second, nothing periodic but the re-raise | done | `overlay_rt` (10): `one_present_per_changed_frame`, `identical_snapshots_present_once`, `changes_within_100ms_are_coalesced`, `speaking_change_is_presented_within_100ms`, `nothing_starts_while_disabled`. Surface events (scale, outputs, loss, an X11 lock) wake the thread themselves: each back end's thread (Wayland reader, X11 event reader and lock watch, Windows message thread) calls the wake it was given (`OverlaySurface::set_wake`, #1062; `surface_events_wake_the_thread`) |
| Runtime | A fault in the overlay never ends the client or the call | done | `catch_unwind` around each wake, `Failed` reported, not restarted until switched off and on (`renderer_panic_is_contained_and_reported`, 10); a lost surface is made again (`lost_surface_is_recreated`) |
| Runtime | Hidden means unmapped; shutdown leaves nothing mapped | done | `hide` per back end (7, 8, 9), `mapped() == 0` after leaving, locking, focusing, toggling and shutting down (`hides_on_leave_lock_focus_and_toggle`, `shutdown_leaves_nothing_mapped`, 10) |
| Rendering | iced's software renderer, no window, a transparent bitmap sized to its content, a 10-row frame under 5 ms at scale 1 | done | `flaxative_ui::overlay::Renderer` (spikes §1, 6): median 0.60 ms at scale 1 and 1.55 ms at scale 2 on the owner's desktop (Overlay 1); `outside_the_pills_alpha_is_zero`, `bitmap_is_as_small_as_its_content`, `any_frame_renders` (6) |
| Safety | The hard rule: a separate top-level window of the client's own process; no injection, hook, other process's handle, `LD_PRELOAD` or graphics layer | done | each overlay PR grepped by its review; Overlay 14 adds the grep as a test |
| Safety | Nothing an agent or CI runs can reach the live desktop | done | `FLUXER_OVERLAY_FORBID` checked before any connection (`forbidden_env_connects_to_nothing`, 5), set by `cargo xtask ci` (`ci_sets_overlay_forbid`); the private-display guard (`private_display_guard_refuses_inherited_display`, 5) |
| Privacy | No names, avatars or overlay pixels in logs | done | `no_names_in_the_log` (10); `Failed` reasons are fixed sentences, never panic text |

## Deferred (spec §15)

| Area | Item | Status | Native client |
| --- | --- | --- | --- |
| When | Game detection, "only over games", game activity and quick share | done | built by sub-project 12 (Game activity, #872; `docs/parity/activity.md`): "When" gains "Only while a game is running" (`ShowWhen::GameRunning`, appended, `game_running`; not `GameFocused`, since focus cannot be known on Wayland: game activity spec §11); hidden as `HiddenBecause::NoGame` unless a game is detected and Flaxative is not focused; with detection off it behaves as the default and says "Needs game detection (Privacy & safety → Game activity)" (`game_running_hides_without_a_game`, `overlay_when_has_three_choices`, `overlay_note_when_detection_off`). The default is unchanged |
| Window | gamescope session / Steam Deck Game Mode | later (20) | an X11 window on gamescope's display with `GAMESCOPE_EXTERNAL_OVERLAY` (#1058); today `Unavailable(GamescopeSession)` with its sentence; the parity remainder (Settings spec §4.2, #1243) |
| Placement | Interactive mode: dragging the panel into place | later (20) | the x/y offsets are built (Layout, above); a drag needs the window to take pointer input on demand on three back ends and an on-screen affordance to end it (spec §10, §18 Q8, #1059); the parity remainder (Settings spec §4.2, #1243) |
| Privacy | Telling monitor from window shares on Wayland, so the overlay stays during window shares | later (20) | the portal's `source_type` surfaced by `flaxative-capture` (#1060); the parity remainder (Settings spec §4.2, #1243) |
| Layout | Fractional scale on Wayland | done | `wp_fractional_scale_v1` and `wp_viewporter` in the layer-shell back end (#1061): drawn at the scale in 120ths, a buffer of scale 1 given its logical size by `set_destination`; without them, the next integer scale as before. See Layout (11) |
| Window | Overlay as a separate program fed by the status API | not planned | not asked for (Desktop shell spec §18 Q2): a second binary in packages and updates; the presenter takes only the status snapshot, so the move stays possible |
| Window | Exclusive fullscreen on Windows; a Vulkan or GL layer on Linux | not planned | never: it needs code in the game's process (spec §12.1). The settings say so on Windows and suggest borderless mode |
| Content | Channel name header, a clock, message notifications, per-user volume from the overlay | not planned | out of the request; the last needs input (spec §10) |

Also left by the tasks and tracked: the
Windows capture exclusion still reported `Unknown` (#1063) and GNOME's XWayland fallback (#1064).
Avatars drawn square by the software renderer outside the overlay (#1065) are fixed: every
avatar, the overlay's included, is masked round on that renderer (`widgets::round_image`).

## Strings

All new: there is no original text. From the PRs of the tasks that added them.

- Settings (11): "Overlay"; "Show a voice overlay over games"; "A small panel shows who is in
  your call and who is talking while another app is in front."; "Experimental on GNOME"; "Not
  shown over games in exclusive fullscreen. Use borderless or windowed mode."; "The overlay
  stopped after an error: {reason}. Turn it off and on again to retry."; "Position" ("Top
  left", "Top right", "Bottom left", "Bottom right"); "Size" ("Small", "Medium", "Large");
  "Opacity"; "Horizontal offset", "Vertical offset" and their "{n} px" (#1059); "Display"
  ("Automatic"); "Show" ("Everyone in the call", "Only people
  speaking"); "When" ("Only while Flaxative is not focused", "Whenever I am in a call"; game activity added
  "Only while a game is running" and its note, listed in `activity.md`); "Show
  myself"; "Show camera and stream marks"; "Show when someone joins or leaves"; "Show in
  screen captures"; "Show a preview"; "Toggle with {combo}"; "Change in Shortcuts" ("No
  shortcut set" is Settings → Shortcuts' own).
- "Show in screen captures" descriptions (11): Windows, excluded: "When off, the overlay is
  left out of screenshots, recordings and screen shares, Flaxative's and other apps'.";
  Windows, not excluded or not known: "When off, the overlay hides while you share your screen
  from Flaxative. Other apps that record your screen will include it."; Linux: "When off, the
  overlay hides while you share a screen from Flaxative; on Wayland, during every share, since
  the system picker does not say whether you chose a screen or a window. When on, it stays,
  and viewers of a whole-screen share see it; window shares never include it. On Linux, other
  apps that record your whole screen will include the overlay."
- Not available (3): "The overlay is turned off for this run of Flaxative." (forbid switch);
  "The overlay is turned off by the --no-overlay option."; "The overlay does not work in a
  gamescope session (Steam Deck Game Mode) yet."; "The overlay is not available on GNOME.";
  "This desktop offers no way to show a window above a game."
- Failures (10): "The overlay stopped after an internal error."; "The overlay could not
  start."
- The panel (4): "+N more"; "{name} joined"; "{name} left"; "Reconnecting…"; the preview's
  sample names "Juniper", "Marlow", "Sable", "Tamsin", "Wren".
- Shortcut (3): "Toggle voice overlay". Command line (10): `--no-overlay`, "Show no in-game
  voice overlay for this run".
- Never shown: the X11 window name "Flaxative overlay" and class `flaxative-overlay` (8), the
  Wayland namespace `flaxative-overlay` (7), the Windows window title "Flaxative overlay" and
  class `FlaxativeOverlay` (9).

## Platform matrix (spec §4)

What was checked where, per cell: **tested by CI** (a test of `cargo xtask ci`: the pure parts
on every OS, the Windows back end compiled and linted on the Windows runner; never a display),
**checked in a private display** (an opt-in test or the probe run by an agent inside a headless
display the same command started, `tools/overlay-private-display.sh`, never real hardware or a
real game), **checked by hand on <date, machine>**, or **not checked**. No cell has been checked
by hand yet: no agent may open a window on the owner's desktop, and his runs are the
acceptance's (`docs/acceptance/overlay.md`, Overlay 14; the requests of #705).

| Where | Technique | Windowed / borderless game | Fullscreen game | Click-through, no focus | Evidence and verdict |
| --- | --- | --- | --- | --- | --- |
| KDE Plasma 6, Wayland (the owner's; NVIDIA) | layer-shell, overlay layer (7) | checked in a private display (nested KWin 6.8.2 on a virtual output, 2026-11-20: `maps_above_a_fullscreen_client`, `hide_unmaps`, `no_commit_between_identical_frames`); a real game not checked | checked in a private display (the same, over a fullscreen client); a real game, its frame rate, VRR and tearing not checked | the empty input region and no keyboard tested by CI (`requests_include_empty_input_region_and_no_keyboard`); a click not checked (KWin offers no virtual pointer) | first target; works in a headless KWin, real hardware pending |
| sway | layer-shell (7) | checked in a private display (headless sway 1.12, 2026-11-20: panel colour read back over a fullscreen `foot`) | checked in a private display (the same) | checked in a private display (a virtual-pointer click reaches the client below; fails with the default input region: `click_reaches_the_client_below`); output removal recovered (`survives_output_removal`) | works in a headless sway |
| Hyprland, niri, river, labwc, COSMIC | layer-shell (7) | not checked | not checked | not checked | expected as sway (doc); community testers |
| GNOME (Mutter), Wayland | none: `Unavailable(Gnome)` (5) | — | — | — | not available, tested by CI (`choose_table`); the XWayland fallback not checked (no Mutter, #1064) |
| X11 session with a compositor | override-redirect ARGB window, re-raised (8) | not checked (no compositing manager could run, spikes §2.2); a compositor leaving reports `Transparency(false)`: checked in a private display (Xvfb with a stand-in owner of `_NET_WM_CM_S0`) | not checked | the input shape emptied tested by CI (`input_shape_is_empty`); in Xvfb the pointer resolves to the window below: checked in a private display | expected; the owner's KDE-on-X11 run |
| X11 session without a compositor | the same window, opaque (8) | checked in a private display (Xvfb, 2026-11-20: `maps_and_has_no_input_rectangles`, `hide_unmaps`; the opaque fallback, spikes §2.2) | checked in a private display (Shell 5: above `glxgears -fullscreen` with the re-raise, Xvfb) | checked in a private display (`pointer_inside_resolves_to_the_window_below`) | works in Xvfb, opaque square panel |
| gamescope nested on a desktop | the desktop's back end | not checked | not checked | not checked | expected (doc) |
| gamescope session / Steam Deck Game Mode | none: `Unavailable(GamescopeSession)` (5) | — | — | — | not available, tested by CI (`choose_table`); deferred (#1058) |
| Windows 10/11, windowed or borderless | layered topmost click-through window (9) | not checked (compiled and linted only) | — | the style bits and hit-test answers tested by CI on every OS (`ex_styles_are_layered_transparent_topmost_noactivate_toolwindow`, `hit_test_answers_transparent`, `mouse_activate_answers_noactivate`); not checked on Windows | expected; the owner's run |
| Windows, "fullscreen" with fullscreen optimisations | the same (9) | — | not checked | as above | expected (doc) |
| Windows, true exclusive fullscreen | none without injection | — | not shown, by decision (spec §12.1) | — | cannot work; the settings say so (`capture_description_per_platform`, Windows notes model-tested, 11) |

| Feature | KDE Wayland | wlroots (sway) | X11 | Windows |
| --- | --- | --- | --- | --- |
| Capture exclusion | none by protocol: `NotSupported`, tested by CI; hidden during every Flaxative share (#1060) | as KDE | none: `NotSupported`, tested by CI | `WDA_EXCLUDEFROMCAPTURE` from build 19041 (`exclusion_needs_build_19041`, tested by CI); reported `Unknown` until checked (#1063); not checked |
| Lock screen | covered by the session lock, by protocol; not checked | as KDE | logind `LockedHint` (`locked_hint_true_reports_locked`, fake logind on a private bus: tested by CI); a real locker not checked | another desktop; not checked |
| Scale | integer buffer scale, or the fractional one through a viewport (`fractional_scale_wins_then_the_output_guess_then_whole_numbers`, tested by CI; on headless sway at 150 %, #1061); not checked on KDE | as KDE | `Xft.dpi / 96` (`scale_from_xft_dpi`, tested by CI); not checked | `GetDpiForMonitor`, per-monitor-v2 (`scale_from_monitor_dpi`, tested by CI); not checked |
| Display choice | `wl_output.name` (`unknown_output_name_falls_back_to_automatic`, tested by CI); two monitors not checked | output added and unplugged: checked in a private display | RandR monitors (`origin_from_randr_monitor`, tested by CI); not checked | GDI device names (`monitors_as_outputs_and_rects`, tested by CI); not checked |
| Shortcut | through the portal (Desktop shell); the new action's prompt from source only (spikes §2, 6b); not checked | the shell's back end; not checked | the shell's X11 grab; not checked | the shell's hook; not checked |
| Cost on the game | from source: the game may stay on an underlay plane (spikes §2, 6a); not checked | composited while mapped (from source); not checked | not checked | not checked |
