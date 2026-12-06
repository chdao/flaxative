# Fluxer Native Capture Card Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Flaxative user picks a capture card in the share picker's "Devices" list and streams it into a voice channel: the card's picture as the screen-share track at the stream quality (1080p60 from a 1080p60 feed), the card's audio input as the stream's stereo sound, unprocessed and never in the microphone track, on Linux and Windows. Closes #183.

**Architecture:** No new crate and no new capture back end. `fluxer-capture::camera` gains two pure pieces (`format::choose_for_stream`, `pair`). `fluxer-audio` gains a second, unprocessed capture stream (the "line input") and a monitor source. `fluxer-core` gains the device share context (`SourceChoice::Device`, the quality mapping, `EncodeParams::motion`, the audio-device setting, the same-device rules). `fluxer-voice` publishes a `motion` share from a non-screencast source. `apps/fluxer`'s `capture_rt` drives a second `CameraCapturer` for the share and `audio_rt` feeds the line input to `push_screen_audio`. `fluxer-ui` gains the Devices tab, the Wayland menu row and the "Audio device" submenu.

**Tech Stack:** as Camera. **No new dependency** is expected; on Windows `fluxer-capture` may add the `windows` feature `Win32_Devices_Properties` for `ContainerId` (Task 2 names it; `cargo deny` stays green). Any other new crate: the task stops and asks.

**Spec:** `docs/superpowers/specs/2026-11-20-fluxer-native-capture-card-design.md` (cited as *spec §n*; its inventory of the original as *row n*). It is an addendum to the Camera spec (*Cam §n*) and the Screen share spec (*SS §n*). **The original is `~/src/fluxer-soundboard` (branch `main`, ba98441b4)**, read-only; read it for exact values and strings.

## Global Constraints

- Everything in the Camera plan's Global Constraints (`2026-11-19-camera.md`) still applies: toolchain, crate rules of `CLAUDE.md`, attribution lines, no tokens, server data never panics the client, `fluxer-core` never sees pixels or samples, `fluxer-capture` depends on neither `fluxer-core`, `fluxer-audio` nor `livekit`, append-only registries (add `SourceKind`, `SourceChoice`, `CaptureCommand`, `CaptureEvent`, `Degradation`, `SourceId`, `VideoKey` to the list as used here), file ownership within a wave, gate commands run detached, `CARGO_BUILD_JOBS=4`.
- **No agent opens a camera, a capture card, a microphone, a sound card or a screen, and no agent runs the client.** Never run `camera_probe`, never set `FLUXER_CAMERA_TESTS` or `FLUXER_CAPTURE_TESTS`, never touch `/dev/video*` or `/dev/snd/*` from a shell, never start `fluxer` (the acceptance test runs the runtime in-process). Every `cargo test` outside `cargo xtask ci` runs with `FLUXER_CAMERA_FORBID=1`. Audio tests use `NullHost` only. What needs a real device is written, compiled, and handed to Charles as a command and an expected output.
- **No frame and no audio sample is written anywhere** (spec §8.4): not in a log, a file, a snapshot, a test artefact, `--record` or `--debug-info`. Logs carry device names, the chosen mode, counts and timings; ids only as `camera::id_hash`. Goldens show the test pattern. A reviewer greps the diff for `tracing::` and `std::fs` near frame and sample data.
- **The camera back ends are not modified** (`camera/v4l2.rs`, `camera/media_foundation*`): the plan needs nothing from them that they do not do. A task that finds it must change one stops and opens a `question` issue.
- Integration branch `capture-card` (cut from `origin/textchat`). Task branches `capture-card-N-<slug>`, worktrees `~/src/fluxer-native-wt/cc-N`, target dir `~/src/fluxer-native-target/<worktree basename>` (deleted when merged). PRs target `capture-card`; only Charles (or the orchestrator acting for him) merges.
- Issues: label `task`, milestone `Capture card`, title `Capture card N: <name>`; created by the orchestrator before a task starts. Commits `Refs #<issue>`, PR body `Closes #<issue>`. **#183** is closed by Task 9's PR only, after Charles's check.
- **At most three tasks are built at once** (the waves below). A wave starts when the previous one is merged and the gate is green on `capture-card`.
- **Strings are the original's** where it has them (rows 1, 7, 8); the new ones are listed in spec §12 Q6 and may be reworded by Charles until Task 6 merges. A task records the strings it copied in its PR.
- **Windows code cannot be run by agents**: it compiles and passes clippy on the Windows runner, `unsafe` carries `SAFETY:`, and the PR lists what Charles must check (Task 9 collects the lists).

## Review Focus

1. The card's sound reaches `push_screen_audio` and nothing else: never the capture chain, never the microphone track, and the microphone's state is unchanged by a device share starting or stopping (Tasks 3, 5; the runtime test's assertion on the microphone path).
2. Devices are open exactly while used: the video device by "Select" or a live share, the audio input by a live share with sound on; both closed on every ending (Tasks 1, 3, 5; `open_now == 0` and the line-input counter).
3. Listing and pairing open nothing (Tasks 2, 5): the fake's `opened` stays 0 through them.
4. The mode chosen for a stream favours the frame rate and never exceeds the box when a mode inside it reaches the rate (Task 2's tables; Task 5's `running_mode` assertions).
5. A device share is published as a non-screencast source under the `screen_share` track, and a screen or window share is exactly as before (Task 4's unchanged existing tests).
6. The same device is never opened as camera and stream at once, and the user reads the right sentence each way (Task 1).
7. No frame or sample bytes outside memory and the encoder (every task).

## Dependency graph and waves

```text
Task  ← depends on (direct)
1     ← —
2     ← —
3     ← —
4     ← 1
5     ← 1, 2, 3
6     ← 1, 2
7     ← 4, 5
8     ← 6
9     ← 7, 8
```

| Wave | Tasks | What lands |
|---|---|---|
| 1 | 1, 2, 3 | core: the device share context and ports; capture: stream mode rule and pairing; audio: the line input |
| 2 | 4, 5, 6 | the room's motion share; the runtime; the picker tab, menu row and audio submenu |
| 3 | 7, 8 | LiveKit interop and the devserver scenario; parity and READMEs |
| 4 | 9 | acceptance and the owner checklist |

**If a measurement goes against the plan** (the orchestrator asks Charles; meanwhile):
Task 4 finds a non-screencast `screen_share` track is not received or costs more than a
screencast one at 1080p60 → `motion` shares keep the screencast source and only the
degradation changes; the spec's §4.4 is corrected by the task. Task 2 cannot compile
`ContainerId` on the runner in its time box → Windows pairs by name only.

---

### Task 1: Core — the device share context, ports and rules

**Depends on:** — **Crate:** `fluxer-core`.

**Goal:** Everything the store decides about a device share, testable with plain asserts.

**Files:**
- Modify: `crates/fluxer-core/src/voice/port.rs`, `voice/settings.rs`, `voice/stream/{params.rs,golive.rs,state.rs,audio_prefs.rs,mod.rs}`, `voice/camera/own.rs` (the same-device rule only), `event.rs` (one action), README
- Create: `crates/fluxer-core/src/voice/stream/device.rs`
- Test: `crates/fluxer-core/tests/stream_device.rs`, additions to `stream_golive.rs`, `stream_params.rs`, the camera property test

**Produces (spec §3, §4.1, §4.4, §5, §6):**
- Appended: `SourceKind::Device`, `SourceChoice::Device(DeviceId)`, `UserAction::OpenDevicePicker { switch }`, `CaptureCommand::{PreviewDevice(Option<DeviceId>)}`, `CaptureEvent::{DeviceMode { width, height, fps }, DevicePairs(Vec<(DeviceId, String)>)}`, `Degradation::Balanced`, the audio port's line-input command and event (`OpenLineInput { device, monitor }`, `CloseLineInput`, `SetLineMonitor(bool)`; `LineInput{Started, Lost, Failed}`), `VoiceSettingChange::{DeviceAudioInput, DeviceAudioMonitor}`; `VideoSettings` gains `device_audio_input: Option<String>` (stored `screen_share_audio_device_id`; `None` = "Device audio only") and `device_audio_monitor: false`, stored value by value.
- **The one reshape:** `EncodeParams` gains `motion: bool`; this task fixes every constructor (false everywhere but a device share).
- `stream::params`: the `device` context (row 3: "Screen share" → "Gaming", "Source" → "1440p"; row 4: `motion` and `Balanced`), the bitrate at the device's delivered rate once `DeviceMode` arrived.
- `stream::device`: the Devices list from `voice.camera`'s devices (no "Default"), each with `in_use_as_camera`; the audio choice (`chosen input → paired input → none`) and its summary (row 8 strings as an enum the UI words); the no-picture flag from `Stalled` / `Resumed` for a device share.
- Go-live: a `Device` choice runs the same machine; the audio is the line input, not an `AudioRule` (`CaptureCommand::Start { audio: None }` plus `OpenLineInput` once live, `CloseLineInput` before the unpublish); `LineInput{Lost, Failed}` keep the share and raise the toast; `PreviewDevice(None)` whenever the picker closes or the tab changes.
- Same device: selecting a device that is the camera is refused before any command; `CameraAction::TurnOn` / `OpenPreview` with the streamed device fails with the new sentence and sends no `CameraCommand::Start`.

**Tests that prove it:** `device_context_maps_screenshare_to_gaming_and_source_to_1440p`, `device_share_is_motion_and_balanced_unless_text_or_detail`, `screen_and_window_shares_encode_exactly_as_before` (the existing tables untouched), `bitrate_follows_the_devices_rate`, `device_source_goes_live_through_same_machine`, `line_input_opens_only_while_live_with_sound_on`, `audio_choice_prefers_chosen_then_paired_then_none`, `stored_input_that_is_gone_falls_back_to_pairing`, `audio_failure_keeps_the_share`, `picker_close_releases_preview`, `device_in_use_as_camera_is_refused_both_ways`, `stall_sets_and_resume_clears_the_notice`, `switch_between_screen_and_device`, the property test "no reachable state has a device or line input open with no use".

**Must not:** import anything outside the crate rules; reorder or reshape any registry but `EncodeParams`; change what a screen or window share sends; let the core see a path or a property other than the ids it already holds.

- [ ] Failing tests → implement → green → commit `feat(core): capture devices as a stream source`.

### Task 2: Capture — the stream mode rule, pairing, card modes for the fake, the probe

**Depends on:** — **Crates:** `fluxer-capture`, plus one appended variant in `fluxer-video` (`VideoKey::DevicePreview`, a registration line that Tasks 5 and 6 both need, landed here so that they can run in the same wave).

**Goal:** The two pure decisions the runtime needs, and the fake and the probe able to stand for a capture card.

**Files:**
- Modify: `crates/fluxer-capture/src/camera/{format.rs,fake.rs,mod.rs}`, `examples/camera_probe.rs`, `Cargo.toml` (Windows feature only if `ContainerId` needs it), README; `crates/fluxer-video/src/bus.rs` (`VideoKey::DevicePreview` appended, with its place in the key's exhaustive tests)
- Create: `crates/fluxer-capture/src/camera/pair.rs`
- Test: unit tests in `format.rs` and `pair.rs`; `crates/fluxer-capture/tests/camera_stream_modes.rs`

**Produces (spec §4.2, §5.1):**
- `format::choose_for_stream(modes, max_width, max_height, fps) -> Option<StreamMode>` where `StreamMode { mode, target: CameraTarget }`: the rule of spec §4.2, and the `CameraTarget` to hand `CameraCapturer::start` (equal to the mode when it fits the box, the box otherwise).
- `fake::capture_card_modes()` (and two or three named variants: MJPEG-only 1080p60, USB 3 with NV12 1080p60 and MJPEG 4K30/4K60, 1080p30-only) for tests of later tasks.
- `pair::paired_input(video: &CameraDevice, inputs: &[(id, name)]) -> Option<String>`: Linux — the udev string rule on ids, then the sysfs rule over a root path (reads directory entries and links, opens nothing under `dev/`); Windows — `ContainerId` behind a small trait with an in-memory implementation for tests, then the name rule; elsewhere `None`.
- `camera_probe pair`: prints, per video device, its name and the name of the paired audio input or "none" (it takes the input list from a `--inputs` file of `id<TAB>name` lines or, without one, prints the video half of the key so Charles can compare by eye); opens nothing; refuses under `FLUXER_CAMERA_FORBID=1` only for `capture`.

**Tests that prove it:** tables `choose_for_stream_*` for every row of spec §4.2 and every fake mode list at boxes 720p30, 1080p60, 1440p60; property `target_equal_to_chosen_mode_is_chosen_by_choose` (proptest over mode lists: `format::choose(modes, stream.target, PREFER_UNCOMPRESSED)` returns a mode of the same size and a rate that reaches it); `rate_wins_over_size`; `never_larger_than_box_when_a_fitting_mode_reaches_the_rate`; `pair_by_udev_string` (with and without a serial, two identical cards → first), `pair_by_sysfs_parent` on a temp tree, `pair_none_for_a_pci_card`, `pair_by_name_on_windows_ids`, `listing_and_pairing_open_nothing` (the fake's `opened == 0`).

**Must not:** modify `v4l2.rs` or `media_foundation*`; change `format::choose` (the camera's rule stays); read anything under `/dev`; depend on `fluxer-audio`.

- [ ] Failing tests → implement → green → commit `feat(capture): stream mode selection and audio pairing for capture devices`.

### Task 3: Audio — the line input and its monitor

**Depends on:** — **Crate:** `fluxer-audio`.

**Goal:** A second capture stream that delivers an input device as raw 48 kHz stereo 10 ms frames, optionally heard locally.

**Files:**
- Modify: `crates/fluxer-audio/src/{engine.rs,mixer.rs,lib.rs}`, README
- Create: `crates/fluxer-audio/src/line_input.rs`
- Test: `crates/fluxer-audio/tests/line_input.rs`

**Produces (spec §5.2–§5.4):**
- `AudioEngine::open_line_input(device: Option<&str>, monitor: bool) -> Result<Receiver<Frame>, …>`, `close_line_input()`, `set_line_monitor(bool)`; `EngineEvent::LineInput{Started { name }, Lost, Failed(String)}` (appended).
- The stream is opened through `AudioHost::open_input`, cut by `Capture::new(format, /* stereo */ true)`, and **bypasses `CaptureChain`** entirely; a constant `LINE_DELAY_MS = 0` delay line sits before the hand-out (spec §5.3).
- `SourceId::LineMonitor` (appended); `output_route` gives it `OutputRoute::Sound` (the match is exhaustive: this is the line that decides it); present in the mix only while `monitor` is on.
- Loss: the stream is closed, `Lost` is reported, nothing is reopened by itself (the store decides).

**Tests that prove it (all on `NullHost`):** `line_input_delivers_stereo_48k_10ms_frames`, `mono_device_is_doubled`, `other_rates_are_resampled`, `quiet_tone_below_the_gate_arrives_unchanged` (no chain), `microphone_capture_is_unaffected_by_line_input` (both open, the microphone's frames and chain state identical with and without), `monitor_plays_on_the_sounds_output_device_when_set`, `monitor_off_plays_nothing`, `output_route_of_line_monitor_is_sound`, `device_loss_reports_lost_and_closes`, `close_releases_the_stream`.

**Must not:** route line frames through any processor, gain or level meter of the microphone; allocate, lock or log in a device callback; write a sample anywhere.

- [ ] Failing tests → implement → green → commit `feat(audio): an unprocessed line input for stream sound`.

### Task 4: Voice — a motion share

**Depends on:** 1. **Crate:** `fluxer-voice`.

**Goal:** A share whose `EncodeParams::motion` is true is published from a non-screencast source with the balanced preference; everything else about a share is unchanged.

**Files:**
- Modify: `crates/fluxer-voice/src/{rtc.rs,room.rs,fake.rs}`, README
- Test: `crates/fluxer-voice/tests/livekit_interop.rs` (new cases; `cargo xtask ci` runs exactly this file and `apps/fluxer/tests/voice_livekit.rs` against the local server, `xtask/src/main.rs:462`, so cases added elsewhere would not run in CI), unit tests in `rtc.rs`
- Docs: a section "Motion shares" appended to `docs/superpowers/research/2026-11-19-camera-spikes.md` with the measurements

**Produces (spec §4.4):** `NativeVideoSource::new(resolution, !params.motion)` on the software path (publish and republish); `Degradation::Balanced` → the SDK's balanced preference if `third_party/livekit` has one (read it first), else `MaintainFramerate`; the pre-encoded Windows path untouched; `FakeRoom` records `motion`. Measured and written down: per codec the build encodes, a 1080p60 pattern published as a motion share — received rate, the sender's quality limitation, encoder thread cost — against the same as a screencast share.

**Tests that prove it:** `motion_share_uses_a_non_screencast_source`, `screen_share_options_unchanged_without_motion` (the existing option tests untouched), `balanced_maps_as_documented`; behind `FLUXER_LIVEKIT_TESTS=1`: `motion_share_is_received_as_screen_share_track_per_codec` (track source `ScreenShare`, stream name `screen_share`, frames decodable, rate within 10 % of 60 on the runner or the measured ceiling recorded), `motion_share_beside_camera`.

**Must not:** touch the camera's publication, the encoder self-test or the GPU order; change any option of a non-motion share.

- [ ] Read the SDK → failing tests → implement → measure → green → commit `feat(voice): motion shares for capture devices`.

### Task 5: Runtime — the device share and its sound

**Depends on:** 1, 2, 3. **Crate:** `apps/fluxer` (one crate; it is where the three meet).

**Goal:** `SourceChoice::Device` is captured by a second `CameraCapturer` and published through the share's existing sinks; the line input feeds the share's audio track.

**Files:**
- Modify: `apps/fluxer/src/{capture_rt.rs,audio_rt.rs,runtime.rs,config.rs,debug_info.rs}`, README
- Test: `apps/fluxer/tests/device_share_runtime.rs`

**Produces (spec §3, §4.2, §5, §6, §8):**
- `CaptureBackend` gains `device: Box<dyn CameraCapturer>` (system: a second `camera::default_camera()`; fake: a `FakeCamera` on the **same** `FakeCameraControl` as the camera's, so `Busy` between the two is real in tests).
- Start with a device: `modes` → `format::choose_for_stream` with the store's `CaptureTarget` → `start` with the returned target; `CameraOutput::Started` → `CaptureEvent::Started` and `DeviceMode`; frames through the existing `FrameGate` to `FrameBus[LocalCapture]` and `VoiceHandle::push_video`; `Stalled` / `Resumed` passed on; `Ended(DeviceLost)` → `CaptureEvent::Ended` as a closed source; failures mapped with the camera's table.
- `PreviewDevice(Some(id))`: the same open at the current target, frames to `VideoKey::DevicePreview` (Task 2) only; `PreviewDevice(None)`, a start and shutdown close it first. Going live reuses the open capture when the mode is the same.
- Line input: the engine's receiver is drained on the audio runtime's existing thread into `VoiceHandle::push_screen_audio`; `EngineEvent::LineInput*` → the store.
- Pairing: when the camera list or the input list changes, `pair::paired_input` per video device → `CaptureEvent::DevicePairs`.
- `--debug-info`: the share's device back end and "line input: open (name) / closed"; names only.

**Tests that prove it (fake camera with card modes, `NullHost`, `FakeRoom`):** `default_quality_picks_1080p60_from_a_1080p60_and_4k30_card` (`running_mode`), `quality_720p30_picks_a_720p_mode`, `thirty_only_card_reports_its_rate`, `frames_reach_bus_and_room_only_while_live`, `preview_goes_to_its_own_key_and_never_to_the_room`, `picker_close_and_stop_leave_open_now_zero`, `sound_reaches_push_screen_audio_in_stereo`, `no_line_frame_reaches_the_microphone_path` (the room's microphone frames are bit-identical with and without the share), `audio_input_loss_keeps_video_running`, `device_loss_ends_share_and_closes_line_input`, `same_device_as_camera_is_busy_not_opened_twice`, `pairs_are_reported_on_list_changes_and_open_nothing`, `no_frame_or_sample_bytes_in_log_or_recording`, `shutdown_releases_both`.

**Must not:** let the stream-audio capturer (`StreamAudioCapturer`) run for a device share; hold the capture worker while a device opens (it has its own thread already — keep it so); log an id other than hashed; start anything real under `FLUXER_CAMERA_FORBID=1`.

- [ ] Failing tests → implement → green → commit `feat(app): capture devices through the share runtime`.

### Task 6: UI — the Devices tab, the Wayland row, the audio submenu

**Depends on:** 1, 2 (`VideoKey::DevicePreview`). **Crate:** `fluxer-ui`.

**Goal:** What the user sees and clicks, cloned from the original where it exists.

**Files:**
- Modify: `crates/fluxer-ui/src/screens/main/screenshare/{picker.rs,mod.rs,settings_menu.rs,active_menu.rs}`, the own stream tile's notice in `screens/main/call/` (one file), `crates/fluxer-ui/tests/screenshots.rs` (registration), README
- Test: `crates/fluxer-ui/tests/screenshare_picker.rs`, goldens `picker_devices`, `picker_devices_selected`, `picker_devices_empty`, `picker_devices_in_use_as_camera`, `picker_devices_no_picture`, `picker_devices_only_modal` (Wayland), `stream_menu_audio_device`, `stream_tile_no_picture`

**Produces (spec §3, §5, §6; rows 1, 7, 8):** `Tab::Devices` and `ShareContext::Device`; cards by name with "Select", the selected card drawing `VideoKey::DevicePreview`, the footer's "Stream" and the summary (quality as the device context resolves it, the real rate once known, the sound summary); the standing HDCP hint line; the disabled "In use as your camera" card; the no-picture notice in the preview and on the own tile; on a desktop without the in-app picker, the rows "Share a capture device…" in both share menus opening the modal with the Devices content only; in the stream settings menu for the device context: "Capture device audio", submenu "Audio device" ("Device audio only" with its subtext, the inputs by name, then "Listen to this device" with its subtext). Side-by-side screenshots with the original attached to the PR.

**Tests that prove it:** model tests `devices_tab_lists_cameras_without_default`, `select_emits_preview_then_stream_emits_start`, `leaving_the_tab_emits_preview_none`, `device_in_use_card_is_disabled`, `wayland_rows_open_devices_only_modal`, `audio_device_submenu_emits_setting_changes`, `summary_strings_per_audio_state`; the goldens above.

**Must not:** add an I/O path to `fluxer-ui` (frames come from the `FrameBus` in `widgets::video` only); hand-pick colours; invent strings beyond spec §12 Q6.

- [ ] Failing tests → implement → goldens → green → commit `feat(ui): the Devices tab and capture device audio`.

### Task 7: Interop and the devserver scenario

> **Added by the orchestrator, 2026-11-20 (found in Task 6's review).** On a desktop with no
> in-app picker (Wayland: the owner's), the menu row "Share a capture device…" only appears once
> `capture_sources` has reported `in_app_picker = false`, and today that report only arrives at
> the first share attempt of a session, so the row is missing until then. This task also makes
> `apps/fluxer` report the capture capabilities once at startup (no portal dialog, no device
> opened: the capability is known from the platform back end alone), with a runtime test that a
> fresh session on a no-in-app-picker back end offers the row before any share attempt, and that
> the in-app-picker back ends are unchanged.

**Depends on:** 4, 5. **Crates:** `apps/fluxer` (tests), `fluxer-devserver` (scenario) — two crates, serialised here because the scenario exists only to feed these tests.

**Goal:** Proof that the whole path arrives at another client: picture as a stream, sound in stereo.

**Files:**
- Create: `fixtures/scenarios/capture-card.toml`
- Modify: `apps/fluxer/tests/voice_livekit.rs` (new cases there, because `cargo xtask ci` runs that file against the local server and no other of this crate; no `xtask` change), `crates/fluxer-devserver/src/voice.rs` (scenario registration), `apps/fluxer/src/config.rs` only if `--devserver` needs the card modes on the fake

**Produces:** behind `FLUXER_LIVEKIT_TESTS=1` (as CI's Linux job sets) on the local `livekit-server --dev`: session A runs the real runtime with `FakeCamera` (USB 3 card modes) and `NullHost` playing 440 Hz on the left and 880 Hz on the right into the line input; session B subscribes. The devserver scenario `capture-card`: two video devices ("USB Video", "Integrated Camera"), two inputs (the card's, a microphone), a watcher.

**Tests that prove it:** `capture_device_share_arrives_with_stereo_sound` (B receives a `ScreenShare` video track of the chosen size with a non-zero rate, and a `ScreenShareAudio` track whose left channel carries 440 Hz and right 880 Hz, by a Goertzel check on each channel; A's microphone track carries neither tone), `motion_flag_reaches_the_room`, `stopping_unpublishes_both_and_releases_devices`.

**Must not:** need a sound card, a camera or PipeWire; contact the live server; write received audio or frames to a file.

- [ ] Failing tests → implement → green locally with the test server → commit `test: capture device share interop`.

### Task 8: Parity and READMEs

**Depends on:** 6. **Files:** `docs/parity/{screenshare.md,camera.md,settings.toml,README.md}`, crate READMEs touched by Tasks 1–6 if a task left one behind.

**Goal:** The parity lists say what was built.

**Produces:** `screenshare.md` "Devices tab (capture cards)" → done, with new rows for rows 2–8 of the spec's inventory (done / not planned with the deviation: D3, D4, D8); `camera.md` row 51 → done and its D13 note; `settings.toml`: hand-kept entries for "Capture device audio" (`shareDeviceAudio`), "Audio device" (`screenShareAudioDeviceId`), "Listen to this device" (native only), `screenShareDeviceAudioUsesMicrophone` → `dropped` with D4's reason; the platform matrix of spec §7 with, per cell, tested by CI / checked by hand / not checked.

**Tests that prove it:** `cargo xtask parity-check` green.

**Must not:** mark anything "checked by hand" that Charles has not checked.

- [ ] Edit → `cargo xtask parity-check` → commit `docs: parity for capture devices`.

### Task 9: Acceptance and the owner checklist

> **Added by the orchestrator, 2026-11-20 (left over from Tasks 7 and 8).** Also in this task:
> add the new goldens (`picker_devices*`, `stream_menu_audio_device`, `stream_tile_no_picture`)
> to `SCREENSHARE_SCREENS` in `crates/fluxer-ui/tests/screenshot_suite.rs`; set parity row D7 in
> `docs/parity/screenshare.md` from Partial to its real state now that Task 7 is merged. The
> owner checklist must name the exact probe commands (`camera_probe list | pair | modes <n>`,
> and the Windows probe) and say what output to paste into #183.

**Depends on:** 7, 8. **Closes:** #183 (the PR stays open until Charles has run the checklist). **Crate:** `apps/fluxer` (test) and docs.

**Goal:** One in-process end-to-end run, and the list of what only Charles's card can prove.

**Files:**
- Create: `apps/fluxer/tests/capture_card_acceptance.rs`, `docs/acceptance/capture-card.md`

**Produces:**
- `capture_card_session_end_to_end`: the whole client against the in-process devserver playing `capture-card.toml`, with the fake camera, `FakeRoom`, `NullHost`, a `FakeTray`: open the device list, select (preview), stream, sound summary "Device audio (…)", change the audio device, monitoring on and off, stall and resume, switch to a screen and back, turn the camera on with another device, the same-device refusals, unplug the audio input, unplug the card, quit; at the end `open_now == 0`, the line input closed, and no frame or sample bytes in the log or the recording. Skips without `FLUXER_CAMERA_FORBID=1`, as the camera's.
- `docs/acceptance/capture-card.md`, in the shape of `docs/acceptance/camera.md`: what was tested and how; the collected "Charles must check" lists of Tasks 2–7; the known gaps; and **the owner checklist**, one section for Linux and one for Windows:
  1. Prerequisites: the card on a USB 3 port; the console's **HDCP off** (PS5: Settings → System → HDMI → Enable HDCP, off); your account has the higher stream quality (else expect 720p30).
  2. `camera_probe list` shows the card by name and nothing lights up; `camera_probe modes <n>` (paste the output); `camera_probe pair` names the card's audio input.
  3. The Devices list (Wayland: "Share a capture device…") shows the card; "Select" shows the picture; the footer says "Device audio (name)".
  4. "Stream" with the default quality: the log's chosen mode is 1080p at 60; a watcher sees smooth motion; CPU use of the client noted (decode thread, encoder).
  5. Sound: a watcher hears the game in stereo (a left/right test in a game or the console's audio settings), not thin or gated in quiet scenes; with your microphone muted the game is still heard; with "Capture device audio" off it is silent; your microphone track alone carries no game sound (watcher mutes the stream, hears only you).
  6. **Sync:** a watcher (or a second client of yours) checks a sharp sound against its picture — a menu click, a clap in front of a camera fed through the card; note the direction if it is off.
  7. Monitoring: "Listen to this device" on → you hear the game on the "Sounds and streams output device"; off → silence; with speakers and the microphone open, note the echo the subtext warns about.
  8. HDCP on: black picture or the "No picture from this device" notice; off again: the picture returns without restarting the stream.
  9. Console off / HDMI out while live: the notice; back on: the stream resumes.
  10. Unplug the card's USB while live: the stream ends with the source-closed message; nothing stays open (the card's light, `--debug-info`).
  11. Your webcam on as the camera while the card streams; the card selected as the camera while it streams → the refusal sentence; the webcam in the Devices list while it is your camera → disabled.
  12. An Electron, a web and an Android watcher see and hear the stream; their stream volume slider works.
  13. Everything above on Windows (the encoder path used, from the stream statistics, noted).

**Tests that prove it:** the acceptance test in `cargo xtask ci`; the checklist is Charles's.

**Must not:** tick a box of the checklist; close #183 before Charles has run it; run the client or the probe.

- [ ] Failing test → green → write the checklist → commit `test: capture card acceptance; docs: owner checklist`.
