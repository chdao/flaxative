# Fluxer Native — Camera design (sub-project 5)

Date: 2026-11-19
Status: written by an orchestrator sub-agent under Charles's standing instruction to keep going
until the native client has parity with the original. **Not yet reviewed by Charles.** Choices
he may want to overrule are listed in §19; none of them blocks the build.

Inputs: program overview (sub-project 5), the Screen share design (the pipeline this reuses;
cited as *SS §n*) and the Desktop shell design and plan (the model for this document), the
code on `origin/textchat` (ff50ccf31), `docs/parity/{voice,screenshare,dailyuse,shell}.md`
(rows `later (5)`), `docs/parity/settings.toml`, issues #183, #937, #938, and the original at
**`~/src/fluxer-soundboard` (branch `main`, ba98441b4, read-only)**. `~/src/fluxer` is a stale
checkout and was not used.

Fork paths: `app/` = `fluxer_app/src/features/voice/`, `feat/` = `fluxer_app/src/features/`,
`D/` = `fluxer_desktop/src/main/`, `pkg/` = `packages/`, `gw/` = `fluxer_gateway/src/`. Line
numbers are at ba98441b4 and approximate (±2); an implementer re-reads the file before
relying on a value. Strings quoted here are the original's English source text with
`{productName}` = `Flaxative`; where a string is not quoted, the task copies it from the file
named. A fact marked *(unverified)* could not be confirmed in a source or on a machine and is
repeated in §17.

No camera was opened to write this document, and none may be opened to build it (§13, §14).

> **Owner decisions of 2026-11-19.** The screen-share picker's "Devices" tab (§10.5, Q7, D13, #183) is **not built in this sub-project**; it stays deferred, and the capture trait must keep it easy to add: no webcam-only assumptions in capture (any mode the device offers, mirroring in display only, frames independent of their consumer). Tray (Q6): the "Turn off camera" row and tooltip suffix. The other questions of §19 are built as recommended. See the plan's "Owner decisions" section.

## 1. Goal

A user of the native client can turn a camera on in a voice channel or a DM call on
`fluxer.forked.io`, be seen by Electron, web and Android clients, and see their cameras —
on Linux and on Windows, without Chromium anywhere in the capture, encode, decode or render
path. The UI is the original's: the camera button with its caret menu, the "Camera preview"
modal before the camera goes live, camera video inside the participant tiles (the own one
mirrored), the camera group of Settings → Voice & video, "Show my own camera" and "Show
non-video participants", focus and fullscreen on a camera, the "Toggle camera" shortcut and
the `selfVideo` field of the status API.

Built here, in priority order:

1. **Capture** behind a trait, with a fake pattern source, a V4L2 back end (Linux) and a
   Media Foundation back end (Windows), device listing and hot-plug, device loss.
2. **Publish**: one camera track next to the microphone and the screen share, with the
   original's presets and codec rule; `self_video` on the gateway.
3. **Watch**: remote cameras received only while their tile is shown, drawn in the tile.
4. **The call UI**: control bar and voice panel buttons, the camera menu, the preview modal,
   tile states, layout rules, menus.
5. **Settings**: device, mirror, quality, the camera test.
6. **Shortcut, tray row, status API, sounds.**
7. **Capture devices as a screen-share source** (the picker's "Devices" tab, deferred to
   this sub-project by SS §16 Q5, #183).

### Non-goals

- Background blur and virtual backgrounds (decided; §15 says what they would need).
- Pop-out windows ("Pop out video", "Pop out user"): sub-project 7, with the other pop-outs.
- macOS, and with it the original's macOS permission prompts.
- A camera variant of the picture-in-picture card: the original has none (§3 row 44).
- P2P mesh calls: the native client always uses the SFU.
- "Prioritize speakers" reordering (#142; unchanged by this sub-project).

## 2. Acceptance

Charles's checklist (`docs/acceptance/camera.md`, written by the last task; §14 lists what only
he can check) has one section for Linux and one for Windows. In short, on each:

1. Settings → Voice & video lists the machine's cameras by name without the camera's light
   coming on; "Start camera test and configure effects" shows the picture, mirrored; closing
   the modal turns the light off within a second.
2. In a voice channel with an Electron client: the camera button opens "Camera preview";
   "Turn on camera" shows the own tile (mirrored locally, not mirrored for the other side),
   the Electron client sees the video, and the sidebar shows the camera icon for both.
3. The Electron client turns its camera on: its tile shows video in the native client;
   "Disable video locally" and "Show non-video participants" behave as in the original.
4. Turning the camera off, leaving the call, closing the window to the tray and choosing
   "Quit", and killing the camera's USB cable each turn the light off at once and clear
   `self_video` for the others.
5. With the camera held by another program, turning it on says so and leaves the client in
   a clean "off" state.
6. A screen share and the camera run together; a Stream Dock plugin reads `selfVideo`.
7. The "Toggle camera" shortcut works while a game has the focus.

The automated acceptance (devserver `camera` scenario, fake camera, no device) is in the
plan's last task.

## 3. What the original does (inventory)

Status legend: **In** built by this sub-project; **Done** already built (where); **7** left to
the long tail, with the reason; **Def** deferred (§15); **NP** not planned, with the reason.

| # | Area | Item | Original (file) | Status |
|---|---|---|---|---|
| 1 | Button | Control bar camera button: `CameraIcon` / `CameraSlashIcon` (fill), `aria-pressed`, right-click opens the camera menu | `app/components/VoiceControlBar.tsx:813-855` | In (the disabled placeholder exists: `call/control_bar.rs`) |
| 2 | Button | Tooltips "Turn on camera", "Turn off camera", "You can't turn on your camera in this channel", "Cameras are off above {voiceChannelCameraUserLimit} participants", "Camera limit reached — up to {voiceChannelCameraUserLimit} people can share video in this channel." | `app/components/VoiceControlBarStateMachine.ts:88-92`, `app/utils/VoiceMessageDescriptors.ts:213`, `feat/i18n/utils/CommonMessageDescriptors.ts:515`, `app/utils/VoiceSharedMessageDescriptors.ts:79`, `VoiceControlBar.tsx:128`, `app/engine/media_engine_facade/shared.ts:27` | In |
| 3 | Button | Disabled when: more than 25 participants; 25 camera users and own camera off; no STREAM and own camera off | `VoiceControlBarStateMachine.ts:113-119` | In |
| 4 | Button | Caret next to it, tooltip "Camera settings" | `VoiceMessageDescriptors.ts:234` | In |
| 5 | Button | A click with the camera off always opens the preview modal; with it on, turns it off; not connected: nothing | `VoiceControlBar.tsx:311-342` | In |
| 6 | Button | Sidebar voice panel: the same button, first in the row, "Waiting for connection..." while connecting, no participant-count check | `app/components/voice_connection_status/LocalParticipantControls.tsx:52,93-118` | In (`voice_panel.rs` leaves the slot) |
| 7 | Button | DM header: `VideoCameraIcon`, "Turn on camera" / "Turn off camera" in the call (no preview), "Join video call", "Join video call ({n} participants)", "Start video call", "System DMs cannot host video calls"; "Start video call" only changes the confirm text ("Start a video call?"), it does not turn the camera on | `feat/channel/components/channel_header_components/CallButtons.tsx:128-132`, `app/utils/CallUtils.tsx:23,114` | In (also `dailyuse.md` "Friends page → Start video call") |
| 8 | Menu | Camera menu: "Camera" submenu (hint: the device or "Default"; radio rows), "Mirror camera" checkbox, "Preview camera", "Video settings" | `app/components/VoiceSettingsMenus.tsx:562-620`, `VoiceSharedMessageDescriptors.ts:124` | In |
| 9 | Preview | "Camera preview" modal: "Camera" device box, the picture (mirrored with the setting), status "Initializing camera..." / "Optimizing camera..." / "Finalizing camera...", error overlay "Camera error" + message, footer "Mirror camera" switch, "Cancel", "Turn on camera" (disabled with the cap or permission tooltip) | `app/components/modals/CameraPreviewModal.tsx` | In (one status text: "Initializing camera..."; the other two belong to the background pipeline) |
| 10 | Preview | Background row: "Background", "Change background", "Blur strength" | same | Def (§15) |
| 11 | Preview | Errors "Failed to start camera preview. Check your camera permissions." and "Failed to enable camera." (generic modal "Something went wrong") | same `:62,67` | In |
| 12 | Preview | 16:9 asked for; the resolution "fix" by toggling the background; skipped on mobile | same `:265` | NP — Chromium artefacts; the native capture picks its mode (§7.3) |
| 13 | Devices | List from `enumerateDevices`, `devicechange` listener; a synthetic `default` entry labelled as the first camera; opaque labels blanked; fallbacks "Default", "Camera" | `app/utils/VoiceDeviceManager.ts:11,180,317-335,441,743`, `VoiceMessageDescriptors.ts:283` | In |
| 14 | Devices | A stored device that is gone falls back to the first; the preview resets the choice to `default` | `VoiceDeviceManager.ts:11`, `CameraPreviewModal.tsx:424-435` | In (the stored choice is kept, as for audio devices; §16 D6) |
| 15 | Devices | Changing device or quality while live unpublishes and republishes | `app/commands/VoiceSettingsCommands.ts:19,75`, `app/engine/v2/VoiceEngineV2AppMediaExecutionAdapter.tsx:1357-1378` | In (the capture is restarted; the publication is kept when the codec does not change) |
| 16 | Devices | Device lost in a call: lifecycle fault `captureDeviceLost`, camera off, a sound, no message | `…MediaExecutionAdapter.tsx:256-303`, `app/engine/v2/VoiceEngineV2AppSourceLifecycleBridge.ts:65` | In, with a toast (§16 D5) |
| 17 | Settings | Video section: "Camera" device box, "Mirror camera", "Start camera test and configure effects", "Camera quality" (480p / 720p / 1080p; 1080p needs `feature_higher_video_quality`) | `feat/user/components/modals/tabs/UserVideoTab.tsx:102,282,306`, `feat/user/utils/UserMessageDescriptors.ts:265`, `app/utils/VideoQualityEntitlement.ts` | In |
| 18 | Settings | "No camera found" notice: "Connect a camera and try again."; the permission variants and "Allow camera" | `UserVideoTab.tsx:233-276` | In (the first); NP for the macOS permission variants |
| 19 | Settings | Stored: `videoDeviceId` `default`, `cameraResolution` `medium`, `mirrorCamera` true, `showMyOwnCamera` true, `showNonVideoParticipants` true, `preferredVideoCodec` `auto` (no UI) | `app/state/VoiceSettings.ts:576,616,803` | Done for four (`VideoSettings`, `VoiceSettings::video_device`); In for `showMyOwnCamera` |
| 20 | Settings | `backgroundImageId`, `backgroundImages`, `backgroundBlurStrength` | same | Def |
| 21 | Publish | `setCameraEnabled(true, {resolution, deviceId}, options)`; presets high 1920×1080@30 (`h1080`), medium 1280×720@30 (`h720`), low 640×360@20 (`h360`; labelled "480p") | `…MediaExecutionAdapter.tsx:1244-1250`, `app/engine/v2/VoiceEngineV2AppCameraResolutionPresets.ts:14-18` | In |
| 22 | Publish | Codec: the stored preference if encodable, else VP9 if encodable, else H264 on Windows, else VP8; backup codec H264 with simulcast when the primary is neither H264 nor VP8 | `app/utils/CodecCapabilityDetector.ts:345-365,531-546` | In, without the backup codec (§16 D2) |
| 23 | Publish | LiveKit's defaults otherwise: simulcast on, encoding from the preset *(the resolved values are unverified)*; room `dynacast: true`, `adaptiveStream: false` | `app/engine/v2/VoiceEngineV2AppConnectionHostAdapter.ts:152-178` | In (§8.1) |
| 24 | Publish | Negotiated codec checked after publishing, corrected once, else the camera is turned off | `…MediaExecutionAdapter.tsx:1268-1291` | NP — the Rust SDK publishes the codec it is told |
| 25 | Publish | At most one camera publication | `app/engine/VoiceTrackPublicationUtils.ts:185` | In |
| 26 | Publish | Codec negotiation data channel: screen share only | `app/engine/ScreenShareCodecNegotiation.ts:56` | Done (nothing to add) |
| 27 | Signal | Op 4 carries `self_video`; join and disconnect always send `false`; sent after the camera state is applied | `feat/gateway/transport/GatewaySocket.ts:102-112`, `app/engine/VoiceChannelConnector.tsx:193,212,220-245` | In (the field exists in `fluxer-proto`) |
| 28 | Signal | Shown camera state: `voiceState.self_video ?? participant.isCameraEnabled` | `app/utils/VoiceParticipantDisplayState.ts:79` | In |
| 29 | Signal | Permission STREAM (`1<<9`); the gateway strips `self_video` without it and clears it when it is lost; the client then unpublishes; always allowed in DMs, never in system DMs | `gw/guild/voice/voice_utils.erl:45-49,209`, `guild_voice_permission_sync.erl:142-155`, `app/engine/MediaEngineFacade.ts:1930-1937`, `VoiceControlBar.tsx:237` | In |
| 30 | Signal | Limit 25: gateway error `VOICE_CAMERA_USER_LIMIT`; with a camera on, the channel's user limit is at most 25 | `pkg/constants/src/LimitConstants.ts:17`, `gw/guild/voice/guild_voice_connection_util.erl:106-126`, `guild_voice_permissions.erl:188-192`, `app/utils/VoiceCameraCapacity.ts:33` | In (the error code is in `fluxer-proto`, the devserver enforces both) |
| 31 | Tile | Camera video in the participant's tile, `object-fit: contain`, 16:9 tiles; own camera mirrored with the setting (`transform: scaleX(-1)`), only locally | `app/components/VoiceParticipantTile.tsx:357,926`, `VoiceParticipantTile.module.css:145`, `VoiceCallView.module.css:83-86` | In |
| 32 | Tile | Plate (name, mute and deafen icons), speaking ring, "⋯" button on others' tiles | `VoiceParticipantTile.tsx:1409-1520` | Done (plate, ring); In ("⋯" over video) |
| 33 | Tile | "Camera loading" frame; "Camera hidden" with "Show camera" on the own tile; `VideoCameraSlashIcon` when disabled locally | `app/components/voice_participant_tile/shared.ts:39,43,47` | In |
| 34 | Tile | Subscribed only while visible (120 px margin), unsubscribed 2000 ms after it stops being | `app/components/voice_participant_tile/hooks.ts:68,137-160,195-290`, `app/engine/VoiceRoomEventBinder.ts:604-609` | In |
| 35 | Tile | Quality layers per tile (`CAMERA_SUBSCRIPTION_QUALITY_LAYERS`) | defined, no caller seen *(unverified)* | NP until a caller is found |
| 36 | Menu | Participant menu: "Focus this person" / "Focus this device" / "Unfocus", "Preview camera" (self, camera off), "Disable video locally" (per connection, not stored), "Show non-video participants", self on other devices "Turn off device camera", "Turn off all device cameras" | `feat/ui/action_menu/items/VoiceParticipantMenuData.tsx:895-916`, `voice_participant_menu_data/shared.ts` | In |
| 37 | Menu | "Pop out video" / "Pop out user" | same | 7 — pop-out windows |
| 38 | Layout | Grid: screen shares first, then cameras by member; pinning a tile switches to focus | `app/components/…/useVoiceCallTracksAndLayout.ts:355-360`, `app/state/VoiceCallLayout.ts` | In (the native grid keeps each stream next to its sharer, SS §10; unchanged) |
| 39 | Layout | Focus default: the first screen share, else the most recent speaking camera | `…/usePinnedTrackRef.ts:115` | In (the second half) |
| 40 | Layout | "Show non-video participants" off: only tiles with an unmuted camera publication; if nobody has one, everybody | `useVoiceCallTracksAndLayout.ts:337-344` | Done from the voice state (`call/grid.rs::shown`, `call/focus.rs:267`); In: from the publication |
| 41 | Layout | More options: "Show my own camera"; off asks "Hide your own camera?" — "Turning this off only hides your camera from your own view. Others in the call can still see your camera feed.", "Don't ask me again", "Cancel" / "Hide" (`skip_hide_own_camera_confirm`, synced) | `VoiceSettingsMenus.tsx:775-819`, `HideOwnCameraConfirmModal` | In (the skip flag is stored locally, §16 D7) |
| 42 | Layout | Fullscreen of the focused tile | call view | In (the corner controls exist for streams) |
| 43 | Layout | Sidebar: `VideoCameraIcon` "Camera on"; guild and DM voice badge `video` | `feat/app/components/layout/VoiceStateIcons.tsx:64-70`, `sidebar_nav/VoiceBadge.tsx:25` | Done (icon, `voice_state_icons.rs`); In (the badge's camera variant, `guild_rail.rs`) |
| 44 | Layout | Picture-in-picture: streams only (`PiP.ts:7`) | `feat/ui/state/PiP.ts:7` | NP — the original has no camera card; `voice.md` row "PiPOverlay" is corrected |
| 45 | Errors | OS permission: macOS prompts; elsewhere "Camera permission required" — "{productName} needs access to your camera. Allow camera access in your operating system privacy settings and restart the app." | `feat/permissions/system/components/MediaPermissionBlockedModal.tsx:16-42`, `D/IpcHandlers.ts:514-548` | In (the second) |
| 46 | Errors | Camera in use, not found, publish failed: logged, a sound, "Failed to enable camera." from the preview | `app/engine/v2/VoiceEngineV2AppCameraTransition.ts:39,79-84` | In, with one clearer line for "in use" (§16 D4) |
| 47 | Shortcut | `voice_toggle_camera` "Toggle camera", unbound, global allowed, hidden from the defaults list, allowed in fullscreen; toggles without the preview | `feat/input/state/InputKeybind.ts:897-904`, `input_keybind/shared.ts:342`, `defaultHandlers.ts:248`, `app/engine/MediaEngineFacade.ts:2344-2347` | In (closes the camera part of #938) |
| 48 | Sounds | `camera-on.mp3`, `camera-off.mp3`; sound settings "Camera on", "Camera off" | `feat/notification/utils/SoundLabels.ts:50` | In |
| 49 | Status API | `selfVideo`; per participant `cameraOn`, any device | `feat/platform/utils/DesktopVoiceStatusBridge.ts:65-140`, `pkg/desktop_ipc/src/DesktopBridgeTypes.ts:340,361` | In (`cameraOn` is done; `selfVideo` is hard-wired `false`) |
| 50 | Rules | Reconnect of the same room republishes the camera; a new join starts with it off; the restart nagbar restores it | `MediaEngineFacade.ts:2752-2765`, `feat/app/components/layout/app_layout/nagbars/VoiceSessionRestoreNagbar.tsx:84-91` | In (reconnect); NP for restart (§16 D8) |
| 51 | Screen share | Picker "Devices" tab: cameras and capture devices as a stream source, "Enable camera access to preview cameras and capture devices before choosing one to stream." | `app/components/modals/ScreenSharePickerModal.tsx:164-212,887,1139` | In (#183) |

## 4. Platform matrix

| | Linux | Windows 10/11 |
|---|---|---|
| Capture API | V4L2 (`/dev/video*`), unless Task 1 says otherwise | Media Foundation source reader |
| Listing without opening | `/sys/class/video4linux/*/{name,index}` | `MFEnumDeviceSources` (activation objects, not activated) |
| Hot-plug | watching `/dev` for `video*` nodes | `RegisterDeviceNotification` for `KSCATEGORY_VIDEO_CAMERA`, or a 2 s re-list (Task 2) |
| "In use" | `EBUSY` from `VIDIOC_STREAMON` or `open` | `MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED`, `0xC00D3704`, sharing violations *(codes unverified)* |
| "Not allowed" | `EACCES` (not in the `video` group) | `E_ACCESSDENIED` (Settings → Privacy → Camera → desktop apps) |
| Formats | YUYV, MJPEG, NV12 as delivered | NV12 asked of the source reader (it inserts the MJPEG decoder and colour converter) |
| Encoders | software VP9 / VP8; VAAPI or NVENC H264 when the build has them and the codec is H264 | software VP9 / VP8 (§8.1) |
| What agents can run | pure logic, the fake, the format code on recorded buffers | compiled and linted only |

## 5. Architecture

The shape of Screen share, with a second, smaller capture path:

```
fluxer-ui ──UserAction::Camera──▶ fluxer-core::voice::camera ──Effect::{Camera,Voice}──▶ apps/fluxer
   ▲  ▲                              ▲                                              │ camera_rt
   │  └──────── &App ────────────────┴──CoreEvent::{Camera,Voice}───────────────────┤
   │                                                                                ▼
   └─ reads frames ─ FrameBus[LocalCamera | Remote{sid}] ◀─ fluxer-capture::camera (v4l2 | media_foundation | fake)
                                                         ◀─ fluxer-voice (camera publish, remote camera frames)
```

### 5.1 `fluxer-video`

- `FrameData` gains nothing: every camera frame leaves the capture crate as I420. New
  conversions in `convert`: `yuyv_to_i420`, `mjpeg_to_i420` (§7.4), and a
  `full_to_limited_range` pass (MJPEG is full-range; the widget and the encoders assume
  BT.601 limited, SS §8.2).
- `VideoKey::LocalCamera` (the own camera, live or in preview) — appended. Remote cameras
  use the existing `Remote { sid }`.
- `pattern::TestPattern` gains a second look (`TestPattern::camera`: a face-sized oval that
  is not left-right symmetric, with the frame counter), so tests can tell a mirrored frame
  from an unmirrored one and a camera from a screen share.

### 5.2 `fluxer-capture::camera`

```rust
pub trait CameraCapturer: Send {
    /// The cameras, by name. Never opens a device (§13).
    fn list(&mut self) -> Result<Vec<CameraDevice>, CameraError>;
    /// Calls `on_change` when a camera appears or goes; until dropped.
    fn watch(&mut self, on_change: Box<dyn Fn() + Send>) -> Result<(), CameraError>;
    /// Opens `device` and delivers to `sink` until `stop` or `CameraOutput::Ended`.
    fn start(&mut self, device: &CameraChoice, target: CameraTarget, sink: CameraSink)
        -> Result<(), CameraError>;
    /// Ends the session and closes the device before it returns. Idempotent.
    fn stop(&mut self);
}
```

- `CameraDevice { id, name }` (`id` stable across re-plugs where the OS gives one: the
  `by-id` path on Linux, the symbolic link on Windows); `CameraChoice::{Default, Device(id)}`;
  `CameraTarget { width, height, fps }`; `CameraOutput::{Started { width, height, fps },
  Frame(VideoFrame), Stalled, Resumed, Ended(CameraEnd::DeviceLost), Error(String)}`;
  `CameraError::{Unsupported, NotFound, Busy, NotAllowed, Backend}`.
- `camera::format` (pure): from a device's list of (pixel format, size, frame interval) and
  a target, the mode to ask for (§7.3). `camera::decode` (pure): a delivered buffer of a
  known format to an I420 `VideoFrame`.
- Back ends: `camera::v4l2` (Linux), `camera::media_foundation` (Windows), `camera::fake`
  (feature `fake`: the camera test pattern, a scripted device list, scripted `Busy`,
  `NotAllowed`, loss, stall, and counters `opened` / `open_now` that tests assert on).
  `default_camera()` returns this OS's, or `Unsupported` with the reason.
- **A switch that forbids real cameras:** with `FLUXER_CAMERA_FORBID=1` in the environment,
  the real back ends refuse `start` with `Unsupported("forbidden by FLUXER_CAMERA_FORBID")`.
  `cargo xtask ci` sets it for every test it runs. It does not affect `list`, which opens
  nothing.
- The existing `ScreenCapturer` is untouched. One session at a time per capturer; the
  runtime owns one.

### 5.3 `fluxer-core::voice::camera`

New module, one state value `voice.camera`:

- `camera::own` — the machine of §6.1: `Off`, `Previewing`, `Starting`, `Live { sid }`,
  `Stopping`; the device list; the last error; which uses hold the capture open.
- `camera::remote` — which remote cameras are received (§9), "Disable video locally", the
  tile state selector (§10.2).
- `camera::params` — preset → `CameraTarget` and `CameraEncode` (§8.1), the codec rule, the
  1080p entitlement (`stream::entitlement`, which already reads `feature_higher_video_quality`).
- `camera::limits` — the three button states of §3 row 3, from the voice states.

Ports (`voice::port`), all appended:

- `CameraCommand::{List, Watch, Start { device, target }, Stop}` in `Effect::Camera`;
  `CameraEvent::{Devices(Vec<CameraDeviceInfo>), Started { width, height, fps }, Stalled,
  Resumed, Ended { reason }, Failed(CameraFailure)}` in `CoreEvent::Camera`, with
  `CameraFailure::{NotFound, Busy, NotAllowed, Unsupported, Other(String)}`.
- `VoiceCommand::{PublishCamera { id: CameraId, codec, encode: CameraEncode },
  UnpublishCamera, UpdateCameraEncoding(CameraEncode)}`; `VoiceEvent::LocalTrackPublished`
  already carries a source — for `TrackSource::Camera` its `share` field is replaced by a
  small `LocalPublication::{Share(ShareId), Camera(CameraId)}` (the one shape change of this
  sub-project to an existing variant; Task 5 makes it and fixes the three users).
- `UserAction::Camera(CameraAction)`: `Toggle` (the shortcut: no preview), `OpenPreview`,
  `ClosePreview`, `TurnOn` (from the preview), `TurnOff`, `SelectDevice`, `SetShown(Vec<…>)`
  (§9), `SetDisabledLocally { connection_id, disabled }`, `TurnOffDevice(connection_id)`,
  `TurnOffAllDevices`.
- `Chime::{CameraOn, CameraOff}`; `VoiceSettingChange::{CameraResolution, MirrorCamera,
  ShowMyOwnCamera, SkipHideOwnCameraConfirm}`; `VideoSettings` gains `show_my_own_camera:
  true` and `skip_hide_own_camera_confirm: false` (stored value by value, so an older file
  loads the defaults).

### 5.4 `fluxer-voice`

`Room` gains `publish_camera(CameraPublish) -> Result<String, RoomError>` (the sid),
`unpublish_camera()`, `update_camera_encoding(CameraEncode)`, `push_camera(VideoFrame)`, each
with a default for a room that cannot publish video, as the screen methods have.
`VoiceHandle::push_camera`. Remote camera frames come out of the existing `remote_video`
queue; `RemoteVideo` gains its `TrackSource`. `FakeRoom` records camera publications and
frames, and can play a remote camera (`play_video` with a source). The screen share's
pre-encoded path, encoder self-test and GPU order are not used by the camera (§8.1).

### 5.5 `fluxer-ui`, `apps/fluxer`, the rest

- `fluxer-ui`: `widgets::video` gains `mirror: bool` (a flip of the `uv` rectangle, both
  renderers); `call/tile.rs` draws video; `call/camera_menu.rs`, `screens/main/camera_preview.rs`
  (the modal), `settings/voice_video/camera.rs`; additions to the control bar, voice panel,
  More options, participant menu, DM header and the screen-share picker. No new I/O path: the
  frames arrive on the `FrameBus`.
- `apps/fluxer`: `camera_rt.rs` beside `capture_rt.rs` (a worker thread driving the
  `CameraCapturer`; frames to `FrameBus[LocalCamera]` always and to `VoiceHandle::push_camera`
  while published); `--camera-fake` (feature `capture-fake`; `--devserver` always uses the
  fake); the camera in `--debug-info` (back end, device names).
- `fluxer-audio`: the two bundled sounds. `fluxer-status-api`: nothing (the payload type has
  the field). `fluxer-devserver`: scenario `camera` (§14).

### 5.6 New dependencies (each named by its task; `cargo deny` stays green)

Linux: `v4l` 0.14 (MIT; libv4l-free "v4l2" feature, bindgen like `pipewire`) **or** direct
ioctls through `rustix` (already in the tree) — Task 1 decides. Windows: none (`windows` 0.62
with `Win32_Media_MediaFoundation`, already used by `fluxer-voice::mf_encoder`; `fluxer-capture`
adds the feature). MJPEG: `zune-jpeg` 0.5 (already in the tree through `image`) as a direct
dependency of `fluxer-video`, unless Task 4's measurement sends it to FFmpeg (§7.4). `nokhwa`
is considered by Tasks 1 and 2 and expected to lose (§7.1).

## 6. Core rules (each is a reducer test)

### 6.1 The own camera

```
Off ──OpenPreview──▶ Previewing ──TurnOn──▶ Starting ──published──▶ Live ──TurnOff──▶ Off
 │  ◀──ClosePreview──┘     │ capture Failed ▶ Previewing(error)         │ lost / denied / left
 └──Toggle (shortcut)──────────────────────▶ Starting                   └────────────▶ Off
```

- **The capture is open exactly while something uses it**: the preview (the modal or the
  settings test is on screen) or the publication. `CameraCommand::Start` is sent when the
  first use begins, `Stop` when the last ends; "Turn on camera" in the preview keeps the
  running capture (the original opens a second track; the user sees no difference).
- **Turning on**: allowed only while connected, with STREAM (always in DMs), within the
  limits (§3 row 3). Capture `Started` → `VoiceCommand::PublishCamera` → the room confirms →
  op 4 `self_video: true` → `Chime::CameraOn`. The gateway never hears of a camera that is
  not published.
- **Turning off** (button, shortcut, menu): at once `CameraCommand::Stop` (unless the
  preview is open), op 4 `self_video: false`, `UnpublishCamera`, `Chime::CameraOff`. The
  capture stop does not wait for the room or the gateway.
- **It also ends, the same way**, when: the voice connection is left, lost for good, moved
  or replaced (the move's op 4 already says `false`); the gateway clears `self_video` or
  STREAM goes (seen in the permissions); the device is lost (`Ended`); the capture fails;
  the room refuses or drops the publication; the client shuts down (§13).
- **Reconnect of the same room**: the capture stays open, the camera is published again
  when the room is back, op 4 is re-sent (row 50). Not after 30 s without the room: then it
  ends.
- **Device or quality changed while live**: the capture restarts on the new device or mode
  (`Stop`, `Start`); the publication is kept and its encoding updated; if the capture does
  not come back in 5 s the camera ends.
- **Limits**: `participants > 25` disables the button with row 2's third string (not in the
  voice panel, as the original); 25 distinct users with `self_video` and none of them this
  user gives the fourth. A gateway `VOICE_CAMERA_USER_LIMIT` ends the attempt with the fourth
  string as a toast (§16 D3).
- **Other devices of the same account**: "Turn off device camera" sends op 4 for that
  connection with `self_video: false`, as the original; "Turn off all device cameras" for
  each.
- **The preview** closes, and its capture use ends, when the modal or the settings page
  closes, the window is hidden or closed, or the session locks.
- **Failures** map to §11's messages; after any failure the state is `Off` (or
  `Previewing` with the error shown) and the device is closed.

### 6.2 Selectors

`camera_button(app) -> CameraButton { state: On | Off | Disabled(reason), tooltip }`;
`tile_camera(app, connection) -> TileCamera` (§10.2); `call_focus_default`;
`keep_awake::camera_keeps_display_awake` extended to a remote camera that is shown;
`voice_status.self_video` from the machine (`Live`), at once, as #734 asked for streams.

## 7. Capture

### 7.1 Which API (Tasks 1 and 2 decide; this is the expected outcome)

| Candidate | For | Against |
|---|---|---|
| **V4L2 directly** (Linux) | closing the descriptor releases the camera at once; `EBUSY` and `EACCES` are exact; no daemon; the client is an AppImage, not a sandbox | no headless integration test (needs a kernel module); exclusive use |
| PipeWire camera nodes (with or without the Camera portal) | shared between programs; a virtual node could be tested on a private daemon; the future of Linux camera access | the camera is released when the session manager suspends the node, seconds later (§13 asks for "at once"); CI has no daemon; format negotiation in SPA pods |
| `nokhwa` | one crate for both OSes | drags its own format and threading model, an MJPEG decoder and `wgpu` features; coarse errors (no "busy" / "not allowed" distinction); listing opens devices on Linux *(unverified)* |
| **Media Foundation source reader** (Windows) | the documented path, `windows` crate already in the tree, converts to NV12 itself, listing does not activate | COM threading; agents cannot run it |

### 7.2 Listing and naming

The list is `Default` (labelled as the first camera, as the original's synthetic entry),
then the cameras by name. Names that look like paths or ids are replaced by "Camera" (row
13). Linux lists `index == 0` nodes of `/sys/class/video4linux` (the capture node of each
camera; metadata nodes have a higher index) *(that this is enough to leave out non-capture
devices is unverified; §19 Q4)*. The list is refreshed on a hot-plug event and when a
settings page or menu that shows it opens.

### 7.3 Mode selection (`camera::format`, pure)

Target from the preset (§8.1). Among the device's modes: the smallest size that covers the
target in both dimensions at the target frame rate or more, 16:9 preferred; an uncompressed
format (NV12, YUYV) when it offers that mode, else MJPEG; if nothing covers the target, the
largest 16:9 mode, else the largest. Frames larger than the target are scaled down to it
(`scale::area_downscale`), never cropped: a 4:3 camera is sent 4:3 and letterboxed by the
tiles (`contain`). Frames faster than the target are dropped by a `Pacer`.

### 7.4 Pixel formats and where conversion happens

Conversion happens **in the capture back end's thread**, so that one I420 frame serves the
`FrameBus`, the encoder and the preview: YUYV → I420 (new, trivial), NV12 → I420 (exists),
MJPEG → I420 by `zune-jpeg` decoding to YCbCr, subsampled to 4:2:0 and brought to limited
range. Task 4 measures 1080p30 MJPEG on recorded JPEG frames (a file in `fixtures/media`, not
a camera): if decode plus conversion costs more than 8 ms a frame on one core of the Linux
runner, the MJPEG path moves to the bundled FFmpeg (`tools/ffmpeg/configure-flags.txt` gains
`mjpeg`; a dependency of `fluxer-capture` on `fluxer-media-playback`) in a follow-up, and
Linux prefers uncompressed modes even at a lower frame rate meanwhile. On Windows the source
reader delivers NV12 and Media Foundation does the decoding.

## 8. Publish, receive, encode

### 8.1 Publish

- `NativeVideoSource::new(resolution, is_screencast: false)`, track source `Camera`, track
  name `camera`, no stream name override.
- Presets (row 21; bitrates are LiveKit's `VideoPresets`, to be re-read in the fork's
  `node_modules/livekit-client` by the task): high 1920×1080, 30 fps, 3 Mbit/s; medium
  1280×720, 30 fps, 1.7 Mbit/s; low 640×360, 20 fps, 450 kbit/s. `high` needs the
  entitlement; without it the stored `high` behaves as `medium`.
- Codec (`camera::params::codec`): the stored `preferred_video_codec` when the build encodes
  it; else VP9 when encodable; else H264 on Windows when encodable; else VP8 (row 22). No
  backup codec (§16 D2).
- Layers: VP8 and H264 with simulcast and the SDK's default lower layers; VP9 with one
  encoding and scalability mode `L3T3_KEY`, as the LiveKit JavaScript SDK does for VP9
  *(unverified in the fork's bundle)*. Task 3 confirms that the pinned Rust SDK produces
  both, next to a running screen share.
- Encoder: the SDK's own (`VideoEncoderBackend::Auto`): software libvpx for VP9 and VP8 on
  both OSes; VAAPI or NVENC only when the codec is H264 and the build has them. **The
  Windows Media Foundation encoder of the screen share is not used**: it is one pre-encoded
  H264 stream with a self-test and a GPU order built around one share (`rtc/pre_encoded.rs`),
  and cannot simulcast. "Encoder path" and "Encoding GPU" stay screen-share settings.
- `degradation_preference`: the SDK's default for a camera (balanced) — nothing is set.
- Room options are unchanged (`dynacast: true`, `adaptive_stream: false`).
- End-to-end encrypted channels (`experimental_e2ee`): the SDK's frame encryption covers
  every track of the room; Task 3 checks a camera frame decrypts in the second session.

### 8.2 Receive

- A camera publication is not subscribed when it appears (as today: `voice::live` tells the
  room so). `camera::remote` subscribes the cameras in `SetShown` and unsubscribes one
  2000 ms after it left the set (row 34), never one that is "disabled locally".
- Subscribed frames → `FrameBus[Remote { sid }]`, `VoiceEvent::VideoFrameInfo` on the first
  frame and on a size change — the existing screen-share path; the runtime removes the key
  when the track goes.
- Decoding is what the build decodes (`CodecCapabilities::decode`): VP8, VP9, AV1; H264
  only where a decoder exists (SS §8.1, #179). A camera published in a codec the client
  cannot decode never delivers a frame: its tile stays in "Camera loading" for 5 s, then
  shows the avatar with the sidebar's camera icon (§17).

## 9. What is shown decides what is received

The UI knows which tiles are on screen; the core decides subscriptions. The call view sends
`CameraAction::SetShown(connections)` whenever the set of tiles it draws with a camera
changes: the grid's visible tiles (`grid::metrics().visible`), the focus layout's main tile
and members row, nothing while the call view is not on screen (another channel, the compact
call over the chat, a hidden window). The own camera is never in the set (it is local).

## 10. UI

Dimensions, colours and strings come from the files named in §3; every screen below has a
screenshot test with the camera test pattern.

### 10.1 Buttons, menu, preview

- **Control bar**: the camera button in its place (after deafen). Off: `CameraSlash`,
  neutral; on: `Camera`, the success look the screen share button has while sharing
  (`.buttonCameraOn`, re-read in `VoiceControlBar.module.css`); disabled: 45 % with row 2's
  tooltip. Its caret opens the camera menu; so does a right-click.
- **Voice panel**: the camera button first in the row (`LocalParticipantControls.tsx`), on
  in `--status-online`.
- **DM header**: row 7.
- **Camera menu** (`camera_menu.rs`): row 8. Choosing a device stores it and, live or in
  preview, restarts the capture on it.
- **"Camera preview" modal**: row 9, without the background row. The picture is the
  `video` widget on `LocalCamera`, `Contain`, mirrored with the setting, in a 16:9 frame;
  "Initializing camera..." until the first frame; an error replaces the picture. "Turn on
  camera" publishes and closes; "Cancel", Escape and the backdrop close and release the
  camera. Opened from the control bar, the voice panel, "Preview camera" (camera menu,
  own participant menu) and, without the "Turn on camera" button, from the settings.

### 10.2 Tiles

`tile_camera` gives one of: `None` (avatar tile, as today), `Loading` ("Camera loading"
frame), `Video { key, mirrored }`, `Hidden` (own camera with "Show my own camera" off:
"Camera hidden" and a "Show camera" button), `DisabledLocally` (`VideoCameraSlash` over the
avatar), `Unavailable` (§8.2). The video fills the tile with `Contain` on
`--voice-surface-0`, under the existing plate, speaking ring and soundboard emoji; others'
tiles get the "⋯" button that opens the participant menu. The own tile is mirrored when
`mirror_camera` is on; what is sent is never mirrored. A participant with both a camera and
a screen share keeps two tiles (camera tile, stream tile), as today.

### 10.3 Layout

- **Grid**: unchanged order (members, each stream next to its sharer). "Show non-video
  participants" off keeps the tiles whose camera is published and not muted (from the room;
  from the voice state while the room has not said), or everybody when nobody has one
  (row 40); stream tiles stay.
- **Focus**: a watched stream is still the default focus. Without one, nothing is focused
  by default (the grid shows); "Focus this person" / "Focus this device" pins a participant's
  tile large, the others in the members row, "Unfocus" returns; with "Grid view" on, pinning
  is offered but the grid stays (as #935 does for streams). The original's "most recent
  speaking camera" default applies only when the layout is Focus and no stream is watched
  (row 39).
- **Fullscreen**: the corner controls of the focused tile, for a camera as for a stream
  (no volume control on a camera).
- **Mini preview**: the picture-in-picture card stays stream-only (row 44). While the user
  is elsewhere in the client with the camera on, the voice panel's green camera button is
  the indication (§13); the compact call over the chat keeps its avatars.
- **More options**: "Show my own camera" between "Grid view" and "Show non-video
  participants", with the confirmation of row 41; in a DM call the menu has this row and
  "Show non-video participants" only.
- **Participant menu**: row 36, in the original's positions.
- **Guild rail badge**: the camera variant when someone has a camera on and nobody shares.

### 10.4 Settings → Voice & video → Video

Above the screen sharing group (`UserVideoTab.tsx` order): "Camera" dropdown (as the audio
device dropdowns; while the stored camera is missing it shows what would be used), "Mirror
camera" switch, "Start camera test and configure effects" button (the preview modal without
"Turn on camera"), "Camera quality" (480p, 720p, 1080p; 1080p disabled without the
entitlement, with the premium note the screen share quality uses). With no camera: the
"No camera found" notice with "Connect a camera and try again." in place of the dropdown
and the test button. Settings → Notifications → Sounds gains "Camera on" and "Camera off".
Settings → Keybinds gains "Toggle camera".

### 10.5 Screen-share picker, "Devices" tab

On desktops with the in-app picker (X11, Windows): a third tab "Devices" listing the cameras
and capture cards by name, without thumbnails until one is selected (selecting opens it for
the thumbnail — "opened the preview" in the sense of §13 — and closes it when another is
selected or the picker closes). Choosing one shares it as a screen share
(`SourceChoice::Device(id)`, captured by the `CameraCapturer`, published through the
existing screen-share path with its settings). On Wayland, where the portal picks, a row
"Share a capture device…" in the screen-share menu opens the same list as a small modal.
The camera and a shared device cannot be the same device at once (`Busy` → §11).

## 11. Errors and device loss

| Situation | What the user sees | State after |
|---|---|---|
| OS refuses access (`NotAllowed`) | modal "Camera permission required" (row 45) | Off |
| No camera (`NotFound`, empty list) | preview: "Camera error" — "Failed to start camera preview. Check your camera permissions."; settings: the "No camera found" notice | Off / Previewing(error) |
| In use by another program (`Busy`) | preview: "Camera error" — "Your camera is being used by another app. Close it and try again." **(new string, §16 D4)**; from the shortcut: the same line as a toast | Off / Previewing(error) |
| Any other start failure | preview: the first string of row 11; turning on: "Something went wrong" — "Failed to enable camera." | Off |
| Device unplugged while live or in preview | camera-off sound, toast "Your camera was disconnected." **(new string, §16 D5)**; the others see the tile go back to the avatar | Off; the device closed |
| Capture stalls (no frame for 3 s) | nothing for 3 s more, then as "unplugged" | Off |
| Publish refused or lost | "Something went wrong" — "Failed to enable camera." | Off; the device closed |
| `VOICE_CAMERA_USER_LIMIT`, or the client-side cap | row 2's fourth string (tooltip; toast for the gateway's answer) | Off |
| STREAM lost while live | camera off, no message (as the original) | Off |
| No back end in this build | button disabled, tooltip with the reason from `Unsupported` | Off |

Every row ends with the device closed; a reducer property test checks that no sequence of
events leaves `voice.camera` in a state where the capture is open and nothing uses it.

## 12. Shortcut, tray, status API, sounds

- `ShortcutAction::VoiceToggleCamera` (`voice_toggle_camera`, "Toggle camera") appended to
  `ShortcutAction::ALL`: unbound by default, may be global, fires on press, is not a hold.
  It reduces to `CameraAction::Toggle`: on → off; off → on **without the preview**, as the
  original's keybind; ignored while not connected or disabled. A stored binding for the id
  (an older file's, or the original's) is kept and now applies.
- Tray menu, in voice with the camera on: "Turn off camera" after "Deafen" — a native
  addition (§16 D9), because the window can be closed to the tray with the camera live. No
  "Turn on camera" row: the camera is never started from a menu the user cannot see a
  picture in.
- Status API: `selfVideo` true from the moment the camera is `Starting`, and the local
  participant's `cameraOn` with it. No control op for the camera.
- `Chime::CameraOn` / `CameraOff` with the fork's `camera-on.mp3` / `camera-off.mp3`, under
  the notification sound switches "Camera on" / "Camera off".

## 13. Privacy and safety

1. **Opened only on request.** The device is opened only by `CameraCommand::Start`, which
   the core sends only for a use the user asked for: the preview (modal or settings test),
   the "Turn on camera" button, the shortcut, or selecting a device in the "Devices" tab.
   Listing never opens a device. Nothing opens it at startup, on joining a call, on
   reconnecting to another room, or to "warm up".
2. **Released at once.** `CameraCapturer::stop` closes the device before it returns. It is
   called as soon as the last use ends — before the gateway or the room is told — and on:
   leaving or losing the call, closing the preview, hiding the window while only the preview
   uses it, session lock (preview only), device loss, every failure, and shutdown. The
   runtime's shutdown path stops the camera before anything that can block (the existing
   5 s limits), and `CameraRuntime` stops it in `Drop`, so a panic elsewhere releases it too.
3. **A visible indication whenever it is live.** While the capture is open one of these is
   on screen: the preview modal; or the control bar button in the on look and the own tile
   ("Camera hidden" still says so); or, away from the call view, the voice panel's green
   camera button; or, with the window hidden, the tray's "Turn off camera" row and the
   tooltip suffix " - Camera on". The camera's own light is the device's business; the
   client never claims it is off before `stop` returned.
4. **No frame leaves memory except to the encoder.** No frame, thumbnail or statistic of
   its content is written to disk, a log, `--record`, `--debug-info`, a crash report or the
   status API. The stream-preview uploader never reads `LocalCamera`. The "Devices" tab's
   share is a screen share and follows its preview rules (the "Disable stream previews"
   switch applies).
5. **Device names only in logs**: name, chosen mode, frame counts and timings. Not the
   device's serial-bearing id (logged as a short hash), not picture data.
6. **Tests cannot reach a real camera**: `FLUXER_CAMERA_FORBID=1` under `cargo xtask ci`
   (§5.2); the devserver mode always uses the fake; the real-device tests are `#[ignore]`d
   and need `FLUXER_CAMERA_TESTS=1`, which no agent sets.
7. Remote cameras: received only while shown (§9); "Disable video locally" stops the bytes.

## 14. Testing

| Layer | How |
|---|---|
| Video | `yuyv_to_i420`, `mjpeg_to_i420` and the range pass against known pixels; a recorded JPEG frame per subsampling (4:2:2, 4:2:0) in `fixtures/media`; the cost measurement of §7.4. |
| Capture, pure | `camera::format` tables (real cameras' mode lists transcribed from documentation and from Charles's probe output), `camera::decode` per format, name cleaning, the V4L2 sysfs listing against a temp directory tree, `errno` and `HRESULT` → `CameraError` tables. |
| Capture, fake | The trait's contract on `FakeCamera`: start, frames at the rate, stop closes before returning, `Busy`, `NotAllowed`, loss, stall, hot-plug; `opened` stays 0 unless started. |
| Core | Reducer tests for every rule of §6.1 and row of §11; the property test of §11; limits tables; subscription timing with paused time; the preset and codec tables. |
| Voice | Session rules against `FakeRoom` (camera next to a share, unpublish on disconnect, republish after reconnect); interop with `FLUXER_LIVEKIT_TESTS=1` on a local `livekit-server --dev`: the camera pattern published per codec and layer set, received by a second session, with a screen share running, with E2EE. |
| UI | Headless model tests; screenshot tests on lavapipe: control bar (off, on, disabled), camera menu, preview (initializing, picture, error), tiles (each `TileCamera`), mirrored against unmirrored, grid and focus with cameras and streams, settings group, "No camera found", the confirm modal, the "Devices" tab. |
| Runtime | `apps/fluxer/tests/camera_runtime.rs` with the fake camera and room: frames reach the bus and the room only while they should; `open_now` is 0 after every ending of §6.1 and after shutdown; no frame bytes in the log or the recording. |
| Whole app | Devserver `camera` scenario (the acceptance task). |
| Real device, opt-in | `FLUXER_CAMERA_TESTS=1 cargo test -p fluxer-capture --test camera_real -- --ignored`: a non-black frame within 5 s, the rate, a clean stop. Run by Charles only. |
| Manual tool | `cargo run -p fluxer-capture --example camera_probe -- list | modes <n> | capture <n> [seconds]`: names; modes; a capture that prints size, format, measured rate, time to first frame and mean brightness, and writes nothing. Run by Charles only; its output is what Tasks 1 and 2 ask him for. |
| Windows | Compiled and clippy-clean on the Windows runner; logic behind traits tested everywhere; the Media Foundation code checked by Charles with the probe and the checklist. |

**Only Charles, on real hardware, can verify** (the manual checklist of
`docs/acceptance/camera.md`): that a real camera lists by its name without its light coming
on; that a picture arrives, the right way up, in true colours and at the asked rate (YUYV and
MJPEG cameras on Linux; any on Windows); that the light goes off within a second of every
ending of §6.1 and on quit; "in use" and "not allowed" on each OS; unplugging and re-plugging;
hot-plug updating the list; mirroring as seen by himself and by the other side; an Electron,
a web and an Android client seeing the native camera and being seen; camera and screen share
together; CPU use of software VP9 at 720p and 1080p; a capture card in the "Devices" tab;
the shortcut in a game; everything on Windows.

## 15. Deferred

| Item | To | What it would need |
|---|---|---|
| Background blur and custom backgrounds (rows 10, 20; the gallery `feat/theme/components/modals/BackgroundImageGalleryModal.tsx`, limits `max_custom_backgrounds` 1 / 15, 10 MiB, jpeg/png/gif/webp/mp4/webm) | Built: see `2026-12-06-flaxative-camera-backgrounds-design.md` (#993) | The original runs MediaPipe selfie segmentation (`camera-effects/models/selfie_segmentation_256x256.onnx`, Apache-2.0) with `onnxruntime-web` in a downloadable module (`fluxer_camera_effects`). Natively: the ONNX runtime the Kokoro TTS work brings (sub-project 7), the model as a bundled or downloaded asset, a mask-refine and composite step (CPU first, a wgpu pass later) between capture and the bus, animated backgrounds through `fluxer-media-playback`, the gallery UI and a local media cache. The seam is ready: a `FrameFilter` slot in `camera_rt` between the capturer and its two sinks. |
| Pop out video / user | 7 | The multi-window shell. |
| Restoring the camera after a restart (row 50) | — | Not planned (§16 D8). |
| PipeWire camera back end | 7 | A second `CameraCapturer`; wanted when a Flatpak build or camera sharing between programs is. |
| Hardware H264 for the camera on Windows | 7 | A second, simulcast-free pre-encoded stream; only worth it if software VP9 proves too heavy (§17). |
| Per-tile quality layers (row 35) | 7 | A caller in the original first. |
| Device formats beyond YUYV / MJPEG / NV12 (H264 cameras, Bayer, 10-bit) | 7 | Reported as "no usable mode" by `camera::format` and listed in the probe output. |

## 16. Deviations from the original (deliberate)

- **D1 — One capture for preview and call.** "Turn on camera" keeps the preview's capture
  instead of opening a second one: the light does not blink and the device is not opened
  twice.
- **D2 — No backup codec.** The Rust SDK has none (SS §14). A VP9 camera is invisible to a
  viewer that cannot decode VP9 (old Safari). §19 Q2 offers VP8 instead.
- **D3 — `VOICE_CAMERA_USER_LIMIT` is shown**, with the cap string; the original shows
  nothing for the gateway's refusal.
- **D4 — "In use" has its own sentence**; the original shows the generic failure.
- **D5 — Device loss is announced** with a toast; the original only plays the sound.
- **D6 — The stored camera choice survives its absence** (the default is used meanwhile),
  as the native client does for microphones; the original's preview resets it.
- **D7 — "Don't ask me again" is stored on this machine**, like every voice setting of the
  native client; the original syncs it with the account's preferences.
- **D8 — The camera is never restored after a restart** (`rejoin.rs` already says so): a
  camera that turns itself on at launch contradicts §13.1.
- **D9 — Tray row "Turn off camera"** and the tooltip suffix: §13.3.
- **D10 — The preview closes when the window hides** and on session lock.
- **D11 — Windows encodes the camera in software**; the Electron client uses the GPU through
  Chromium.
- **D12 — No macOS permission flow**, no "Optimizing" / "Finalizing" statuses, no codec
  correction pass (rows 9, 12, 24): Chromium or macOS artefacts.
- **D13 — On Wayland the "Devices" tab is a menu row**, because the portal owns the picker.
- **D14 — Cameras are subscribed from the layout**, not from an intersection observer: the
  same set, computed from the grid's metrics.

## 17. Risks and what could not be verified

- **No real camera was used**, by rule. Every statement about what cameras deliver comes
  from documentation; the back ends' first real run is Charles's.
- **Nothing for Windows can be run by agents**; the error codes of §4 are from reading.
- **LiveKit's JavaScript defaults** for a camera (simulcast layers, VP9 SVC mode, preset
  bitrates) were not read in the fork's bundled SDK; Task 3 does, and matches them.
- **Simulcast and SVC in the pinned Rust SDK** (`third_party/livekit`, `options.rs:137-185`)
  exist but have not been exercised by this client; nor has a second video track beside the
  share, nor two hardware encoder sessions on one GPU.
- **Software VP9 at 720p30 with three spatial layers** may be heavy on old CPUs, more so
  with a software-encoded share running; Task 3 measures on the test pattern; the fallback
  is VP8 simulcast.
- **H264-only publishers** (Safari, some mobile browsers) are not decodable without NVDEC
  (#179); their tile ends as `Unavailable`.
- **V4L2 listing from sysfs** may show a node that cannot capture, or miss one (§19 Q4).
- **`zune-jpeg`'s speed** on 1080p MJPEG and its handling of the malformed frames some
  cameras emit (missing Huffman tables, "AVI1" markers) are unmeasured; a frame that does
  not decode is dropped and counted, never fatal.
- **Whether the channel survives a camera's bitrate** next to a share on a slow uplink is
  the SFU's and the congestion controller's business; not tested.
- **The "Devices" tab** treats a capture card as a camera; cards that need audio alongside
  (HDMI audio as a separate ALSA device) get video only.
- **`CAMERA_SUBSCRIPTION_QUALITY_LAYERS`** has no caller that was found; if one exists,
  row 35 changes.
- **Channel switch**: that the original turns the camera off on a move was inferred from its
  connection reset, not traced.

## 18. Parity plan

- New `docs/parity/camera.md`: every row of §3 with done / later (7) / not planned + reason,
  and the matrix of §4 with what was checked by hand and by whom.
- `voice.md`: rows "Control bar → Camera", "Participant menu → Disable video locally …",
  "Preview camera", "Self: Turn off device camera …", "Voice settings → `videoDeviceId`",
  "Camera fields" → done (backgrounds: later (7)); the "Partial:" notes about the camera in
  "Connection panel", "More options", "VoiceParticipantTile", "PiPOverlay" (corrected: the
  original has no camera card) and "Voice keybind actions" removed or narrowed; "Pop out
  user or camera" stays later (7).
- `screenshare.md`: "Devices tab" and "Camera group of the video section" → done.
  `dailyuse.md`: "Start video call" → done. `shell.md` row 67 → done (#938 stays open for
  the other two actions).
- `settings.toml`: `section-voice_video-video` loses its "Partial:"; new hand-kept entries
  for the camera device, mirror, quality and the two sounds if the index lacks them.
- `README.md` and `xtask parity-check`: `camera.md` in `FEATURE_LISTS`, `"5"` in `FINISHED`.

## 19. Questions for Charles (non-blocking; the recommended choice is what gets built)

- **Q1 — Linux capture API.** Recommended: V4L2 directly (released at once, exact errors).
  Alternative: PipeWire camera nodes (shareable, sandbox-ready, released seconds late).
  Built meanwhile: V4L2, behind the trait, unless Task 1's findings say otherwise.
- **Q2 — Camera codec.** Recommended: the original's rule (VP9, three spatial layers),
  without a backup codec. Alternative: VP8 with simulcast for everybody — decodable
  everywhere, cheaper to encode, less sharp per bit. Built meanwhile: the original's rule,
  with `preferred_video_codec` honoured and Task 3's CPU measurement able to flip the
  default to VP8.
- **Q3 — Preview before every start.** Recommended: as the original — the button always
  opens "Camera preview", the shortcut does not. Alternative: a "skip the preview" switch.
  Built meanwhile: the original's behaviour.
- **Q4 — Listing on Linux.** Recommended: names from sysfs, no device opened; a node that
  turns out not to capture is reported when chosen. Alternative: open each node briefly for
  `VIDIOC_QUERYCAP` (no streaming, no light on any camera known to us) for an exact list.
  Built meanwhile: sysfs only; your probe output decides.
- **Q5 — Device loss toast and the "in use" sentence** (D4, D5; two new strings).
  Recommended: add them. Alternative: the original's silence and generic text.
- **Q6 — Tray row and tooltip** (D9). Recommended: add them. Alternative: turn the camera
  off when the window is closed to the tray. Built meanwhile: the row.
- **Q7 — "Devices" tab (#183) in this sub-project.** Recommended: yes, one task, built last
  before parity. Alternative: move it to sub-project 7 and keep this one to cameras.
- **Q8 — 1080p.** Recommended: honour `feature_higher_video_quality` as the original and as
  the screen share does (#181). Alternative: always offer 1080p.
- **Q9 — Windows camera encoding.** Recommended: software in this pass (D11). Alternative:
  make hardware H264 for the camera part of this sub-project (about three more tasks and a
  hardware check per GPU vendor).
- **Q10 — Your hardware runs.** Recommended: you run `camera_probe` once on Linux and once
  on Windows when Tasks 1 and 2 ask (five minutes each, output pasted into the issue), and
  `docs/acceptance/camera.md` at the end. Nothing in the build opens a camera or contacts
  the live server.

## 20. Sources

The fork at ba98441b4 (files in §3). The native tree at ff50ccf31:
`crates/fluxer-core/src/voice/{settings,port,live}.rs` and `voice/stream/*`,
`crates/fluxer-voice/src/{room,session,rtc}.rs`, `crates/fluxer-capture/src/{lib,screen,fake}.rs`,
`crates/fluxer-video/src/*`, `crates/fluxer-ui/src/screens/main/call/*`,
`crates/fluxer-ui/src/widgets/video.rs`, `apps/fluxer/src/capture_rt.rs`,
`crates/fluxer-devserver/src/voice.rs`, `third_party/livekit/src/room/options.rs`,
`tools/ffmpeg/configure-flags.txt`. Platform facts (V4L2 ioctls and sysfs layout, Media
Foundation's source reader and device enumeration, PipeWire's node suspension, the LiveKit
JavaScript presets) are from memory of their documentation and were not re-read on this
machine: each is marked *(unverified)* above or owned by a spike.
