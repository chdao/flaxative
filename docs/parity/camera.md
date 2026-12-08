# Camera parity

Where the native client stands on every item of the original client's camera, at the end of
the Camera sub-project (5): every row of the Camera spec's inventory (§3 "What the original
does", numbered as there, in the Area column), what spec §15 defers, the deliberate deviations
(§16), and every cell of its platform matrix (§4).

Status is one of:

- `done`: built; the last column names the native module (and its screenshot test, where
  there is one), and after "Partial:" what of the original is still missing, with its
  `follow-up` issue.
- `later (N)`: built by sub-project N of the program overview (13–20 = the follow-ups of User settings, Settings spec §4.2, with 20 = the parity remainder), with
  spec §15's reason and its `follow-up` issue.
- `not planned`: will not be built; the last column says why.

`cargo xtask parity-check` (part of `cargo xtask ci`) checks the inventory as it checks the
other lists: every row has a status, a `later` names its sub-project, a `not planned` gives a
reason, and no row of any list is left `later (5)` now that sub-project 5 has built its UI.
The platform matrix is not a status table and is not checked.
`crates/flaxative-ui/tests/screenshot_suite.rs` checks that every camera screenshot
(`CAMERA_SCREENS`) is named here.

Owner decision of 2026-11-19: the screen-share picker's "Devices" tab (capture cards, row 51,
#183) is not built in this sub-project; the capture trait is kept general for it (any mode a
device offers, mirroring in display only, frames independent of their consumer). The Capture
card plan built it on that trait right after Camera; its rows and platform matrix are in
`screenshare.md` ("Capture devices").

Fork paths as in the spec (`app/` = `fluxer_app/src/features/voice/`, `feat/` =
`fluxer_app/src/features/`, `D/` = `fluxer_desktop/src/main/`, `pkg/` = `packages/`, `gw/` =
`fluxer_gateway/src/`), at ba98441b4. Native paths: `ui/` = `crates/flaxative-ui/src/screens/main/`,
`core/camera/` = `crates/flaxative-core/src/voice/camera/`, `capture/` =
`crates/flaxative-capture/src/camera/`, `camera_rt` = `apps/flaxative/src/camera_rt.rs`. Numbers in
brackets are the Camera plan's tasks. Screenshots are the golden images of
`crates/flaxative-ui/tests/screenshots.rs`, with a reference copy in `docs/screenshots/`; every
picture in them is the camera test pattern, never a camera.

## Buttons

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Button (1) | Control bar camera button: `CameraIcon` / `CameraSlashIcon`, pressed state, right-click opens the camera menu (`app/components/VoiceControlBar.tsx:813-855`) | done | `ui/call/control_bar.rs` (14), screenshots `control_bar_camera_off`, `control_bar_camera_on` |
| Button (2) | Tooltips "Turn on camera", "Turn off camera", "You can't turn on your camera in this channel", "Cameras are off above {n} participants", "Camera limit reached — up to {n} people can share video in this channel." (`VoiceControlBarStateMachine.ts:88-92`, `VoiceMessageDescriptors.ts:213`) | done | `core/camera/limits.rs` (7), drawn by `ui/call/control_bar.rs` (14); screenshot `control_bar_camera_disabled` |
| Button (3) | Disabled above 25 participants; at 25 camera users with the own camera off; without STREAM with the own camera off (`VoiceControlBarStateMachine.ts:113-119`) | done | `core/camera/limits.rs` (`camera_block`, the original's `selectCameraLabel` order, 7); the reducer refuses a toggle by the same rules |
| Button (4) | Caret next to it, "Camera settings" (`VoiceMessageDescriptors.ts:234`) | done | `ui/call/control_bar.rs`, always enabled as the original's (14) |
| Button (5) | Camera off: a click opens the preview; on: turns it off; not connected: nothing (`VoiceControlBar.tsx:311-342`) | done | `ui/call/camera_menu.rs` messages (14), spec §19 Q3 as recommended |
| Button (6) | Sidebar voice panel: the same button first in the row, "Waiting for connection..." while connecting, no participant check (`LocalParticipantControls.tsx:52,93-118`) | done | `ui/voice_panel.rs` (`CameraSurface::VoicePanel`, 14), screenshot `voice_panel_camera_on` |
| Button (7) | DM header: `VideoCameraIcon`, "Turn on camera" / "Turn off camera" in the call (no preview), "Join video call", "Join video call ({n} participants)", "Start video call" (starts the call, the camera stays off), "System DMs cannot host video calls" (`CallButtons.tsx:128-132`, `CallUtils.tsx:23,114`) | done | `ui/calls/dm_header.rs` (14); the friends page's "Start video call" is `ui/friends/mod.rs` (`dailyuse.md`). "System DMs cannot host video calls" has no case: the client has no system DMs |

## Camera menu and preview

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Menu (8) | "Camera" submenu (hint: the device or "Default"; radio rows), "Mirror camera", "Preview camera", "Video settings" (`VoiceSettingsMenus.tsx:562-620`) | done | `ui/call/camera_menu.rs` (14), `widgets/context_menu.rs` `Item::HintedSubmenu`, screenshot `camera_menu`. Each device radio leads with the camera icon (#998) |
| Preview (9) | "Camera preview": device box, the picture (mirrored with the setting), "Initializing camera..." / "Optimizing camera..." / "Finalizing camera...", "Camera error" + message, "Mirror camera", "Cancel", "Turn on camera" disabled with the cap or permission tooltip (`app/components/modals/CameraPreviewModal.tsx`) | done | `ui/camera_preview.rs` (14); "Turn on camera" keeps the preview's capture (D1); screenshots `camera_preview`, `camera_preview_initializing`, `camera_preview_error`. "Initializing camera..." under the spinner (still, as the client's other spinners; #998). "Optimizing camera..." / "Finalizing camera..." are not planned: they belong to row 12's Chromium workaround, not to backgrounds (camera backgrounds spec §1, #993). In a window too low for the modal its content scrolls between the header and the footer (`widgets::modal::card_scrolling`; screenshot `camera_preview_small_window`) |
| Preview (10) | Background row: "Background", "Change background", "Blur strength" (`CameraPreviewModal.tsx:708-743`); the gallery "Choose background" (`theme/components/modals/BackgroundImageGalleryModal.tsx`) | done | Camera backgrounds (#993; spec `2026-12-06-flaxative-camera-backgrounds-design.md`, plan Tasks 1–15): the row between the device box and the picture, the slider 0–100 % with its reset (`ui/camera_preview.rs`); the gallery in both layouts, upload, drop, the GIF picker, the counter, the upsell, the messages and the replace confirm (`ui/background_gallery.rs`); blur and custom backgrounds (stills, GIF and WebP animations, MP4 and WebM videos) composited on the CPU behind the frame seam (`flaxative-camera-fx`, `camera_rt::FxStage`, `camera_backgrounds_rt`). Screenshots `camera_preview_background`, `camera_preview_blur`, `light_camera_preview_blur`, `camera_preview_effects_unavailable`, `background_gallery_one`, `background_gallery_one_set`, `background_gallery`, `light_background_gallery`, `background_gallery_drop`, `background_gallery_tile_failed`, `background_replace_confirm`, `background_gallery_gif_tile`. Deviations below ("Camera backgrounds"); checklist `docs/acceptance/camera-backgrounds.md` |
| Preview (11) | "Failed to start camera preview. Check your camera permissions.", "Failed to enable camera." in "Something went wrong" (`CameraPreviewModal.tsx:62,67`) | done | `core/camera/own.rs` strings (7), `ui/camera_preview.rs` `notice_modal` (14) |
| Preview (12) | 16:9 asked for, the resolution "fix" by toggling the background, skipped on mobile (`CameraPreviewModal.tsx:265`) | not planned | Chromium artefacts; the native capture chooses its mode (`capture/format.rs` `choose`, 6; spec §7.3) |

## Devices

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Devices (13) | List from `enumerateDevices`, `devicechange`, a synthetic `default` entry named as the first camera, opaque labels blanked, fallbacks "Default", "Camera" (`app/utils/VoiceDeviceManager.ts:11,180,317-335,441,743`) | done | `CameraCapturer::list` / `watch` (6), V4L2 from sysfs only with a 2 s re-list (10, spec §19 Q4), Media Foundation activation objects with `CM_Register_Notification` (11); `capture/names.rs` (`cleanVideoDeviceLabel`); listing opens no device; the runtime lists at start and at login (12) |
| Devices (14) | A stored device that is gone falls back to the first; the preview resets the choice to `default` (`CameraPreviewModal.tsx:424-435`) | done | `core/camera/own.rs` `camera_device` (7): the system's camera is used meanwhile and the stored choice is kept (D6) |
| Devices (15) | Changing device or quality while live unpublishes and republishes (`app/commands/VoiceSettingsCommands.ts:19,75`) | done | `core/camera/own.rs` (7): the capture restarts; a new frame rate or size follows at once (`UpdateCameraEncoding`), a new bitrate or layer set publishes the camera anew (`UnpublishCamera`, `PublishCamera`, as the original; op 4 keeps `self_video`, no chime) (#997) |
| Devices (16) | Device lost in a call: camera off, a sound, no message (`…MediaExecutionAdapter.tsx:256-303`) | done | `core/camera/own.rs` (7), `camera_rt` (12); the toast "Your camera was disconnected." is added (D5) |

## Settings

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Settings (17) | Video section: "Camera" device box, "Mirror camera", "Start camera test and configure effects", "Camera quality" (480p / 720p / 1080p; 1080p needs `feature_higher_video_quality`) (`feat/user/components/modals/tabs/UserVideoTab.tsx:102,282,306`) | done | `crates/flaxative-ui/src/screens/settings/voice_video/camera.rs` (15), 1080p as the original (spec §19 Q8); screenshots `settings_video_camera`, `settings_camera_test`; the camera test is Camera 14's "Camera preview" modal without "Turn on camera" (`camera_preview`, #991) |
| Settings (18) | "No camera found", "Connect a camera and try again."; the permission variants and "Allow camera" | done | `voice_video/camera.rs` (15), screenshot `settings_video_no_camera`; the macOS permission variants are not planned (no macOS build) |
| Settings (19) | Stored: `videoDeviceId`, `cameraResolution` medium, `mirrorCamera` on, `showMyOwnCamera` on, `showNonVideoParticipants` on, `preferredVideoCodec` auto (`app/state/VoiceSettings.ts:576,616,803`) | done | `flaxative_core::voice::VideoSettings`, `VoiceSettings::video_device` (5), local settings file; `docs/parity/settings.toml` (`voice-video-camera-*`) |
| Settings (20) | `backgroundImageId`, `backgroundImages`, `backgroundBlurStrength` | done | Camera backgrounds (#993): `VideoSettings::{background, background_blur_strength}`, stored on this machine as `background_image_id` (`none`, `blur` or an id; an id the gallery does not hold reads as `none` and stays stored) and `background_blur_strength` (0–100, default 50, clamped); the backgrounds themselves in `data_dir/camera-backgrounds/` with an `index.toml` (camera backgrounds spec §5.1, §7); `docs/parity/settings.toml` (`voice-video-camera-background`, `voice-video-background-blur-strength`) |

## Publish and signalling

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Publish (21) | Presets high 1920×1080@30, medium 1280×720@30, low 640×360@20 labelled "480p" (`VoiceEngineV2AppCameraResolutionPresets.ts:14-18`) | done | `core/camera/params.rs` (7), bitrates set explicitly in `flaxative-voice` `rtc.rs` (9; spikes §3.2) |
| Publish (22) | Codec: the stored preference if encodable, else VP9, else H264 on Windows, else VP8; H264 backup codec (`CodecCapabilityDetector.ts:345-365,531-546`) | done | `core/camera/params.rs` `codec_for` (7), spec §19 Q2 as recommended. Differs: no backup codec, the Rust SDK has none (D2); Windows encodes in software (D11; hardware H.264 is #996) |
| Publish (23) | LiveKit defaults: simulcast, encodings from the preset; `dynacast: true` (`VoiceEngineV2AppConnectionHostAdapter.ts:152-178`) | done | `flaxative-voice` `camera_video_options` (9): VP9 / AV1 `L3T3_KEY`, VP8 / H264 simulcast with `livekit-client` 2.22.3's layers (Camera 3 spike) |
| Publish (24) | Negotiated codec checked after publishing, corrected once (`…MediaExecutionAdapter.tsx:1268-1291`) | not planned | the Rust SDK publishes the codec it is told (D12) |
| Publish (25) | At most one camera publication (`app/engine/VoiceTrackPublicationUtils.ts:185`) | done | `flaxative-voice` `Room::publish_camera` replaces a second (9) |
| Publish (26) | Codec negotiation data channel: screen share only (`app/engine/ScreenShareCodecNegotiation.ts:56`) | done | nothing to add: negotiation matches `LocalPublication::Share` only (5) |
| Signal (27) | Op 4 carries `self_video`; join and disconnect send `false`; sent after the camera state is applied (`GatewaySocket.ts:102-112`, `VoiceChannelConnector.tsx:193,212,220-245`) | done | `connection::Announced::self_video` (7): `true` only after the room confirmed the publication, `false` before the unpublish, every op 4 carries the current flags |
| Signal (28) | Shown camera state: `voiceState.self_video ?? participant.isCameraEnabled` (`VoiceParticipantDisplayState.ts:79`) | done | `core/camera/remote.rs` `has_live_camera` (8) |
| Signal (29) | STREAM (`1<<9`): the gateway strips `self_video` without it and clears it when lost; the client unpublishes; always allowed in DMs (`gw/guild/voice/voice_utils.erl:45-49,209`, `MediaEngineFacade.ts:1930-1937`) | done | `core/camera/limits.rs`, `own.rs` (7); the devserver strips and clears (18) |
| Signal (30) | Limit 25: gateway error `VOICE_CAMERA_USER_LIMIT`; with a camera on, the channel's user limit is at most 25 (`pkg/constants/src/LimitConstants.ts:17`, `gw/guild/voice/guild_voice_connection_util.erl:106-126`) | done | the error ends the camera with the cap toast (7, 14; D3); the devserver enforces both (18) |

## Tiles and layout

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Tile (31) | Camera video in the tile, `object-fit: contain`, own camera mirrored with the setting, only locally (`VoiceParticipantTile.tsx:357,926`) | done | `ui/call/tile.rs`, `widgets/video.rs` `.mirrored` (13): the widget flips the picture, the frame sent is never mirrored; screenshots `camera_tile_video`, `camera_tile_own_mirrored` |
| Tile (32) | Plate (name, mute and deafen), speaking ring, "⋯" on others' tiles (`VoiceParticipantTile.tsx:1409-1520`) | done | `ui/call/tile.rs` (13). "⋯" on every tile of others in the grid, a camera on or not; none in the focus layout (`isGridTile`, #998) |
| Tile (33) | "Camera loading"; "Camera hidden" with "Show camera" on the own tile; `VideoCameraSlashIcon` when disabled locally (`voice_participant_tile/shared.ts:39,43,47`) | done | `core/camera/remote.rs` `tile_camera` (8), `ui/call/tile.rs` (13); screenshots `camera_tile_loading`, `camera_tile_hidden`, `camera_tile_disabled_locally`; a camera that cannot be decoded ends as `Unavailable` after 5 s (spec §8.2) |
| Tile (34) | Subscribed only while visible (120 px margin), unsubscribed 2000 ms after (`voice_participant_tile/hooks.ts:68,137-160`) | done | `core/camera/remote.rs` (8), `ui/call/shown.rs` (13): from the layout (D14). The focus layout reports the members row's and the mini grid's tiles on screen, following their scroll (`ui/call/focus.rs` `members_row_shown`, `mini_grid_shown`; #998); the 120 px margin widens only the window's box in the original, never a scroll container's, so it changes nothing here |
| Tile (35) | Quality layers per tile (`CAMERA_SUBSCRIPTION_QUALITY_LAYERS`) | not planned | defined in the original with no caller found (spec §17); if one is found it goes to the parity remainder (20, Settings spec §4.2, #1243; spec §15) |
| Menu (36) | Participant menu: "Focus this person" / "Focus this device" / "Unfocus", "Preview camera", "Disable video locally", "Show non-video participants", "Turn off device camera", "Turn off all device cameras" (`VoiceParticipantMenuData.tsx:895-916`) | done | `ui/participant_menu.rs` (16), `CameraAction::{Focus, Unfocus, SetDisabledLocally, TurnOffDevice, TurnOffAllDevices}` (7, 8); screenshots `participant_menu_camera`, `call_focus_camera` |
| Menu (37) | "Pop out video" / "Pop out user" | later (13) | pop-out windows need the multi-window shell (#994); pop-out windows (Settings spec §4.2, #1236) |
| Layout (38) | Grid: screen shares first, then cameras by member; pinning switches to focus (`useVoiceCallTracksAndLayout.ts:355-360`) | done | `ui/call/grid.rs` (16); the native grid keeps each stream next to its sharer (Screen share spec §10); screenshot `call_grid_cameras` |
| Layout (39) | Focus default: the first screen share, else the most recent speaking camera (`usePinnedTrackRef.ts:115`) | done | `core/camera/remote.rs` `focus_default` (8), `ui/call/focus.rs` (16). Partial: with nothing pinned the grid shows; the speaking camera is focused only when the pinned participant left (#998) |
| Layout (40) | "Show non-video participants" off: only tiles with an unmuted camera; nobody: everybody (`useVoiceCallTracksAndLayout.ts:337-344`) | done | `core/camera/remote.rs` `non_video_filter` (8), `ui/call/grid.rs` (16); screenshot `call_grid_video_only` |
| Layout (41) | More options: "Show my own camera"; off asks "Hide your own camera?" with "Don't ask me again" (`VoiceSettingsMenus.tsx:775-819`, `HideOwnCameraConfirmModal`) | done | `ui/call/more_options.rs`, `ui/modals/hide_own_camera.rs` (16), the skip flag stored locally (D7); screenshots `more_options_camera`, `hide_own_camera_modal`. A DM call's bar has the button too, with the menu's DM shape (#998) |
| Layout (42) | Fullscreen of the focused tile | done | `ui/call/corner_controls.rs` (16), screenshot `call_focus_camera_fullscreen` |
| Layout (43) | Sidebar `VideoCameraIcon` "Camera on"; guild and DM voice badge `video` (`VoiceStateIcons.tsx:64-70`, `VoiceBadge.tsx:25`) | done | `widgets/voice_state_icons.rs` (Voice), `selectors::guild_voice_badge` (8), `ui/guild_rail.rs` (16); the DM badge on the rail's unread DMs, `selectors::dm_voice_badge` (#1579) |
| Layout (44) | Picture-in-picture: streams only (`feat/ui/state/PiP.ts:7`) | not planned | the original has no camera card; `voice.md`'s "PiPOverlay" row is corrected |

## Errors, shortcut, sounds, status

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Errors (45) | macOS prompts; elsewhere "Camera permission required" — "{productName} needs access to your camera. …" (`MediaPermissionBlockedModal.tsx:16-42`) | done | `core/camera/own.rs` (7), `ui/camera_preview.rs` (14), screenshot `camera_permission_modal`; no macOS flow (D12) |
| Errors (46) | In use, not found, publish failed: logged, a sound, "Failed to enable camera." (`VoiceEngineV2AppCameraTransition.ts:39,79-84`) | done | `core/camera/own.rs` (7); "in use" has its own sentence (D4); a refused publication ends after `PUBLISH_TIMEOUT` (10 s), the session reports no failure |
| Shortcut (47) | `voice_toggle_camera` "Toggle camera": unbound, global allowed, toggles without the preview (`InputKeybind.ts:897-904`, `MediaEngineFacade.ts:2344-2347`) | done | `ShortcutAction::VoiceToggleCamera` (17), in the window and system-wide; `shell.md` row 67. The other reserved actions stay with #938 |
| Sounds (48) | `camera-on.mp3`, `camera-off.mp3`; "Camera on", "Camera off" (`SoundLabels.ts:50`) | done | `flaxative-audio` `Chime::{CameraOn, CameraOff}` with the original's files (12), Notifications → Sounds rows (15) |
| Status API (49) | `selfVideo`; per participant `cameraOn` (`DesktopVoiceStatusBridge.ts:65-140`) | done | `selectors/voice_status.rs` (7): from `Starting` on (spec §12) |
| Rules (50) | Reconnect republishes the camera; a new join starts with it off; the restart nagbar restores it (`MediaEngineFacade.ts:2752-2765`, `VoiceSessionRestoreNagbar.tsx:84-91`) | done | `core/camera/own.rs` (7): reconnect keeps the capture and republishes. Not after a restart (D8) |
| Screen share (51) | Picker "Devices" tab: cameras and capture devices as a stream source (`ScreenSharePickerModal.tsx:164-212,887,1139`) | done | not built in sub-project 5 (owner decision of 2026-11-19); built right after it by the Capture card plan with the card's audio (#183): `ui/screenshare/picker.rs` `Tab::Devices`, a second `CameraCapturer` in `capture_rt`, the same device never camera and stream at once; screenshots `picker_devices`, `picker_devices_in_use_as_camera`; the rows are in `screenshare.md` "Capture devices" |

## Native additions

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Tray | "Turn off camera" row and " - Camera on" tooltip suffix while the camera is on (none in the original) | done | `TrayAction::TurnOffCamera` (17, D9, spec §19 Q6); closing to the tray does not turn the camera off |
| Indication | A visible sign in every state where the capture is open (spec §13.3) | done | `flaxative_core::voice::camera::indication` (17), its 48-case table test |
| Privacy | The device is open exactly while the preview or the camera on uses it; no frame in a log, file or recording; device ids only as a hash (spec §13) | done | `core/camera/own.rs` property test (7), `camera_rt` `open_now` and log-and-recording tests (12), `FLUXER_CAMERA_FORBID=1` under `cargo xtask ci` (6) |

## Deferred beyond the inventory (spec §15)

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Capture | PipeWire camera back end | later (20) | a second `CameraCapturer`, when a Flatpak build or sharing a camera between programs is wanted (#995); the parity remainder (Settings spec §4.2, #1243) |
| Encode | Hardware H.264 for the camera on Windows | later (20) | a second, simulcast-free pre-encoded stream; only if software VP9 is too heavy (D11, spec §19 Q9, #996); the parity remainder (Settings spec §4.2, #1243) |
| Capture | Device formats beyond YUYV, UYVY, NV12, I420 and MJPEG | done | `capture/camera/format.rs`, `decode.rs` (#999): YVYU, VYUY, NV21, YV12, P010 (read at 8 bits), GREY, RGB3, BGR3, XR24 (and Media Foundation's RGB24, RGB32, ARGB32, bottom-up unless the type says), 8-bit Bayer (BA81, GBRG, GRBG, RGGB; one colour per 2 × 2 block). At one size and rate the usual four come first, then these, then MJPEG, then Bayer, then grey |
| Capture | H.264 cameras, 10-bit Bayer and other compressed or 16-bit formats | later (20) | reported as "no usable mode" and listed by the probes (#999); an H.264 camera needs a decoder in the capture path; the parity remainder (Settings spec §4.2, #1243) |
| Capture | MJPEG through FFmpeg instead of `zune-jpeg` | not planned | not needed: 1080p frames decode in under 8 ms on one core (Camera 4, spikes §4; `PREFER_UNCOMPRESSED` is false). To be redone on the Linux runner by Charles's acceptance |

## Deviations from the original (spec §16)

- D1 — one capture for the preview and the call: "Turn on camera" keeps the preview's capture.
- D2 — no backup codec (the Rust SDK has none); a VP9 camera is invisible to a viewer that
  cannot decode VP9.
- D3 — `VOICE_CAMERA_USER_LIMIT` is shown with the cap string.
- D4 — "in use" has its own sentence: "Your camera is being used by another app. Close it and
  try again."
- D5 — device loss is announced: "Your camera was disconnected."
- D6 — the stored camera choice survives its absence.
- D7 — "Don't ask me again" (hide own camera) is stored on this machine.
- D8 — the camera is never restored after a restart.
- D9 — the tray row "Turn off camera" and the tooltip suffix.
- D10 — the preview closes when the window hides and on session lock or suspend.
- D11 — Windows encodes the camera in software.
- D12 — no macOS permission flow, no "Optimizing" / "Finalizing" statuses, no codec
  correction pass.
- D13 — the "Devices" tab as a menu row on Wayland: built with the tab by the Capture card plan
  (#183, Capture card spec §10 D7): "Share a capture device…" in the stream settings menu and
  the active-share menu opens the picker with the Devices alone (screenshot
  `picker_devices_only_modal`).
- D14 — cameras are subscribed from the layout, not from an intersection observer; the
  layout computes what its scroll shows (#998).
- Camera backgrounds (#993; camera backgrounds spec §17, §18), deliberate:
  1. A failed effect blurs the whole frame and says so ("Background effects aren't available
     right now. Your camera is fully blurred until you choose "No background"."); the
     original sends the raw camera silently (D5).
  2. The Background row is always shown; the original hides it where the browser cannot run
     the pipeline.
  3. Backgrounds above a lowered limit are kept and usable; the original's desktop cache
     trims to 16 files and its upload evicts the oldest.
  4. Gallery thumbnails do not animate (D15).
  5. The file type is decided by the file's bytes at import, not by its name or the type the
     system reports.
  6. CPU only; the original prefers WebGPU (D4). The look is its canvas path's (D13).
  7. At the limit of one, "Replace background?" is asked after the file is picked (or
     dropped, or the GIF chosen); the original asks before it opens the file dialog or the
     GIF picker.
  8. An animation frame's delay over 10 s is clamped to 10 s; the original refuses the file.
- One new string beyond the spec's two: "Camera capture isn't available on this system.", the
  tooltip of a system without a camera back end (Camera 7; an N edition of Windows without the
  Media Feature Pack, Camera 11).

## Platform matrix (spec §4)

What was checked where, per cell: **tested by CI** (a test of `cargo xtask ci` on the Linux
runner, or compiled and linted on the Windows runner, against the back end's in-memory I/O,
a temporary sysfs tree, the fake camera or the fake room; never a device), **checked by hand
on <date, machine>**, or **not checked**. No cell has been checked by hand yet: no agent may
open a camera, and Charles's runs of `camera_probe`, `camera_probe_win`, `camera_real` and
`camera_real_win` (#953, #954) are the acceptance's (`docs/acceptance/camera.md`, Camera 21).

| Feature | Linux | Windows 10/11 |
| --- | --- | --- |
| Capture API | V4L2 through `v4l` 0.14 (`capture/v4l2.rs`, 1, 10): tested by CI (`camera_v4l2.rs`, 26 tests over `MemoryIo`); a real device not checked | Media Foundation source reader, NV12 asked for, native type decoded as fallback (`capture/media_foundation.rs`, 2, 11): logic tested by CI on every OS (`camera_mf.rs` over `MemoryIo`); `win.rs` compiled and linted only; a real device not checked |
| Listing without opening | sysfs `name` / `index`, `/dev/v4l/by-id` (`capture/v4l2_sysfs.rs`): tested by CI (temporary trees, open counter 0); the real sysfs not checked | `MFEnumDeviceSources`, nothing activated: tested by CI (`list_activates_nothing`); not checked |
| Hot-plug | 2 s sysfs re-list: tested by CI (plug, unplug, metadata node ignored); not checked | `CM_Register_Notification` for `KSCATEGORY_VIDEO_CAMERA` and `KSCATEGORY_CAPTURE`, debounced 250 ms: tested by CI (debounce, replacement); not checked |
| "In use" | `EBUSY` from `S_FMT`, `S_PARM`, `REQBUFS` or `STREAMON`: tested by CI (errno table, `busy_at_streamon_closes_descriptor`); not checked | preempted / sharing-violation HRESULTs → `Busy` (`mf_errors.rs`): tested by CI (table, codes compared with the `windows` crate on the Windows runner); the codes a real camera gives not checked |
| "Not allowed" | `EACCES` / `EPERM`: tested by CI (errno table); not checked | `E_ACCESSDENIED` at activation or first read: tested by CI; the privacy switch not checked |
| Device lost | `ENODEV` → `Ended(DeviceLost)`, closed first: tested by CI; not checked | removed codes, error flag, end of stream → `Ended(DeviceLost)`, source released first: tested by CI; not checked |
| Formats | YUYV, UYVY, NV12, I420, MJPEG decoded to I420 (`capture/decode.rs`, `flaxative-video` 4): tested by CI on recorded buffers and the generated MJPEG fixtures; a real YUYV or MJPEG camera not checked | NV12 from the reader, else the native type through the same decode: tested by CI; a real MJPEG-only and YUY2 camera not checked |
| Encoders | software VP9 `L3T3_KEY` (VP8 / H264 simulcast by preference): tested by CI (`camera_options_per_codec_and_layers`; `livekit_interop` camera round trip per codec and beside a share on the Linux runner) | software VP9 (D11): the options tested by CI on every OS; a Windows publish not checked |
| Release of the device | `stop` and `Drop` close before returning; shutdown stops the camera first (`camera_rt`): tested by CI (`open_now == 0` after every ending, `camera_runtime.rs`); the light going off not checked | as Linux, with COM released on every path (`com_wrappers_release_on_every_path`); not checked |
| Interop with Electron, web and Android | not checked | not checked |
