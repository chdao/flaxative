# Voice Messages Implementation Plan (sub-project 15)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Amended 2026-12-05 (Charles): no mic button on desktop, as in the original.** Task 10 was
> built and then removed before the branch merged: `composer/voice_button.rs`,
> `widgets/key_focus.rs`, the window pointer routing in `app.rs`, `LockSimpleOpen`, the
> recorder's button-only actions (`Press`, `Drag`, `Release`, `Cancel`, `KeyToggle`, `Trash`;
> `SendNow` became the modal's `Send`), `Origin`, `Tooltip`, `Held`, the lock thresholds, the
> `voice_button` selector and the 24-bar meter. Voice messages are recorded only in the modal
> (plus menu, Ctrl+Alt+V). The text below is the plan as executed; spec §5.1 and §15 Q1 have
> the decision.

**Goal:** From the composer of a text channel or DM where the user may send and attach files, the user records their voice and sends it as a voice message (AAC-LC `.m4a`, flag `VOICE_MESSAGE`, `duration` and `waveform` computed as the original computes them), through the original desktop modal (plus menu "Send voice message", Ctrl+Alt+V). While a recording runs in a call, the call is muted and the user's own mute state comes back afterwards. Voice messages are played with 32 waveform bars (#635). Charles, 2026-12-04: parity with the web app, AAC in `.m4a`, recording allowed in a call, the call muted while recording (spec §0, Q5).

**Architecture:**
- `fluxer-audio`: pure `voice_note::{waveform, meter, spool}` and a second capture consumer on the engine, `start_recording`/`stop_recording`, with its own `CaptureChain` and no gate.
- `fluxer-media-playback`: `encode::encode_voice`, PCM to AAC-LC 48 kHz mono 96 kbit/s in the `mp4` muxer with `+faststart` (the `ipod` muxer once FFmpeg r3 ships, Task 14).
- `fluxer-core`: `chat::voice_note`, a state machine with no I/O and no clock (time is sample counts in the runtime's events); `send_voice_message` builds the `UploadJobSpec`; an `UploadJob` knows it carries a voice note (retry keeps it, cancel and dismissal delete the file); `MachineVoice::recording_hold`, a mute on top of the user's switches.
- `apps/fluxer`: `voice_note_rt`, which turns the tap into a spool file and meters, encodes on the blocking pool, plays the preview, deletes files only inside `voice-messages/` and sweeps that folder at start-up.
- `fluxer-ui`: the plus menu item, the keybind, the "Voice message" modal on a trim waveform widget shared with the soundboard trimmer, the "Muted while recording" line, and the 32-bar player.
- `fluxer-proto` and `fluxer-devserver`: the `1200` default, `.m4a`/`.aac` types, `duration`/`waveform` echoed, the server's voice-message rules.

**Tech Stack:** Rust 1.98.1, iced 0.14, tokio, rsmpeg 0.18 over the bundled LGPL FFmpeg 8.0.3, symphonia (tests), axum devserver, as before. **No new external dependency.** New dev-dependencies, all already in the workspace: `proptest` and `tempfile` in `fluxer-audio` (Task 1); `fluxer-audio` (path) and `tempfile` in `fluxer-media-playback` (Task 3). A task that finds it needs anything else stops and asks.

**Spec:** `docs/superpowers/specs/2026-12-04-fluxer-native-voice-messages-design.md` (cited as *spec §n*; approved by Charles on 2026-12-04; its settled questions as *Q1–Q5*). The original web client is `~/src/fluxer-soundboard/fluxer_app` at `ba98441b4`, read only (*original*, paths under `src/features/`). The agent contract is `CLAUDE.md`.

## Global Constraints

- **Tracking issue: #1238.** Every commit carries `Refs #1238` and its task issue. Task issues: label `task`, milestone of sub-project 15, title `Voice messages <N>: <name>`, body linking #1238 and this plan. PR titles `Voice messages <N>: <name> (#<issue>)`, body `Closes #<issue>` and `Refs #1238`. Commit trailer: `Co-Authored-By: Claude <the implementing model> <noreply@anthropic.com>`.
- Everything in the earlier plans' Global Constraints still applies:
  - The crate rules of `CLAUDE.md`: `fluxer-core` has no I/O, no clock and no randomness (time arrives as sample counts in `CoreEvent::VoiceNote`; the hint and error tooltips are hidden by `Effect::Schedule`). `fluxer-ui` gains **no** I/O path: recording, encoding, preview and file deletion are effects the runtime carries out.
  - **Server data never panics the client.** A `waveform` that is not base64, is empty or is huge draws flat bars, never a panic.
  - Nothing on Charles's desktop: every `cargo` command outside `cargo xtask ci` runs under `dbus-run-session` with `FLUXER_GAMES_FORBID=1 FLUXER_OVERLAY_FORBID=1 FLUXER_CAMERA_FORBID=1 FLUXER_KWIN_FORBID=1 FLUXER_NO_DESKTOP_NOTIFICATIONS=1`. Never contact `fluxer.forked.io` from a test.
- **No real microphone, ever** (spec §8). Every test uses `fluxer_audio::NullHost` (`feed_input`, `set_tone`, `advance`, `unplug_input`), the devserver or fixtures. The runtime tests run with `--audio-null` semantics (`VoiceBackend::new(room, Arc::new(host))`, as `apps/fluxer/tests/audio_attachment.rs`).
- **Values, verbatim from the original (spec §3.1, §3.3, §3.4):** hold tooltip 2000 ms; minimum send 500 ms (modal minimum selection 0.5 s); recorder tick 120 ms; 24 live bars, refreshed every 70 ms; lock drag 52 px up, at most 96 px sideways; modal: at most 600 live bars sampled every 60 ms over 1024 samples, amplitude `min(1, rms × 2.5)`, 600 review peaks; limit key `max_voice_message_duration`, fallback 1200 s; `VOICE_MESSAGE = 1 << 13` (8192); player 32 bars, rates `[0.75, 1, 1.5, 2]`.
- **The file (spec §5.5):** AAC-LC, 48 kHz, mono, 96 kbit/s CBR, `movflags=+faststart`; muxer `mp4` until Task 14, then `ipod`; name `voice-message-<unix ms>.m4a`; content type `audio/mp4`; title = file name; stereo input averaged to mono.
- **Strings, word for word** (each a `pub const` beside its widget, its doc comment naming the original's file:line, as `composer/mod.rs:88-89`): "Hold to record. Drag up to lock, or release to send."; "Unable to start recording. Allow microphone access."; "Recording failed. Try again."; "Unable to send voice message. Try again."; "Discard voice message"; "Send voice message"; "Voice message"; "Recording"; "Speak now. Press Stop when you are done — you can trim afterwards."; "Stop"; "Cancel"; "Send"; "Play"; "Pause"; "Re-record"; "Drag the handles to trim, then press Send."; "Selection: {n.nn}s"; "{start}s → {end}s" (two decimals); "Selection must be at least {seconds}s."; "Selection start"; "Selection end"; "Microphone access was denied. Enable it in your system settings and try again."; "Start recording"; "Something went wrong"; "You can't send messages in this channel." (the existing `composer::CANNOT_SEND`); "You can't upload files in this channel."; "Ctrl+Alt+V"; "Slowmode is active (m:ss)" (the existing `status_rail` text); "Muted while recording".
- **Privacy (spec §8):** no audio, file name, path, spool id, channel name or message content in a log, a `Debug` output or `--record` output; logs carry durations, sizes and error kinds only. `Debug` of every new type hides paths as `FileSource::Path` does (`chat/port.rs:62-70`). Spool files are mode 0600 on Unix, named by a random id under `<cache_dir>/voice-messages/`.
- **Goldens are never rendered on the host.** A UI task writes its scenes (code in `crates/fluxer-ui/tests/screenshots.rs`, the `VOICE_MESSAGE_SCREENS` const and its `voice_message_screens_are_in_the_suite_and_described` test in `screenshot_suite.rs`, a row each in `docs/screenshots/README.md`) and lists the new scene names in its report and PR. It does **not** run `UPDATE_GOLDEN=1`. The main session draws the PNGs in the `fluxer-native-shots:u2204` container on lavapipe (`WGPU_BACKEND=vulkan VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.x86_64.json`, `--user "$(id -u):$(id -g)" -e HOME=/tmp`) and commits them on the task branch before review. **No existing golden changes**: `git diff --name-only origin/feat-voice-messages -- fixtures/golden` lists added files only. Because comparison tolerates 0.5 % of pixels, every small element has a behaviour test beside its scene (named in each task).
- **The gate, per task:** `cargo xtask ci` green locally (the host has no lavapipe, so the screenshot step stays off there), then the PR's CI green on **both** runners: the Linux job (with screenshots, once the main session has drawn them) and the **Windows job's clippy** (`-D warnings`). Windows clippy cannot be run locally (`ring` needs the MSVC SDK headers): read `cfg(not(windows))` imports and Linux-only test helpers with that in mind. Tests that link FFmpeg need `eval "$(cargo xtask ffmpeg env)"` first.
- **Resource rules for agents (2026-11-24 incident):** at most **4 compiling agents across all workflows**, each with `CARGO_BUILD_JOBS=6 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0`. Check `free -g` (≥ 20 GB available) and `df -h /home` (≥ 300 GB free) before a wave. One target dir per worktree, `~/src/fluxer-native-target/vm-<N>`, deleted at merge. No binaries, audio or large logs in `/tmp` or the scratchpad.
- **Repository and branching:** the orchestrator cuts **`feat-voice-messages`** from `origin/settings` and pushes it before Task 1. Task branches `vm-<N>-<slug>` from `origin/feat-voice-messages`; worktrees `~/src/fluxer-native-wt/vm-<N>`; PRs target `feat-voice-messages`. Task PRs merge under the fluxer-native merge authority (reviewed, green, labelled); the task branch and worktree are deleted at merge. **Merging `feat-voice-messages` into `settings` is Charles's.** Never `git stash`; never merge your own branch.
- **CHANGELOG:** Tasks 10, 11, 12 and 13 each add one line under `## Unreleased` (10 and 11 under `### Highlights`), as `CHANGELOG.md` says. Other tasks add none.
- **Registries are append-only; registration files take short additions and conflicts keep both sides:** `Effect`, `CoreEvent`, `UserAction`, `AudioCommand`, `keybinds::Command`, `IconName`; `lib.rs`/`mod.rs`, READMEs, `crates/fluxer-core/src/{app.rs,event.rs,effect.rs,machine/scope.rs}`, `apps/fluxer/src/account_link.rs` (`effect_name`), `crates/fluxer-ui/tests/{screenshots.rs,screenshot_suite.rs}`, `docs/parity/*`.

## Decisions made in the plan

1. **The tap takes `ChainConfig`.** `AudioEngine::start_recording(ChainConfig)`; the engine forces `gate: None`. Core's `VoiceNoteCommand::Open` carries the call's `CaptureConfig` (`voice/port.rs:542`) as the spec's `RecordingConfig`, and the runtime converts it the way `audio_rt.rs` converts `StartCapture`.
2. **The encoder reads through a closure, not a spool type**, so `fluxer-media-playback` does not depend on `fluxer-audio`: `encode_voice(read: &mut dyn FnMut(&mut [i16]) -> io::Result<usize>, out: &Path)`. FFmpeg has no protocol compiled in (`lib.rs:4`), so it muxes into an in-memory, seekable, readable AVIO buffer (`+faststart` reads back what it wrote; the test support's `Sink` in `tests/support/clips.rs:91` is the pattern) and then writes the bytes to `out` (mode 0600, fsynced). 20 minutes is about 14.4 MB.
3. **One recorder per machine, state per account.** The recorder's state lives in the account's `Chat` (`app.chat.voice_note`), next to the composer it serves. The machine knows two things, written through the existing machine-write path (`MachineRequest::Write`, as `mic_test`): `MachineVoice::recording_hold: bool` (a tap is open) and `MachineVoice::voice_note_busy: bool` (some account's recorder is not `Idle`). `voice_message_allowed` reads `voice_note_busy`.
4. **The hold rides `hold_muted()`.** `MachineVoice::hold_muted()` (`voice/transmit.rs:167`) becomes `self.ptt_muted() || self.ptm_held() || self.recording_hold`. `effective_mute` and `announced_self_mute` (`transmit.rs:172`) already read it, so the track sends nothing, op 4 says `self_mute: true`, push-to-talk cannot open it, and `machine.local` is never written. A call that starts meanwhile announces from the same function. "No call → no voice state sent" holds because nothing sends op 4 outside a call. A change of `recording_hold` brings the call in line the way a push-to-talk change does: the owner account's connection re-announces (`connection.rs:507`) and sets the track.
5. **Event identity.** Every `VoiceNoteCommand` and `VoiceNoteEvent` carries a `NoteId(u64)` that the recorder counts up. An event of another session is ignored, so a late `Meter` after Re-record or Cancel never touches the new recording.
6. **The waveform fixtures use integer generators.** `tools/voice-note/waveform-fixtures.mjs` and the Rust test build the same `i16` input from a description (`silence`, `square { period, amp }`, `ramp`, `lcg { seed }`) and convert it the way an `AudioBuffer` holds it, `Math.fround(s / 32768)`. Float sine generators would differ in the last bit between JS and Rust.
7. **A failed job's leak is fixed for all jobs.** `UserAction::DeleteMessage` on a failed pending message (`messages.rs:288-293`) today forgets the record but leaves `Uploads::jobs` holding the job. Task 5 removes the job there too (and emits `DeleteFile` for a voice job). A non-voice job's files are not ours to delete.
8. **The trim waveform moves to `widgets/trim_waveform.rs`** with a `TrimWaveform` model (`bars`, `start`, `end`, `playhead: Option<f32>`, `bar_count`) and the messages `Pointer(f32)`, `Press`, `Release`. The soundboard trimmer passes `playhead: None` and its goldens stay byte-identical.
9. **New icon:** `LockSimpleOpen => "lock-simple-open-fill"`, Phosphor's SVG vendored into `crates/fluxer-ui/assets/icons/` under the existing `LICENSE-PHOSPHOR.txt` (Task 9). Everything else exists (`Microphone`, `MicrophoneSlash`, `LockSimple`, `CaretUp`, `Trash`, `PaperPlaneRight`, `Stop`, `Play`, `Pause`).

---

## Review Focus

1. **The call hears the message, or stays muted after it.** A recording in a call must silence the call from `Open` until the last exit, and every exit must give back exactly `machine.local`: send, discard, trash, Cancel, ×, Escape, `OpenFailed`, Stop, `Held`, logout, the call ending, an account switch, a crash. Pinned by `hold_on_and_off_on_every_transition` and the property test `wire_self_mute_returns_to_local` (Task 7), and `call_gets_no_audio_while_recording` (Task 8).
2. **A recording or its `.m4a` stays on disk** after any exit, including those the spec does not list as rows: Re-record twice, the app killed during the encode, a failed job whose account logs out, two failures in a row. And the reverse: a delete outside `voice-messages/`. Pinned by `spool_discarded_on_every_exit` (Task 6), `every_exit_leaves_the_folder_empty` and `delete_file_refuses_outside_the_folder` (Task 8).
3. **The server or the web app refuses or misplays the message**: `content_type` not `audio/mp4` on one of the two upload paths, `upload_filename` without `.m4a`, `duration` of 0 for a 0.4 s selection, a waveform of the wrong length, a brand the web app's `<audio>` rejects. Pinned by `send_voice_message_builds_the_exact_request` (Task 5), `voice_rules_match_the_server` (Task 4), `request_fixture_matches_the_original_shape` (Task 4) and `both_upload_paths_send_audio_mp4` (Task 8).
4. **The tap disturbs the real-time path.** A slow spool writer, a full disk, or a receiver dropped mid-recording must neither delay the call's frames nor stop the engine. Pinned by `a_dropped_tap_receiver_stops_only_the_tap` and `call_frames_flow_while_the_tap_is_not_drained` (Task 2), and `a_spool_write_error_ends_the_recording_cleanly` (Task 8).
5. **Late or crossed events.** A `Meter`, `Stopped` or `Encoded` of a cancelled or re-recorded session, a Press while the modal records, Ctrl+Alt+V while the button records, a second account starting a recording: the recorder must stay single and the newest session must not be touched. Pinned by `events_of_another_session_are_ignored` and `second_entry_point_does_nothing` (Task 6).

## Dependency graph and waves

```text
Task ← depends on
1 ← —          6 ← 5           11 ← 6, 9
2 ← —          7 ← 6           12 ← 7
3 ← —          8 ← 1, 2, 3, 4, 7   13 ← 5
4 ← —          9 ← —           14 ← 3, and w3-ci (FFmpeg r2) merged into settings
5 ← 4          10 ← 6, 9       15 ← all
```

| Wave | Tasks | What lands |
|---|---|---|
| v1 | 1, 2, 3, 4 | audio pure functions and spool; the engine tap; the encoder on `mp4`; proto default and devserver rules |
| v2 | 5, 9 | core ports, gates and voice upload jobs; the shared trim waveform and the new icon |
| v3 | 6, 13 | the recorder state machine; the player's bars |
| v4 | 7, 10 | muted while recording; the mic button |
| v5 | 8, 11, 12 | the runtime end to end; plus menu, keybind and modal; the "Muted while recording" line |
| v6 | 14 | FFmpeg r3 (`ipod`), only once w3-ci has merged |
| v7 | 15 | acceptance checklist, parity, documents |

Nothing but Task 14 waits for FFmpeg r3. If w3-ci has not merged when v6 comes, Task 15 runs first and Task 14 lands alone afterwards; Task 15's parity text then says `mp4` and Task 14 changes that one row.

## File structure

New:
- `crates/fluxer-audio/src/voice_note/{mod.rs,meter.rs,spool.rs,waveform.rs}`; `crates/fluxer-audio/tests/{voice_note.rs,recording_tap.rs}`; `tools/voice-note/{waveform-fixtures.mjs,README.md}`; `fixtures/voice_note/waveform/*.json`
- `crates/fluxer-media-playback/src/encode.rs`; `crates/fluxer-media-playback/tests/encode.rs`
- `crates/fluxer-devserver/tests/voice_messages.rs`; `fixtures/scenarios/{voice_messages,voice_messages_presigned,voice_messages_limit,voice_messages_flaky,voice_messages_slowmode}.toml`; `fixtures/textchat/voice_message_request.json`
- `crates/fluxer-core/src/chat/voice_note.rs`; `crates/fluxer-core/src/selectors/voice_note.rs`; `crates/fluxer-core/tests/{voice_note_uploads,voice_note_machine,voice_note_hold}.rs`
- `apps/fluxer/src/voice_note_rt.rs`; `apps/fluxer/tests/voice_message_runtime.rs`
- `crates/fluxer-ui/src/widgets/trim_waveform.rs`; `crates/fluxer-ui/src/screens/main/composer/voice_button.rs`; `crates/fluxer-ui/src/screens/main/voice_note.rs`; `crates/fluxer-ui/src/widgets/message_content/voice_message.rs`; `crates/fluxer-ui/assets/icons/lock-simple-open-fill.svg`; `crates/fluxer-ui/tests/{voice_button,voice_note_modal,voice_message_player}.rs`
- `docs/acceptance/voice-messages.md`

---

### Voice messages 1: `fluxer-audio` the waveform, the meters and the spool

**Depends on:** — · **Crates:** `fluxer-audio` (and `tools/`, `fixtures/`) · spec §3.2 "Live bars", §3.3, §3.4, §7.1

**Files:**
- Create: `crates/fluxer-audio/src/voice_note/{mod.rs,waveform.rs,meter.rs,spool.rs}`, `tools/voice-note/waveform-fixtures.mjs`, `tools/voice-note/README.md` (how to regenerate; that it reproduces `voice/utils/VoiceMessageRecordingUtils.ts:22-58`), `fixtures/voice_note/waveform/*.json`, `crates/fluxer-audio/tests/voice_note.rs`
- Modify: `crates/fluxer-audio/src/lib.rs` (`pub mod voice_note`), `Cargo.toml` (dev-deps `proptest`, `tempfile`), `README.md`

**Interfaces:**
- Consumes: `frame::Frame` (`frame.rs:19`).
- Produces:
```rust
// voice_note/mod.rs
pub const SAMPLE_RATE: u32 = 48_000;
pub fn to_mono(frame: &Frame) -> Vec<i16>;               // stereo: (l + r) / 2 in i32; mono: as is
pub fn duration_seconds(samples: u64, sample_rate: u32) -> u32;   // max(1, round(samples / rate))
pub use waveform::{waveform, MAX_POINTS /* 256 */};
// waveform.rs
pub fn waveform(samples: &[i16], sample_rate: u32) -> Vec<u8>;    // buildWaveformBytes, §3.4
// meter.rs
pub const WAVEFORM_BAR_COUNT: usize = 24;
pub const WAVEFORM_UPDATE_INTERVAL_MS: u64 = 70;
pub const ANALYSER_WINDOW: usize = 128;                   // fftSize 256 → 128 time-domain samples
pub const ANALYSER_SAMPLE_INTERVAL_MS: u64 = 60;
pub const MODAL_WINDOW: usize = 1024;
pub const MAX_LIVE_BARS: usize = 600;
pub fn update_bars(prev: &[f32; WAVEFORM_BAR_COUNT], window: &[i16]) -> [f32; WAVEFORM_BAR_COUNT];
pub fn modal_amplitude(window: &[i16]) -> f32;
// spool.rs: raw little-endian mono i16 at SAMPLE_RATE, no header
pub struct SpoolWriter { .. }   // Debug: "SpoolWriter(<n> samples)"
impl SpoolWriter {
    pub fn create(path: &Path) -> io::Result<Self>;       // create_new, mode 0o600 on Unix
    pub fn write(&mut self, samples: &[i16]) -> io::Result<()>;
    pub fn samples(&self) -> u64;
    pub fn finish(self) -> io::Result<u64>;               // flush + sync; returns samples
}
pub struct SpoolReader { .. }   // Debug: "SpoolReader(<n> samples)"
impl SpoolReader {
    pub fn open(path: &Path) -> io::Result<Self>;         // a torn last sample (odd byte) is dropped
    pub fn len(&self) -> u64;
    pub fn read_range(&mut self, range: Range<u64>) -> io::Result<Vec<i16>>;  // clamped to len
    pub fn blocks(&mut self, range: Range<u64>, block: usize, f: &mut dyn FnMut(&[i16]) -> io::Result<()>) -> io::Result<()>;
    pub fn peaks(&mut self, bins: usize) -> io::Result<Vec<f32>>;  // max |s|/32768 per bin, as edit::outline's buckets
}
```

- [ ] **Step 1: Write the fixture script and generate the fixtures.** `waveform-fixtures.mjs` copies `buildWaveformBytes` and `computeVoiceWaveformFromAudioBuffer` line for line (channel data `Float32Array` from `Math.fround(s / 32768)`; sums in JS numbers; `btoa`), builds the inputs of Decision 6, and writes one JSON per case: `{ "input": {...}, "sample_rate": 48000, "start_s": .., "end_s": .., "points": n, "waveform": "<base64>", "duration": d }`. Cases: `silence_3s` (all bytes 0), `square_2s` (all 255), `ramp_5s`, `short_0_05s` (1 point), `points_21_2_04s` (21), `points_256_25_6s`, `points_256_1200s` (lcg), `uneven_len` (samples not divisible by points), `range_mid` (`start 1.0`, `end 3.0` of 4 s). Run `node tools/voice-note/waveform-fixtures.mjs` and commit its output.
- [ ] **Step 2: Failing tests** in `tests/voice_note.rs`:
  - `waveform_matches_the_original` for every fixture file: rebuild the input with the same generator, `waveform(&samples[range], 48_000)` base64-encoded (standard alphabet, padded) equals `waveform`, and `duration_seconds(len, 48_000) == duration`.
  - `point_count_rule`: 0.05 s → 1; 2.04 s → 21; 25.6 s → 256; 1200 s → 256.
  - `bars_follow_the_original`: on a full-scale square window every bar after one update is `0.45`, after three `0.45 + 0.55·0.45 + 0.55²·0.45`; on silence they decay by `× 0.55`; slices are `5` samples wide (`floor(128/24)`), the last 8 samples unused.
  - `modal_amplitude_caps`: silence → 0; RMS 0.2 → 0.5; RMS 0.5 → 1.0 (capped).
  - `to_mono_averages_stereo`.
  - `spool_round_trip`: write 3 frames, `finish` → 1440; reading `0..1440`, `100..200`, `1400..2000` (clamped) gives the samples; `peaks(600)` of a 2-sample file has 600 bins, the rest 0.
  - `spool_torn_last_sample_is_dropped`: a file of 2001 bytes reads as 1000 samples.
  - `spool_is_private` (`#[cfg(unix)]`): mode `0o600`; `create` on an existing path fails.
  - `spool_debug_hides_the_path`.
  - proptest `waveform_never_panics_and_holds_its_rules`: any samples and rate 8000..=96000 → length `min(256, max(1, ceil(dur/0.1)))` (1 for empty input), never panics.
- [ ] **Step 3: Run** `cargo test -p fluxer-audio --test voice_note` → FAIL (module missing).
- [ ] **Step 4: Implement.** `waveform` follows spec §3.4 exactly; `|s| / 32768` stands in for the analyser's `|b − 128| / 128`.
- [ ] **Step 5: Run** the tests → PASS; gate.
- [ ] **Step 6: Commit** `feat(audio): voice note waveform, meters and spool`.

### Voice messages 2: `fluxer-audio` the recording tap

**Depends on:** — · **Crates:** `fluxer-audio` · spec §6

**Files:**
- Modify: `crates/fluxer-audio/src/engine.rs` (`Command::{StartRecording, StopRecording}`, the worker's `recording: Option<(CaptureChain, mpsc::Sender<Frame>)>`, `reconcile_input`'s `wanted` at :1737, the input loop at :1926-1940), `README.md`
- Test: `crates/fluxer-audio/tests/recording_tap.rs` (pattern of `tests/engine.rs`)

**Interfaces:**
- Produces:
```rust
impl AudioEngine {
    /// A second consumer of the opened input: its own CaptureChain (config.gate forced to None),
    /// no push-to-talk, no mute, not paused by the microphone test. Calling it again replaces
    /// the previous receiver.
    pub fn start_recording(&self, config: ChainConfig) -> mpsc::Receiver<Frame>;
    pub fn stop_recording(&self);
}
```

- [ ] **Step 1: Failing tests** (all on `NullHost`):
  - `tap_and_call_get_the_same_audio`: capture and recording both started, `set_tone(Some((1000.0, 0.5)))`, `advance(1 s)` → both receivers hold 100 frames whose RMS agree within 1 dB (chains with the same settings).
  - `tap_has_no_gate`: call chain with a gate above the tone's level → the call's frames are silent, the tap's are not.
  - `mic_test_does_not_pause_the_tap`: `start_mic_test` → the tap keeps receiving 100 frames per second.
  - `stopping_one_leaves_the_other`: in both orders.
  - `device_closes_with_the_last_consumer`: after `stop_capture` and `stop_recording` (and no mic test), `is_open(Direction::Input)` is false; with only the tap it is true.
  - `stereo_follows_the_config`: `stereo: true` gives 2-channel frames.
  - `unplug_ends_the_tap`: `unplug_input` with no other input → the tap's receiver is disconnected once the engine gives up on the input (where it reports the input lost and sets `input_blocked`).
  - `a_dropped_tap_receiver_stops_only_the_tap` (**Review Focus 4**): drop the tap receiver → the call keeps 100 frames per second, the device stays open.
  - `call_frames_flow_while_the_tap_is_not_drained` (**Review Focus 4**): 60 s of input with the tap never read → the call gets 6000 frames.
- [ ] **Step 2–4:** FAIL → implement (the tap takes the frame as the call chain receives it, cloned before `self.chain.process`) → PASS → gate.
- [ ] **Step 5: Commit** `feat(audio): a second capture consumer for voice messages`.

### Voice messages 3: `fluxer-media-playback` the AAC encoder (on the `mp4` muxer)

**Depends on:** — · **Crates:** `fluxer-media-playback` · spec §5.5, §7.2; Decision 2

**Files:**
- Create: `crates/fluxer-media-playback/src/encode.rs`, `tests/encode.rs`
- Modify: `src/lib.rs` (`pub mod encode`; the crate doc gains "and encodes voice messages"), `Cargo.toml` (dev-deps `fluxer-audio`, `tempfile`), `README.md`

**Interfaces:**
- Produces:
```rust
pub const VOICE_MUXER: &CStr = c"mp4";         // Task 14 makes it c"ipod"
pub const VOICE_BIT_RATE: i64 = 96_000;
pub const VOICE_SAMPLE_RATE: i32 = 48_000;
pub const VOICE_CONTENT_TYPE: &str = "audio/mp4";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Encoded { pub duration_ms: u64, pub bytes: u64 }
#[derive(Debug, thiserror::Error)]
pub enum EncodeError { #[error("nothing to encode")] Empty, #[error("i/o: {0:?}")] Io(io::ErrorKind),
                       #[error("ffmpeg {step}: {code}")] Ffmpeg { step: &'static str, code: i32 } }
/// Mono 48 kHz i16 from `read` (0 = end), in 1024-sample blocks converted to FLTP, to an
/// AAC-LC .m4a at `out` (mode 0600, synced). No path in errors or logs.
pub fn encode_voice(read: &mut dyn FnMut(&mut [i16]) -> io::Result<usize>, out: &Path) -> Result<Encoded, EncodeError>;
```

- [ ] **Step 1: Failing tests** in `tests/encode.rs` (`eval "$(cargo xtask ffmpeg env)"` first):
  - `three_seconds_of_tone_round_trip`: 3 s of 1 kHz at −6 dBFS. Decoded with this crate's demuxer and with `fluxer_audio::clip::decode(bytes, Some("audio/mp4"))`: codec AAC (LC profile), 48 kHz, 1 channel, duration within 1024 samples of 3 s, the spectral peak at 1 kHz ± 50 Hz, RMS within 1 dB of the input's.
  - `moov_before_mdat` (faststart).
  - `brand_follows_the_muxer`: major brand `isom` with `mp4` (`assert_eq!(VOICE_MUXER, c"mp4")` here; Task 14 changes both).
  - `half_a_second_encodes`; `empty_input_is_empty_error`.
  - `twenty_minutes_of_noise_under_15_mb`: an LCG noise source → `bytes < 15_000_000`; prints the encode time (spec §14 asks for it).
  - `waveform_from_pcm_matches_waveform_from_decoded` (spec §5.5): the same 4.2 s speech-like input (an LCG burst envelope); `fluxer_audio::voice_note::waveform` over the PCM and over the decoded file have the same point count and differ by at most 8 per byte.
  - `file_is_private` (`#[cfg(unix)]`, mode 0600) and `errors_name_no_path`.
- [ ] **Step 2–4:** FAIL → implement (the AAC set-up of `tests/support/clips.rs:257-271` with mono layout; `movflags=+faststart` through the muxer's options) → PASS → gate.
- [ ] **Step 5: Commit** `feat(media): encode voice messages as AAC-LC in MP4`.

### Voice messages 4: `fluxer-proto` the limit, `fluxer-devserver` voice messages

**Depends on:** — · **Crates:** `fluxer-proto`, then `fluxer-devserver` (serialised in this one task: the devserver reads the proto constant) · spec §3.5, §4, §10 rows proto and devserver

**Files:**
- Modify: `crates/fluxer-proto/src/limits.rs` (`MAX_VOICE_MESSAGE_DURATION` key const; `default_limit` → `Some(1200.0)`), `crates/fluxer-devserver/src/uploads.rs` (`content_type_of`: `m4a` → `audio/mp4`, `aac` → `audio/aac`), `crates/fluxer-devserver/src/chat.rs` (echo `duration` and `waveform`; `validate_voice_message`), `src/scenario.rs` (`[textchat] voice_message_limit`, `upload_failures`), READMEs
- Create: `fixtures/textchat/voice_message_request.json`, the five `fixtures/scenarios/voice_messages*.toml` (each `extends = "textchat"`; `_presigned` with `presigned = true`; `_limit` with `voice_message_limit = 2`; `_flaky` with `upload_failures = 1`, which refuses the first presigned `PUT` and the first multipart send with a 503; `_slowmode` with `general` at `rate_limit_per_user = 60`), `crates/fluxer-devserver/tests/voice_messages.rs`
- Test: `crates/fluxer-proto/tests/chat_requests.rs` (extend)

**Interfaces:**
- Produces: `fluxer_proto::limits::MAX_VOICE_MESSAGE_DURATION: &str = "max_voice_message_duration"`; `default_limit(MAX_VOICE_MESSAGE_DURATION) == Some(1200.0)`. Scenario names above. Devserver error codes, as `ValidationErrorCodes.ts:57-65`: `VOICE_MESSAGES_CANNOT_HAVE_CONTENT`, `…_CANNOT_HAVE_EMBEDS`, `…_CANNOT_HAVE_FAVORITE_MEMES`, `…_CANNOT_HAVE_STICKERS`, `…_REQUIRE_SINGLE_ATTACHMENT`, `…_ATTACHMENT_WAVEFORM_REQUIRED`, `…_ATTACHMENT_DURATION_REQUIRED`, `…_DURATION_EXCEEDS_LIMIT` (with `maxDuration`), `…_ATTACHMENT_MUST_BE_AUDIO`, inside the `INVALID_FORM_BODY` shape the devserver already uses (`cosmetics.rs:962`), field paths as `MessageValidationService.ts:239-288`.

- [ ] **Step 1: Failing tests.**
  - proto `voice_message_limit_default`: `default_limit("max_voice_message_duration") == Some(1200.0)`.
  - proto `request_fixture_matches_the_original_shape` (**Review Focus 3**): a `SendMessageRequest { content: "", flags: Some(8192), attachments: [AttachmentPayload { id: Index(0), filename: "voice-message-1764806400000.m4a", title: Some(same), duration: Some(3), waveform: Some("AAAA"), .. }], .. }` serialises byte for byte to `voice_message_request.json`, and once more with the presigned fields (`file_size`, `content_type: "audio/mp4"`, `upload_filename`).
  - devserver `m4a_and_aac_types`.
  - devserver `duration_and_waveform_are_echoed` (both paths).
  - devserver `voice_rules_match_the_server` (**Review Focus 3**): with flag 8192, each of content, two attachments, no waveform, no duration, `duration` 3 over the `_limit` scenario's 2, and a `.txt` attachment is refused with its code and field; a valid one is accepted and keeps flag 8192.
  - devserver `limit_is_published`: the `_limit` scenario's discovery `limits` carry `max_voice_message_duration: 2`.
  - devserver `flaky_refuses_the_first_upload_once`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(devserver): voice messages: types, echo, server rules, scenarios`.

### Voice messages 5: `fluxer-core` the ports, the gates and the voice upload

**Depends on:** 4 · **Crates:** `fluxer-core`, `apps/fluxer` (dispatch arm and `effect_name` only) · spec §5.4, §5.6, §9.1 (types), §9.2; Decisions 3, 5, 7

**Files:**
- Create: `crates/fluxer-core/src/chat/voice_note.rs` (types only here, the reducer in Task 6), `crates/fluxer-core/src/selectors/voice_note.rs`, `tests/voice_note_uploads.rs`
- Modify: `chat/state.rs` (`ChatLimits.max_voice_message_duration: u32`, default 1200, resolved like `max_attachment_size` at :208), `chat/composer.rs` (`PendingAttachment` gains `duration: Option<u32>`, `waveform: Option<String>`; `attachment_payload` at :1170 takes them; `send_voice_message`), `chat/uploads.rs` (`UploadJob.voice`; Cancel, Done, Failed, DeleteMessage, logout per §9.2), `chat/mod.rs` (`Chat.voice_note`), `effect.rs` (`Effect::VoiceNote`), `event.rs` (`CoreEvent::VoiceNote`, `UserAction::VoiceNote`), `machine/voice.rs` (`recording_hold`, `voice_note_busy`), `machine/scope.rs` (`CoreEvent::VoiceNote` and `UserAction::VoiceNote` are `Scope::Account`; `effect_scope` tags `Effect::VoiceNote` as the account's), `apps/fluxer/src/account_link.rs` (an arm that logs `"VoiceNote"` and drops it until Task 8; `effect_name`), READMEs

**Interfaces:**
- Consumes: `fluxer_proto::limits::MAX_VOICE_MESSAGE_DURATION` (Task 4).
- Produces:
```rust
// chat::voice_note
pub type Samples = u64;                          // at 48 kHz
pub const RATE: Samples = 48_000;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)] pub struct NoteId(pub u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum Origin { Button, Modal }
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum ReviewError { TooShort }   // "Selection must be at least 0.5s."
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum Tooltip { Hint, StartFailed, NothingCaptured, SendFailed }
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum Failure { NothingCaptured, SendFailed }  // the modal's error modal
pub enum VoiceNote { Idle, Opening{..}, Recording{..}, Reviewing{..}, Held{..}, OpenFailed{..}, Encoding{..} }
//   fields exactly as spec §9.1; `Uploading` is not a state: the job is the uploads reducer's
//   from `send_voice_message` on, and the recorder is `Idle` (spec §9.2 last paragraph).
pub struct VoiceNoteState { pub note: VoiceNote, pub tooltip: Option<Tooltip>, pub failure: Option<Failure>,
                            pub(crate) next: u64, pub(crate) tooltip_timer: Option<TimerId> }
#[derive(Clone, PartialEq)] pub struct VoiceNoteFile { pub file: FileRef }   // Debug hides the path
pub enum VoiceNoteAction {                       // UserAction::VoiceNote(..)
    Press { channel: Snowflake }, Drag { dx: f32, dy: f32, inside_lock: bool }, Release, Cancel,
    KeyToggle { channel: Snowflake }, Trash, SendNow, OpenModal { channel: Snowflake }, Stop,
    SetSelection { start: Samples, end: Samples }, TogglePlay, Rerecord, CloseModal, RetryOpen,
    DismissFailure }
pub enum VoiceNoteEvent {                        // CoreEvent::VoiceNote(..)
    Opened { session: NoteId }, OpenFailed { session: NoteId },
    Meter { session: NoteId, elapsed: Samples, bars: [f32; 24], amplitude: f32 },
    Stopped { session: NoteId, total: Samples, peaks: Vec<f32> },
    Encoded { session: NoteId, file: FileRef, duration_s: f64, waveform: String },
    EncodeFailed { session: NoteId }, PreviewEnded { session: NoteId } }
pub enum VoiceNoteCommand {                      // Effect::VoiceNote(..)
    Open { session: NoteId, config: CaptureConfig }, Close { session: NoteId, keep: bool },
    Outline { session: NoteId, bins: usize }, Encode { session: NoteId, range: Range<Samples> },
    Preview { session: NoteId, range: Range<Samples> }, StopPreview { session: NoteId },
    Discard { session: NoteId }, DeleteFile(FileRef) }
// MachineVoice gains: pub recording_hold: bool, pub voice_note_busy: bool  (never persisted)
// UploadJob gains: pub voice: Option<VoiceNoteFile>
impl Composers {
    pub(crate) fn send_voice_message(&mut self, channel_id: Snowflake, file: FileRef,
        duration_s: f64, waveform: String, ctx: &ChatCtx<'_>, effects: &mut Effects<'_>) -> bool;
}
// selectors::voice_note
pub fn voice_message_allowed(app: &App, channel: Snowflake) -> bool;  // can_send && can_attach (DM passes)
                                                                       // && not a forum/media channel && !voice_note_busy
pub fn voice_send_blocked(app: &App, channel: Snowflake) -> Option<u32>; // the composer's slowmode, active only
pub fn max_voice_samples(app: &App, channel: Snowflake) -> Samples;     // limit × RATE
```

- [ ] **Step 1: Failing tests** in `tests/voice_note_uploads.rs`:
  - `limit_resolves_with_fallback`: no key → 1200; key 60 → 60; `-1`, `NaN` → 1200.
  - `allowed_follows_the_gates`: DM → true; no `SEND_MESSAGES` → false; no `ATTACH_FILES` → false; a forum channel → false; `voice_note_busy` → false.
  - `send_blocked_reads_the_composer_slowmode`: rate 60 and 42 s left → `Some(42)`; `BYPASS_SLOWMODE` → `None`; rate set but nothing left → `None`.
  - `send_voice_message_builds_the_exact_request` (**Review Focus 3**), on both paths: `content == ""`, `flags == Some(8192)`, one attachment, `filename == title == file.name`, `duration == Some(max(1, round(s)))` for 0.4 → 1, 2.5 → 3, 3.0 → 3; `waveform` as given; presigned also `content_type == Some("audio/mp4")` and `file_size`; the pending message has `flags: 8192`; `job.voice == Some(VoiceNoteFile { file })`; the composer's draft text and attachments are untouched.
  - `attachment_payload_carries_duration_and_waveform`: an ordinary attachment still sends `None`, `None` (today's body byte for byte).
  - `failed_voice_job_keeps_its_file`: `Failed` → no `DeleteFile`.
  - `retry_reruns_the_voice_job_unchanged`: `RetrySend` → the restarted spec equals the first, flags 8192, duration and waveform intact, on both paths.
  - `cancel_of_a_voice_job_deletes_instead_of_restoring`: the draft has no attachment, `DeleteFile(file)` emitted, the pending message removed.
  - `cancel_of_an_ordinary_job_restores_as_before` (the existing tests stay unchanged).
  - `dismissing_a_failed_voice_message_deletes_its_file` and `dismissing_any_failed_message_drops_its_job` (Decision 7).
  - `done_deletes_the_voice_file`; `logout_deletes_every_voice_file` (one `DeleteFile` per voice job).
  - `debug_hides_paths`: `VoiceNoteFile`, `VoiceNoteEvent::Encoded`, `VoiceNoteCommand::DeleteFile` print no path.
  - `scope_is_account`: `scope(&CoreEvent::VoiceNote(..)) == Scope::Account` (the exhaustive match has no catch-all).
- [ ] **Step 2–4:** FAIL → implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(core): voice note ports, gates and voice upload jobs`.

### Voice messages 6: `fluxer-core` the recorder state machine

**Depends on:** 5 · **Crates:** `fluxer-core` · spec §3.2, §3.3, §5.1–§5.4, §5.7, §9.1; Decision 5

**Files:**
- Modify: `chat/voice_note.rs` (`VoiceNoteState::reduce`), `chat/mod.rs` (wire it into the chat reducer, with `ChatCtx`), `selectors/voice_note.rs` (the view models below), README
- Test: `tests/voice_note_machine.rs`

**Interfaces:**
- Consumes: Task 5's types, `voice_message_allowed`, `voice_send_blocked`, `max_voice_samples`, `Composers::send_voice_message`.
- Produces:
```rust
pub const MIN_SEND: Samples = 24_000;          // 500 ms
pub const LOCK_DY: f32 = 52.0; pub const LOCK_MAX_DX: f32 = 96.0;
pub const TOOLTIP: Duration = Duration::from_millis(2000);
pub const REVIEW_PEAKS: usize = 600;
// selectors::voice_note
pub fn voice_button(app: &App, channel: Snowflake, draft: bool) -> Option<VoiceButtonModel>;
pub struct VoiceButtonModel { pub enabled: bool, pub overlay: Option<VoiceOverlay>, pub tooltip: Option<Tooltip> }
pub struct VoiceOverlay { pub elapsed_ms: u64, pub bars: [f32; 24], pub locked: bool, pub lock_preview: bool,
                          pub sending: bool, pub held: bool, pub send_blocked: Option<u32> }
pub fn voice_modal(app: &App) -> Option<VoiceModalModel>;
pub enum VoiceModalModel {
    Starting, PermissionError,
    Recording { elapsed_ms: u64, amplitudes: Vec<f32> },
    Reviewing { total_ms: u64, peaks: Vec<f32>, start_ms: u64, end_ms: u64, playing: bool,
                error: Option<ReviewError>, can_send: bool, send_blocked: Option<u32> } }
pub fn voice_failure(app: &App) -> Option<Failure>;
```

- [ ] **Step 1: Failing tests** (table tests with fake events; every `[Charles]`/`[our call]` row of spec §3.2, §3.3, §5.1, §5.7 is one case):
  - Button: `press_opens_and_shows_the_hint` (`Open` with a new `NoteId`, `Tooltip::Hint`, a 2 s `Schedule`; the timer clears it); `release_under_500ms_discards` (499 ms → `Discard`, `Idle`, no upload); `release_at_500ms_sends` (`Close { keep: true }` then `Encode { range: 0..24000 }`, then `Encoded` → an upload job and `Idle`); `release_in_opening_discards`.
  - `lock_by_threshold`: `dy = −52, dx = 96` previews; `dy = −51` or `dx = 97` does not; `inside_lock` previews at any delta; release with preview → locked, recording continues; `locked_release_does_nothing`.
  - `trash_discards`; `send_now_applies_the_500ms_rule`; `cancel_unlocked_is_release`; `key_toggle_starts_locked`.
  - `limit_auto_sends_the_button`: `Meter { elapsed: limit }` → `Encode` of the full range.
  - Modal: `open_modal_records_at_once`; `stop_goes_to_review` (`Close { keep: true }`, `Outline { bins: 600 }`, `Stopped` → `Reviewing` with the full selection); `selection_clamps` (end ≤ total; start < end; `end − start < 24000` → `ReviewError::TooShort` and Send refused); `toggle_play_previews_the_selection` (`Preview { range }`; `PreviewEnded` → not playing); `rerecord_discards_and_opens_again` (new `NoteId`); `close_modal_discards` (`StopPreview`, `Discard`); `modal_limit_stops_into_review`; `send_closes_the_modal_and_encodes_the_selection`; `open_failed_shows_the_permission_error` and `retry_open`; `nothing_captured` (`Stopped { total: 0 }` → `Failure::NothingCaptured`, back to idle; the button shows `Tooltip::NothingCaptured`); `encode_failed` (`Tooltip::SendFailed` / `Failure::SendFailed`).
  - Slowmode (spec §5.7): `send_refused_while_slowmode` in locked `Recording` and `Reviewing`, accepted when it ends; `release_under_slowmode_locks_instead`; `limit_under_slowmode_holds` (`Held`, no `Encode`; trash discards; Send once slowmode ends encodes); `nothing_queued_while_blocked` (no upload job exists).
  - Lifetime (spec §5.7): `channel_switch_discards_the_button`; `channel_switch_keeps_the_modal`; `permission_lost_discards_the_button`; `permission_lost_modal_send_refused` (`Failure::SendFailed`); `logout_discards_both`.
  - `second_entry_point_does_nothing` (**Review Focus 5**): Press while the modal records, `OpenModal` while the button records, and `OpenModal` while `voice_note_busy` is set by another account → no effect.
  - `events_of_another_session_are_ignored` (**Review Focus 5**): after Re-record and after Cancel, a `Meter`, `Stopped`, `Encoded` or `PreviewEnded` of the old `NoteId` changes nothing.
  - `new_recording_while_a_voice_job_failed`: a failed voice job waits and a Press opens a new session.
  - `spool_discarded_on_every_exit` (**Review Focus 2**): for every path that leaves `Recording`/`Held`/`Reviewing` without `Encode`, exactly one `Discard` of that session.
  - `voice_note_busy_mirrors_the_recorder`: true from `Opening` to the hand-over or discard, then false.
  - proptest `every_opened_session_is_closed_once`: any sequence of actions and events → every `Open` is followed by exactly one `Close` or `Discard` of its session, and no session sends twice.
  - View models: `button_hidden_with_content` (text, attachment, sticker, editing, draft → `None`); `button_disabled_with_slowmode_or_over_limit`; `overlay_values` (elapsed in ms from samples, `send_blocked` from the selector).
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(core): the voice note recorder`.

### Voice messages 7: `fluxer-core` muted while recording

**Depends on:** 6 · **Crates:** `fluxer-core` · spec §6.1; Decisions 3, 4

**Files:**
- Modify: `voice/transmit.rs` (`hold_muted` ORs `recording_hold`), `voice/local.rs` (`Voice::set_recording_hold(&mut self, machine: &mut MachineVoice, on: bool)` and its doc), `chat/voice_note.rs` (calls it on the transitions of spec §6.1 "When the hold is on"), `voice/connection.rs` (re-announce and set the track on a change of `recording_hold`, as a push-to-talk change does), `selectors/voice_note.rs` (`muted_while_recording`), `persist` (a test only: the hold is never written), README
- Test: `tests/voice_note_hold.rs`

**Interfaces:**
- Produces: `MachineVoice::recording_hold` semantics (on from the `Open` effect until each exit listed in spec §6.1; independent of a call); `pub fn muted_while_recording(app: &App) -> bool` (`recording_hold` and this account owns the call).

- [ ] **Step 1: Failing tests** (spec §10 "Muted while recording", one case each; a call joined through the existing voice test support):
  - `hold_on_and_off_on_every_transition` (**Review Focus 1**): not muted before → at `Open` the next op 4 has `self_mute: true`, `effective_mute` true, `machine.local` unchanged; after each of send, discard under 0.5 s, trash, modal Cancel, `OpenFailed`, Stop, `Held`, logout → op 4 `self_mute: false`.
  - `already_muted_stays_muted` after each of those.
  - `toggle_during_wins`: mute toggled once → toggled state after; twice → the original.
  - `deafen_during_is_immediate`: deafened at once (`effective_deaf`) and after.
  - `ptt_held_sends_nothing`: push-to-talk and priority push-to-talk held during → `effective_mute` stays true; released after the end → the normal PTT state.
  - `call_joined_during_starts_muted`: the join's first op 4 has `self_mute: true`.
  - `call_left_during_drops_the_hold_from_the_wire`: `local` untouched; a new call after the recording is unmuted.
  - `no_call_no_voice_state`: a recording with no call sends no op 4.
  - `rerecord_holds_again`; `review_does_not_hold` (Stop → off; preview plays → still off).
  - `soundboard_blocked_while_held` (a mute blocks it; spec §6.1).
  - `hold_is_never_persisted`: the local settings write during a recording has the user's `self_mute`.
  - `muted_while_recording_label`: true only while held in a call this account owns.
  - proptest `wire_self_mute_returns_to_local` (**Review Focus 1**): over any sequence of recorder, mute, deafen, PTT and call events, whenever the recorder is in `Idle`, `Reviewing` or `Encoding`, the last op 4's `self_mute == local.self_mute || ptt/ptm hold`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(core): mute the call while a voice message records`.

### Voice messages 8: `apps/fluxer` the voice note runtime, end to end

**Depends on:** 1, 2, 3, 4, 7 · **Crates:** `apps/fluxer` · spec §7.1, §7.2, §8, §9.2, §10 rows "Runtime" and "Logs"

**Files:**
- Create: `apps/fluxer/src/voice_note_rt.rs`, `apps/fluxer/tests/voice_message_runtime.rs` (feature `devserver`, the rig of `tests/audio_attachment.rs` with a `FakeRoom`)
- Modify: `src/account_link.rs` (the `Effect::VoiceNote` arm hands the command to `LinkShared::voice_notes` with the link's reporter), `LinkShared` (`voice_notes: VoiceNotes`; the existing `recorder` field is the `--record` recorder, a different thing), `src/runtime.rs` (one `VoiceNotes` per process, built on the audio engine; the start-up sweep), `src/lib.rs`, README

**Interfaces:**
- Consumes: `AudioEngine::start_recording/stop_recording` (Task 2); `voice_note::{to_mono, waveform, duration_seconds, meter::*, spool::*}` (Task 1); `encode::encode_voice`, `VOICE_CONTENT_TYPE` (Task 3); `VoiceNoteCommand`/`VoiceNoteEvent` (Task 5).
- Produces:
```rust
pub(crate) struct VoiceNotes { .. }      // one tap at a time; Debug prints the state name only
impl VoiceNotes {
    pub(crate) fn new(engine: Arc<AudioEngine>, cache_dir: &Path) -> Self;   // dir = cache_dir/voice-messages
    pub(crate) fn execute(&self, command: VoiceNoteCommand, report: Arc<dyn Fn(CoreEvent) + Send + Sync>);
    pub(crate) fn sweep(&self);           // deletes everything in the folder; at start-up and logout
}
```
Behaviour, in order: `Open` creates the spool (random id from `getrandom`), starts the tap with the converted config (Decision 1), drains it on a dedicated thread (to mono, spool, meters at 70 ms and 60 ms of sample time), reports `Opened` at the first frame or `OpenFailed`; `Close { keep }` stops the tap and finishes or deletes the spool, then `Stopped { total, peaks: vec![] }`; `Outline` → `Stopped` with `SpoolReader::peaks(bins)`; `Encode` → on the blocking pool, waveform and duration over the range, `encode_voice` into `voice-message-<unix ms>.m4a`, delete the spool, `Encoded { file: FileRef { source: Path, name, size, content_type: "audio/mp4" }, .. }` or `EncodeFailed`; `Preview` → the range as `AudioCommand::PlayClipBytes`-style playback of the WAV of the range (`edit::trim_to_wav` layout), `PreviewEnded` when it finishes; `Discard` → stop and delete; `DeleteFile` → delete only a path whose parent is the folder, else log `refused` with no path.

- [ ] **Step 1: Failing tests** in `voice_message_runtime.rs` (scenario `voice_messages`, `NullHost` with `set_tone(Some((1000.0, 0.5)))`, the null clock advanced by the test):
  - `button_sends_a_voice_message`: Press, 3 s, Release → the devserver holds a message with flag 8192, one attachment of type `audio/mp4`, `duration: 3`, a waveform of 30 points; the uploaded bytes decode as AAC 48 kHz mono; the folder is empty afterwards.
  - `short_press_sends_nothing`: 400 ms → no request to the devserver, folder empty.
  - `modal_sends_the_selection`: record 4 s, Stop, select 1–3 s, Send → `duration: 2`, 20 points.
  - `both_upload_paths_send_audio_mp4` (**Review Focus 3**): the same in `voice_messages_presigned`; the presign request names `content_type: "audio/mp4"` and an `.m4a` upload name.
  - `limit_auto_sends` (`voice_messages_limit`, 2 s).
  - `slowmode_sends_nothing` (`voice_messages_slowmode`): no send request reaches the devserver while it runs.
  - `failed_upload_then_retry` (`voice_messages_flaky`): the first try fails and the `.m4a` stays; `RetrySend` sends flag 8192 with `duration` and `waveform`; the folder is empty after.
  - `cancel_mid_upload`: no message, the composer's draft has no attachment, the file is gone.
  - `logout_mid_recording`: nothing sent, folder empty.
  - `startup_sweep_removes_leftovers`: a planted file in the folder is gone after start.
  - `every_exit_leaves_the_folder_empty` (**Review Focus 2**): discard, trash, Cancel, Re-record twice then Cancel, encode then cancel, two failures then dismiss.
  - `delete_file_refuses_outside_the_folder` (**Review Focus 2**): a `DeleteFile` naming a file in the temp dir leaves it in place.
  - `a_spool_write_error_ends_the_recording_cleanly` (**Review Focus 4**, `#[cfg(unix)]`): the folder made read-only after `Opened` → `Tooltip::NothingCaptured` or `SendFailed`, the call's capture keeps running.
  - In a call (`FakeRoom`, the `voice` fixtures): `call_gets_no_audio_while_recording` (**Review Focus 1**): from `Open` to the send the room receives no microphone audio and the devserver's voice state has `self_mute: true`; afterwards audio and `self_mute: false`; with push-to-talk held during, still nothing; already muted before → `self_mute: true` and no audio after; mute toggled during → the toggled state after; the same with modal Cancel and with a start failure (`unplug_input` before the press). `local_settings_never_hold_the_hold`: the settings file read back has the user's `self_mute`.
  - `logs_name_nothing`: the captured log of a whole button run and a whole modal run contains no file name, no path, no spool id and no channel id.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(app): record, encode and send voice messages`.

### Voice messages 9: `fluxer-ui` the shared trim waveform and the open padlock

**Depends on:** — · **Crates:** `fluxer-ui` · spec §5.2, §9.3; Decisions 8, 9

**Files:**
- Create: `crates/fluxer-ui/src/widgets/trim_waveform.rs`, `crates/fluxer-ui/assets/icons/lock-simple-open-fill.svg` (Phosphor 2.x, `lock-simple-open` fill weight)
- Modify: `screens/main/soundboard/trimmer.rs` (its private `waveform` at :773-863 becomes a call to the widget), `widgets/mod.rs`, `theme/icons.rs` (`LockSimpleOpen`), `assets/icons/README.md`, README

**Interfaces:**
- Produces:
```rust
pub struct TrimWaveform { pub bars: Vec<f32>, pub bar_count: usize, pub start: f32, pub end: f32,
                          pub playhead: Option<f32>, pub width: f32, pub height: f32 }   // ratios 0..=1
#[derive(Clone, Copy, Debug, PartialEq)] pub enum TrimMessage { Pointer(f32), Press, Release }
pub fn trim_waveform<'a, M: Clone + 'a>(model: &TrimWaveform, on: impl Fn(TrimMessage) -> M + 'a) -> Element<'a, M>;
```

- [ ] **Step 1: Failing tests:** `trim_waveform_draws_the_playhead_only_when_given` (widget tree: a playhead layer present for `Some(0.5)`, absent for `None`); `icon_lock_simple_open_parses` (as the existing icon tests); the soundboard and entrance trimmer goldens (`soundboard_trimmer*`) unchanged.
- [ ] **Step 2–4:** FAIL → move the code → PASS → gate. **No golden changes at all** in this task.
- [ ] **Step 5: Commit** `refactor(ui): share the trimmer's waveform; add the open padlock icon`.

### Voice messages 10: `fluxer-ui` the mic button, the overlay and the lock

> **Removed 2026-12-05 (Charles): no mic button on desktop, as in the original** (see the
> note at the top). Kept here as the record of what was built.

**Depends on:** 6, 9 · **Crates:** `fluxer-ui` · spec §5.1, §5.7 (button column), §11

**Files:**
- Create: `screens/main/composer/voice_button.rs`, `tests/voice_button.rs`
- Modify: `screens/main/composer/mod.rs` (the button after the input buttons; the overlay over the composer's box), `composer/buttons.rs` (the slot), README, `CHANGELOG.md`
- Test: `tests/screenshots.rs`, `tests/screenshot_suite.rs`, `docs/screenshots/README.md`

**Interfaces:**
- Consumes: `selectors::voice_note::{voice_button, VoiceButtonModel, VoiceOverlay}`, `VoiceNoteAction`, `Tooltip` (Task 6); `IconName::LockSimpleOpen` (Task 9).
- Produces:
```rust
pub struct Gesture { .. }                         // view state: press origin, pressed, lock bounds
pub fn on_mouse(gesture: &mut Gesture, event: GestureInput, channel: Snowflake) -> Option<UserAction>;
pub enum GestureInput { Press(Point), Move(Point), Release, Left, FocusLost, Key(keyboard::Key) }
pub fn view<'a>(model: &VoiceButtonModel, gesture: &Gesture) -> Element<'a, Message>;
pub const HOLD_HINT: &str; pub const START_FAILED: &str; pub const NOTHING_CAPTURED: &str;
pub const SEND_FAILED: &str; pub const DISCARD: &str; pub const SEND: &str;
pub fn format_duration(ms: u64) -> String;        // m:ss, or h:mm:ss (DateDuration.ts:28-41)
```

- [ ] **Step 1: Failing tests** in `tests/voice_button.rs`:
  - `gesture_to_actions`: press → `Press`; move by `(0, −52)` → `Drag { dy: −52, .. }` in logical px at scale 1.0 and 2.0; release → `Release`; window left and focus lost while held unlocked → `Cancel`; Space and Enter on the focused button → `KeyToggle`.
  - `inside_lock_uses_the_indicator_bounds`.
  - `format_duration`: 0 → `0:00`; 83_000 → `1:23`; 3_723_000 → `1:02:03`.
  - `overlay_contents`: trash, red dot, timer, 24 bars at `max(0.2, bar) × 100 %` height, 3 px wide, send; send disabled with `send_blocked` and the countdown text beside it.
  - `lock_indicator_states`: open padlock and caret on black; closed padlock in the success colour when previewing or locked.
  - `tooltips_are_the_texts` (each of the four).
  - `button_hidden_and_disabled` (as the model says).
- [ ] **Step 2: Scenes** (in `VOICE_MESSAGE_SCREENS`): `composer_voice_button` (+ `light_`), `composer_voice_button_disabled`, `composer_voice_hold_hint`, `composer_voice_recording` (+ `light_`; 0:07, fixed bars), `composer_voice_lock_preview`, `composer_voice_locked` (1:23), `composer_voice_sending`, `composer_voice_error`, `composer_voice_locked_slowmode` ("Slowmode is active (0:42)").
- [ ] **Step 3–5:** FAIL → implement → PASS → gate (Linux screenshots once drawn; Windows clippy). Report the eleven scene names for the main session to draw.
- [ ] **Step 6: Commit** `feat(ui): the composer's mic button records voice messages`; CHANGELOG Highlights: "Hold the mic button in an empty message box to record a voice message; drag up to lock it hands-free. (#1238)".

### Voice messages 11: `fluxer-ui` the plus menu item, Ctrl+Alt+V and the modal

**Depends on:** 6, 9 · **Crates:** `fluxer-ui` · spec §5.2, §5.3, §11

**Files:**
- Create: `screens/main/voice_note.rs` (the modal), `tests/voice_note_modal.rs`
- Modify: `composer/plus_menu.rs` (`PlusItem::SendVoiceMessage`; the module doc drops "is not built"), `keybinds.rs` (`Command::SendVoiceMessage`, bound to `ch('v').ctrl().alt()` with `ALLOW` beside Ctrl+Shift+U at :383; `send_voice_message(app, local) -> Option<UserAction>` beside `upload` at :759), `screens/settings/keybinds.rs` (the row "Send voice message" in group 2 at :610), `screens/main/mod.rs` (the modal layer and the error modal), `app.rs` (the command), README, `CHANGELOG.md`
- Test: `tests/keybinds.rs`, `tests/screenshots.rs`, `tests/screenshot_suite.rs`, `docs/screenshots/README.md`

**Interfaces:**
- Consumes: `voice_modal`, `VoiceModalModel`, `voice_failure`, `voice_message_allowed` (Task 6); `trim_waveform` (Task 9).
- Produces:
```rust
// plus_menu.rs
pub fn items(can_send: bool, can_attach: bool, has_text: bool, draft: bool) -> Vec<PlusItem>;  // voice after UploadAsFile, never in a draft
pub fn hint(item: PlusItem, can_send: bool, can_attach: bool) -> Option<&'static str>;          // CANNOT_SEND / CANNOT_UPLOAD / "Ctrl+Alt+V"
pub fn disabled(item: PlusItem, can_send: bool, can_attach: bool) -> bool;
pub const CANNOT_UPLOAD: &str = "You can't upload files in this channel.";
// voice_note.rs
pub fn view<'a>(model: &VoiceModalModel, playhead: Option<f32>) -> Element<'a, Message>;
pub fn format_elapsed(ms: u64) -> String;         // m:ss.t (formatElapsedMs, :114-120)
pub fn seconds2(ms: u64) -> String;               // "1.23s"
```

- [ ] **Step 1: Failing tests:**
  - `plus_menu_items_and_hints`: allowed → the item with hint "Ctrl+Alt+V", enabled; no SEND → disabled with `CANNOT_SEND`; no ATTACH → disabled with `CANNOT_UPLOAD`; draft → absent; order after "Upload your message as a file".
  - `ctrl_alt_v_is_bound_and_listed`: the chord resolves to `SendVoiceMessage` while typing; Ctrl+Alt+Shift+V still `CurrentCall`; Settings → Keybinds lists "Send voice message".
  - `keybind_gating`: allowed → `UserAction::VoiceNote(OpenModal { channel })`; no ATTACH, no SEND, a forum draft, busy → `None`.
  - `modal_texts_per_stage`: Starting/Recording ("Recording", `0:12.3`, the hint, Cancel and Stop); Reviewing ("Selection: 1.23s", "0.00s → 1.23s", Play/Pause, Re-record, Cancel, Send; the hint); PermissionError (the denied text, "Start recording").
  - `format_elapsed`: 12_345 → `0:12.3`; 61_000 → `1:01.0`.
  - `handles_are_keyboard_sliders` ("Selection start", "Selection end"; arrows move by 0.1 s within the clamps).
  - `send_disabled_too_short_and_slowmode`: too short → the error line "Selection must be at least 0.5s."; slowmode → Send disabled with "Slowmode is active (0:42)".
  - `live_waveform_geometry`: 3 px bars, 2 px gap, 96 px high, height `max(3, amp × 0.85 × 96)`, the newest 8 styled recent.
  - `playhead_advances_from_the_preview_start` (view state: an `Instant` taken when `playing` turns true; stops at the selection end).
  - `escape_and_close_cancel`; `error_modal_texts` ("Something went wrong" / "Unable to send voice message. Try again." and "Recording failed. Try again.").
- [ ] **Step 2: Scenes:** `plus_menu_voice_message`, `plus_menu_voice_message_no_attach`, `voice_message_modal_recording` (+ `light_`), `voice_message_modal_reviewing` (+ `light_`), `voice_message_modal_too_short`, `voice_message_modal_permission`, `voice_message_modal_slowmode`.
- [ ] **Step 3–5:** FAIL → implement → PASS → gate. Report the nine scene names.
- [ ] **Step 6: Commit** `feat(ui): "Send voice message" and Ctrl+Alt+V open the voice message modal`; CHANGELOG Highlights: "Send voice message in the plus menu, or Ctrl+Alt+V, records a voice message you can trim before sending. (#1238)".

### Voice messages 12: `fluxer-ui` "Muted while recording"

**Depends on:** 7 · **Crates:** `fluxer-ui` · spec §6.1 "What the user sees", §11

**Files:**
- Modify: `screens/main/voice_panel.rs` (the line under the connection line), `screens/main/user_area.rs` (the same when there is no panel), README, `CHANGELOG.md`
- Test: `tests/voice_panel.rs` (or the existing voice panel test file), `tests/screenshots.rs`, `tests/screenshot_suite.rs`, `docs/screenshots/README.md`

**Interfaces:**
- Consumes: `selectors::voice_note::muted_while_recording` (Task 7).
- Produces: `pub const MUTED_WHILE_RECORDING: &str = "Muted while recording";`

- [ ] **Step 1: Failing tests:** `label_shows_only_while_held` (with `IconName::MicrophoneSlash`); `mute_button_shows_the_users_own_choice` (the user area's mute button reads `machine.local`, unmuted while held).
- [ ] **Step 2: Scene:** `voice_panel_muted_while_recording` (+ `light_`).
- [ ] **Step 3–5:** FAIL → implement → PASS → gate. Report the two scene names.
- [ ] **Step 6: Commit** `feat(ui): show "Muted while recording" in a call`; CHANGELOG Other: "In a call, recording a voice message mutes you and shows "Muted while recording"; your mute comes back afterwards. (#1238)".

### Voice messages 13: `fluxer-ui` the voice message player's bars (#635)

**Depends on:** 5 · **Crates:** `fluxer-ui` · spec §5.8, §11; original `channel/components/embeds/media/VoiceMessagePlayer.tsx:37-100`

**Files:**
- Create: `widgets/message_content/voice_message.rs`, `tests/voice_message_player.rs`
- Modify: `widgets/message_content/mod.rs` and `audio.rs` (an attachment for which `fluxer_core::chat::media::is_voice_message` holds draws the voice player; the ordinary card for everything else), README, `CHANGELOG.md`
- Test: `tests/screenshots.rs`, `tests/screenshot_suite.rs`, `docs/screenshots/README.md`

**Interfaces:**
- Consumes: `is_voice_message` (`chat/media.rs:239`); the audio card's existing playback model and rates.
- Produces:
```rust
pub const BAR_COUNT: usize = 32;
pub fn decode_waveform(b64: &str) -> Vec<f32>;            // bytes / 255; invalid or empty → []
pub fn resample(samples: &[f32], bars: usize) -> Vec<f32>; // resampleWaveform, :67-87
pub fn played_bars(progress: f32, bars: usize) -> usize;   // round(progress × bars), clamped
pub fn bar_height(value: f32) -> f32;                      // (22 × clamp(v) + 2) / 24, a fraction
```

- [ ] **Step 1: Failing tests:** `decode_matches_atob` (`"AH//"` → `[0, 127/255, 1]`; not base64 → `[]`, no panic; 1 MB of input → no panic); `resample_matches_the_original` (equal length copies; shorter pads with 0; 256 → 32 averages with the original's `Math.round` boundaries, checked on a ramp); `played_bars_rounds`; `bar_height_range` (0 → 2/24, 1 → 1); `player_has_rates_and_remaining_time` (`[0.75, 1, 1.5, 2]`, remaining `m:ss`); `click_on_bar_seeks` (bar 16 of 32 → seek to 50 %); `ordinary_audio_keeps_the_card`.
- [ ] **Step 2: Scenes:** `voice_message_player` (+ `light_`; 32 bars, half played), `voice_message_failed` (the failed pending voice message with "Try again").
- [ ] **Step 3–5:** FAIL → implement → PASS → gate. Report the three scene names.
- [ ] **Step 6: Commit** `feat(ui): voice messages play with their waveform bars (#635)`; CHANGELOG Other: "Voice messages show their waveform in the player. (#635)".

### Voice messages 14: FFmpeg revision 3 (`ipod`) and the `.m4a` brand

**Depends on:** 3, and **branch w3-ci (FFmpeg r2, `--enable-avdevice`) merged into `settings` and `feat-voice-messages` updated from it.** Do not start before. · **Crates:** `tools/ffmpeg`, `fluxer-media-playback` · spec §7.3, Q2

**Files:**
- Modify: `tools/ffmpeg/configure-flags.txt` (`--enable-muxer=mp4` → `--enable-muxer=mp4,ipod`; the comment above it becomes "LGPL encoders and the MP4/M4A muxers: the test clips (Task 64) and voice messages (sub-project 15)"), `tools/ffmpeg/ffmpeg.lock` (`revision = 3`, the r3 artifact URLs and checksums), `tools/ffmpeg/bindings/8.0.3-r3-win-x64.rs` (regenerated with `tools/ffmpeg/gen-binding.sh`; the r2 file removed), `crates/fluxer-media-playback/src/encode.rs` (`VOICE_MUXER = c"ipod"`), `tests/encode.rs` (`brand_follows_the_muxer` expects `M4A `), `tools/ffmpeg/README.md` if it lists the muxers

- [ ] **Step 1:** Change the flag and `revision`; confirm `check_configure_flags` still passes (no GPL, nonfree or v3; `aac`, `mp4`, `ipod` are LGPL).
- [ ] **Step 2:** Dispatch `.forgejo/workflows/ffmpeg.yaml` for r3 **only when no other CI run is in progress** (one run at a time on the runners). **Committing the checksums is a person's step** (`ffmpeg.lock` header): the implementer reports the printed `[artifacts.*]` lines and the main session (or Charles) commits them.
- [ ] **Step 3:** With the r3 archives fetched (`cargo xtask ffmpeg fetch`), change `VOICE_MUXER` and the brand test → `cargo test -p fluxer-media-playback --test encode` PASS (major brand `M4A `, compatible brands include `isom`); the playback tests and `xtask/tests/package.rs` (`FLUXER_PACKAGE_TESTS=1` once) still pass.
- [ ] **Step 4:** Gate on both runners (the Windows job builds against the regenerated bindings).
- [ ] **Step 5: Commit** `build(ffmpeg): revision 3 adds the ipod muxer; voice messages are .m4a`.

### Voice messages 15: acceptance checklist, parity and documents

**Depends on:** all (Task 14 may follow it; see the waves) · **Crates:** docs only, and `apps/fluxer/tests` if a gap turns up

**Files:**
- Create: `docs/acceptance/voice-messages.md` (spec §2's twelve items as Charles's steps, each with what to look for, the web app and iOS checks of item 1, the media-proxy check of spec §14)
- Modify: `docs/parity/textchat.md` (:61 → done, modal, goldens `plus_menu_voice_message*`, `voice_message_modal_*`; :117 → voice messages have bars; new rows under the composer: the mic recorder (the original's mobile only), the lock, the 0.5 s rule, the limit, the file (AAC/m4a on both paths; the modal deviates from the original's WAV), the errors), `docs/parity/dailyuse.md` (:313 → done, Partial: not rebindable; :337 → done, #635), `docs/parity/usersettings.md` (:206, :253 → done, with the spec and this plan), `docs/superpowers/specs/2026-11-22-fluxer-native-settings-design.md` §4.2 (:335-341: "Amended 2026-12-04: AAC in .m4a, see the voice messages spec"), `docs/superpowers/specs/2026-11-11-fluxer-native-program-overview.md` row 15 (the spec's link); a comment on #1238 through `tools/fj.sh` (the format decision and links); `docs/parity/settings.toml` if `cargo xtask parity-check` asks
- [ ] **Step 1:** `grep -rn "Opus in Ogg\|Ogg" docs/superpowers/specs docs/parity | grep -i voice` returns nothing after the edits.
- [ ] **Step 2:** Walk the checklist against the runtime tests: each item names the test that covers it or says "Charles only" (items 1 web/iOS, 5 the second account's ears, 7 a real unplug).
- [ ] **Step 3:** Gate (`cargo xtask parity-check` is part of it).
- [ ] **Step 4: Commit** `docs: voice messages acceptance checklist and parity`.

---

## Self-review notes

- Spec coverage: §0/§1 → Tasks 10, 11; §2 → Task 15 (and the runtime tests of Task 8); §3 values → Global Constraints and Tasks 1, 6, 10, 11; §4 inventory → the Files lists; §5.1 → 6, 10; §5.2 → 6, 9, 11; §5.3 → 11; §5.4 → 4, 5, 6; §5.5 → 3, 8; §5.6 → 5; §5.7 → 6, 8; §5.8 → 13; §6 → 2; §6.1 → 7, 8, 12; §7.1 → 1, 8; §7.2 → 3, 8; §7.3 → 14; §8 → Global Constraints, 1, 3, 5, 8; §9.1 → 5, 6; §9.2 → 5, 8; §9.3 → 9–12; §10 → each task's tests; §11 → 10–13; §12 → 15; §13 deviations → 6 (slowmode), 7, 11 (attach check), 15 (parity text).
- Names used across tasks: `NoteId`, `Samples`, `VoiceNoteAction`/`VoiceNoteEvent`/`VoiceNoteCommand`, `VoiceNoteFile`, `UploadJob.voice`, `MachineVoice::{recording_hold, voice_note_busy}`, `voice_message_allowed`, `voice_send_blocked`, `voice_button`, `voice_modal`, `voice_failure`, `muted_while_recording`, `encode_voice`, `VOICE_MUXER`, `trim_waveform`, `TrimMessage`.
- The spec's `Uploading` state is the uploads reducer's job (spec §9.2 says the recorder is `Idle` once the job is handed over); the spec's `RecordingConfig` is the existing `CaptureConfig` (Decision 1).
