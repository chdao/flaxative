# Screen share parity

Where the native client stands on every piece of the original client's screen-share UI
(Screen share spec §3.8 "UI inventory", built as spec §10 "UI") and on every screen-share
setting (spec §11), at the end of the Screen share sub-project's UI work (Screen share plan,
Task 29). The per-setting list of the settings pages is `docs/parity/settings.toml` (its
owner-3 entries); this file is the feature-level view. `docs/parity/voice.md` is the same
view of the voice UI.

Status is one of:

- `done`: built; the last column names the native module and its screenshot test, and after
  "Partial:" what of the original is still missing, with its `follow-up` issue.
- `later (N)`: built by sub-project N of the program overview (5 = Camera, 6 = Desktop
  shell, 13–20 = the follow-ups of User settings, Settings spec §4.2, with 20 = the parity remainder).
- `not planned`: will not be built; the last column says why.

`cargo xtask parity-check` (part of `cargo xtask ci`) checks this table as it checks
`voice.md`: every row has a status, a `later` names its sub-project, a `not planned` gives a
reason, and no row is left `later (3)` now that sub-project 3 has built its UI. Fork paths are
under `fluxer_app/src/`; native paths under `crates/flaxative-ui/src/`; screenshots are the
golden images of `crates/flaxative-ui/tests/screenshots.rs`, with a reference copy in
`docs/screenshots/`.

One gap runs through every row that draws video: the running app does not hand its
`FrameBus` to the views yet (#237). The screens draw the bus they are given (the screenshot
tests give them one), but in the app the picker's thumbnails, the hover card's preview, the
stream tiles and the focused stream show their placeholder or surface until #237 lands. The
capture, the encode, the publication, the op 4 sequence, the previews and the remote video
on the runtime's bus all work (`apps/flaxative/tests/screenshare_runtime.rs`).

## Control bar and connection panel

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Control bar | Screen share button (`VoiceControlBar.{tsx,module.css}`): `MonitorPlayIcon`, `--vc-success` while sharing, disabled at 0.45 | done | `screens/main/screenshare/mod.rs` (`share_button`), screenshot `control_bar_sharing` |
| Control bar | Tooltips "Share your screen" / "End screen share" / "You can't share your screen in this channel" | done | `screenshare::share_button` (`can_stream`) |
| Control bar | Caret (1.0625 rem, on hover) and right-click: the stream settings menu and "Screen share settings" | done | `screenshare::menu`, screenshot `stream_settings_menu` |
| Control bar | `ActiveScreenShareMenu.tsx`: "Stop streaming", "Change stream", "Stream quality" submenu | done | `screenshare/active_menu.rs`, screenshot `control_bar_sharing` |
| Control bar | "Stop watching stream" (`EyeSlashIcon`, `--vc-danger-bg`) while a stream is focused | done | `call/control_bar.rs` (`ControlBarModel::stop_watching`), screenshot `stream_focus` |
| Connection panel | Media button (2 rem, `--status-online` 15 % while sharing), "Configure or end screen share" | done | `screens/main/voice_panel.rs` with `screenshare::share_button(MenuOrigin::Panel)` |

## Stream settings menu

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Stream settings | `StreamSettingsMenuContent.tsx`: "Streaming mode" radios (Gaming / Screen share / Custom) with the two-line descriptions | done | `screenshare/settings_menu.rs`, screenshot `stream_settings_menu` |
| Stream settings | Custom: "Resolution" (480p–Source) and "Frame rate" (15/30/60 FPS) submenus | done | `settings_menu::full` |
| Stream settings | Premium options: atom badge in `--plutonium-icon`, the "requires" notice; hidden without premium on the instance | done | `settings_menu.rs` from `flaxative_core::voice::stream::stream_settings_model` |
| Stream settings | Audio group: "Capture desktop audio" / "Capture app audio" / "Share stream audio" | done | `settings_menu.rs` (`SetMuteStreamAudio`) |
| Stream settings | Stream audio in stereo: `SCREEN_SHARE_AUDIO_PUBLISH_OPTIONS` publishes with `forceStereo: true` at 128 kbit/s (`features/voice/utils/AudioPublishOptions.ts:40-49`) | done | `flaxative-voice` `rtc::screen_audio_options` (`stereo: true`) through the patched `livekit` 0.10.1 (`third_party/livekit`, Text chat 54, #223); `tests/livekit_interop.rs` `screen_share_audio_arrives_in_stereo` |
| Stream settings | Linux "Audio sources: {summary}" submenu (`AudioSourcePickerLinux.tsx`): "Capture" (Entire system audio / None), "Include apps", "Exclude from system", "Refresh audio sources"; hidden without PipeWire | done | `settings_menu.rs` from `flaxative_core::voice::stream::audio_sources` and `Streams::audio_targets` (#233), screenshot `stream_menu_audio_sources`. For an application share (a window, or "Stream <game>") the submenu holds the window share setting instead, stored apart from the screen's (`window_share_audio_source_mode`, a native addition: the original's window scope lasted one share): "Shared window audio" (the default, the window's process tree), "Entire system audio", "Include apps" on Linux; offered on Windows too (process loopback) |
| Stream settings | Linux "Audio settings" submenu (`VenmicSettingsSubmenu`): Only speakers, Only default speakers, Ignore input media, Ignore virtual, Ignore hardware devices, Granular selection, Device selection | done | `settings_menu.rs` (`VoiceSettingChange::LinuxAudioCapture`), screenshot `stream_menu_audio_settings` |
| Stream settings | Windows "Playback devices" submenu (session-mixer mode) | not planned | the native client captures by process loopback, which has no per-device mode (spec §14) |
| Stream settings | "Hide preview thumbnail" checkbox | done | `settings_menu.rs` (`HidePreview`) |
| Stream settings | Compact live variant in the active-share menu ("Stream quality") | done | `screenshare/active_menu.rs`, screenshot `control_bar_sharing` |

## Source picker

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Source picker | `ScreenSharePickerModal.{tsx,module.css}`: the modal (73.75 × 47.5 rem, min 32.5 rem, radius 1 rem) | done | `screens/main/screenshare/picker.rs` (`metrics`), screenshot `picker_windows` |
| Source picker | Tabs "Applications" / "Entire screen" | done | `picker::Tab` |
| Source picker | "Devices" tab (capture cards) | done | Capture card 6 (#183): `picker.rs` (`Tab::Devices`, `Content::Devices`) from `flaxative_core::voice::stream::device::devices` (the camera's list without "Default"; nothing is opened to list it), "Select" previews under `VideoKey::DevicePreview`, the footer's "Stream" shares `SourceChoice::Device`; screenshots `picker_devices`, `picker_devices_selected`, `picker_devices_empty`. The capture cards' rows are in "Capture devices" below |
| Source picker | `PickerCardButton.tsx`: 16:9 cards, hover overlay with "Share screen" | done | `picker.rs`; Partial: thumbnails stay placeholders in the app until #237 |
| Source picker | Footer summary ("Screen share • Clearer text • 1080p • 30 FPS • …") and the gear "Stream settings" | done | `picker::Summary`, the gear opens the stream settings menu (`MenuOrigin::Picker`) |
| Source picker | Previews notice ("Screen share previews are enabled." / "Disable") | done | `picker.rs`; "Disable" turns on the privacy switch that stops preview uploads (#238) |
| Source picker | `NativeDisplayPickerState.tsx`: Wayland's "Open system picker" | done | `picker::Content::SystemPicker`, screenshot `picker_wayland` |
| Source picker | "Change stream" (switch source while live) | done | `picker` opened with `switch: true` → `ChangeScreenShareSource` |

## Capture devices

The capture card addendum (Capture card spec §2 "What the original does", rows 1 to 8, built
by the Capture card plan, Tasks 1 to 6, #183): a video capture device (a capture card, or a
camera) as a stream source, with its own sound. Row 1 is the "Devices" row of the source
picker above; the rows here are numbered as the spec's inventory (in the Area column), then
the native additions and the deviations of spec §10. Fork paths as in the spec (`app/` =
`fluxer_app/src/features/voice/`); `core/stream/` = `crates/flaxative-core/src/voice/stream/`.

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Devices (2) | A device share is a third share context, `device`, next to `display` and `app` (`app/utils/ScreenShareOptions.ts:265`) | done | `core/stream/params.rs` `ShareContext::Device` (from `SourceChoice::Device`), through the same go-live machine as a screen (Capture card 1); `SourceKind::Device`, `UserAction::OpenDevicePicker { switch }`; "Change stream" switches between a screen, a window and a device |
| Devices (3) | In the `device` context "Screen share" is "Gaming", and the resolution "Source" is 1440p (720p without the entitlement) (`ScreenShareOptions.ts:267-286`) | done | `core/stream/params.rs` `effective_quality_in(.., ShareContext::Device)` (Capture card 1, spec §12 Q3 as recommended); a device that delivers a lower rate sets the stream's rate and its bitrate (`CaptureEvent::DeviceMode`); the mode is chosen by `flaxative_capture::camera::format::choose_for_stream` (Capture card 2, `camera_stream_modes.rs`), checked in the runtime by `device_share_runtime.rs` `default_quality_picks_1080p60_from_a_1080p60_and_4k30_card` |
| Devices (4) | Content hint `motion` only for a device share ("Gaming", or the custom mode's hint); degradation `balanced` for a device share (`ScreenShareOptions.ts:333-341,381-397`) | done | `EncodeParams::motion` and `Degradation::Balanced` (Capture card 1); `flaxative-voice` `rtc.rs` publishes a `motion` share from a non-screencast source under the `screen_share` track (`screen_source_is_screencast`, Capture card 4); `tests/livekit_interop.rs` `motion_share_is_received_as_screen_share_track_per_codec`. A change of `motion` while live applies from the next publish (the bitrate, degradation and layers change in place, #224) |
| Devices (5) | Sound: `shareDeviceAudio` (on); the input chosen in "Audio device", else the microphone with `screenShareDeviceAudioUsesMicrophone`, else the input with the video device's `groupId`, else none (`app/utils/ScreenShareStartFlow.ts:856-880`, `ScreenShareAudioSummary.ts:68-92`) | done | `core/stream/device.rs` `audio_choice`: the input chosen in "Audio device" while it is listed, else the input paired with the video device (`flaxative_capture::camera::pair`: the udev string or sysfs on Linux, `ContainerId` or the name on Windows; opens nothing; Capture card 2), else none (spec §12 Q2 as recommended); the microphone switch is D4 below |
| Devices (6) | The input captured with echo cancellation, noise suppression and automatic gain off, 2 channels, 48 kHz, published as the stream's audio track (`app/engine/v2/VoiceEngineV2AppScreenShareLiveKitFlows.ts:382-387`) | done | `flaxative-audio` line input (Capture card 3: 48 kHz stereo 10 ms frames, a mono input doubled, no processing chain; `tests/line_input.rs`), `audio_rt` hands it to `VoiceHandle::push_screen_audio` only (Capture card 5); `device_share_runtime.rs` `sound_reaches_push_screen_audio_in_stereo`, `no_line_frame_reaches_the_microphone_path`. Open only while a device share is live with sound on |
| Devices (7) | Stream settings menu, device context: "Capture device audio"; "Audio device" submenu with "Device audio only" ("Silent when the capture device has no audio input of its own") and every input by name (`app/components/StreamSettingsMenuContent.tsx:139,812,850-915`) | done | `settings_menu.rs` (Capture card 6): no "Screen share" mode for a device, "Capture device audio", the "Audio device" submenu, also in the compact live menu; screenshot `stream_menu_audio_device` |
| Devices (8) | Footer summary of the sound: "Device audio ({deviceLabel})", "Device audio only", "No audio from this device", "Microphone ({deviceLabel})", "Audio muted" (`ScreenShareAudioSummary.ts:43-60,133-143`, `ScreenSharePickerModal.tsx:251`) | done | `core/stream/device.rs` `audio_summary` (`DeviceAudioSummary::text`), drawn by `picker::Summary` (Capture card 6); screenshots `picker_devices`, `picker_devices_selected` |
| Devices (D1) | Hearing the device locally (none in the original) | done | native addition: "Listen to this device" in the "Audio device" submenu with "Use headphones, or your microphone will pick it up.", off by default (spec §12 Q1); `flaxative-audio` `SourceId::LineMonitor`, played as a sound (on the "Sounds and streams output device" when one is set); stored as `device_audio_monitor`; screenshot `stream_menu_audio_device` |
| Devices (D2) | "No picture" notice and HDCP hint (none in the original) | done | native addition: the standing HDCP hint of the tab and, after 3 s without a frame, "No picture from this device. Check that the source is on and that HDCP is off." on the selected card and on the own stream tile; the share stays live (`core/stream/device.rs` `no_picture`); screenshots `picker_devices_no_picture`, `stream_tile_no_picture`. A black picture is not detected (spec §12 Q5) |
| Devices (D3) | Linux "specific sources" routing replaces the device audio (`ScreenShareStartFlow.ts:842-855`) | not planned | a device share's sound is the device's or none (spec §10 D3): the Linux audio submenus are not shown for a device; later if wanted |
| Devices (D4) | `screenShareDeviceAudioUsesMicrophone` (`AudioSourcePickerLinux.tsx:169,190`) | not planned | picking the microphone's device in "Audio device" does the same (spec §10 D4) |
| Devices (D5) | A lost or unopenable audio input (the original's track failure) | done | deviation: the stream goes on without sound with "The stream's audio device was disconnected." / "Could not open the stream's audio device." (spec §10 D5); `device_share_runtime.rs` `audio_input_loss_keeps_video_running` |
| Devices (D6) | The same device as camera and as stream (the original lets the browser fail) | done | deviation: decided by the core before a device is touched (spec §10 D6): the camera's device is a faded card "In use as your camera" (screenshot `picker_devices_in_use_as_camera`), and the camera refuses the streamed device with "This device is being streamed. Stop the stream to use it as your camera." (`flaxative_core::voice::camera::own`, `CameraFailure::StreamedDevice`) |
| Devices (D7) | The "Devices" tab on Wayland, where the picker is the portal's | done | deviation (spec §10 D7, Camera spec §16 D13): "Share a capture device…" in the stream settings menu and after "Change stream" in the active-share menu opens the picker with the Devices alone (`screenshare::Message::OpenDevicePicker`, `offers_device_row`); screenshot `picker_devices_only_modal`. The row is offered from the start of a session: a capture backend without an in-app picker reports so when the account logs in (Capture card 7, #1016; `device_share_runtime.rs` `without_in_app_picker_the_device_row_is_offered_before_any_share`, `with_in_app_picker_nothing_is_reported_at_startup`) |
| Devices (D8) | Camera-permission state in the tab ("Camera access is needed for device previews") | not planned | a desktop permission flow that Linux and Windows desktops do not have; `NotAllowed` is reported when a device is selected (spec §10 D8) |

### Capture devices: platform matrix (Capture card spec §7)

What was checked where, per cell: **tested by CI** (a test of `cargo xtask ci` on the Linux
runner, or compiled and linted on the Windows runner, against the fake camera, `NullHost`, a
temporary sysfs tree, in-memory container ids or the fake room; never a device), **checked by
hand on <date, machine>**, or **not checked**. No cell has been checked by hand yet: no agent
may open a capture card, a camera or a sound card; Charles's runs of `camera_probe list`,
`modes <n>` and `pair` (spec §12 Q8) and the owner checklist of the acceptance (Capture card 9,
`docs/acceptance/capture-card.md`) are where they will be recorded.

| Feature | Linux | Windows 10/11 |
| --- | --- | --- |
| Video capture | V4L2 back end of Camera 10, unchanged; the device share drives a second `CameraCapturer` (`capture_rt`, Capture card 5): tested by CI (`device_share_runtime.rs` on the fake camera with capture-card modes; `camera_v4l2.rs` over `MemoryIo`); a real card not checked | Media Foundation back end of Camera 11, unchanged: the runtime path tested by CI on the fake camera (every OS); `win.rs` compiled and linted only; a real card not checked |
| Mode for the stream | `format::choose_for_stream` (Capture card 2): tested by CI (`camera_stream_modes.rs`: the spec's card mode tables, the agreement with `choose`); the mode a real card offers not checked | the same pure rule: tested by CI on the Windows runner too; not checked |
| MJPEG decode | in the client (`zune-jpeg` through `flaxative-video`): tested by CI on generated MJPEG fixtures; 1080p60 from a real card, and its CPU cost, not checked | the source reader (NV12 out), else the native type through the same decode: tested by CI (`camera_mf.rs` over `MemoryIo`); a real card not checked |
| Where the Devices list shows | X11: the third tab, tested by CI (screenshots `picker_devices*`); Wayland: menu row and modal, tested by CI (screenshot `picker_devices_only_modal`, `screenshare_picker.rs` `wayland_rows_open_devices_only_modal`); a real desktop not checked | third tab: the same model, tested by CI on Linux (the screenshot tests do not run on Windows, #93); not checked |
| Audio input | PipeWire source through `cpal` (ALSA fallback), the line input (Capture card 3): tested by CI on `NullHost` (`line_input.rs`); a real card's input not checked | WASAPI shared-mode capture through `cpal`: the same engine code, tested by CI on `NullHost` on every OS; not checked |
| Pairing | udev string, sysfs fallback (`camera::pair`): tested by CI (`pair_by_udev_string`, `pair_by_sysfs_parent`, `pair_none_for_a_pci_card` on temporary trees; `listing_and_pairing_open_nothing`); a real card not checked | `ContainerId` (`pair::win::SystemContainers`), name fallback: the rule tested by CI on every OS (`pair_by_container_id_first`, `pair_by_name_on_windows_ids` over `MemoryContainers`); the configuration manager call compiled and linted only; not checked |
| Encoder for 1080p60 | a `motion` share per codec at 1080p60 on the local `livekit-server` (`livekit_interop.rs` `motion_share_is_received_as_screen_share_track_per_codec`, Capture card 4): tested by CI in software on the Linux runner; VAAPI / NVENC with a real card not checked | Media Foundation H.264 (pre-encoded path, which takes no screencast flag), else software: the options tested by CI on every OS; a Windows publish not checked |
| Sound and picture at another client | the stream's video and a stereo `screen_share_audio` track at a second session: `device_share_runtime.rs` and the whole client in `capture_card_acceptance.rs` against the fake room (tested by CI); over the local `livekit-server` to a second native session, the tones on their own channels (`voice_livekit.rs` `capture_device_share_arrives_with_stereo_sound`, `motion_flag_reaches_the_room`, `stopping_unpublishes_both_and_releases_devices`, Capture card 7; tested by CI on the Linux runner); an Electron, a web and an Android watcher not checked; lip-sync not checked | not checked |
| Card-specific | one node per input listed as a camera: the listing tested by CI (temporary sysfs trees); real cards not checked | vendor drivers with more than one video source, listed as the system names them: not checked |

## Sidebar

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Sidebar | `LiveBadge.{tsx,module.css}` after the state icons (`VoiceStateIcons.tsx:91`) | done | `widgets/live_badge.rs`, `widgets/voice_state_icons.rs`, screenshot `sidebar_live` |
| Sidebar | `sidebar_nav/VoiceBadge.tsx:17`: the guild rail's screen share badge | done | `screens/main/guild_rail.rs` (`GuildRailItem::voice`, `VoiceBadge::ScreenShare`), screenshot `sidebar_live` |
| Sidebar | `StreamWatchHoverCard.tsx` / `StreamWatchHoverPopout.tsx`: preview, "Watch stream" / "Watching stream", "No preview yet", protip; 200 ms open, 150 ms close | done | `screens/main/stream_hover.rs`, screenshot `stream_hover_card`; Partial: the preview stays "No preview yet" in the app until #237 |
| Sidebar | `useStreamWatchDoubleClick.ts`: double-click within 300 ms watches | done | `stream_hover::DoubleClick` |

## Stream tile

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Stream tile | `VoiceParticipantTile.{tsx,module.css}`: a stream tile next to the sharer's tile | done | `screens/main/call/stream_tile.rs`, `call/grid.rs` (`arrange`) |
| Stream tile | `WatchStreamOverlay.tsx`: preview at brightness .4, "Watch stream" / "Add stream", icon-only at narrow widths | done | `stream_tile::Overlay`, `stream_tile::buttons`, screenshot `stream_tile_not_watching` |
| Stream tile | Watching: the video | done | `widgets/video.rs`, screenshot `stream_tile_watching`; Partial: the surface only in the app until #237 |
| Stream tile | `StreamInfoPill.tsx` and the LIVE badge (HUD) | done | `call/info_pill.rs`, screenshot `stream_tile_watching` |
| Stream tile | Control pill: stream volume and "{n} watching" | done | `stream_tile.rs`, screenshot `stream_tile_watching` |
| Stream tile | `StreamSpectatorsPopout.tsx`: "Spectators - {count}" | done | `call/spectators.rs` |
| Stream tile | "Stream ended" + "Stop watching", "Stream buffering", "Watching failed :(" | done | `stream_tile::Overlay`, screenshot `stream_tile_ended` |
| Watch | A watched stream that ends stops being watched by itself: focus back to the grid, picture-in-picture card gone (`deferStopWatchingStreamKey`, `PUBLISHER_REPUBLISH_GRACE_MS` 4 s, `pruneInactiveWatchedStreamsForChannel`) | done | `flaxative-core` `voice/stream/watch.rs` (`REPUBLISH_GRACE`), #867: at once when the voice state no longer shares and nothing is published, 4 s after the publication went while it still shares unless published again; not while this client's own room reconnects. "Stream ended" thus shows only during that grace, where the original shows no "Stream ended" overlay |
| Stream tile | Own tile: "Stream hidden" and its reveal (`showMyOwnScreenShare`) | done | `stream_tile::Overlay` |
| Stream tile | Own tile: "Preview paused to save resources" / "Your stream is still live" | done | `stream_tile::Overlay` (`pause_own_preview_on_unfocus`) |
| Stream tile | Own tile: "What you're sharing isn't updating" | done | `stream_tile::Overlay::OwnStalled`, set by the capture's `Stalled` until `Resumed` (`own_capture_stalled`, #246); the paused preview of an unfocused window comes first |
| Stream tile | Hover preview popover (9.5 × 6 rem) on a tile not watched | done | `stream_tile.rs` |

## Focus layout and picture-in-picture

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Focus layout | `VoiceCallView.module.css:471-622`: the watched stream in a 16:9 area, others in a mini grid | done | `screens/main/call/focus.rs`, screenshot `stream_focus` |
| Focus layout | Fullscreen: the others in a bottom row; "Show participants" / "Hide participants" | done | `focus::layout`, `Message::ToggleFullscreen`, `Message::ToggleParticipants` |
| Focus layout | Choosing the large stream among several watched ones (asked by Charles 2026-11-27): the original's tile click pins any tile (`VoiceParticipantTile.tsx` `handleTileClick`: `setPinnedParticipant`), a pinned one unpins on a second click, a tile not watched is watched and pinned; without a pin it falls back to the first screen share in participant order (`usePinnedTrackRef` `defaultFocusTrack`); no label | done | `call::Message::FocusStream`, `State::focus_stream`, `stream_tile::small`, `stream_menu::model_in_call`, tests `stream_focus_click.rs`: a left click on a watched stream drawn small (mini grid, fullscreen members row) makes it large, every stream stays watched, and it wins over a pinned participant; the same as "Show large" in the stream menu. Not the original's: "Show large" (the client's words, as tooltip and menu row; the original has none), a click on the large stream does nothing (no unpin), a click on the body of an unwatched tile does nothing (its buttons watch), and when the large stream is no longer watched the most recently watched of the others takes over; not keyboard-reachable (the call view's tiles take no keyboard focus); the picture-in-picture card shows one stream, so there is nothing to click there |
| Focus layout | `StreamFocusHeaderInfo.tsx`: "{name}'s screen", info pill, up to 5 spectator avatars | done | `focus.rs`, screenshot `stream_focus` |
| Focus layout | `VoiceCallCornerControls.tsx`: "Enter fullscreen" / "Exit fullscreen" and stream volume | done | `call/corner_controls.rs`, screenshot `stream_focus` |
| Focus layout | "Pop out call" | later (13) | pop-out windows (spec §1; #182); pop-out windows (Settings spec §4.2, #1236) |
| Grid layout | "Grid view" (`VoiceCallLayout.layoutMode`): every tile alike while streams are watched, each watched stream at `quality: 'high'`; "Watch stream" goes back to focus, "Add stream" keeps the grid | done | `call/more_options.rs`, `call::large`, `VideoSettings::call_layout` (#935), screenshots `stream_grid`, `stream_grid_streams_only`; stored across restarts (the original's is not); "Show non-video participants" off leaves out the tiles of participants without a camera (in the grid, and in focus when nobody has a camera none are left out, as `cameraBase`), so Grid view can show the streams alone; every watched stream is received at its single full-quality layer (no simulcast); Partial: no fallback to focus when the grid overflows (tiles that do not fit are not drawn), streams stay next to their sharer instead of first |
| Picture-in-picture | `PiPOverlay.{tsx,module.css}`: 20 rem 16:9 card away from the call, "Back to call", streamer, viewer count | done | `call/pip.rs`, screenshot `stream_pip`; Partial: no confirmation dialog on "Disable screen share picture-in-picture popouts" |
| Picture-in-picture | Dragging the card to another corner (`floating_pane`: 3 px threshold, snap to the quadrant's corner, 20 px from the edges, `pip_corner` stored) | done | `widgets/floating.rs`, `flaxative_core::voice::call_view`, `VideoSettings::pip_corner` (#934), screenshot `stream_pip_top_left`; Partial: no fling lookahead (the snap is by position only), no title bar inset (the native window has system decorations) |
| Picture-in-picture | Resizing the card (`pip_width`) | later (20) | the card keeps its default width; the parity remainder (Settings spec §4.2, #1243) |
| Picture-in-picture | Expand button on the card (not in the original) | done | `pip::Message::Expand`: the call with the stream pinned, in fullscreen, worded and drawn as the call's "Enter fullscreen" (#934), screenshot `stream_pip_top_left` |

## Stream context menu

Items of `ui/action_menu/items/VoiceParticipantStreamMenuBuilder.tsx:72-272`; the native menu
is `screens/main/stream_menu.rs` on `widgets/context_menu.rs` (screenshot `stream_menu`).

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Stream menu | Own stream: "Stop streaming", "Change stream" | done | `stream_menu::model` |
| Stream menu | Others: "Watch stream" / "Stop watching" | done | `stream_menu::model`, screenshot `stream_menu` |
| Stream menu | "Mute" and "Stream volume" (0–200, 100 detent) | done | `stream_menu.rs` with `participant_menu::slider_row`, screenshot `stream_menu` |
| Stream menu | "More options": "Show my screen share", "Pause preview when Fluxer isn't focused" | done | `stream_menu.rs` (own stream) |
| Stream menu | "Screen share privacy" (DM calls) | not planned | its semantics were not traced; the previews switch lives in the settings (spec §14) |
| Stream menu | "Pop out stream" | later (13) | pop-out windows (spec §1; #182); pop-out windows (Settings spec §4.2, #1236) |
| Stream menu | "Copy stats JSON" | later (20) | stats for nerds (spec §1); the parity remainder (Settings spec §4.2, #1243) |
| Stream menu | The stream section of the participant menu | done | `participant_menu.rs` with `stream_menu::items` |

## Sounds

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Sounds | "Screen share start" / "Screen share stop" (`SoundLabels.ts:37-59`) | done | `flaxative_core::voice::stream::golive` plays `Chime::ScreenShareStart` / `Stop`; `flaxative-audio` bundles `stream-start.mp3`, `stream-stop.mp3` |
| Sounds | "Viewer joins stream" / "Viewer leaves stream" | done | `flaxative_core::voice::stream` viewer chimes (debounced) |
| Sounds | Someone else in the channel starts or stops streaming (none in the original) | done | native addition (#1527): `flaxative_core::voice::live` plays `Chime::UserStreamStart` / `UserStreamStop` (the original's `stream-start.mp3`, `stream-stop.mp3`) when a member of the client's voice channel turns `self_stream` on or off while staying, under the join sound's rules (never for streams live when the channel is joined, replayed states, other channels, the own connection; a streamer leaving plays the leave sound alone); switches "User starts streaming", "User stops streaming" in Settings → Notifications → Sounds (`docs/parity/settings.toml`); `cargo run -p flaxative -- --devserver stream_sounds` |
| Sounds | Toggles for the four stream sounds | later (20) | the notification sounds page (Settings spec D15); the parity remainder (Settings spec §4.2, #1243) |

## Screen-share settings

The settings page is `screens/settings/voice_video/screenshare.rs` (screenshot
`settings_screenshare`) and Advanced → Media `screens/settings/advanced_media.rs` (screenshot
`settings_advanced_media`); the store is `flaxative_core::voice::VideoSettings`, persisted with
the rest of the local settings. The per-setting entries are the owner-3 entries of
`settings.toml`.

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Settings | `UserVideoTab.tsx`: "Screen share quality", "Frame rate", instance-limit and preset notes | done | `voice_video/screenshare.rs`, screenshot `settings_screenshare` |
| Settings | "Bitrate" (entitled only) | done | `voice_video/screenshare.rs` |
| Settings | "Open advanced media settings" | done | `voice_video/screenshare.rs` |
| Settings | `AdvancedVideoControls.tsx`: "Screen share codec" ("Automatic ({codec})", unsupported disabled, opt-in labels) | done | `advanced_media.rs`, screenshot `settings_advanced_media`; AV1 while its switch is off: "AV1 (turned off in settings)" (#1535) |
| Settings | "Allow AV1 for screen sharing", "Allow H.265 (HEVC) for screen sharing" | done | `advanced_media.rs`. Deviation (#1535, Charles 2026-12-02): AV1 is on by default (the original's is an opt-in, off), stored as `screen_share_av1` so that existing profiles get it too; its note is "Used when your GPU encodes AV1 and every viewer can play it." instead of the compatibility warning, which stays under H.265. "Automatic" uses AV1 only when it is encoded in hardware and not on "Prefer software" (`flaxative_core::voice::stream::rank_codecs`; the original also picks software AV1 once opted in, and libaom is not clamped); a pinned AV1 is used in software too; `stream_codec.rs` `av1_by_default_only_in_hardware_unless_pinned`, `voice_settings.rs` `av1_is_on_by_default_also_for_profiles_with_the_old_opt_in` |
| Settings | "Screen share preview behavior" switch group | done | `advanced_media.rs`, with "Hide my stream preview thumbnail" (the privacy switch, #240; kept locally, not synced to the account) |
| Settings | Encoder controls modal ("Encoder path", "SVC mode", "Content hint") | done | `advanced_media::encoder_controls_over` |
| Settings | "Encoding GPU" in the encoder controls modal (an addition, #857) | done | not in the original (its browser picks the GPU): shown with two GPUs or more that encode, "Automatic" or one GPU by name and kind, stored by its PCI id on this machine only; `advanced_media.rs`, screenshot `settings_encoder_controls_gpus` |
| Settings | Camera group of the video section | done | `settings/voice_video/camera.rs` (Camera 15), golden `settings_video_camera` |
| Settings | "Screen share audio boost" | not planned | only a search keyword in the original (`VoiceVideoSections.ts:89`); no setting stands behind it |
| Settings | Stored fields: `showMyOwnScreenShare`, `pauseOwnScreenSharePreviewOnUnfocusPrefV2`, `disablePictureInPicturePopoutScreenShare`, content hint, encoder and SVC mode, audio source mode and lists, `disableStreamPreviews` | done | `flaxative_core::voice::VideoSettings`, `VoiceSettings::disable_stream_previews`, `StreamAudioPrefs`; old settings files keep loading |
| Settings | Screen share keybind | not planned | the original has none (`InputKeybind.ts:681-920`) |
