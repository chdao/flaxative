# Fluxer Native Screen Share Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Share a screen or window with its audio from the native client, and watch other people's screen shares, alongside Electron/web/Android clients, with the original's picker, stream settings, LIVE badges, stream tiles, focus layout, stream menu and settings — sub-project 3 of the program.

**Architecture:** `fluxer-core::voice::stream` decides everything (pure reducers; it never sees pixels). Two new crates: `fluxer-video` (frame type, conversions, test pattern, preview JPEG, and the `FrameBus` that carries frames to views) and `fluxer-capture` (screen/window capture through libwebrtc's `DesktopCapturer`, stream audio through PipeWire and WASAPI process loopback, a fake backend). `fluxer-voice` gains video publish/subscribe and screen audio. `fluxer-ui` gains a wgpu video widget and the screens. `apps/fluxer` wires them and executes `Effect::Capture`.

**Tech Stack:** as Voice, plus `libwebrtc` (same version `livekit` pins, for `DesktopCapturer` and `yuv_helper`), `pipewire` (Linux), `windows` 0.62 (Windows), iced's `shader` widget on wgpu. Each new dependency is added by the one task that names it.

**Spec:** `docs/superpowers/specs/2026-11-11-fluxer-native-screenshare-design.md` (cited as *spec §n*; it gives fork paths with line numbers — read the fork at `~/src/fluxer-soundboard` for exact values, never modify it). Voice facts: `docs/superpowers/research/2026-11-11-voice-interop-facts.md` (*facts §n*). Spike results go to `docs/superpowers/research/2026-11-11-screenshare-spikes.md` (*spikes §n*), one section per spike task.

## Global Constraints

- Everything in the Foundation and Voice plans' Global Constraints still applies (toolchain 1.98.1, crate rules, attribution lines, no tokens, server data never panics the client, real-time rule for audio callbacks).
- Integration branch is `screenshare` (cut from `origin/voice`). Task branches are `screenshare-N-<slug>` (remote and local), worktrees `~/src/fluxer-native-wt/ss-N`, target dir `~/src/fluxer-native-target/ss-N`. PRs target `screenshare`. Stacked-branch rules of `CLAUDE.md` apply: nobody but Charles merges.
- Issues: label `task`, milestone `Screen share`, title `Screen share N: <name>`. Commits `Refs #<issue>`, PR title `Screen share N: <name> (#<issue>)`, body `Closes #<issue>`.
- `fluxer-core` never sees pixels or audio samples and gains no new dependency other than what a task names. `fluxer-video` depends on no OS library, no LiveKit and no iced. `fluxer-capture` depends on neither `fluxer-core` nor `livekit`; `libwebrtc` types stay inside `fluxer-capture/src/desktop.rs` and `fluxer-voice/src/rtc.rs`. LiveKit types appear in no public signature.
- `fluxer-ui` reads frames only through `fluxer_video::FrameBus` (the second sanctioned exception, added to `CLAUDE.md` by Task 6). No other I/O path.
- No test needs a GPU, a display server, a capture source, a sound card, credentials or the live instance. Real capture tests run only with `FLUXER_CAPTURE_TESTS=1`, hardware-encoder tests with `FLUXER_HW_ENCODER_TESTS=1`, LiveKit tests with `FLUXER_LIVEKIT_TESTS=1` (Linux runner). On CI the real backends' "unsupported here" path is tested: constructors return an error, never panic.
- Windows runner: no GPU, no WGC, no `opengl32.dll` (#93). Test binaries that build a renderer are `#![cfg(not(windows))]`, as Foundation Task 20 established.
- Spike tasks (2, 4, 5, 6, 19) end with production code where the spike succeeds and with the spec's named fallback where it does not; they always write their findings to *spikes §n* so later tasks build on facts. A spike that hits its fallback does not block: it says so in the PR and in a `follow-up` issue.
- Before using a new crate, read its current docs (docs.rs); before using an SDK API, read it in `~/.cargo/registry/src/index.crates.io-*/` at the pinned version. If the crate cannot do what a step needs, stop and open a `question` issue with what you found; do not substitute another crate silently.
- Local gate before pushing: `FLUXER_SCREENSHOT_TESTS=1 cargo xtask ci`.

## Review Focus

1. The op 4 order: `self_stream: true` only after the video publication is confirmed, `self_stream: false` before unpublishing, and every op 4 carries the current mute/deaf/stream flags and viewer keys — tests in Screen share 10.
2. A watch op 4 must never carry a key the gateway rejects (own key handling, pruned keys, keys of another channel): one bad key fails the whole op 4 — tests in Screen share 9 and the devserver validation of Screen share 20.
3. The codec advertisement must claim only codecs this build can actually decode (H264 is usually absent) — tests in Screen share 12 and the probe of Screen share 17.
4. Codec selection must match the fork's rules exactly (viewers only, 3000 ms grace, 10 000 ms suppression, never upgrade) — table tests in Screen share 12.
5. No preview upload URL, token or frame content may reach logs or `--record` output; previews stop at once when the privacy switch is on — tests in Screen share 13 and 21.
6. The `FrameBus` reader never blocks the UI thread and frames are never queued for the UI (latest wins) — test in Screen share 1; the widget re-uploads only on a new generation — test in Screen share 6.
7. Stream audio must exclude the native client's own output on both OSes — real-device checks in Screen share 14 and 15, and the acceptance checklist.

## Parallelism map

- Phase 0 (start, all parallel): Screen share 1, 2, 7. After 1: 3, 6. After 3: 4, 5, 14, 15.
- Phase 1 (core, after 7): 8 → 9 → 10 → 11 → 12 (also after 2, whose codec facts it encodes) → 13 (serialised: they all extend `effect.rs`, `event.rs`, `persist.rs` and `voice/port.rs`).
- Phase 2 (transport, after 8 and 1): 16 → 17 (after 2) → {18, 19}; 20 after 7 and 16.
- Phase 3 (runtime): 21 after 4, 5, 13, 14, 15, 17, 20.
- Phase 4 (UI, after 6 and their core task): 22 and 23 after 13 and 6; 24 and 27 after 23; 25 after 11; 26 after 25 and 6; 28 after 12.
- Phase 5: 29 (parity + screenshots) after 22, 24, 26, 27, 28; 30 (packaging) after 21 and 18; 31 (acceptance) last.

Follow-up issues pulled into this plan: **#125** (report `ParticipantJoined` when the participant can receive data) → Screen share 17; **#127** (Windows target-dir size) → Screen share 30. Accounted for, not resolved here: **#93** (renderer tests stay Linux-only; Screen share 6 and 29 follow its pattern), **#129** (Screen share 27 builds the stream menu on the general `widgets::context_menu`; the message/channel/guild/user menus stay with Text chat). The other Voice follow-ups (#107–#146) do not concern screen share.

---

## Phase 0 — Primitives and spikes

### Task 1: `fluxer-video` crate — frames, conversions, `FrameBus`, test pattern, preview JPEG

**Issue:** #148

**Files:**
- Create: `crates/fluxer-video/{Cargo.toml,README.md}`, `src/{lib.rs,frame.rs,convert.rs,scale.rs,bus.rs,pattern.rs,jpeg.rs}`
- Modify: workspace `Cargo.toml` (member; `image` gains the `jpeg` encoder feature if it lacks it)
- Test: `crates/fluxer-video/tests/{convert.rs,bus.rs,jpeg.rs}`

**Interfaces:**
- Produces: `VideoFrame { width: u32, height: u32, timestamp_us: i64, data: FrameData }` (`Clone` is cheap: `Arc` planes); `FrameData::{I420 { y, u, v, strides }, Nv12 { y, uv, strides }, Bgra { data, stride }, Rgba { data, stride }}`; `convert::{bgra_to_i420, i420_to_rgba, nv12_to_i420}` (BT.601 limited range, the libyuv convention); `scale::area_downscale(&VideoFrame, max_w, max_h) -> VideoFrame` (keeps aspect, even dimensions); `pattern::TestPattern::new(w, h).frame(n) -> VideoFrame` (moving bars + frame counter blocks, decodable back to `n` within ±1 after lossy coding: `pattern::read_counter(&VideoFrame) -> Option<u32>`); `jpeg::preview_jpeg(&VideoFrame) -> Result<Vec<u8>, JpegError>` with spec §3.6's budget (≤ 640 px, ≥ 160 px, quality 0.7→0.4 step 0.15, then ×0.8, ≤ 6 attempts, ≤ 1 000 000 bytes); `VideoKey::{Remote { sid: String }, LocalCapture, Preview { stream_key: String }, Source { id: String }}`; `FrameBus` (`Clone`, `Send + Sync`): `publish(key, VideoFrame)`, `get(&key) -> Option<(u64 /*generation*/, VideoFrame)>`, `generation(&key) -> Option<u64>`, `remove(&key)`, `keys()`.

- [ ] **Step 1: Write failing tests**: `bgra_i420_round_trip_within_2_levels`, `i420_to_rgba_known_colours` (pure red/green/blue/grey to the libyuv values), `area_downscale_keeps_aspect_and_even_dims`, `pattern_counter_survives_blur_and_downscale`, `preview_jpeg_respects_size_and_bytes_budget` (a 4K noise frame), `bus_latest_frame_wins`, `bus_reader_never_blocks_writer` (writer thread at 1 kHz, reader asserts monotonically increasing generations and no stalls > 5 ms over 2 s), `bus_remove_forgets_key`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(video): frames, conversions, frame bus, test pattern and preview JPEG`.

### Task 2: Spike — LiveKit video publish/receive and codec facts

**Issue:** #149

**Files:**
- Create: `crates/fluxer-voice/tests/livekit_video_spike.rs`, `docs/superpowers/research/2026-11-11-screenshare-spikes.md` (§1)
- Modify: nothing else (production video code is Screen share 16/17)

**Interfaces:**
- Produces facts, not APIs: in *spikes §1* record, for the pinned SDK and the prebuilt `webrtc-a545de4` on Linux and (from the Windows runner's build log) Windows: the defines in `webrtc.ninja` (`WEBRTC_USE_H264`, `RTC_USE_LIBAOM_AV1_ENCODER`, `RTC_DAV1D_IN_INTERNAL_DECODER_FACTORY`, `WEBRTC_USE_PIPEWIRE`); `VideoEncoderBackend::list_available()` and `video_encoder_codecs(backend)` for each backend; whether the `PeerConnectionFactory` is reachable through `livekit`'s public API (and how) for receiver capabilities; which codecs a second session actually decodes (frames arrive) for VP8, VP9, AV1, H264; CPU time per second of encoding 1280×720/30 and 1920×1080/30 for each software encoder on the runner; whether building with `libva-dev` installed enables VAAPI (build log line) and what `list_available` then says; the encoder implementation name in the sender's stats.
- The test (`#[ignore]` unless `FLUXER_LIVEKIT_TESTS=1`) builds its I420 frames inline (moving bars) rather than using `fluxer-video`, so the spike does not wait for Task 1.

- [ ] **Step 1:** Write the spike test (it uses `livekit` directly, not the session, which has no video yet): two sessions on the local server (`tools/livekit-test-server.sh`), session A publishes a 1280×720/30 screencast source with `TrackSource::Screenshare`, `simulcast: false`, for each codec in turn; session B subscribes and counts decoded frames and their size for 5 s; print a table. Also `decode_probe` (what B could decode) and `encoder_backends` (lists).
- [ ] **Step 2:** Run it locally with and without `libva-dev` headers; record the tables in *spikes §1* with the commands used.
- [ ] **Step 3:** Commit `test(voice): LiveKit video spike and codec facts`. Acceptance: *spikes §1* answers every question above or names why it could not.

### Task 3: `fluxer-capture` crate — traits, model types, fake backend

**Issue:** #150

**Files:**
- Create: `crates/fluxer-capture/{Cargo.toml,README.md}`, `src/{lib.rs,source.rs,screen.rs,audio.rs,fake.rs,error.rs}`
- Modify: workspace `Cargo.toml` (member)
- Test: `crates/fluxer-capture/tests/fake.rs`

**Interfaces:**
- Produces: `SourceKind::{Screen, Window, SystemPicker}`; `CaptureSource { id: String, kind, title: String, app_name: Option<String>, pid: Option<u32>, thumbnail: Option<VideoFrame> }`; `CaptureTarget { max_width, max_height, fps }`; `trait ScreenCapturer: Send` { `fn capabilities(&self) -> CaptureCapabilities { in_app_picker: bool, window_audio: bool }`, `fn list_sources(&mut self, thumbnails: bool) -> Result<Vec<CaptureSource>, CaptureError>`, `fn start(&mut self, source: &SourceChoice, target: CaptureTarget, sink: Box<dyn FnMut(CaptureOutput) + Send>) -> Result<(), CaptureError>`, `fn switch(&mut self, source: &SourceChoice)`, `fn update(&mut self, target: CaptureTarget)`, `fn stop(&mut self)` }; `SourceChoice::{Source(String), SystemPicker}`; `CaptureOutput::{Frame(VideoFrame), Started { width, height }, Stalled, Resumed, Ended(EndReason), Error(String)}`; `AudioRule { mode: System | Applications(Vec<AppMatch>), only_speakers, only_default_speakers, ignore_devices, ignore_input_media, ignore_virtual }` (defaults of spec §9); `StreamAudioFrame { samples: Vec<i16>, channels: 2 }` (10 ms, 48 kHz); `trait StreamAudioCapturer: Send` { `start(rule, exclude_pid_tree: u32, sink)`, `set_rule`, `stop` }; `FakeScreenCapturer` / `FakeAudioCapturer` + `FakeCaptureControl` (sources list, scripted end/stall, test pattern at the target size and rate, 440 Hz stereo tone) behind feature `fake`; `fn default_backends() -> (Box<dyn ScreenCapturer>, Box<dyn StreamAudioCapturer>)` returning `Unsupported` stubs until Tasks 4/5/14/15 fill them.

- [ ] **Step 1: Write failing tests**: `fake_delivers_frames_at_target_rate_and_size`, `fake_switch_changes_source_without_ended`, `scripted_end_is_reported_once`, `stall_and_resume_after_3s_without_frames`, `stop_is_idempotent`, `fake_audio_delivers_10ms_stereo_frames`, `unsupported_backends_return_errors`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(capture): capture traits and fake backends`.

### Task 4: Linux screen capture backend (spike → production)

**Issue:** #151

**Files:**
- Create: `crates/fluxer-capture/src/desktop.rs` (shared with Task 5; this task writes the common part and the Linux `cfg`), `crates/fluxer-capture/tests/linux_real.rs`
- Modify: `crates/fluxer-capture/{Cargo.toml,src/lib.rs,README.md}`, workspace `Cargo.toml` (`libwebrtc` at the version `livekit` pins, feature `glib-main-loop` on `livekit` or `libwebrtc` as the SDK requires), `docs/superpowers/research/2026-11-11-screenshare-spikes.md` (§2)
- Test: `linux_real.rs` (`FLUXER_CAPTURE_TESTS=1` only) plus unit tests of the pacing and conversion glue

**Interfaces:**
- Produces: `DesktopScreenCapturer: ScreenCapturer` (spec §7.1): Wayland → `SourceChoice::SystemPicker` through `DesktopCapturer` `Generic` (portal), `capabilities().in_app_picker == false`; X11 → `Screen`/`Window` lists with 480×270 thumbnails; one capture thread per session pulling `capture_frame()` at `target.fps`, BGRA → I420 at the target size (`libwebrtc::native::yuv_helper` or `fluxer-video`), `Stalled` after 3 s without a new frame, `Ended` when the portal session ends. `default_backends()` returns it on Linux.
- Spike part: record in *spikes §2* the actual pixel format, frame pacing, behaviour of the portal from a winit app with the GLib thread, what `DesktopCapturer::new` does without a session (CI container), CPU cost at 1080p30. **Fallback** (spec §7.1): if the PipeWire path does not work, implement `portal.rs` with `ashpd` (ScreenCast) + `pipewire` video stream behind the same trait, and say so in the PR.

- [ ] **Step 1: Write failing tests**: unit `pacing_holds_target_fps`, `bgra_frames_become_i420_at_target_size`; CI `new_without_session_is_an_error_not_a_panic`; real (`FLUXER_CAPTURE_TESTS=1`) `wayland_portal_capture_delivers_non_black_frames`, `x11_lists_screens_and_windows_with_thumbnails`, `portal_close_reports_ended`.
- [ ] **Step 2–5:** FAIL → implement → PASS (real tests run by the implementer on a Linux desktop; state in the PR which compositor) → commit `feat(capture): Linux screen capture`.

### Task 5: Windows screen capture backend (spike → production)

**Issue:** #152

**Files:**
- Modify: `crates/fluxer-capture/src/desktop.rs` (Windows `cfg`), `crates/fluxer-capture/{Cargo.toml,README.md}`, `docs/superpowers/research/2026-11-11-screenshare-spikes.md` (§3)
- Create: `crates/fluxer-capture/tests/windows_real.rs`
- Test: as above

**Interfaces:**
- Produces: `DesktopScreenCapturer` on Windows: WGC screen and window capture (DXGI fallback for screens as libwebrtc chooses), `Screen`/`Window` lists with titles, owning `pid` (for application audio, Task 15) and 480×270 thumbnails; own window excluded from the list; cursor included. `default_backends()` returns it on Windows.
- Spike part: *spikes §3*: pixel format, the yellow WGC border (present? can it be disabled through the SDK?), window-capture behaviour on minimise/resize, what happens on Server Core (the CI runner), CPU at 1080p30. **Fallback**: a `wgc.rs` backend on the `windows` crate (0.62) if `DesktopCapturer` misbehaves.
- If Task 4 is not merged, create `desktop.rs` with only the Windows part and leave the merge to the integrator (mechanical).

- [ ] **Step 1: Write failing tests**: CI `server_core_reports_unsupported_or_lists_nothing_without_panicking`; real `screen_capture_delivers_frames`, `window_list_has_titles_and_pids_and_excludes_self`, `closing_captured_window_reports_ended`.
- [ ] **Step 2–5:** FAIL → implement → PASS (real tests on a Windows 10/11 desktop by the implementer if one is available; otherwise say so and keep them `#[ignore]`) → commit `feat(capture): Windows screen capture`.

### Task 6: wgpu video widget (spike → production)

**Issue:** #153

**Files:**
- Create: `crates/fluxer-ui/src/widgets/video.rs`, `crates/fluxer-ui/src/widgets/video.wgsl`, `crates/fluxer-ui/tests/video_widget.rs` (`#![cfg(not(windows))]`)
- Modify: `crates/fluxer-ui/{Cargo.toml,README.md,src/widgets/mod.rs}` (depend on `fluxer-video`), `CLAUDE.md` (crate rules: the `FrameBus` exception, worded like the image one), `docs/superpowers/research/2026-11-11-screenshare-spikes.md` (§4)
- Test: as above + screenshot `video_widget_pattern`

**Interfaces:**
- Produces: `widgets::video::video(bus: &FrameBus, key: VideoKey, fit: Fit) -> Element<'_, M>` with `Fit::{Contain, Cover}`; wgpu path = iced `shader` widget, three `R8Unorm` textures re-uploaded only when the bus generation changed, BT.601 limited-range shader, letterbox in `VOICE_SURFACE_0`; tiny-skia fallback = `fluxer-video` RGBA downscaled to the widget size via `image::Handle::from_rgba`; `widgets::video::redraw_subscription(bus, keys) -> Subscription<()>` (window frames, emits only when a key's generation moved).
- Spike part: *spikes §4*: frame time of uploading 1080p I420 per frame on lavapipe and on a real GPU, whether the `shader` primitive renders in `testing::offscreen::render`, and memory per key.

- [ ] **Step 1: Write failing tests**: `uploads_only_on_new_generation` (counting pipeline hook), `contain_letterboxes_and_cover_crops`, `missing_key_draws_surface`, `fallback_matches_wgpu_within_tolerance` (both paths render the pattern; mean error bound); screenshot `video_widget_pattern`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(ui): wgpu video widget`.

### Task 7: `fluxer-proto` streams, limits, capability adverts; `fluxer-api` preview endpoints

**Issue:** #154

Serialised across two crates (proto first, then api) because the endpoints are thin.

**Files:**
- Create: `crates/fluxer-proto/src/{stream.rs,limits.rs}`, `crates/fluxer-api/src/streams.rs`, fixtures `crates/fluxer-proto/fixtures/{gateway/voice_stream_*.json,rest/stream_preview_*.json,instance/limits_*.json}`
- Modify: `crates/fluxer-proto/src/{lib.rs,rtc.rs,gateway/voice.rs,models/instance.rs}`, `crates/fluxer-proto/tests/spec_contract.rs`, `crates/fluxer-api/src/lib.rs`
- Test: `crates/fluxer-proto/tests/{stream.rs,limits.rs,rtc.rs}`, `crates/fluxer-api/tests/streams.rs`

**Interfaces:**
- Produces (proto): `StreamKey { scope: StreamScope::{Guild(Snowflake), Dm, Orphan}, channel_id: Option<Snowflake>, connection_id: String }` with `StreamKey::new(guild_id: Option<Snowflake>, channel_id, connection_id)`, `FromStr`, `Display` (spec §5); `VoiceState.viewer_stream_keys: Option<Vec<String>>` (absent ≠ empty; update existing users); `rtc::SelectProtocol::with_capabilities(rtc_connection_id, encode: &[CodecName], decode: &[CodecName])` (`voice_only` = both empty, unchanged output); `rtc::SessionUpdate::new(video_codec: CodecName, media_session_id: String, reason: NegotiationReason, codecs: Vec<CodecAdvert>)`; `rtc::{MIGRATION_TOPIC, MigrationMessage::{Candidate, Ready, Commit, Abort, Break, Unknown}, MigrationMessage::parse}` (≤ 4096 bytes, limits of spec §3.4); `limits::{LimitConfig, LimitRule, LimitFilter, resolve(&LimitConfig, key: &str, traits: &Traits, guild_features: &BTreeSet<String>) -> Option<f64>}` following `packages/limits/src/LimitResolver.ts`; `WellKnown.limits: Option<LimitConfig>`; `StreamPreviewUploadUrl { upload_url: SecretString, method, content_type, expires_at, expires_in, max_bytes }` (`Debug` hides the URL).
- Produces (api): `ApiClient::{stream_preview(&StreamKey) -> Result<Option<Bytes>, ApiError>, stream_preview_upload_url(&StreamKey, channel_id) -> Result<StreamPreviewUploadUrl, ApiError>, put_stream_preview(&StreamPreviewUploadUrl, jpeg: Bytes) -> Result<(), ApiError>` (no auth header), `post_stream_preview(&StreamKey, channel_id, jpeg: &[u8])`}.

- [ ] **Step 1: Write failing tests**: `stream_key_forms_round_trip`, `orphan_key_parses_but_is_flagged`, `viewer_keys_absent_vs_empty`, `op4_sharer_and_viewer_fixtures_serialise_like_the_fork`, `capability_advert_flags_follow_arguments`, `voice_only_unchanged`, `session_update_shape`, `migration_messages_parse_and_oversize_rejected`, `limits_resolve_rules_with_filters`, `well_known_without_limits_still_parses`, `upload_url_debug_hides_url`; wiremock `preview_get_404_is_none`, `upload_url_then_put_without_auth`, `post_preview_sends_base64`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(proto,api): stream keys, instance limits, capability adverts and preview endpoints`.

---

## Phase 1 — Core

### Task 8: `fluxer-core::voice::stream` state, ports and selectors

**Issue:** #155

**Files:**
- Create: `crates/fluxer-core/src/voice/stream/{mod.rs,state.rs}`, `crates/fluxer-core/src/selectors/streams.rs`
- Modify: `crates/fluxer-core/src/voice/{mod.rs,port.rs,live.rs}`, `crates/fluxer-core/src/{effect.rs,event.rs,app.rs,lib.rs}`, `crates/fluxer-core/Cargo.toml` (nothing new expected)
- Test: `crates/fluxer-core/tests/streams.rs`

**Interfaces:**
- Produces: `Voice.streams: Streams` (spec §6.1; later fields `Default`); every port addition of spec §6.4 (`VoiceCommand::{PublishScreenShare, UpdateScreenShareEncoding, RepublishScreenShare, UnpublishScreenShare, SetScreenShareAudioMuted}`, `VoiceEvent::{LocalTrackPublished, LocalTrackUnpublished, CodecCapabilities, VideoFrameInfo, EncoderStats}`, `CaptureCommand`, `CaptureEvent`, `Effect::Capture(CaptureCommand)`, `CoreEvent::Capture(CaptureEvent)`, `VideoCodec`, `CodecCap`, `EncodeParams { width, height, fps, max_bitrate, degradation: Degradation, scalability_mode: Option<String>, backend: EncoderBackend }`, `SourceChoice`, `CaptureTarget`, `AudioRule`, `CaptureSources`, `PlaybackSource::Stream(String)`, `Chime::{ScreenShareStart, ScreenShareStop}`); selectors `streams_in_channel`, `spectators`, `is_streaming(&App, user_id)`, `stream_of(&App, user_id, connection_id) -> Option<StreamKey>`; the live room keeps screen-share publications per participant (they were ignored before) without subscribing.
- The capture-side port types mirror `fluxer-capture`'s but are defined here (the core does not depend on that crate); the runtime converts.

- [ ] **Step 1: Write failing tests**: `self_stream_state_lists_stream_in_channel`, `viewers_counted_from_viewer_keys_excluding_owner`, `absent_viewer_keys_are_not_listed_as_watching`, `screen_tracks_recorded_but_not_subscribed`, `dm_stream_keys`, `new_ports_have_debug_without_secrets`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): stream state, ports and selectors`.

### Task 9: `fluxer-core` watching, subscriptions, stream volume, viewer chimes

**Issue:** #156

**Files:**
- Create: `crates/fluxer-core/src/voice/stream/{watch.rs,audio_prefs.rs}`
- Modify: `voice/stream/mod.rs`, `voice/live.rs` (subscription policy), `voice/connection.rs` (join/move op 4 carry viewer keys), `persist.rs`
- Test: `crates/fluxer-core/tests/stream_watch.rs`

**Interfaces:**
- Produces: `UserAction::{WatchStream(StreamKey), AddStream(StreamKey), StopWatching(StreamKey), StopWatchingAll, SetStreamVolume { key, percent }, SetStreamMuted { key, muted }}`; `StreamAudioPrefs` persisted (TTL 6 h, prune on load and every 10 min of store time); `RemoteStream` states (spec §6.3 "Remote stream state") driven by `VideoFrameInfo`, track unpublish and subscription failures, `Buffering` after 5 s via `Effect::Schedule`.
- Behaviour: spec §6.3 "Watch", "Subscriptions", stream-audio gain; op 4 per change with all current flags; prune on the streamer's connection leaving; rewrite on its connection change; keys only of the viewer's own channel; chimes with 180 ms debounce / 900 ms cooldown.

- [ ] **Step 1: Write failing tests**: `watch_replaces_add_appends_stop_removes`, `each_change_sends_op4_with_current_flags`, `keys_sent_in_join_op4_when_not_connected`, `streamer_leaving_prunes_key`, `streamer_connection_change_rewrites_key`, `key_of_other_channel_never_sent`, `video_subscribed_iff_watched`, `stream_audio_subscribed_iff_watched_and_not_deaf`, `stream_gain_is_curve_times_output_and_zero_when_muted`, `viewer_chimes_debounced_and_cooled_down`, `ended_and_buffering_states`, `audio_prefs_expire_after_6h`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): watching streams`.

### Task 10: `fluxer-core` go-live machine

**Issue:** #157

**Files:**
- Create: `crates/fluxer-core/src/voice/stream/golive.rs`
- Modify: `voice/stream/mod.rs`, `voice/connection.rs` (disconnect/move reset), `voice/local.rs` (`self_stream` in op 4)
- Test: `crates/fluxer-core/tests/stream_golive.rs`

**Interfaces:**
- Produces: `GoLive` (spec §6.1); `UserAction::{OpenScreenSharePicker { switch: bool }, CloseScreenSharePicker, StartScreenShare(SourceChoice), ChangeScreenShareSource(SourceChoice), StopScreenShare, SetMuteStreamAudio(bool)}`; `can_stream(&App) -> Result<(), CannotStream::{NotConnected, NoPermission}>` (STREAM `1 << 9` or ADMINISTRATOR in the connected channel); opening the picker emits `CaptureCommand::ListSources { thumbnails: true }` when the backend has an in-app picker, otherwise `Start { source: SystemPicker, .. }` directly.
- Behaviour: spec §6.3 "Go live", "Stop", "Change stream", "Sharer audio mute"; 30 s start timeout; the move/disconnect/permission-loss/room-loss triggers; at most one share.

- [ ] **Step 1: Write failing tests**: `start_order_capture_publish_op4_ownkey_chime`, `self_stream_never_true_before_publication`, `stop_order_op4_before_unpublish`, `capture_ended_stops_share`, `portal_cancel_returns_idle_without_op4`, `start_timeout_30s`, `permission_loss_stops_share`, `disconnect_and_move_reset_stream`, `change_source_keeps_publication`, `no_permission_blocks_start_with_reason`, proptest `any_event_order_keeps_golive_consistent`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): go-live state machine`.

### Task 11: `fluxer-core` stream settings and encode parameters

**Issue:** #158

**Files:**
- Create: `crates/fluxer-core/src/voice/stream/{params.rs,entitlement.rs}`
- Modify: `voice/settings.rs` (new `VideoSettings` fields of spec §11, `VoiceSettingChange` variants), `persist.rs`, `voice/stream/golive.rs` (live updates)
- Test: `crates/fluxer-core/tests/stream_params.rs`

**Interfaces:**
- Produces: `encode_params(&App, source_w, source_h, codec) -> EncodeParams` and `capture_target(&App) -> CaptureTarget` exactly as spec §3.3 (presets, effective fps, mode presets, free-tier limits, bitrate table and formula, ceiling from `max_screen_share_bitrate` or 9 000 000 clamped to 1–50 Mbit/s, user bitrate only when entitled, reduction for smaller sources, degradation rule, scalability mode for AV1/VP9, software-H264 720p30 clamp); `entitlement(&App) -> QualityEntitlement { higher_quality: bool, bitrate_ceiling: u32, premium_exists: bool }` from `WellKnown.limits` (unknown → the original's fallbacks); `stream_settings_model(&App)` for the menu (spec §10, which options are premium, the two-line mode descriptions); settings changes while live emit `CaptureCommand::Update` and `VoiceCommand::UpdateScreenShareEncoding`.

- [ ] **Step 1: Write failing tests**: `preset_dimensions_keep_aspect_and_even`, `fps_steps_15_30_60`, `mode_presets_with_and_without_entitlement`, `free_tier_clamps_to_720p30`, `bitrate_table_and_formula_reference_points` (720p30 → 3 000 000; 1080p60 → 6 000 000 floor vs formula; ceiling clamp), `user_bitrate_needs_entitlement`, `smaller_source_reduces_bitrate`, `degradation_rule_order`, `scalability_only_for_av1_vp9`, `software_h264_clamped`, `retired_240p_maps_to_480p`, `live_setting_change_updates_capture_and_encoder`, `old_settings_files_load`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): stream settings and encode parameters`.

### Task 12: `fluxer-core` codec negotiation as a sharer; capability advertisement

**Issue:** #159

**Files:**
- Create: `crates/fluxer-core/src/voice/stream/codec.rs`
- Modify: `voice/codec_advert.rs` (advertise `with_capabilities` once `CodecCapabilities` arrived, `voice_only` before), `voice/stream/golive.rs`
- Test: `crates/fluxer-core/tests/stream_codec.rs`

**Interfaces:**
- Produces: `rank_codecs(caps: &[CodecCap], settings: &VideoSettings) -> Vec<VideoCodec>` (spec §3.4 ranking and opt-ins); `select_codec(local: &[VideoCodec], viewers: &[ViewerCaps], published: Option<VideoCodec>, now, last_change) -> Selection { codec, reason, recheck_at: Option<Instant> }`; `CodecNegotiation` state (adverts per identity with first-seen time, chosen codec, `media_session_id`); op 14 on each change; `VoiceCommand::RepublishScreenShare { codec }` when the chosen codec differs from the published one; `preferred_screen_share_codec` pins the codec when every viewer decodes it; `select_codec`'s codec is what `PublishScreenShare` uses.
- Behaviour: viewers = participants whose voice state lists the key or has no list; 3000 ms grace (timer); 10 000 ms suppression (timer, re-evaluate after); never upgrade; keep when last viewer leaves; migration-topic messages dropped without error.

- [ ] **Step 1: Write failing tests**: table `selection_matches_fork_rules` (≥ 12 cases: all-advertised, unknown viewer within/after grace, H264-less native viewer forces VP9, opt-in off removes AV1/H265, pinned codec, suppression window, never upgrade, last viewer leaves), `ranking_hardware_first_and_h264_not_hardware_order`, `advert_switches_to_capabilities_and_never_claims_missing_decoder`, `op14_on_change_only`, `republish_command_on_codec_change`, `migration_messages_ignored`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): screen-share codec negotiation`.

### Task 13: `fluxer-core` previews

**Issue:** #160

**Files:**
- Create: `crates/fluxer-core/src/voice/stream/previews.rs`
- Modify: `effect.rs` (`ApiRequest::{UploadStreamPreview { key, channel_id }, FetchStreamPreview { key }}`), `event.rs` (`ApiResult::{StreamPreviewUploaded, StreamPreview { key, found }}`), `voice/settings.rs` (privacy switch)
- Test: `crates/fluxer-core/tests/stream_previews.rs`

**Interfaces:**
- Produces: spec §6.3 "Previews (sharer)" and "(viewer)"; `UserAction::RequestStreamPreview(StreamKey)`; `preview_state(&App, key) -> PreviewState { version: u64, missing: bool }` for views (the pixels are in the `FrameBus`); deterministic jitter `jitter(key, n) -> Duration` in ±60 s.

- [ ] **Step 1: Write failing tests**: `bootstrap_10_attempts_1s_apart`, `then_every_4min_with_bounded_jitter_only_with_viewers`, `no_viewers_polls_every_5s`, `privacy_switch_stops_uploads_at_once`, `stopping_share_stops_uploads`, `viewer_fetch_every_60s_for_channel_streams`, `404_retries_every_1s_for_10_attempts`, `hover_request_fetches_once_then_refreshes`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(core): stream previews`.

---

## Phase 2 — Capture audio and transport

### Task 14: Linux stream audio capture (PipeWire)

**Issue:** #161

**Files:**
- Create: `crates/fluxer-capture/src/pipewire_audio/{mod.rs,routing.rs,self_identity.rs}`, `crates/fluxer-capture/tests/pipewire_real.rs`
- Modify: `crates/fluxer-capture/{Cargo.toml,README.md,src/lib.rs}`, workspace `Cargo.toml` (`pipewire`), `deny.toml` if needed, CI workflow only if a package (libclang for bindgen) is missing
- Test: unit tests of `routing.rs`; real tests with `FLUXER_CAPTURE_TESTS=1`

**Interfaces:**
- Produces: `PipeWireAudioCapturer: StreamAudioCapturer` (spec §9): hidden private null sink, passive links from nodes matching `AudioRule`, F32 → `i16` 10 ms stereo frames at 48 kHz; self-exclusion by PID tree (from `/proc`), binary name and application name; `list_applications() -> Vec<AudioApp { name, pid, binary }>` for the "Audio sources" submenu. Ported from `desk/native/linux-audio-capture` (`routing.rs`, `self_identity.rs`, `pipewire_bridge.rs`, `stream_ops.rs`) with an attribution header; no napi.
- Also check what `fluxer-audio`'s cpal/ALSA playback stream reports as `application.name` / `application.process.id` and record it in the README.

- [ ] **Step 1: Write failing tests**: unit `rule_matches_like_the_fork` (table from the fork's `routing.rs` tests and defaults), `self_identity_excludes_own_tree_and_names`, `input_media_and_devices_ignored_by_default`; CI `no_pipewire_daemon_is_an_error`; real `system_capture_hears_a_test_tone_from_another_process`, `own_playback_not_captured`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(capture): Linux stream audio`.

### Task 15: Windows stream audio capture (WASAPI process loopback)

**Issue:** #162

**Files:**
- Create: `crates/fluxer-capture/src/wasapi/{mod.rs,loopback.rs}`, `crates/fluxer-capture/tests/wasapi_real.rs`
- Modify: `crates/fluxer-capture/{Cargo.toml,README.md,src/lib.rs}`, workspace `Cargo.toml` (`windows` 0.62 features)
- Test: unit + real (`FLUXER_CAPTURE_TESTS=1`)

**Interfaces:**
- Produces: `WasapiAudioCapturer: StreamAudioCapturer` (spec §9): "system" = exclude own process tree, "application" = include the target tree (`AppMatch::Pid`); float or 16-bit PCM → `i16` 10 ms stereo 48 kHz; `supported() -> bool` (OS build check; below the minimum the toggle is disabled with a reason). Ported from `desk/native/win-process-loopback` (`lib.rs:1114-1219,1419-1471`) with an attribution header; no napi.

- [ ] **Step 1: Write failing tests**: unit `pcm16_and_f32_convert_to_i16_frames`, `frames_are_exactly_10ms`; CI `server_core_without_audio_is_an_error_not_a_panic`; real `system_mode_hears_other_process_not_self`, `application_mode_hears_only_target`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(capture): Windows stream audio`.

### Task 16: `fluxer-voice` video over the `Room` trait; fake room video

**Issue:** #163

**Files:**
- Modify: `crates/fluxer-voice/src/{room.rs,session.rs,fake.rs,lib.rs}`, `crates/fluxer-voice/{Cargo.toml,README.md}` (depend on `fluxer-video`)
- Test: `crates/fluxer-voice/tests/session_video.rs`

**Interfaces:**
- Produces: `Room` gains `publish_screen(ScreenPublish { codec, params, with_audio }) -> Result<ScreenSids, RoomError>`, `update_screen_encoding(params)`, `unpublish_screen()`, `set_screen_audio_muted(bool)`, `push_video(VideoFrame)`, `push_screen_audio(Frame10ms)`, `codec_capabilities() -> CodecCapabilities`; `RoomEvent::{Video { identity, sid, frame: VideoFrame }, LocalTrackPublished, LocalTrackUnpublished, EncoderStats}`; `VoiceHandle::{push_video(VideoFrame), push_screen_audio(&[i16]), remote_video() -> mpsc::Receiver<RemoteVideo { identity, sid, frame }>}` (latest-wins, bounded 2 per sid); session executes the new `VoiceCommand`s and reports the new `VoiceEvent`s (`VideoFrameInfo` on first frame and size change only); `RepublishScreenShare` = unpublish + publish with the same `params`; `FakeRoom` publishes/receives video (scripted remote streamer with test pattern, screen audio tone).
- Behaviour: video frames reach the room only while a screen publication is up; frames beyond the encoder's pace are dropped (latest wins); remote video passed on only for subscribed tracks.

- [ ] **Step 1: Write failing tests**: `publish_reports_local_track_published`, `video_frames_dropped_when_not_publishing`, `republish_swaps_codec_and_reports_new_sid`, `remote_video_only_while_subscribed`, `video_frame_info_on_first_frame_and_resize_only`, `screen_audio_muted_stops_frames`, `disconnect_unpublishes_everything`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(voice): screen share over the room trait`.

### Task 17: `fluxer-voice` LiveKit video, screen audio, codec probe, interop test

**Issue:** #164

**Files:**
- Modify: `crates/fluxer-voice/src/rtc.rs`, `crates/fluxer-voice/tests/livekit_interop.rs`, `crates/fluxer-voice/README.md`
- Create: `crates/fluxer-voice/assets/codec-probe/*` if the decode probe needs sample bitstreams (generated by the test itself if possible)
- Test: interop (`FLUXER_LIVEKIT_TESTS=1`) + unit tests in `rtc.rs`

**Interfaces:**
- Produces: `LiveKitRoom` implements Task 16's methods per spec §7.3 and §8.1: screencast `NativeVideoSource`, `TrackSource::Screenshare`, `stream: "screen_share"`, `simulcast: false`, `video_codec`, `video_encoding`, `degradation_preference`, `scalability_mode`, `video_encoder` from `EncoderBackend`; screen audio stereo 128 kbit/s RED on DTX off; `dynacast: true`; remote video via `NativeVideoStream` → `fluxer_video::VideoFrame` (I420); `codec_capabilities()` from the probe of *spikes §1* (encoders per backend; decoders actually working, H264 only if it decodes); `EncoderStats` every 2 s from sender stats (codec, implementation name, hardware flag).
- **#125:** report `RoomEvent::ParticipantJoined` once the participant can receive data (the SDK's active point), keeping the `ParticipantJoined` → `TrackPublished` order the session relies on.

- [ ] **Step 1: Write failing tests** (interop, `#[ignore]` unless `FLUXER_LIVEKIT_TESTS=1`): `screen_share_pattern_arrives_for_each_encodable_codec` (frames decode to the pattern counter), `screen_audio_tone_arrives_stereo`, `republish_with_other_codec_reaches_viewer`, `unsubscribe_stops_video_bytes`, `advert_reaches_newcomer_after_active` (#125); unit `publish_options_from_params`, `probe_never_claims_h264_without_decoder`.
- [ ] **Step 2–5:** FAIL → implement → PASS locally with the server script → commit `feat(voice): LiveKit screen share and interop test`.

### Task 18: Linux hardware encoding (VAAPI; NVENC documented)

**Issue:** #165

**Files:**
- Modify: CI workflow (Linux: `libva-dev`), `crates/fluxer-voice/{README.md,src/rtc.rs}` (backend selection and reporting), `docs/superpowers/research/2026-11-11-screenshare-spikes.md` (§5), release docs (how to build with CUDA headers for NVENC)
- Test: `crates/fluxer-voice/tests/hw_encoder.rs` (`FLUXER_HW_ENCODER_TESTS=1`)

**Interfaces:**
- Produces: builds with VAAPI H264 compiled in (lazy-loaded `libva`, so machines without it still run); `CodecCap { codec: H264, hardware: true }` reported when VAAPI or NVENC is usable at run time; "Encoder path" honoured; *spikes §5*: CPU and quality comparison VAAPI vs software at 1080p30/60 on the implementer's machine.

- [ ] **Step 1: Write failing tests**: unit `backend_mapping_from_encoder_mode`; real `vaapi_reports_hardware_and_publishes` (`FLUXER_HW_ENCODER_TESTS=1`).
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(voice): Linux hardware encoding`.

### Task 19: Spike — Windows hardware H264 through the pre-encoded path

**Issue:** #166

**Files:**
- Create: `crates/fluxer-voice/src/mf_encoder.rs` (Windows only, behind feature `mf-encoder`, off by default), `docs/superpowers/research/2026-11-11-screenshare-spikes.md` (§6)
- Modify: `crates/fluxer-voice/{Cargo.toml,src/rtc.rs,README.md}`
- Test: `crates/fluxer-voice/tests/mf_encoder.rs` (`FLUXER_HW_ENCODER_TESTS=1`)

**Interfaces:**
- Produces: if successful, a MediaFoundation H264 encoder (hardware MFT: NVENC/AMF/QSV) fed from I420/NV12 that drives `NativeVideoSource::new_encoded` + `capture_encoded_frame`, honouring `take_keyframe_request` and `take_rate_control_request`, published with `VideoEncoderBackend::PreEncoded`; reported as `CodecCap { H264, hardware: true }` when the feature is on and an MFT exists. **Exit**: if after the task's session the stream is not stable in the interop test (keyframes on request, rate control within 20 %), leave the feature off, write why in *spikes §6* and open a `follow-up`; Windows stays software-only (spec §16 Q2).

- [ ] **Step 1: Write failing tests**: real `mft_found_and_encodes_pattern`, `keyframe_on_request`, `rate_control_within_20_percent`.
- [ ] **Step 2–5:** FAIL → implement → PASS or exit as above → commit `feat(voice): MediaFoundation H264 encoder spike`.

### Task 20: `fluxer-devserver` screenshare scenario

**Issue:** #167

**Files:**
- Create: `crates/fluxer-devserver/scenarios/screenshare.toml` (or the crate's format), fixtures (a preview JPEG)
- Modify: `crates/fluxer-devserver/src/{scenario.rs,gateway.rs,http.rs,voice.rs}`
- Test: `crates/fluxer-devserver/tests/screenshare.rs`

**Interfaces:**
- Produces: scenario `screenshare`: the `voice` guild plus a member streaming (`self_stream`, viewer keys of two members); op 4 viewer-key validation with the gateway's rules (spec §3.2: whole op 4 rejected with `voice_invalid_state` / `voice_connection_not_found`); STREAM permission per channel (one channel without it); preview endpoints (GET serves the fixture or 404, upload-url returns a local PUT URL, PUT/POST store the latest JPEG and enforce JPEG + 1 MB); scripted steps `start_stream`, `stop_stream`, `revoke_stream_permission`, `viewer_join`, `viewer_leave`; the `FakeRoom` script that matches (remote test pattern on the streamer's `screen_share`).

- [ ] **Step 1: Write failing tests**: `op4_with_valid_keys_updates_state`, `op4_with_foreign_key_is_rejected_whole`, `self_stream_forced_false_without_permission`, `preview_upload_url_put_then_get`, `non_jpeg_preview_rejected`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(devserver): screenshare scenario`.

---

## Phase 3 — Runtime

### Task 21: `apps/fluxer` screen-share runtime wiring

**Issue:** #168

**Files:**
- Create: `apps/fluxer/src/{capture_rt.rs,preview_rt.rs}`
- Modify: `apps/fluxer/src/{runtime.rs,voice_rt.rs,audio_rt.rs,config.rs,record.rs,main.rs,debug_info.rs}`, `apps/fluxer/Cargo.toml`, `crates/fluxer-audio/src/{chime.rs,mixer.rs}` + `assets/sounds/stream-{start,stop}.mp3` (copied from `fluxer_app/src/media/sounds/`) — serialised with this task
- Test: `apps/fluxer/tests/screenshare_runtime.rs`

**Interfaces:**
- Consumes: `fluxer-capture` backends, `VoiceHandle` video methods, `FrameBus`, the preview `ApiClient` methods.
- Produces: execution of `Effect::Capture` (conversion between the core's and the capture crate's port types); capture frames → `push_video` and `FrameBus[LocalCapture]` (at most the encode rate); stream audio → `push_screen_audio`; `remote_video()` → `FrameBus[Remote { sid }]`; remote screen audio → mixer `Stream(identity)`; `UploadStreamPreview` → `preview_jpeg` of the latest local frame → cached upload URL (renewed 60 s before expiry) → `PUT`; `FetchStreamPreview` → `FrameBus[Preview]`; `ListSources` thumbnails → `FrameBus[Source { id }]`; `CaptureEvent`/new `VoiceEvent`s → `CoreEvent`; `--capture-fake` flag and `--devserver screenshare` use the fake backends; `fluxer --debug-info` lists capture backends and codec capabilities.

- [ ] **Step 1: Write failing tests** (devserver + fakes): `go_live_publishes_and_sends_op4_sequence`, `local_frames_reach_room_and_bus`, `watching_fake_streamer_puts_frames_on_bus`, `stream_audio_reaches_mixer_with_stream_gain`, `preview_uploaded_after_go_live`, `record_mode_never_contains_upload_url_or_token`, `capture_end_stops_share`, `debug_info_lists_capture_and_codecs`.
- [ ] **Step 2–5:** FAIL → implement → PASS → commit `feat(app): screen share runtime`.

---

## Phase 4 — UI

Every UI task: clone the fork component named in spec §3.8/§10, add the icons it needs through `theme::icons`, a headless widget test, and a screenshot test (Linux) against the devserver `screenshare` scenario with the video widget showing the test pattern. PRs attach the screenshot next to a reference from the Electron app where available; otherwise state which fork component and CSS file the dimensions came from.

### Task 22: Sidebar LIVE badge, guild voice badge, hover card, double-click to watch

**Issue:** #169

**Files:**
- Create: `crates/fluxer-ui/src/widgets/live_badge.rs`, `crates/fluxer-ui/src/screens/main/stream_hover.rs`
- Modify: `screens/main/voice_participants.rs`, `widgets/voice_state_icons.rs`, `screens/main/guild_rail.rs`, `theme/icons.rs`
- Test: `crates/fluxer-ui/tests/stream_sidebar.rs`

**Interfaces:**
- Produces: spec §10 "Sidebar"; `live_badge(tone: Default | VoiceTile)` reused by the tiles; hover card emits `RequestStreamPreview` and `WatchStream`; double-click (300 ms) emits `WatchStream`.

- [ ] Tests: `live_badge_last_in_state_icons`, `guild_badge_when_someone_streams`, `hover_card_shows_preview_or_placeholder`, `double_click_watches`; screenshot `sidebar_live`, `stream_hover_card`.
- [ ] Commit `feat(ui): LIVE badges and stream hover card`.

### Task 23: Stream tile, watch overlay, HUD, control pill, spectators

**Issue:** #170

**Files:**
- Create: `crates/fluxer-ui/src/screens/main/call/{stream_tile.rs,spectators.rs,info_pill.rs}`
- Modify: `screens/main/call/{grid.rs,mod.rs,tile.rs}`
- Test: `crates/fluxer-ui/tests/stream_tile.rs`

**Interfaces:**
- Produces: spec §10 "Stream tile" in full (not watching / watching / ended / buffering / failed / own hidden / own paused / own stalled; Watch and Add stream with the container-width rules; info pill; LIVE badge; control pill with stream volume slider and viewer count; spectators popout; hover preview popover); stream tiles take part in the grid sizing of `grid::metrics`.

- [ ] Tests: `overlay_buttons_collapse_at_300_and_190`, `watch_emits_watch_stream`, `states_render_their_overlays`, `viewer_count_excludes_owner`, `volume_slider_emits_set_stream_volume`; screenshots `stream_tile_not_watching`, `stream_tile_watching`, `stream_tile_ended`.
- [ ] Commit `feat(ui): stream tiles`.

### Task 24: Focus layout, fullscreen, corner controls, stop watching, picture-in-picture

**Issue:** #171

**Files:**
- Create: `crates/fluxer-ui/src/screens/main/call/{focus.rs,corner_controls.rs,pip.rs}`
- Modify: `screens/main/call/{mod.rs,control_bar.rs}` (Stop watching button), `screens/main/mod.rs` (PiP over other screens), `crates/fluxer-ui/src/app.rs` (window fullscreen task)
- Test: `crates/fluxer-ui/tests/stream_focus.rs`

**Interfaces:**
- Produces: spec §10 "Focus layout" and "In-window picture-in-picture"; watching pins the stream; "Show/Hide participants"; fullscreen through `iced::window::set_mode`; Escape leaves fullscreen; PiP shows when the selected channel is not the call and a stream is watched, unless `disable_pip_popout`.

- [ ] Tests: `focus_area_max_height_rule`, `fullscreen_moves_members_to_bottom_row`, `stop_watching_button_only_when_focused`, `pip_shows_away_from_call_and_back_to_call_returns`, `pip_disabled_by_setting`; screenshots `stream_focus`, `stream_pip`.
- [ ] Commit `feat(ui): focused stream layout and picture-in-picture`.

### Task 25: Control bar screen share, connection panel button, stream settings menu, active-share menu

**Issue:** #172

**Files:**
- Create: `crates/fluxer-ui/src/screens/main/screenshare/{mod.rs,settings_menu.rs,active_menu.rs}`
- Modify: `screens/main/call/control_bar.rs`, `screens/main/voice_panel.rs`, `theme/icons.rs`
- Test: `crates/fluxer-ui/tests/screenshare_controls.rs`

**Interfaces:**
- Produces: spec §10 "Control bar", "Connection panel media button", "Stream settings menu" (full and compact live variants, premium badges, hidden when no premium), active-share menu ("Stop streaming", "Change stream", "Stream quality"); all bound to the Task 10/11 actions.

- [ ] Tests: `button_states_and_tooltips`, `disabled_without_permission_with_reason`, `caret_opens_menu`, `custom_mode_reveals_resolution_and_fps`, `premium_options_badged_or_hidden`, `active_menu_actions_emit`; screenshots `control_bar_sharing`, `stream_settings_menu`.
- [ ] Commit `feat(ui): screen share controls and stream settings menu`.

### Task 26: Source picker

**Issue:** #173

**Files:**
- Create: `crates/fluxer-ui/src/screens/main/screenshare/picker.rs`
- Modify: `screens/main/screenshare/mod.rs`, `screens/main/mod.rs` (modal layer)
- Test: `crates/fluxer-ui/tests/screenshare_picker.rs`

**Interfaces:**
- Produces: spec §10 "Source picker": tabs, 2-column 16:9 cards with `FrameBus[Source]` thumbnails, hover pill, click starts (`StartScreenShare` / `ChangeScreenShareSource` in switch mode), footer summary, gear → settings menu, previews notice with "Disable"; Wayland empty state with "Open system picker" (`StartScreenShare(SystemPicker)`); Escape closes.

- [ ] Tests: `tabs_split_screens_and_windows`, `card_click_starts_share`, `switch_mode_changes_source`, `wayland_shows_system_picker_state`, `footer_summary_text`; screenshots `picker_windows`, `picker_wayland`.
- [ ] Commit `feat(ui): screen share source picker`.

### Task 27: Stream context menu

**Issue:** #174

**Files:**
- Create: `crates/fluxer-ui/src/screens/main/stream_menu.rs`
- Modify: `screens/main/participant_menu.rs` (stream section), `screens/main/call/stream_tile.rs` (right-click)
- Test: `crates/fluxer-ui/tests/stream_menu.rs`

**Interfaces:**
- Produces: spec §10 "Stream context menu" on `widgets::context_menu` (no voice- or stream-specific code goes into the widget; #129); own vs others; "Mute" and "Stream volume" (0–200, 100 detent); "More options" for the own stream.

- [ ] Tests: `items_for_own_stream`, `items_for_watched_and_unwatched`, `volume_and_mute_emit`, `participant_menu_has_stream_section_when_streaming`; screenshot `stream_menu`.
- [ ] Commit `feat(ui): stream context menu`.

### Task 28: Settings — screen share quality and Advanced media controls

**Issue:** #175

**Files:**
- Create: `crates/fluxer-ui/src/screens/settings/voice_video/screenshare.rs`, `crates/fluxer-ui/src/screens/settings/advanced_media.rs`
- Modify: `screens/settings/{voice_video/mod.rs,advanced.rs,mod.rs}`, `docs/parity/settings.toml`
- Test: `crates/fluxer-ui/tests/settings_screenshare.rs`

**Interfaces:**
- Produces: spec §10 "Settings" (quality, frame rate, bitrate, instance-limit notes, "Open advanced media settings"; codec combobox with "Automatic ({codec})" and disabled unsupported entries, AV1/HEVC opt-ins, preview behaviour switches, encoder controls modal, "Disable stream previews"); parity entries of spec §11 set.

- [ ] Tests: `quality_options_follow_entitlement`, `codec_combobox_disables_unsupported_and_marks_opt_in`, `encoder_modal_round_trips_settings`, `preview_switches_bind`, `parity_check_passes`; screenshot `settings_screenshare`, `settings_advanced_media`.
- [ ] Commit `feat(ui): screen share settings`.

---

## Phase 5 — Parity, packaging, acceptance

### Task 29: Parity list and screenshot suite for screen share

**Issue:** #176

**Files:**
- Modify: `docs/parity/settings.toml`, `docs/parity/README.md`, `docs/parity/voice.md` (resolve `later (3)` rows), screenshot harness and references
- Create: `docs/parity/screenshare.md` (every item of spec §3.8/§10 → done / later (sub-project) / not planned + reason)

- [ ] Every screen-share setting and UI item has a status; `cargo xtask parity-check` passes; all Phase 4 screenshots run in one suite on Linux (Windows skips renderer tests per #93); commit `docs(parity): screen share`.

### Task 30: Packaging and CI for screen share

**Issue:** #177

**Files:**
- Modify: `xtask` (`package`), CI workflow, `deny.toml`, `packaging/linux/*`, release docs, `crates/fluxer-voice/README.md` (sizes)

- [ ] Release artifacts include what capture needs and start on a clean machine image (Linux declares `libpipewire-0.3-0` and the portal; `libva` optional; Windows: `fluxer --debug-info` runs in CI and exits 0, or record why the runner cannot). **#127**: measure the Windows target dir after a clean build (workflow step) and record it in `crates/fluxer-voice/README.md` next to the Linux figure; retune `MIN_FREE_GB`. Linux CI image gets `libva-dev` (Task 18) and libclang if `pipewire` bindgen needs it. Commit `build: package screen share dependencies`.

### Task 31: Acceptance

**Issue:** #178

**Files:**
- Create: `docs/acceptance/screenshare.md`
- Test: `apps/fluxer/tests/screenshare_acceptance.rs`

- [ ] End-to-end test on devserver + fakes: login → join → go live (fake capture) → op 4 sequence and publication → preview upload → a viewer joins (viewer count) → change quality live → stop; then watch the fake streamer → frames on the bus → stream volume → stop watching; permission revoked mid-share stops it; asserts on snapshots.
- [ ] `docs/acceptance/screenshare.md`: the live checklist for Charles (spec §2 items 1–7, 9 with exact steps and what to look for, incl. the Electron console lines for codec selection and `chrome://webrtc-internals`-equivalent checks in Electron's devtools), the open `question` and `follow-up` issues, and known gaps.
- [ ] Commit `test: screen share acceptance`.
