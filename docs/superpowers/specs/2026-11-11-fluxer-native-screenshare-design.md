# Fluxer Native — Screen share design (sub-project 3)

Date: 2026-11-11
Status: written by the orchestrator under Charles's standing instruction to move on when a
sub-project's workflow completes. **Not yet reviewed by Charles.** Choices he may want to
overrule are listed in §16 and raised as `question` issues; none of them blocks the build.

Inputs: program overview, Foundation and Voice designs, the Voice interop facts
(`docs/superpowers/research/2026-11-11-voice-interop-facts.md`, cited as *facts §n*), the code
on `origin/voice` (53e3d60), the fork at `~/src/fluxer-soundboard` (ba98441b4, read-only) and
the LiveKit Rust SDK sources pinned by `Cargo.lock` (`livekit` 0.10.1, `libwebrtc` 0.4.0,
`webrtc-sys` 0.3.53, `webrtc-sys-build` 0.3.21; prebuilt WebRTC tag `webrtc-a545de4`).

Fork paths: `app/` = `fluxer_app/src/features/voice/`, `feat/` = `fluxer_app/src/features/`,
`desk/` = `fluxer_desktop/`, `api/` = `fluxer_api/src/api/`, `gw/` = `fluxer_gateway/src/`.
SDK paths: `lk/` = `livekit-0.10.1/`, `lw/` = `libwebrtc-0.4.0/`, `ws/` = `webrtc-sys-0.3.53/`
under `~/.cargo/registry/src/index.crates.io-*/`.

## 1. Goal

A user of the native client can share a screen or a window, with its audio, into a voice
channel on `fluxer.forked.io`, and watch other people's screen shares, alongside Electron,
web and Android clients — without Chromium anywhere in the capture, encode, decode or render
path. The UI looks like the original's: the source picker, the stream settings menu, LIVE
badges, stream tiles with the "Watch stream" overlay, the focused-stream layout, the stream
context menu and the screen-share settings.

Not in this sub-project (built in the sub-project named): camera capture and camera tiles, and
capture devices (capture cards) as a stream source (5); pop-out windows ("Pop out stream",
"Pop out call") and "Copy stats JSON" / the stats-for-nerds window (7); stream notification
sound customisation (7); global keyboard shortcuts (6). The original has no keybind for screen
share (`feat/input/state/InputKeybind.ts:681-920`), so none is missing.

## 2. Acceptance

1. Start a share of a monitor or a window from the native client on Windows 10/11 and on Linux
   (Wayland through the system picker; X11 with the in-app picker). An Electron viewer sees it
   with a LIVE badge, watches it, and sees the expected resolution and frame rate for the
   chosen preset; the native sharer shows the viewer in the spectator count.
2. Stream audio: the viewer hears the shared applications (Linux: system or selected apps;
   Windows: everything except the native client itself), and never the native client's own
   voice chat output.
3. Watch an Electron sharer from the native client: video renders smoothly at the source frame
   rate, stream audio plays at the stream volume, "Stop watching" ends both, and the sharer's
   viewer count goes up and down.
4. The sharer's codec is chosen with the original's rules (§6.4) from what every viewer can
   decode, including native viewers; a native viewer joining does not break an ongoing share
   (it may cause a codec switch, which the original does too).
5. Previews: the native sharer uploads preview thumbnails on the original's schedule;
   other clients show them on the tile and in the sidebar hover card; the native client shows
   other sharers' previews.
6. Stream settings (mode, resolution, frame rate, audio, hide preview), change stream source,
   stop streaming, and mid-stream quality changes work as in the original.
7. Disconnect, channel move, permission loss (STREAM revoked) and the OS ending the capture
   (portal session closed, window closed) stop the share cleanly with the right voice state.
8. Settings → Voice & video screen-share controls and the Advanced codec / preview /
   encoder controls exist, persist and have parity entries.
9. A 1080p30 share on a 4-core machine with software encoding keeps up (no sustained frame
   drops in the encoder statistics); with a hardware encoder available on Linux it is used.
10. `cargo xtask ci` green on both runners; a LiveKit interop test publishes and receives video
    and stream audio against `livekit-server` v1.12.0 on the Linux runner.

Items 1–6 against Electron need the live instance and a second client; no agent has
credentials, so Charles verifies them from a release build (checklist in the acceptance task).
Everything else is covered by tests against fakes, fixtures, the devserver and the local
LiveKit server.

## 3. What the original does

### 3.1 Start and stop (sharer)

- Entry points: the call-view control bar button (`app/components/VoiceControlBar.tsx:860-916`,
  left click opens the picker or ends the share, right click / caret opens the screen-share
  menu `renderScreenShareMenu` `:343-391`) and the media button of the connection panel
  (`app/components/voice_connection_status/LocalParticipantControls.tsx:233-268`). Without
  STREAM the button is disabled with "You can't share your screen in this channel"
  (`:237-238`).
- Picker: `app/components/modals/ScreenSharePickerModal.tsx`. Clicking an application or a
  screen card **starts the share at once** (`handleCardSelect`, `:1247`); only the capture
  devices tab has a "Stream" button. Under Wayland the app shows no grid: the
  xdg-desktop-portal picker owns the choice (`app/utils/ScreenShareEnvironment.ts:7-33`,
  `desk/src/main/DisplayMedia.ts:211-233`, copy in
  `app/components/modals/screen_share_picker_modal/useNativePickerCopy.ts:30-47`).
- Start order (`app/engine/v2/VoiceEngineV2AppScreenShareLiveKitFlows.ts:300-356`): cap local
  publications to one `screen_share` and one `screen_share_audio`
  (`app/engine/VoiceTrackPublicationUtils.ts:177-192`) → resolve publish options → LiveKit
  publish (video, then audio) → codec policy → `applyState(true)`: op 4 with `self_stream:
  true` (`VoiceEngineV2AppScreenShareStateSync.ts:18-33`) → content hint and sender parameters
  → the sharer adds **its own stream key** to its `viewer_stream_keys` (second op 4,
  `VoiceEngineV2AppScreenShareExecutionAdapter.tsx:795-818`) → `screen-share-start` sound
  (`VoiceEngineV2AppScreenShareRituals.ts:115-122`) → codec reconciliation.
- Stop: op 4 `self_stream:false` **before** unpublishing (`LiveKitFlows.ts:175-190`), unpublish,
  remove the own key (op 4), `screen-share-stop` sound. `self_video` is never touched by a
  screen share.
- Disconnect sends `self_stream:false, viewer_stream_keys:[]`
  (`app/engine/VoiceChannelConnector.tsx:201-217`); a join or move sends `self_stream:false`
  and the initial viewer keys (`:169-198`); the gateway clears viewer keys on moves
  (`gw/guild/voice/guild_voice_connection_move.erl:241,277`).
- Active-share menu (`app/components/ActiveScreenShareMenu.tsx`): "Stop streaming", "Change
  stream" (picker in switch mode), compact live settings (desktop only, `:107-116`).

### 3.2 Stream keys, viewers, permission

- Key (`app/components/StreamKeys.ts:11-20`): `<guild>:<channel>:<connection>`,
  `dm:<channel>:<connection>`; `stream:<connection>` only without a channel, and the server
  rejects it (3 parts required; `api/channel/services/StreamService.ts:36-47`,
  `gw/guild/voice/voice_state_utils.erl:190-210`).
- `viewer_stream_keys` lists what a connection watches, own key included. Watching replaces the
  list with `[key]`; "Add stream" appends; stop removes
  (`app/components/useStreamWatchState.ts:51-151`); every change is an op 4
  (`app/engine/VoiceStreamWatchState.ts:195-251`); keys are pruned when the streamer's
  connection goes away (`:253-285`) and rewritten when the streamer's `connection_id` changes
  (`app/engine/MediaEngineFacade.ts:2520-2560`); a viewer not yet connected sends them in its
  join op 4.
- Gateway: field omitted keeps the list, `null` clears it, anything but a list is
  `voice_invalid_state`; each key must parse, be in the viewer's guild and channel and name a
  connection present there, or **the whole op 4 fails**
  (`gw/guild/voice/guild_voice_connection_util.erl:93-104,232-295`; DMs
  `gw/guild/voice/dm_voice_state.erl:252-300`). No limit on key count or viewers.
- STREAM = `1 << 9` (`packages/constants/src/ChannelConstants.ts:182`). The gateway forces
  `self_stream`/`self_video` false without it (`gw/guild/voice/voice_utils.erl:33-55,192-210`)
  and clears both on a permission change (`guild_voice_permission_sync.erl:139-158`); the
  LiveKit token only grants `SCREEN_SHARE`/`SCREEN_SHARE_AUDIO` publishing with it
  (`api/infrastructure/LiveKitService.ts:37-50,135-147`).
- LiveKit identity `user_<user>_<connection>` (`LiveKitService.ts:351-353`), room
  `guild_<g>_channel_<c>` or `dm_channel_<c>` (`:344-349`). Token TTL 600 s (`:33`).

### 3.3 Publish options

- Presets (`app/utils/ScreenShareOptions.ts:19-24`) are pixel budgets, aspect kept, even
  dimensions (`:155-185`): `low_240p` 426×240 (retired → `low_480p`,
  `app/state/VoiceSettings.ts:52`), `low_480p` 854×480, `medium` 1280×720, `high`
  1920×1080, `ultra` 2560×1440, `source` 3840×2160.
- Frame rate: stored 15–120 (default 30); effective ≥60 → 60, ≥30 → 30, else 15
  (`ScreenShareOptions.ts:26,58-62`).
- Modes: `screenshare` → high/30, `gaming` → ultra/60; without the quality entitlement both
  → medium/30, and only `low_480p`/`medium` at ≤30 fps are allowed (`:100-118,223-244`).
  Entitlement = P2P channel or instance limit `feature_higher_video_quality`, fallback 0
  (`app/utils/VideoQualityEntitlement.ts:8-21`); the limits come from the instance's runtime
  config (`feat/app/state/RuntimeConfigSnapshot.ts:434`, `packages/limits/src/LimitTypes.ts`).
- Bitrate: floor table in kbit/s (`ScreenShareOptions.ts:40-47`; at 30 fps 240p 500, 480p 2000,
  720p 3000, 1080p 4500, 1440p 5500, source 6000; 60 fps 3000/4500/6000/6000/6000), value =
  `max(floor, 0.02 × pixels × fps)` clamped to the ceiling (`:77-88`) = limit
  `max_screen_share_bitrate`, fallback 9 000 000, range 1–50 Mbit/s
  (`packages/constants/src/LimitConstants.ts:75-77`); the user's `screenShareBitrate` only with
  the entitlement; reduced when the source is smaller than the target (`:539-581`). No server
  enforcement of any of this.
- `screenShareEncoding {maxBitrate, maxFramerate, priority:'high'}`; degradation preference
  (`:333-342`): source rung or hint text/detail or bitrate < 500 000 → maintain-resolution,
  else maintain-framerate; content hint: gaming → motion, screenshare → text, custom → setting
  (`:381-397`). `simulcast: false` always; `scalabilityMode` L1T3 (or L1T1 for "single
  layer") for AV1/VP9 only (`:449-457`). Backup codec H264 when the primary is not H264/VP8
  (`app/utils/CodecCapabilityDetector.ts:509-525`). Software H264 clamps to 720p30
  (`ScreenShareOptions.ts:37-38,344-368`).
- Tracks: source `screen_share`, stream `"screen_share"`, no explicit track name
  (`LiveKitFlows.ts:403-407,458`). Audio: 128 kbit/s stereo, RED on, DTX off, source
  `screen_share_audio` (facts §3).
- Room: `adaptiveStream:false`, `dynacast:true`
  (`app/engine/v2/VoiceEngineV2AppConnectionHostAdapter.ts:171-176`).

### 3.4 Codec negotiation (`app/engine/ScreenShareCodecNegotiation.ts`, `app/utils/ScreenShareCodecSelection.ts`)

- Op 1 as in facts §6, but `encode` = codec in the local ranked order and `decode` = what the
  receiver can decode (`ScreenShareCodecSelection.ts:29-42,145-168`).
- Ranking (`:97-132`): `av1, h265, h264, vp9, vp8`; if H264 is not hardware `av1, h265, vp9,
  h264, vp8`; hardware codecs first; H265 only if pinned or hardware; AV1 and H265 need the
  opt-ins (`CodecCapabilityDetector.ts:168-182`). Here AV1 is allowed by default and, like
  H265, only if pinned or hardware (§14, #1535).
- Selection: only viewers count (voice state lists the sharer's key, or no voice state is
  known; `ScreenShareCodecNegotiation.ts:457-473`); candidate = encodable locally and decodable
  by every viewer; a viewer without an advertisement after 3000 ms restricts to H264/VP9/VP8;
  fallback first compatibility codec, else VP8; never upgrades away from the published codec
  (`:150-169`); changes within 10 000 ms of the last change or publish are deferred
  (`:501-518`); the codec is kept when the last viewer leaves.
- Op 14 `{video_codec, media_session_id: "media_<uuid>", reason, codecs}` on every change of
  the sharer's selection (`:689-754`).
- Republish is **break-before-make**: unpublish, publish the same capture with the new codec
  (`LiveKitFlows.ts:740-860`). The migration topic `fluxer.rtc.screen-share-migration.v1`
  (`app/engine/ScreenSharePublicationMigration.ts`) is receive-only in the fork: **no client
  sends CANDIDATE/COMMIT** (searched `.ts/.rs/.erl/.cc`).

### 3.5 Watching

- Video subscribed and enabled iff watching and not locally disabled; audio subscribed iff
  watching; never one's own (`app/utils/ScreenShareSubscriptionPolicy.ts:358-385`).
- Stream volume: store `StreamAudioPrefs` per stream key `{volume 0–200, muted,
  lastAccessed}`, TTL 6 h (`app/state/StreamAudioPrefs.ts:13-70`,
  `packages/constants/src/StreamConstants.ts:17-19`); gain = volume curve × output volume, no
  per-user volume (`app/state/ParticipantVolume.ts:177-200`). `muteStreamAudio` is the
  **sharer's** switch: it mutes its own `screen_share_audio` publication
  (`VoiceEngineV2AppMediaExecutionAdapter.tsx:1646-1660`).
- Chimes `viewer-join` / `viewer-leave` play for the **local viewer** when its own watch set
  changes (start/add/switch → join; stop/last removed → leave), debounce 180 ms, cooldown
  900 ms (`useStreamWatchState.ts:51-151`, `feat/ui/state/Sound.ts:80-86`). The sharer hears
  nothing when others start watching. `screen-share-start`/`-stop` play for the sharer
  (`feat/notification/utils/SoundUtils.ts:30-49`, files `fluxer_app/src/media/sounds/stream-*.mp3`).

### 3.6 Previews

- Endpoints (`api/channel/controllers/StreamController.ts`): `GET /streams/:key/preview`
  (JPEG bytes, `no-store`, 404 when none; 60/10 s), `POST /streams/:key/preview/upload-url`
  `{channel_id, content_type?}` → `{upload_url, method:"PUT", content_type, expires_at,
  expires_in, max_bytes}` (20/10 s), `POST /streams/:key/preview` `{channel_id, thumbnail:
  base64, content_type?}` → 204 (20/10 s), `DELETE` (unused by the client), `PATCH
  /streams/:key/stream {region?}` (unused). Mutations need STREAM and ownership of the
  connection (`StreamService.ts:122-154`); JPEG only, ≤ 1 000 000 bytes, kept one day
  (`api/channel/services/StreamPreviewService.ts:17-18,78-206`).
- Sharer uploads (`feat/voice/components/voice_participant_tile/hooks.ts:638-900`): upload URL
  cached until 60 s before expiry, `PUT` with `Content-Type: image/jpeg`, no auth. Schedule
  (`packages/constants/src/StreamConstants.ts:3-16`, `StreamPreviewUploadPolicy.ts:51-74`):
  bootstrap up to 10 attempts 1000 ms apart, then every 4 min ± 60 s jitter **only while
  someone watches**, otherwise re-check every 5 s. Encoding: longest side ≤ 640 px (≥ 160),
  JPEG quality 0.7 → 0.4 in 0.15 steps, then scale × 0.8, at most 6 attempts
  (`previewEncoding.ts:53-80`).
- The switch that stops uploads is `PrivacyPreferences.disableStreamPreviews`
  (`feat/user/state/PrivacyPreferences.ts:27,40`); `VoiceSettings.hideStreamPreview` ("Hide
  preview thumbnail") is persisted and shown but read by nothing else.
- Viewers refetch every 60 s, on 404 every 1 s for the first 10 attempts
  (`app/components/useStreamPreview.ts:43,195-206`).

### 3.7 Desktop capture in Electron

- Video is Chromium's: `setDisplayMediaRequestHandler` + `desktopCapturer`
  (`desk/src/main/DisplayMedia.ts:180-461`, thumbnails 960×540 `:27`), WGC/DXGI on Windows,
  PipeWire via the portal on Wayland, X11 on X; encoded by Chromium's WebRTC.
- **No fork crate captures or encodes video.** `linux-portals` has no ScreenCast code;
  `win-game-capture` only raises GPU scheduling priority and patches Chromium's WGC item
  creation; `hardware-encoder` only probes NVENC (H264/HEVC) and VideoToolbox; the
  `nativeCapture.*`/`nativeFrameSink.*` commands of `packages/voice_engine_v2` have no
  production implementation (`VoiceEngineV2AppProductionHostPorts.ts:74-90`).
- Stream audio is native (`desk/src/main/NativeAudio.ts:714-951`): Linux
  `desk/native/linux-audio-capture` routes `Stream/Output/Audio` nodes into a hidden private
  null sink and records it (F32 48 kHz stereo; routing rule `routing.rs:109-194`, own process
  tree, binary and display names excluded `self_identity.rs:14-106`); Windows
  `desk/native/win-process-loopback` uses WASAPI process loopback, "system" = exclude the
  app's own process tree, "process" = include a target tree (`lib.rs:1191-1219`), F32 48 kHz
  stereo. System capture is refused unless it excludes the app itself
  (`NativeAudio.ts:755-759`).
- These crates are AGPL-3.0-or-later (as the native client already is through
  `fluxer_markdown_parser`), not in the fork's workspace, and their logic is private behind
  napi bindings (except `sample-pool` and `rt-thread`), so they cannot be used as git
  dependencies as they are (§14).

### 3.8 UI inventory

Listed with dimensions in §10. Sources: `app/components/VoiceControlBar.{tsx,module.css}`,
`modals/ScreenSharePickerModal.{tsx,module.css}`, `StreamSettingsMenuContent.tsx` and
`StreamSettingsMenuContentStateMachine.ts:241-332`, `ActiveScreenShareMenu.tsx`,
`feat/ui/components/LiveBadge.{tsx,module.css}`, `feat/app/components/layout/VoiceStateIcons.tsx:91`,
`sidebar_nav/VoiceBadge.tsx:17`, `VoiceParticipantTile.{tsx,module.css}`,
`voice_participant_tile/WatchStreamOverlay.tsx`, `StreamInfoPill.tsx`,
`StreamSpectatorsPopout.tsx`, `StreamWatchHoverCard.tsx`, `StreamWatchHoverPopout.tsx`,
`app/hooks/useStreamWatchDoubleClick.ts`, `VoiceCallView.module.css:216-274,471-622`,
`StreamFocusHeaderInfo.tsx`, `VoiceCallCornerControls.tsx`, `PiPOverlay.module.css`,
`feat/ui/action_menu/items/VoiceParticipantStreamMenuBuilder.tsx:72-272`,
`feat/user/components/modals/tabs/UserVideoTab.tsx`,
`advanced_settings_tab/AdvancedVideoControls.tsx`.

## 4. Architecture

```
fluxer-ui ──CoreEvent──▶ fluxer-core ──Effect::{Voice,Capture,Api}──▶ apps/fluxer runtime
   ▲  ▲                      ▲                                            │
   │  └──── &App ────────────┴──CoreEvent::{Voice,Capture}────────────────┤
   │                                                                      ▼
   └── reads frames ── fluxer-video::FrameBus ◀── writes ── fluxer-capture (screen, window, stream audio)
                                                            fluxer-voice   (publish/subscribe video + screen audio)
```

- **`fluxer-video`** (new, pure Rust, no I/O, no OS or LiveKit dependency): the video frame
  type every crate exchanges (`VideoFrame` with I420, NV12 or BGRA planes in `Arc` buffers,
  size, timestamp), conversions (BGRA → I420, I420 → RGBA), area scaling, a moving test
  pattern, JPEG thumbnail encoding for previews (the `image` crate already in the workspace),
  and **`FrameBus`**: a map from `VideoKey` (`Remote { sid }`, `LocalCapture`,
  `Preview { stream_key }`, `Source { id }`) to the latest frame and a generation counter,
  written by the runtime and read by views. Lock-free for the reader (one atomic swap per
  write), bounded: one frame per key.
- **`fluxer-capture`** (new): screen and window capture and stream audio capture. `trait
  ScreenCapturer` (list sources with thumbnails where the OS allows, start a session on a
  source with a target size and frame rate, deliver `VideoFrame`s through a callback, report
  `Ended`/`Stalled`/`Error`), `trait StreamAudioCapturer` (start with a rule, deliver 10 ms
  48 kHz stereo `i16` frames, the shape of `fluxer_audio::Frame` and
  `fluxer_voice::Frame10ms`, without depending on either). Backends: `desktop`
  (libwebrtc's `DesktopCapturer`, §7.1) on both OSes, `pipewire_audio` (Linux), `wasapi`
  (Windows), and `fake` (test pattern, sine) behind feature `fake`. It depends on neither
  `fluxer-core` nor `livekit`; `libwebrtc` types stay inside its `desktop` module.
- **`fluxer-voice`** (extended): the `Room` trait gains publish/unpublish of one screen-share
  video track and one screen-share audio track, video frame push, remote video delivery,
  codec capability reporting and encoder statistics. LiveKit types stay in `rtc.rs`.
- **`fluxer-core::voice::stream`** (new modules): streams in the channel, watching, the
  go-live machine, stream settings and encode parameters, codec negotiation as a sharer,
  preview scheduling. No I/O, no frames: the store knows which tracks exist, which are watched,
  their size and whether frames arrive, never the pixels (as images stay out of the core).
- **`fluxer-ui`**: a `widgets::video` widget (iced `shader` widget on wgpu, §8.2) that draws
  a `FrameBus` key, plus the screens of §10. Reading the `FrameBus` is shared memory, not I/O;
  it is the **second sanctioned exception** in `CLAUDE.md`, added by the widget task, and the
  only way frames reach a view.
- **`apps/fluxer`** wires capture → `fluxer-voice`, remote video → `FrameBus`, stream audio
  both ways, preview JPEG upload/download, executes `Effect::Capture`.

### 4.1 Dependencies (new)

| Crate | Use | Notes |
|---|---|---|
| `libwebrtc` 0.4.0 (already in the graph through `livekit`) | `DesktopCapturer`, `yuv_helper` in `fluxer-capture::desktop` | Same version as `livekit`'s, so no second WebRTC build. `livekit`/`libwebrtc` feature `glib-main-loop` for the Wayland portal (`lw/src/native/desktop_capturer.rs:89-130`). |
| `pipewire` 0.10 (Linux) | Stream audio capture | Needs `libpipewire-0.3-dev` (already on the Linux runner) and libclang for bindgen. Also the video stream of the `portal` fallback (§7.1), if that is needed. |
| `windows` 0.62 (Windows) | WASAPI process loopback | Already in the graph through other crates at 0.58/0.62; use 0.62. |
| `ashpd` (Linux, fallback only) | ScreenCast portal if `DesktopCapturer` cannot do Wayland (§7.1 fallback) | Added only by the task that needs the fallback; zbus 5 is already flagged in `deny.toml`. |

As in Voice, the owning task reads the crate's current docs first; this spec names behaviour,
not third-party signatures.

## 5. Protocol (`fluxer-proto`, `fluxer-api`)

- `StreamKey { scope: Guild(Snowflake) | Dm, channel_id, connection_id }` with `parse` and
  `Display` exactly as §3.2; `stream:<connection>` parses to `StreamKey::Orphan` and is never
  sent.
- `VoiceState.viewer_stream_keys` becomes `Option<Vec<String>>` (absent ≠ empty: an absent list
  makes that participant count as a viewer in codec selection, §3.4). Op 4 keeps sending a list.
- `rtc`: `SelectProtocol::with_capabilities(rtc_connection_id, encode: &[CodecName], decode:
  &[CodecName])` (the fork's table, flags from the arguments; `voice_only` stays and equals
  both sets empty); `SessionUpdate` gains a constructor; `MIGRATION_TOPIC` and
  `MigrationMessage::parse` (ops 1–5, ≤ 4096 bytes, limits of
  `ScreenSharePublicationMigration.ts:30-99`) so that such messages are recognised and ignored.
- Instance limits: `WellKnown.limits` (version, trait definitions, rules with filters and
  overrides; `packages/limits/src/LimitTypes.ts`) and
  `limits::resolve(&LimitConfig, key, &Traits) -> Option<f64>` following
  `packages/limits/src/LimitResolver.ts`; keys used here: `feature_higher_video_quality`,
  `max_screen_share_bitrate`. Where the user's traits come from is verified by the task
  against `feat/app/utils/LimitResolverAdapter.ts`; unknown traits resolve as none.
- REST: `StreamPreviewUploadUrl`, `ApiClient::{stream_preview(key) -> Option<Bytes>,
  stream_preview_upload_url(key, channel_id), put_stream_preview(upload_url, jpeg),
  post_stream_preview(key, channel_id, jpeg)}`; the `PUT` carries no auth header and the
  upload URL is treated as a secret (never logged).
- Gateway: op 4 `viewer_stream_keys` and `self_stream` already exist
  (`crates/fluxer-proto/src/gateway/voice.rs`); fixtures for the sharer's two op 4s and the
  viewer forms are added.

## 6. Core (`fluxer-core::voice::stream`)

### 6.1 State

```rust
pub struct Streams {
    pub watching: Vec<StreamKey>,              // this connection's viewer keys, own key excluded
    pub audio_prefs: StreamAudioPrefs,         // per key: volume 0–200, muted, last used (TTL 6 h), persisted
    pub outgoing: GoLive,                      // this client's own share
    pub negotiation: CodecNegotiation,         // as a sharer: adverts seen, chosen codec, timers
    pub previews: Previews,                    // per key: version, last fetch, 404 retries; own upload schedule
    pub remote: BTreeMap<String, RemoteStream>,// per publication sid: state (Waiting, Playing{w,h}, Ended, Failed)
    pub capture_sources: Option<CaptureSources>, // last list from the runtime (Windows/X11 picker)
}
pub enum GoLive {
    Idle,
    Picking { switch: bool },                  // picker open (in-app) or portal requested
    Starting { source: SourceChoice, since: TimerId },
    Live { source, video_sid: Option<String>, audio_sid: Option<String>, codec: VideoCodec, params: EncodeParams },
    Stopping,
}
```

### 6.2 Selectors

`streams_in_channel(&App, channel) -> Vec<StreamRow { key, user_id, connection_id,
display_name, watching, viewers: Vec<Snowflake> (own excluded), has_audio, state,
preview_version }>`; `spectators(&App, key)`; `is_streaming(&App, user)` for LIVE badges;
`go_live_model(&App)` (button states, tooltips, menu); `stream_settings_model(&App)`
(mode, options, entitlement, which options are premium).

### 6.3 Rules (each is a reducer test)

- **Go live:** requires a connected voice room and STREAM (or ADMINISTRATOR) in the channel;
  the button is disabled otherwise with the original's tooltip. Order as §3.1: capture
  started → `VoiceCommand::PublishScreenShare` → publication reported → op 4 `self_stream:
  true` → op 4 adding the own key → `Chime::ScreenShareStart`. A capture that does not start
  within 30 s (the portal dialog open counts as waiting, not failing) or is cancelled returns to
  `Idle` with nothing sent.
- **Stop:** op 4 `self_stream: false` → `UnpublishScreenShare` → `CaptureCommand::Stop` → op 4
  removing the own key → `Chime::ScreenShareStop`. Triggers: user, capture `Ended` (portal
  closed, window gone), STREAM lost (gateway clears the flag), disconnect, move (the move op 4
  carries `self_stream:false`), room `Disconnected`.
- **Change stream:** picker in switch mode; the new source replaces the capture without
  unpublishing (`CaptureCommand::Switch`), as the original keeps the publication.
- **Watch:** `UserAction::WatchStream(key)` → watching = `[key]`, `AddStream(key)` appends,
  `StopWatching(key)` removes; op 4 on each change with the current self flags; while not yet
  connected the keys go into the join op 4. Prune on streamer's connection leaving; rewrite on
  its connection change. Chimes `ViewerJoin`/`ViewerLeave` for the local viewer only, 180 ms
  debounce, 900 ms cooldown.
- **Subscriptions:** screen-share video subscribed iff the stream is watched; screen-share audio
  subscribed iff watched and not deafened; never one's own (the existing microphone policy is
  unchanged). Gain of stream audio = `volume_gain(stream volume) × output volume`, 0 when muted;
  playback source `PlaybackSource::Stream(identity)`, separate from the participant's
  microphone source.
- **Sharer audio mute:** `mute_stream_audio` mutes the published `screen_share_audio` track.
- **Encode parameters:** `encode_params(&App, source_size) -> EncodeParams { width, height,
  fps, max_bitrate, degradation, scalability_mode, codec_preference, backend }` exactly as
  §3.3, from `VideoSettings`, the entitlement and the bitrate ceiling. Changing settings while
  live emits `CaptureCommand::Update` and `VoiceCommand::UpdateScreenShareEncoding`.
- **Codec negotiation (sharer):** §3.4 ported rule for rule into a pure function
  `select_codec(local: &[RankedCodec], viewers: &[ViewerCaps], now, last_change) ->
  Selection`, with timers through `Effect::Schedule` (3000 ms grace, 10 000 ms suppression);
  a change emits op 14 and `VoiceCommand::RepublishScreenShare { codec }`
  (break-before-make, as the original). The advertisement switches from `voice_only` to
  `with_capabilities` using the codecs `fluxer-voice` reports it can encode and decode
  (`VoiceEvent::CodecCapabilities`), so a native **viewer** never claims a decoder it lacks.
  `media_session_id` is derived like `rtc_connection_id` (the store has no randomness).
- **Previews (sharer):** while `Live` and previews are not disabled by the privacy switch:
  bootstrap `ApiRequest::UploadStreamPreview` up to 10 times 1000 ms apart, then every 4 min ±
  60 s (jitter derived from the stream key and the upload count) while the stream has viewers,
  re-checking every 5 s otherwise. The runtime supplies the JPEG from the latest captured frame.
- **Previews (viewer):** for each stream in the selected channel and each hovered stream
  (`UserAction::RequestStreamPreview`): fetch, refetch every 60 s, on 404 every 1 s for 10
  attempts; the runtime puts the image into the `FrameBus` under `Preview { key }` and
  reports `ApiResult::StreamPreview { key, found }`.
- **Remote stream state:** `VoiceEvent::VideoFrameInfo { sid, width, height }` on the first
  frame and on size changes; no frame for 5 s while subscribed → `Buffering`; track unpublished
  while watched → `Ended` with "Stop watching"; subscription failure → `Failed { code }`.

### 6.4 Port additions

```rust
// VoiceCommand (fluxer-voice)
PublishScreenShare { codec: VideoCodec, params: EncodeParams, with_audio: bool },
UpdateScreenShareEncoding(EncodeParams),
RepublishScreenShare { codec: VideoCodec },
UnpublishScreenShare,
SetScreenShareAudioMuted(bool),
// VoiceEvent
LocalTrackPublished { sid: String, source: TrackSource },
LocalTrackUnpublished { sid: String },
CodecCapabilities { encode: Vec<CodecCap>, decode: Vec<VideoCodec> },   // once per process
VideoFrameInfo { identity: String, sid: String, width: u32, height: u32 },
EncoderStats { codec: VideoCodec, implementation: String, hardware: bool, fps: f32, bitrate: u32 },
// CaptureCommand (fluxer-capture), Effect::Capture
ListSources { thumbnails: bool }, Start { source: SourceChoice, target: CaptureTarget, audio: Option<AudioRule> },
Switch { source: SourceChoice }, Update { target: CaptureTarget, audio: Option<AudioRule> }, Stop,
// CaptureEvent, CoreEvent::Capture
Sources(CaptureSources), Started { width, height }, Stalled, Resumed, Ended { reason }, Error(String),
```

`TrackSource`, `PlaybackSource::Stream`, `Chime::{ScreenShareStart, ScreenShareStop}`,
`VideoCodec { Av1, H265, H264, Vp9, Vp8 }`, `CodecCap { codec, hardware }` and `EncodeParams` are
defined in `fluxer-core::voice::port`; existing variants stay.

## 7. Capture, encode, publish

### 7.1 Capture

**Baseline on both OSes: libwebrtc's `DesktopCapturer`**, which the pinned SDK builds in, not
behind a feature (`ws/build.rs:26,61-63,104-106`; API `lw/src/desktop_capturer.rs`:
`DesktopCapturerOptions::new(Screen | Window | Generic)`, `set_include_cursor`,
`DesktopCapturer::new -> Option<_>`, `get_source_list() -> Vec<CaptureSource { id, title,
display_id }>`, `start_capture(source, callback)`, pull-based `capture_frame()`, frames
`width, height, stride, data()`). Backends (`ws/src/desktop_capturer.cpp:25-75`): Windows x64
WGC for screens and windows plus DXGI; Linux PipeWire through the ScreenCast portal when the
prebuilt defines `WEBRTC_USE_PIPEWIRE` (the build script sets `rtc_use_pipewire=true`,
`ws/libwebrtc/build_linux.sh:142`), X11 otherwise.

- `fluxer-capture::desktop` runs one capture thread per session that calls `capture_frame()`
  at the target frame rate, converts the BGRA frame to I420 at the target size, and hands a
  `VideoFrame` to the callback; a source whose frames stop for 3 s reports `Stalled`.
- Linux Wayland: `Generic` source type → the portal picker; the in-app picker is not shown
  (as the original). The `glib-main-loop` feature runs the GLib loop the portal needs.
  The portal session ending (user stops it from the system tray) → `Ended`.
- Linux X11 and Windows: `Screen` and `Window` source lists feed the in-app picker;
  thumbnails are one captured frame per source scaled to 480×270 (the original asks
  Chromium for 960×540, `DisplayMedia.ts:27`; the cards are at most ~580 px wide), refreshed
  while the picker is open.
- Cursor included (the original's default).
- **Fallbacks** (decided by the spike tasks, recorded in
  `docs/superpowers/research/2026-11-11-screenshare-spikes.md`): if `DesktopCapturer`'s
  PipeWire path does not work under Wayland, a `portal` backend with `ashpd` (ScreenCast) and
  a PipeWire video stream; if WGC through `DesktopCapturer` misbehaves (yellow border,
  window-capture flicker), a `wgc` backend on the `windows` crate. Either is a contained
  swap behind `ScreenCapturer`.

### 7.2 Encode

What the pinned SDK can encode (`ws/src/video_encoder_factory.cpp:73-104,295-303,592-673`):
software VP8 and VP9 (libvpx), AV1 (libaom, if the prebuilt enables it; `enable_libaom=true`
in `build_linux.sh`), H264 (OpenH264, if `WEBRTC_USE_H264`; set by the build scripts); no
software H265. Hardware: **VAAPI H264** on Linux x86 if libva headers were found at build time
(`ws/build.rs:203-222`), **NVENC H264/H265/AV1** on Linux if `cuda.h` was found
(`:280-314`), nothing on Windows (`:155-167`, MediaFoundation/AMF/QSV not present). With
`VideoEncoderBackend::Auto` hardware wins when present; `TrackPublishOptions.video_encoder`
selects per track (`lw/src/rtp_sender.rs:25-41`), and `PeerConnectionFactory::video_encoder_codecs(backend)`
lists what a backend can do. Hardware encoders take I420 (`ToI420()` per frame; no D3D11 or
generic DMA-BUF input), so capture → I420 is the pipeline in every case.

- Baseline: software, codec chosen by §6.3 from what the SDK reports encodable, ranked as the
  original ranks for "H264 not hardware" (VP9 first; AV1 and H265 only in hardware or
  pinned, §14). The encoder
  backend follows "Encoder path" (auto / prefer hardware / prefer software).
- Linux hardware: build `webrtc-sys` with libva headers (release and CI images get
  `libva-dev`; libva itself is loaded lazily at run time) so VAAPI H264 is available; NVENC
  only in release builds made on a machine with the CUDA headers (documented, not on CI).
- Windows hardware: the SDK's **pre-encoded path** (`NativeVideoSource::new_encoded`,
  `capture_encoded_frame`, keyframe and rate-control requests, `VideoEncoderBackend::PreEncoded`;
  `lw/src/video_source.rs:92,160-172`) allows our own MediaFoundation H264 encoder (which
  drives NVENC/AMF/QSV through their MFTs). This is a spike with a clear exit: if it does not
  produce a stable stream within its task, Windows ships software-only (§16 Q2).
  Update (#229, Charles 2026-11-18, "Turn it on"): on in Windows builds without a hardware
  run. Each GPU's encoder transform is tried in the display-GPU order of #857 and
  self-tested before its first use in a run (a few frames of the test pattern, checked as a
  bitstream and decoded with FFmpeg's software decoder); one that fails, errors, stalls or
  produces a stream the checks reject is not used again in the run, the next one or
  software takes over, and the user is told once. "Encoder path" → "Prefer software"
  bypasses it entirely. Spikes §6.5.

### 7.3 Publish

- Video: `NativeVideoSource::new(resolution, is_screencast: true)`, track source
  `Screenshare`, `stream: "screen_share"`, `simulcast: false`, `video_codec` from §6.3,
  `video_encoding { max_bitrate, max_framerate }`, `degradation_preference` and
  `scalability_mode` from `EncodeParams` (`lk/src/room/options.rs:129-212,251-259`).
  Timestamps in microseconds from the capture clock.
- Audio: `NativeAudioSource` 48 kHz stereo with echo cancellation, noise suppression and gain
  off; track source `ScreenshareAudio`, `audio_encoding.max_bitrate = 128 000`, RED on, DTX off.
- Republish: `unpublish_track` then `publish_track` with the new codec on the same source
  (`lk/src/room/participant/local_participant.rs:380,690`); the SDK has no `replaceTrack`.
- Room options: `dynacast: true` as the original (lets the server pause an unwatched share);
  `adaptive_stream` stays false.
- `ParticipantJoined` for codec advertisements is moved to the SDK's "participant active" point
  (#125): with native sharers the advertisement now decides other clients' codecs.

## 8. Receive, decode, render

### 8.1 Receive and decode

- Subscribed `screen_share` video → `NativeVideoStream` (queue of 1, drops oldest;
  `lw/src/video_stream.rs:35-73`) → I420 buffers → `VideoFrame` → `FrameBus` under
  `Remote { sid }`. Each new frame bumps the generation; nothing is queued for the UI.
- Decoders (`ws/src/video_decoder_factory.cpp`): VP8/VP9 libvpx; AV1 dav1d if compiled in (AV1
  is advertised unconditionally, `:115-117`); **H264 only if the bundled FFmpeg has it, which
  the SDK's own comment says desktop prebuilts lack** (`:45-69`), or NVDEC on Linux. The voice
  crate probes once at startup (a decode of a bundled one-frame sample per codec, or the
  receiver capabilities after the H264 probe) and reports `CodecCapabilities`; the core
  advertises exactly that set. Consequence: an Electron sharer streaming H264 switches to VP9
  (or AV1 if opted in) when a native client watches (§16 Q1).
- Subscribed `screen_share_audio` → native audio stream at 48 kHz **stereo** (already so in
  `rtc.rs`, `crates/fluxer-voice/README.md`) → mixer source `Stream(identity)`.

### 8.2 The video widget (`fluxer-ui::widgets::video`)

- `video(bus: &FrameBus, key: VideoKey, fit: Contain | Cover) -> Element`. On the wgpu
  renderer it is an iced `shader` widget (`iced_widget-0.14.2/src/lib.rs:113-118`;
  `Primitive::prepare/draw`, `iced_wgpu-0.14.0/src/primitive.rs:14-53`): three `R8Unorm`
  textures (Y, U, V) per key, re-uploaded with `queue.write_texture` only when the generation
  changed, a WGSL fragment shader doing BT.601 limited-range YUV → RGB (libyuv's convention,
  which `i420_to_argb` uses) with bilinear sampling, letterboxed in the tile with the surface
  colour `--voice-surface-0`. Textures are recreated on size change and dropped when the key
  leaves the bus.
- Redraw: a subscription at the window's frame rate (iced `window::frames()`) that only
  requests a redraw when a visible key's generation moved, so an idle call does not spin.
- Fallback when the renderer is tiny-skia (no GPU; Windows Server Core per #93): the frame is
  converted to RGBA by `fluxer-video` (downscaled to the widget size) and shown through
  `image::Handle::from_rgba`; correct, slower, and only used without a GPU.
- Stills (preview thumbnails, picker thumbnails, local preview) go through the same widget.
- Tests: headless conversion tests in `fluxer-video`; screenshot tests of the widget with the
  test pattern on lavapipe (Linux runner); on Windows the widget's renderer tests are
  `#![cfg(not(windows))]` as #93 requires.

## 9. Stream audio capture

- **Windows:** WASAPI process loopback (`ActivateAudioInterfaceAsync` with
  `AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK`): "system" = exclude the client's own process
  tree (the fork's default, `NativeAudio.ts:772-778`), "application" = include the picked
  window's process tree (window → PID via `GetWindowThreadProcessId`). Float 48 kHz stereo,
  converted to `i16` 10 ms frames. Ported from `desk/native/win-process-loopback` (AGPL, same
  licence; attribution in the module header) without napi. Process loopback needs Windows 10
  build 20348 or later (the fork's documented minimum, `lib.rs:505`); older builds get no
  stream audio and a disabled toggle with a tooltip (§13 risk).
- **Linux:** PipeWire graph routing as `desk/native/linux-audio-capture`: a hidden private
  null sink, passive links from matching `Stream/Output/Audio` nodes, a capture stream on the
  sink; rule fields and defaults of `routing.rs:109-194` and `VoiceSettings.ts:491-497`
  (`onlySpeakers`, `onlyDefaultSpeakers`, `ignoreDevices`, `ignoreInputMedia`,
  `ignoreVirtual`), "system" or user-selected applications; self-exclusion by the client's
  PID tree, binary name and the application name it gives PipeWire (`fluxer-native`), which the
  playback stream of `fluxer-audio` must set (`application.name`, `application.process.id`
  through cpal/ALSA — verified by the task; if cpal cannot set them, the PID match alone is
  used). Ported, not linked (§3.7).
- Audio follows the share: started with the capture when "share audio" is on, stopped with it,
  muted by `mute_stream_audio`.
- Links the session made are let go of by dropping their proxies, never with an extra
  `core.destroy`: a link the daemon removes with its stream would be destroyed twice, and the
  daemon's `ENOENT` ("unknown resource N op:7") is not a broken connection; only `EPIPE` on
  the core ends a session (#751). Each step logs at `info` (rule, sink and its ports, linked
  streams, capture stream streaming, first non-silent frame, the published track).
- If the stream audio a share asked for cannot start, the share ends and the sharer sees the
  original's "Screen share audio couldn't start" / "Turn off audio sharing for this source or
  try again in a moment." (`ScreenShareStartFlow.ts` `failRequestedAudioCapture`,
  `ScreenSharePickerModal.tsx`), with the reason at `warn` in the log.

## 10. UI (`fluxer-ui`)

Cloned from the components in §3.8; each screen has a screenshot test and states which fork
component and CSS file its dimensions came from. Strings are the original's.

- **Control bar** (`call/control_bar.rs`): the screen-share button becomes live —
  `MonitorPlayIcon`, `--vc-success` colours when on, neutral off, disabled 0.45; tooltips
  "Share your screen" / "End screen share" / "You can't share your screen in this channel";
  caret (1.0625 rem square, shown on hover) → menu: stream settings + "Screen share settings",
  or the active-share menu ("Stop streaming", "Change stream", "Stream quality" submenu);
  "Stop watching stream" button (`EyeSlashIcon`, `--vc-danger-bg`) while a stream is focused.
- **Connection panel media button** (`voice_panel.rs`): 2 rem high full-width button,
  `--status-online` 15 % background while sharing; "Configure or end screen share".
- **Source picker** (`screens/main/screenshare/picker.rs`): modal `min(73.75rem, window −
  clamp(2rem, 4vw, 4rem))` × `min(47.5rem, …)`, min height 32.5 rem, radius 1 rem; segmented
  tabs "Applications" / "Entire screen" (padding .25 rem, radius .875 rem, tab 15 px/600);
  2-column grid of 16:9 cards (2 px border white 14 %, radius .75 rem, black, contain), hover
  overlay 52 % black with the white pill "Share screen"; footer with the mode summary ("Screen
  share • Clearer text • 1080p • 30 FPS • …"), a gear "Stream settings", and the previews
  notice ("Screen share previews are enabled." / "Disable"). Wayland: each tab shows the
  native-picker empty state with "Open system picker". The "Devices" tab is omitted (§1).
- **Stream settings menu** (`screenshare/settings_menu.rs`): "Streaming mode" radios
  (Gaming / Screen share / Custom with the original's two-line descriptions per entitlement),
  Custom reveals "Resolution" (480p, 720p, 1080p, 1440p, Source) and "Frame rate" (15, 30, 60
  FPS); premium options carry the 12 px atom badge in `--plutonium-icon` and open the
  "requires" notice; hidden entirely when the instance has no premium (as the original on
  self-hosted instances). Audio group ("Capture desktop audio" / "Capture app audio" / "Share
  stream audio", Linux "Audio sources" submenu, Windows playback devices omitted), "Hide preview
  thumbnail" checkbox. Compact live variant in the active-share menu.
- **Sidebar** (`voice_participants.rs`): LIVE badge (`rgb(220 38 38)`, 10 px/600, padding
  2 px 6 px, pill; last of the state icons) for participants with `self_stream`; guild-rail
  voice badge with `MonitorPlayIcon` (1.25 rem green circle) when someone streams; hover card
  on a streaming participant (15 rem wide, preview 7.5 rem high at brightness .6, "Watch
  stream" / "Watching stream", "No preview yet", protip line; opens after 200 ms, closes after
  150 ms); double-click within 300 ms watches.
- **Stream tile** (`call/stream_tile.rs`): a separate tile per stream next to the person's
  avatar tile; not watching: preview at brightness .4 (or the surface), "Watch stream" primary
  and "Add stream" secondary buttons (2 rem, radius .5 rem, 13 px/600; icon-only at ≤ 300 px
  and ≤ 190 px widths); watching: the video widget; top-right HUD with the info pill
  ("1080p 30 FPS", 1.25 rem, black, 10 px/600) and the LIVE badge (voice-tile tone, 1.25 rem);
  top-left control pill (1.5 rem, black, radius .5 rem) with stream volume and "{n} watching"
  opening the spectators popout ("Spectators - {count}", 13.75 rem wide, max 20 rem high);
  overlays "Stream ended" + "Stop watching", "Stream buffering", "Watching failed :("; own tile:
  hidden ("Stream hidden" + reveal, `showMyOwnScreenShare`), "Preview paused to save
  resources" / "Your stream is still live" when the window is unfocused and
  `pauseOwnScreenSharePreviewOnUnfocusPrefV2` is on, "What you're sharing isn't updating" on
  `Stalled`; hover preview popover 9.5 × 6 rem.
- **Focus layout** (`call/focus.rs`): the watched stream fills a 16:9 area, max height
  `min(76 % of window, area − 3 rem)`, square corners; others in a mini grid below (gap .75 rem,
  tiles ≤ 23.75 rem); fullscreen (the window's fullscreen) moves them to a bottom row of
  7.25 rem (clamped 4–7 rem), gap .5 rem; "Show participants" / "Hide participants"; header
  "{name}'s screen" with info pill and up to 5 spectator avatars (20 px); corner controls
  (2.625 rem, radius .875 rem): "Enter fullscreen" / "Exit fullscreen" and stream volume.
  "Pop out call" is omitted (§1).
- **In-window picture-in-picture**: when the user navigates away from the call while watching,
  a floating 20 rem 16:9 overlay (radius .75 rem, min 240 px, ≤ 70 % of the window) with "Back
  to call", the streamer's name, viewer count and disconnect; its context menu has "Disable
  screen share picture-in-picture popouts" (setting `disablePictureInPicturePopoutScreenShare`).
- **Stream context menu** (`screens/main/stream_menu.rs`, on `widgets::context_menu`, the
  general widget from Voice 20 / #129): own stream: "Stop streaming", "Change stream"; others:
  "Watch stream" / "Stop watching"; with audio: "Mute" and "Stream volume" (0–200, 100 detent);
  "More options": own stream "Show my screen share", "Pause preview when Fluxer isn't focused".
  "Pop out stream" and "Copy stats JSON" are omitted (§1). The menu opens from the tile and from
  the participant menu's stream section (Voice's participant menu leaves that section out today).
- **Settings → Voice & video, video section** (`screens/settings/voice_video/screenshare.rs`):
  "Screen share quality", "Frame rate", "Bitrate" (entitled only), the instance-limit notes,
  "Open advanced media settings". **Advanced**: "Preferred screen share codec" ("Automatic
  ({codec})", unsupported disabled, opt-in labels), "Allow AV1 for screen sharing" (on by
  default, §14), "Allow
  H.265 (HEVC) for screen sharing", the preview-behaviour switch group, and "Configure" →
  encoder controls modal (Encoder path, SVC mode, Content hint). Privacy: "Disable stream
  previews" where Foundation's advanced/privacy page lives.

## 11. Settings parity

Entries (`docs/parity/settings.toml`, owner 3) move from `planned` to `done` or `partial`:
`voice-video-screen-share-codec`, `-av1-opt-in`, `-hevc-opt-in`, `-preview-behavior`,
`-encoder-controls`, plus entries the extractor finds for the video section
(`feat/user/components/settings_utils/search_index/VoiceVideoIndex.ts:177-237`,
`section_registry/VoiceVideoSections.ts`). New persisted fields on `VideoSettings`:
`show_my_own_screen_share` (true), `pause_own_preview_on_unfocus` (true),
`disable_pip_popout` (false), `content_hint` (text), `encoder_mode` (auto),
`scalability_mode` (auto), `audio_source_mode` (system) with include/exclude lists, and
`disable_stream_previews` in the privacy section; `StreamAudioPrefs` is its own persisted
section. Old settings files keep loading. "Screen share audio boost" exists only as a search
keyword in the original (`VoiceVideoSections.ts:89`) and gets a `not planned` note. The four
stream sounds ("Viewer joins stream", "Viewer leaves stream", "Screen share start", "Screen
share stop", `feat/notification/utils/SoundLabels.ts:37-59`) play; their toggles belong to the
notification sounds page (later (7)). `docs/parity/voice.md` rows marked `later (3)` are
resolved.

## 12. Runtime, devserver, packaging

- `apps/fluxer` owns the capture backend, the `FrameBus` and the preview uploader: capture
  frames → `VoiceHandle::push_video` and `FrameBus[LocalCapture]` (the own tile) at most at the
  encode frame rate; stream audio → `push_screen_audio`; remote video → `FrameBus`; remote
  stream audio → mixer `Stream(identity)`; `ApiRequest::UploadStreamPreview` → JPEG from the
  latest local frame → upload URL (cached until 60 s before expiry) → `PUT`;
  `FetchStreamPreview` → `FrameBus[Preview]`. Window focus changes are already events; the core
  decides about pausing the own preview. No upload URL or token is logged or recorded.
- `fluxer-devserver` `screenshare` scenario: a member streaming with a test-pattern
  `FakeRoom` publication and screen audio tone, preview endpoints serving a bundled JPEG and
  accepting uploads, op 4 viewer-key validation with the gateway's errors, scripted
  start/stop/permission-loss steps. `--devserver screenshare` uses the fake capture backend.
- Packaging: no new runtime libraries on Windows beyond what libwebrtc already links (d3d11,
  dxgi, dwmapi, shcore are system DLLs); Linux package declares PipeWire (`libpipewire-0.3-0`)
  and the portal as runtime dependencies; `libva` optional. `fluxer --debug-info` lists capture
  backends, encodable/decodable codecs and hardware encoders. Windows target-dir size is
  measured (#127).

## 13. Testing

| Layer | How |
|---|---|
| Video | Conversion round trips with known pixels, scaling, JPEG budget loop, `FrameBus` concurrency test (writer thread, reader never blocks, no stale generation). |
| Protocol | Fixtures for stream keys, op 4 sharer/viewer forms, preview endpoints, limits, capability adverts, migration messages; wiremock tests for the API. |
| Core | Reducer tests for every rule in §6.3; property test: any order of capture, room and gateway events leaves `GoLive` valid and never sends `self_stream:true` without a publication; codec selection table tests against cases taken from the fork's own unit tests where they exist. |
| Capture | Fake backend in CI; `desktop`, `wasapi`, `pipewire_audio` behind `FLUXER_CAPTURE_TESTS=1` on a real desktop session (they assert a non-black frame / non-silent audio within 5 s and clean stop). CI runs their "unsupported here" path (no portal, Server Core): `new` returns an error, never panics. |
| Voice | Session rules against the fake room; interop on Linux with `FLUXER_LIVEKIT_TESTS=1`: publish the test pattern as `screen_share` at 1280×720/30 with each encodable codec, the second session receives frames whose pattern matches (mean error bound), screen audio tone arrives stereo, unpublish/republish with another codec, unsubscribe stops bytes. |
| UI | Headless widget tests; screenshot tests on lavapipe for every screen of §10 with the video widget showing the test pattern. |
| Whole app | Devserver `screenshare` scenario: go live (fake capture) → publication → op 4 sequence → preview upload; watch a fake streamer → frames on the bus → stop watching; asserted on snapshots. |
| Hardware | `FLUXER_HW_ENCODER_TESTS=1` on a machine with VAAPI/NVENC: encoder statistics report hardware. Not in CI. |
| Live | Charles's checklist (acceptance task), including codec checks in the Electron console. |

## 14. Divergences from the original (deliberate)

- **No backup codec**: the Rust SDK has none (`simulcast_codecs` carries only the primary,
  `local_participant.rs:455-463`); codec negotiation already keeps every viewer able to decode.
- **No publication migration messages**: none are sent by any fork client (§3.4); the native
  client recognises and ignores the topic.
- **No H264 decode** unless the platform has NVDEC: the SDK's software H264 decoder is absent
  in desktop prebuilts (§8.1). Native viewers advertise accordingly.
- **No Windows hardware encoding** in the baseline; Linux hardware encoding only H264 (VAAPI)
  on CI-built packages.
- **Video size requests**: shares are single-layer (`simulcast:false` in the original too), so
  the original's `setVideoDimensions` / `setVideoQuality` calls have no effect worth porting;
  not sent.
- **Fork crates are ported, not linked** (§3.7, §16 Q6).
- **AV1 on by default** (#1535, Charles 2026-12-02): "Allow AV1 for screen sharing" is on by
  default (the original's opt-in is off), stored as `screen_share_av1` so that existing
  profiles, which all have the old `screen_share_av1_opt_in = false`, get it too. To keep weak
  sharers from software AV1 (libaom at 1080p takes more than a core of a fast CPU, §7 spikes,
  and nothing clamps it), "Automatic" ranks AV1 only when it is encoded in hardware and the
  encoder path is not "Prefer software", like H.265; a pinned AV1 is used in software too.
  Viewers keep the protection of §3.4: AV1 only when every viewer advertised that it decodes
  it, and never while a viewer is silent past its grace. Its note says when it is used; the
  compatibility warning stays under H.265; the codec picker's AV1 says "(turned off in
  settings)" while the switch is off.
- Omitted surfaces: capture devices tab, pop-out windows, stats JSON, "Screen share privacy"
  (DM-only "More options" item; its semantics were not traced), Windows "Playback devices"
  submenu (session-mixer mode). Each has a parity row.

## 15. Risks and what could not be verified

- **Prebuilt WebRTC contents** were not inspected: the archive is not downloaded on this
  machine, so which of `WEBRTC_USE_H264`, `RTC_USE_LIBAOM_AV1_ENCODER`,
  `RTC_DAV1D_IN_INTERNAL_DECODER_FACTORY`, `WEBRTC_USE_PIPEWIRE` are defined is taken from the
  SDK's build scripts and comments. Task 2 (spike) reads `webrtc.ninja` and settles it.
- **`DesktopCapturer` pixel format** (BGRA assumed from libwebrtc) and its Wayland behaviour
  inside a winit app with the `glib-main-loop` thread are unverified; Tasks 4 and 5 are spikes
  with the fallbacks of §7.1.
- **CPU cost**: BGRA → I420 conversion plus software VP9 at 1080p30 may be heavy on weak CPUs;
  measured in Task 2 and 4/5; the fallback is the original's free-tier preset (720p30).
- **Software AV1/VP9 viewers**: if a native viewer forces an Electron sharer from hardware H264
  to software VP9, the sharer's CPU use rises (§16 Q1).
- **Electron's track name**: the JS SDK's default screen-share track name was not traced; the
  native client names its tracks `screen` / `screen_audio`, and nothing in the fork reads names
  except the migration protocol's `.candidate.` marker.
- **Instance limits**: the trait set a user carries (for limit rules with filters) was not
  traced to its source; the resolver treats unknown traits as absent (§16 Q3).
- **Process loopback minimum Windows build** (20348 per the fork's comment) was not checked
  against Microsoft documentation; Windows 10 21H2 may lack it.
- **PipeWire self-exclusion** depends on what the cpal/ALSA playback stream reports as its
  application properties; unverified.
- **NVENC** needs CUDA headers at build time and is not on CI; untested in this sub-project.
- **Windows CI** has no GPU, no WGC and no opengl32.dll (#93): renderer and capture tests are
  Linux-only or behind flags there; the Windows build is only proven to compile and pass
  headless tests.

## 16. Questions for Charles (non-blocking; recommended choice is what gets built)

- **Q1 (#179) — H264 decoding.** Native viewers advertise no H264 decode (the SDK lacks a software
  H264 decoder on desktop), so an Electron sharer switches to VP9 while a native client
  watches. Recommended: accept. Alternative: a custom H264 decoder factory (patching
  `webrtc-sys`), a large detour.
- **Q2 (#180) — Windows hardware encoding.** Baseline is software (VP9/VP8) on Windows; Task 19 tries a
  MediaFoundation H264 encoder through the SDK's pre-encoded path and ships only if stable.
  Alternative: make it required (blocks acceptance on it).
- **Q3 (#181) — Quality limits.** Honour the instance limits `feature_higher_video_quality` and
  `max_screen_share_bitrate` as the original does (free tier 720p30 if the instance says so).
  Alternative: always allow every preset in the native client.
- **Q4 (#182) — Pop-out windows.** "Pop out stream" / "Pop out call" (separate OS windows) deferred to
  sub-project 7; the in-window picture-in-picture overlay is built now. Alternative: build
  multi-window now.
- **Q5 (#183) — Capture devices as a stream source** (the picker's "Devices" tab) deferred to Camera (5).
  Alternative: build it now.
- **Q6 (#184) — Fork crates.** The overview's plan to depend on the fork's desktop crates does not
  work as they are (napi-entangled, private modules, no video capture); recommended: port the
  audio-capture logic into `fluxer-capture` with attribution, leave the fork untouched.
  Alternative: refactor the fork crates to expose napi-free APIs (a fork change).
