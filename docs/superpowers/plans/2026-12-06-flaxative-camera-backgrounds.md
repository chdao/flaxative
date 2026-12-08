# Camera Backgrounds Implementation Plan (issue #993)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Task 1 is a spike and a gate.** No other task starts before its verdict is written and is "Go" or "Go, with the interval at 100 ms" (spec §10). On "Stop" the main session decides; this plan is then amended before anything else is built.

**Goal:** In "Camera preview", the user chooses "No background", "Blur" (with a "Blur strength" slider) or a custom background (an image, a looping GIF/WebP, or a looping MP4/WebM they added to a gallery). The own tile, the preview and the room get the same composited picture. The choice is kept on the machine and can change while the camera is live. A user who chose a background never sends the raw room: when the effect cannot run, the whole frame is blurred and the client says so (spec §5.5).

**Architecture:**
- `flaxative-onnx` (new): the one place that loads ONNX Runtime (`init_runtime`, `library_path`), moved out of `flaxative-speech` and `speech_rt.rs`.
- `flaxative-camera-fx` (new): the bundled MediaPipe selfie model (Apache-2.0, 462,352 bytes), `Segmenter` and `OrtSegmenter`, mask shaping and refinement with the original's constants, blur, composite in I420, background fitting and animation, and `Processor`, which owns the cadence, the governor and the fail-closed rule. No file or network I/O.
- `flaxative-core`: `VideoSettings::{background, background_blur_strength}`; `voice::camera::backgrounds` (the gallery's state, the limit, the messages, `CameraFxCommand`, `CameraFxEvent`, `FxState`). No I/O.
- `apps/flaxative`: `camera_rt::FxStage` (the effect's thread behind the `FrameFilter` seam, latest frame wins, atomic switch); `camera_backgrounds_rt` (the store in `data_dir/camera-backgrounds/`, thumbnails on the bus, the video background's player).
- `flaxative-ui`: the Background row and slider in `camera_preview.rs`; `background_gallery.rs`.
- `flaxative-video`: `VideoKey::CameraBackground { id }`. `fluxer-proto`: the `max_custom_backgrounds` default.

**Tech Stack:** Rust 1.98.1, iced 0.14, `ort =2.0.0-rc.10` (`load-dynamic`) over the packaged ONNX Runtime 1.32.0, `image` 0.25 (png, jpeg, gif, webp), `flaxative-media-playback` over the bundled FFmpeg, as before. **No new external dependency.** New workspace members: `flaxative-onnx`, `flaxative-camera-fx`. New in-workspace edges: `flaxative-speech → flaxative-onnx` (Task 2); `flaxative-camera-fx → flaxative-video, flaxative-onnx, ort, image, thiserror`, dev `proptest` (Tasks 3, 4); `apps/flaxative → flaxative-camera-fx, flaxative-onnx` (Tasks 2, 8). A task that finds it needs anything else stops and asks.

**Spec:** `docs/superpowers/specs/2026-12-06-flaxative-camera-backgrounds-design.md` (cited as *spec §n*; its decisions as *D1–D15*). The original web client is the fork checkout `fluxer-soundboard`, directory `fluxer_app`, at `ba98441b4`, read only (*original*; paths under `src/features/`; *effects* paths under `src/features/voice/utils/camera-effects/`). The agent contract is `CLAUDE.md`.

## Global Constraints

- **Tracking issue: #993.** Every commit carries `Refs #993` and its task issue. Task issues: label `task`, the milestone of the parity remainder (#1243), title `Camera backgrounds <N>: <name>`, body linking #993 and this plan, created before the task starts. Commit trailer: `Co-Authored-By: Claude <the implementing model> <noreply@anthropic.com>`.
- **The crate rules of `CLAUDE.md`.** `flaxative-core` has no I/O, no clock and no randomness: ids and `created_at_ms` come from the runtime's events. `flaxative-ui` gains **no** I/O path: thumbnails come through the `FrameBus` (`widgets::video`), files through `Dialogs` and dropped `FileRef`s, the GIF through `LocalFiles::keep_downloaded`. `flaxative-camera-fx` reads no file and opens no socket. Every new crate has a `README.md` (what it does, how to use it, what it depends on).
- **Server data and user files never panic the client.** A background file that does not decode is a message; a frame with odd sizes or wide strides is processed or passed to the fail-closed path, never a panic. No `unwrap`, `expect` or indexing that can fail on frame or file data; no `unsafe` in the two new crates.
- **Nothing on Charles's desktop:** every `cargo` command outside `cargo xtask ci` runs under `dbus-run-session` with `FLUXER_GAMES_FORBID=1 FLUXER_OVERLAY_FORBID=1 FLUXER_CAMERA_FORBID=1 FLUXER_KWIN_FORBID=1 FLUXER_TTS_FORBID=1 FLUXER_NO_DESKTOP_NOTIFICATIONS=1`. Never contact a live instance from a test.
- **No real camera and no picture of a real person, ever** (spec §12, D14). Tests use the fake camera's test pattern, generated noise, and the synthetic figure of Task 4. The spike's portrait, if it uses one, stays on the spike's branch.
- **The fail-closed rule (spec §5.5) has one owner, `Processor`.** No other code decides to pass a raw frame while an effect is configured. The runtime's only raw path is the mode `none`.
- **Values, verbatim from the original (spec §3):** model input `pixel_values` `[1,3,256,256]` RGB `x/255`, output `alphas` `[1,1,256,256]`; mask `VOID_MAX 0.3`, `CORE_MIN 0.7`, `BAND_WIDTH 0.4`, `SPECKLE_NEIGHBOUR_MAX 0.28`, `HOLE_NEIGHBOUR_MIN 0.72`, `CORE_GROW_MIN 0.45`, `TEMPORAL_KEEP_STILL 0.55`, `TEMPORAL_MOTION_LOW 0.1`, `TEMPORAL_MOTION_HIGH 0.35`, `BAND_EPSILON 0.004`, `EDGE_SOFTNESS 0.25`, `GUIDE_SPATIAL_FALLOFF 1.5`, `GUIDE_RANGE_FALLOFF 18`; blur `round(4 + strength/100 × 16)` px; strength 0–100, default 50; segmentation at most every 50 ms; file ≤ 10 MiB (10,485,760 bytes); types jpeg, png, gif, webp, mp4, webm; animation ≤ 300 frames, ≤ 32,000,000 pixels in total, ≤ 60 s, delay 20 ms – 10 s; video ≤ 60 s; limit key `max_custom_backgrounds`, fallback 1.
- **Ours (spec §5.5, §7, §10):** a failed inference keeps the mask for at most 15 frames; `Unavailable` output is the whole frame at 20 px; governor: median of 30 frames above 60 % of the frame interval doubles the mask interval (50 → 100 → 200 ms), under 30 % for 300 frames halves it; ONNX session 2 intra-op threads, 1 inter-op, no spinning; decoded edge ≤ 8192; ids are 16 random hex digits; store folder `camera-backgrounds`, files mode 0600 on Unix.
- **Strings, word for word** (each a `pub const` beside its widget or rule, its doc comment naming the original's file:line): "Background"; "Change background"; "Blur strength"; "Reset slider to default value"; "Choose background"; "No background"; "Blur"; "Upload"; "Replace"; "Upload custom background"; "or pick a GIF from {gifProviderName}"; "Replace background"; "Replace with a GIF"; "Remove background"; "Choose a GIF"; "{n} / {max} custom background" / "custom backgrounds"; "Max size: 10 MB."; "Drop to upload background"; "Failed to load"; "Try again"; "Unsupported file format."; "Background image is too large. Choose a file smaller than 10 MB."; "Failed to upload background image. Try again."; "You've reached the maximum of {max} backgrounds. Remove one to add a new background."; "Failed to remove background image. Try again."; "Background image uploaded successfully."; "Background image replaced successfully."; "Background image removed."; "Replace background?"; "You can only have one custom background on the free tier. Picking a new one will replace your existing background."; "Unlock more backgrounds with {premiumProductName}"; "Upgrade to store up to 15 custom backgrounds and unlock HD video quality, higher frame rates, and more."; "Get {premiumProductName}"; "Something went wrong". **Ours** (no original): "Background effects aren't available right now. Your camera is fully blurred until you choose "No background"."
- **Privacy (spec §12):** no frame, mask or background is written by the effect; no path, file name or background id in clear in a log, a `Debug` output or `--record` output (ids as a short hash, as `flaxative_capture::camera::id_hash`); logs carry sizes, counts, kinds, timings and error kinds.
- **Goldens are never rendered on the host.** A UI task writes its scenes (code in `crates/flaxative-ui/tests/screenshots.rs`, the `CAMERA_BACKGROUND_SCREENS` const and its `camera_background_screens_are_in_the_suite_and_described` test in `screenshot_suite.rs`, a row each in `docs/screenshots/README.md`) and lists the new and the changed scene names in its report. It does **not** run `UPDATE_GOLDEN=1`. The main session draws the PNGs in the `fluxer-native-shots:u2204` container on lavapipe and commits them, with their copies in `docs/screenshots/`, before review. **The only existing goldens that may change** are `camera_preview`, `camera_preview_initializing`, `camera_preview_error`, `settings_camera_test` and their `light_` twins if they exist (the modal gains a row, Task 10). Because comparison tolerates 0.5 % of pixels, every small element has a behaviour test beside its scene (named in each task).
- **The gate, per task:** `cargo xtask ci` green locally (without `FLUXER_SCREENSHOT_TESTS`), plus `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings`. Tests that link FFmpeg need `eval "$(cargo xtask ffmpeg env)"` first; tests that run the real model need `FLUXER_ORT_DYLIB`, which `cargo xtask ci` sets.
- **Resource rules for agents:** at most **4 compiling agents across all workflows**, each with `CARGO_BUILD_JOBS=6 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0`. Check `free -g` (≥ 20 GB available) and the home volume (≥ 300 GB free) before a wave. One target dir per worktree, deleted at merge. No binaries or large logs in `/tmp` or the scratchpad.
- **Repository and branching:** the main session cuts **`feat-camera-backgrounds`** from `origin/settings` before Task 2 (the feature reaches nightlies whole, not row by row). Task branches `cb-<N>-<slug>` from `origin/feat-camera-backgrounds`, each in its own worktree with its own target dir. Agents commit on their own branch only: no push, no merge, no PR, no CI dispatch. The main session reviews, runs the gate, merges into `feat-camera-backgrounds` (`--no-ff`), and merges that into `settings` after Task 15. Never `git stash`.
- **CHANGELOG:** Task 15 adds the lines under `## Unreleased` → `### Highlights` (the feature lands whole): "Camera: blur your background or put a picture or a looping video behind you, from Camera preview. (#993)". Other tasks add none.
- **Registries are append-only; registration files take short additions and conflicts keep both sides:** `Effect`, `CoreEvent`, `UserAction`, `VoiceSettingChange`, `VideoKey`; `lib.rs`/`mod.rs`, READMEs, the workspace `Cargo.toml` members and `[workspace.dependencies]`, `apps/flaxative/src/account_link.rs` (`effect_name`), `crates/flaxative-ui/tests/{screenshots.rs,screenshot_suite.rs}`, `docs/parity/*`.

## Decisions made in the plan

1. **`Processor` is generic over nothing; it holds `Box<dyn Segmenter>`.** The runtime builds it with `OrtSegmenter` or, when that fails, with no segmenter at all (`Processor::unavailable()`), which is the fail-closed state from the first frame. Tests pass a fake.
2. **`Effect` carries no background source; `Processor::set_background(Option<Box<dyn BackgroundSource>>)` does.** `FxConfig { mode: Mode, strength: u8 }` with `Mode::{None, Blur, Custom}` is `Copy` and crosses the core boundary; the source is the runtime's.
3. **The stage's switch is an `AtomicU8` mode plus a mutex-guarded configuration** read by the stage's thread between frames. The capture thread reads only the atomic: `none` → today's path; anything else → the mailbox.
4. **The store's index is TOML** (`serde` + `toml`, both already used by `apps/flaxative`'s storage), one `[[background]]` table per entry.
5. **A still background is decoded by `image`** to RGBA once, cover-fitted and converted to I420 per frame size by `flaxative-camera-fx::background::Still`. The runtime hands it bytes, not a path.
6. **A video background is a `flaxative_media_playback::Player`** opened on the file's bytes (`MemorySource`, ≤ 10 MiB), looping, without an `AudioOut`; its `VideoOut` writes the latest frame into a slot that a `BackgroundSource` reads and cover-fits. It is opened when the configuration becomes `Custom` with a video and the camera's capture is open, and closed otherwise.
7. **The limit is resolved in the core** with `fluxer_proto::limits::resolve(config, "max_custom_backgrounds", traits, &BTreeSet::new())` for the front account, as `invites.rs:1725` does for `max_guilds`.
8. **The mask fixtures use integer generators**, as the voice-message waveform fixtures do: the script and the Rust test build the same input from a description, so no float differs between JS and Rust at the input. Outputs are compared as the bytes the original writes (`round(next × 255)`).
9. **The spike's code is not merged.** Its branch (`cb-1-spike-code`) keeps the probe; only the research document reaches `feat-camera-backgrounds`.

---

## Review Focus

1. **A raw frame leaves while a background is chosen.** At the camera's start (a frame before `Configure`), on a switch from `none`, while the session loads, on an inference error, when the custom file is gone, on a frame-size change, on a panic in the stage's thread (the thread must not die silently: a caught panic is `Unavailable`), when the mailbox is replaced. Pinned by `no_output_equals_its_input_while_an_effect_is_on` (Task 5), `configure_then_start_never_lets_a_raw_frame_out` and `a_panicking_segmenter_ends_in_the_full_blur` (Task 8).
2. **The capture thread waits for the effect.** A slow segmenter must cost the capture thread nothing and must add at most one frame of delay. Pinned by `the_capture_thread_never_blocks` and `a_slow_segmenter_drops_frames_latest_wins` (Task 8).
3. **The bus and the room disagree.** Both sinks must get the same frame object. Pinned by `bus_and_room_get_the_same_frame` (Task 8).
4. **A file the user picked hurts the client**: 4 GB named `.png`, a GIF with 100,000 frames, a 20,000 × 20,000 PNG of 2 kB, a truncated MP4, a path outside the store handed to delete. Pinned by `import_refusals` and `delete_refuses_outside_the_folder` (Task 9), `animation_limits` (Task 12).
5. **The mask is not the original's.** Pinned by `mask_matches_the_original` against the script's fixtures (Task 3).
6. **Read aloud breaks.** Moving `init_runtime` must change nothing for Kokoro. Pinned by read aloud's own tests, unchanged (Task 2).

## Dependency graph and waves

```text
Task ← depends on
1 ← —              6 ← 1 (verdict)       11 ← 6, 7, 10
2 ← 1 (verdict)    7 ← 1 (verdict)       12 ← 9
3 ← 1              8 ← 4, 5, 6           13 ← 12
4 ← 2, 3           9 ← 6, 7, 8           14 ← 11, 12
5 ← 3              10 ← 6                15 ← all
```

| Wave | Tasks | What lands |
|---|---|---|
| w0 | 1 | the spike: numbers and the verdict (gate) |
| w1 | 2, 3, 6, 7 | the shared ONNX crate; the pixel functions; the core's settings, ports and gallery rules; the bus key |
| w2 | 4, 5, 10 | the segmenter and the bundled model; the processor; the preview's Background row |
| w3 | 8, 11 | the stage in the camera runtime; the gallery modal |
| w4 | 9 | the store, stills end to end |
| w5 | 12 | animated GIF and WebP |
| w6 | 13, 14 | video backgrounds; the GIF picker in the gallery |
| w7 | 15 | end-to-end tests, acceptance checklist, parity, documents |

Tasks 4 and 5 share a crate and touch only `lib.rs`, `Cargo.toml` and the README in common (short additions). Tasks 8, 9, 12 (its runtime half) and 13 are all in `apps/flaxative` and are serialised by the graph. **Blur alone is complete after w3** (Tasks 1–8, 10): if the later waves slip, `feat-camera-backgrounds` can merge with the gallery showing "No background" and "Blur" only, provided Task 11 has landed with "Upload" disabled; that cut is the main session's call. Tasks 12, 13 and 14 are separable (D9, D10).

## File structure

New:
- `docs/superpowers/research/2026-12-06-camera-backgrounds-spike.md`
- `crates/flaxative-onnx/{Cargo.toml,README.md,src/lib.rs,tests/runtime.rs}`
- `crates/flaxative-camera-fx/{Cargo.toml,README.md}`; `src/{lib.rs,model.rs,segment.rs,mask.rs,blur.rs,composite.rs,input.rs,processor.rs}`; `src/background/{mod.rs,still.rs,animated.rs}`; `assets/{selfie_segmentation_256x256.onnx,NOTICE.txt}`; `tests/{mask.rs,pixels.rs,processor.rs,model.rs,backgrounds.rs}`
- `tools/camera-fx/{mask-fixtures.mjs,README.md}`; `fixtures/camera_fx/mask/*.json`
- `packaging/licenses/mediapipe-selfie-segmentation/NOTICE.txt`
- `crates/flaxative-core/src/voice/camera/backgrounds.rs`; `crates/flaxative-core/tests/{camera_backgrounds.rs,camera_background_settings.rs}`
- `apps/flaxative/src/camera_backgrounds_rt.rs`; `apps/flaxative/tests/{camera_backgrounds.rs,camera_background_store.rs}`
- `crates/flaxative-ui/src/screens/main/background_gallery.rs`; `crates/flaxative-ui/tests/{camera_background_row.rs,background_gallery.rs}`
- `docs/acceptance/camera-backgrounds.md`

---

### Camera backgrounds 1: the spike — model speed and composite cost (gate)

**Depends on:** — · **Crates:** none merged (a probe on branch `cb-1-spike-code`); the document on `cb-1-spike` · spec §10, §15

**Files:**
- Create: `docs/superpowers/research/2026-12-06-camera-backgrounds-spike.md` (the structure of `2026-12-04-read-aloud-spike.md`: the machine, the load on it, the files and their hashes, tables, the verdict)
- Probe (not merged): `spike/probe` on `cb-1-spike-code`, a small binary using `ort` and `flaxative-video`

The model is copied from the original's checkout (`fluxer_app/src/features/voice/utils/camera-effects/models/selfie_segmentation_256x256.onnx`); **nothing is downloaded**. Check its size (462,352) and SHA-256 (`3241ac4a…4531aad`, spec §0) first.

- [ ] **Step 1: The session.** With `FLUXER_ORT_DYLIB` pointing at the fetched library, as `cargo xtask ci` sets it (`xtask/src/onnxruntime.rs`, `add_host_env`; `xtask/README.md` says how to get the same environment by hand): load the model **from memory** (`commit_from_memory`); if `ort` rc.10 refuses that with `load-dynamic`, load from a file and say so. Record the input and output names, types and shapes; they must be spec §3.2's. Record load time and resident size after one run.
- [ ] **Step 2: Inference timing.** 1 warm-up, then 300 runs on a noise input, at 1, 2 and 3 intra-op threads (1 inter-op, no spinning, optimisation level 3): median, p95, maximum. Record the machine's 1-minute load during the runs; if it is above 4, wait or say that every number is under load.
- [ ] **Step 3: The pixel prototype.** Straight-line Rust for spec §9's steps on I420 at 640 × 360, 1280 × 720 and 1920 × 1080 (a test-pattern frame, a disc mask): model input, mask shaping, blur at strengths 0, 50, 100, composite with refinement. Time each step over 300 frames; also the composite at half resolution scaled up (the "Stop" fallback).
- [ ] **Step 4: A look at a mask** (optional, the spike's branch only): one CC0 portrait, its source and licence written in the document, the mask written as a PNG **on the spike branch only**; a sentence on the edge quality. And the synthetic figure of Task 4 (an ellipse on a trapezoid over noise): does the model answer "person" for it? Task 4's last assertion depends on this.
- [ ] **Step 5: The verdict**, by spec §10's rules, at the top of the document: **Go**, **Go, with the interval at 100 ms**, or **Stop**, with the table of targets against measurements, and every *(unverified)* of spec §15 that the spike settled.
- [ ] **Step 6: Commit** `docs: camera backgrounds spike (model speed, composite cost)` on `cb-1-spike`. If the verdict changes a value of the spec, amend the spec in the same commit (a dated "Amended" line at its top).

### Camera backgrounds 2: `flaxative-onnx`, the shared ONNX Runtime loader

**Depends on:** 1 (verdict) · **Crates:** `flaxative-onnx` (new), `flaxative-speech`, `apps/flaxative` — **serialised: it touches three crates because it moves code; nothing else may touch `speech_rt.rs` or `kokoro/session.rs` meanwhile** · spec §6.2, D3

**Files:**
- Create: `crates/flaxative-onnx/{Cargo.toml,README.md,src/lib.rs,tests/runtime.rs}`
- Modify: workspace `Cargo.toml` (member, `flaxative-onnx = { path = … }`), `crates/flaxative-speech/Cargo.toml` and `src/kokoro/session.rs` (`init_runtime` becomes a call to `flaxative_onnx::init_runtime`, its error mapped to `SessionError::Runtime`; the function stays `pub` there so no caller changes), `apps/flaxative/src/speech_rt.rs` (`ort_library()` becomes `flaxative_onnx::library_path()`), `crates/flaxative-speech/README.md`

**Interfaces:**
```rust
// flaxative-onnx
pub const DYLIB_ENV: &str = "FLUXER_ORT_DYLIB";
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("ONNX Runtime unavailable: {0}")]
pub struct RuntimeError(pub String);
/// `FLUXER_ORT_DYLIB`, else the packaged library next to the executable (as speech_rt.rs:905-924).
pub fn library_path() -> std::path::PathBuf;
/// Loads the library once for the process; idempotent; a load panic of `ort` is caught.
pub fn init_runtime(library: Option<&std::path::Path>) -> Result<(), RuntimeError>;
pub const INTRA_THREADS: usize = 2;
/// A session builder with the house settings (level 3, 2 intra, 1 inter, no spinning).
pub fn session_builder() -> Result<ort::session::builder::SessionBuilder, RuntimeError>;
```

- [ ] **Step 1: Failing tests** in `tests/runtime.rs`: `a_missing_library_is_an_error_not_a_panic`; `initialising_twice_is_fine` (runs where `FLUXER_ORT_DYLIB` is set, else prints a skip line); `the_environment_variable_wins`.
- [ ] **Step 2: Run** `cargo test -p flaxative-onnx` → FAIL.
- [ ] **Step 3: Move** the body of `init_runtime` and of `ort_library` (the runtime's name becomes `flaxative`); Kokoro's `Session::load` uses `session_builder()`.
- [ ] **Step 4: Run** `cargo test -p flaxative-onnx -p flaxative-speech -p flaxative` → PASS, with read aloud's tests **unchanged** (a changed read aloud test is a finding).
- [ ] **Step 5:** Gate. **Commit** `refactor(onnx): one loader for ONNX Runtime, shared by speech and camera effects`.

### Camera backgrounds 3: `flaxative-camera-fx` — the pixels

**Depends on:** 1 · **Crates:** `flaxative-camera-fx` (new; and `tools/`, `fixtures/`) · spec §3.3, §3.4, §9

**Files:**
- Create: `crates/flaxative-camera-fx/{Cargo.toml,README.md,src/lib.rs,src/mask.rs,src/blur.rs,src/composite.rs,src/input.rs,src/background/{mod.rs,still.rs}}`, `tests/{mask.rs,pixels.rs,backgrounds.rs}`, `tools/camera-fx/{mask-fixtures.mjs,README.md}`, `fixtures/camera_fx/mask/*.json`
- Modify: workspace `Cargo.toml` (member and path dependency)

**Interfaces:**
```rust
pub const EDGE: usize = 256;                      // SEG_INPUT_EDGE
// input.rs
/// I420 (any strides) → `[3 × 256 × 256]` RGB in 0..=1, NCHW, stretched, BT.601 limited → full.
pub fn model_input(frame: &VideoFrame, out: &mut [f32]) -> Result<(), FrameError>;
// mask.rs — the constants of WebCameraEffectMask.ts:3-15, each a pub const with its line
pub struct MaskState { /* previous: [f32; EDGE*EDGE], primed */ }
impl MaskState {
    pub fn new() -> Self;
    pub fn reset(&mut self);
    /// writeShapedMask: `alphas` (EDGE²) → `mask` (EDGE² bytes), updating the previous mask.
    pub fn shape(&mut self, alphas: &[f32], mask: &mut [u8]);
}
/// The refined alpha (0..=255) at luma position (x, y) of a `w × h` frame (refiner shader).
pub fn refined_alpha(mask: &[u8], guide: &Guide<'_>, x: u32, y: u32, w: u32, h: u32) -> u8;
// blur.rs
pub fn blur_pixels(strength: u8) -> u32;          // round(4 + s/100 × 16), s clamped to 100
pub struct Blur { /* scratch per size */ }
impl Blur { pub fn apply(&mut self, frame: &VideoFrame, sigma_px: u32) -> Planes; }
// composite.rs
/// out = bg + alpha × (frame − bg) on Y, U, V; rows fully 0 or fully 1 are copied.
pub fn composite(frame: &VideoFrame, background: &Planes, mask: &[u8]) -> VideoFrame;
// background/mod.rs, still.rs
pub trait BackgroundSource: Send {
    fn frame(&mut self, at: std::time::Duration, width: u32, height: u32) -> Option<Planes>;
}
pub fn cover(src: (u32, u32), dst: (u32, u32)) -> CoverRect;   // scale = max(W/w, H/h), centred
pub struct Still { /* rgba, cached I420 per size */ }
impl Still { pub fn decode(bytes: &[u8]) -> Result<Self, BackgroundError>; }
impl BackgroundSource for Still { .. }
```
`Planes` is a tightly packed I420 triple with its size (it becomes a `VideoFrame` without copying).

- [ ] **Step 1: The fixture script.** `mask-fixtures.mjs` copies `writeShapedMask` (`WebSelfieSegmenter.ts:241-305`) and `shapeWebCameraEffectMaskAlpha` line for line, builds inputs from descriptions (Decision 8: `zeros`, `ones`, `disc { cx, cy, r }`, `disc_with_speckle_and_hole`, `ramp`, `lcg { seed }`, and two-frame cases `still` and `moved { dx }`), and writes one JSON per case with the description and the base64 of the mask bytes after each frame. Run `node tools/camera-fx/mask-fixtures.mjs`; commit the output and a README saying how to regenerate.
- [ ] **Step 2: Failing tests.**
  - `tests/mask.rs`: `mask_matches_the_original` (every fixture, byte for byte, frame by frame); `reset_forgets_the_previous_mask`; proptest `shape_never_panics_and_stays_in_range`.
  - `tests/pixels.rs`: `model_input_is_rgb_0_to_1_nchw` (a frame of one colour gives that colour in each channel plane; limited-range black and white map to 0 and 1 within 1/255); `model_input_handles_strides_and_odd_sizes`; `blur_pixels_at_0_50_100` (4, 12, 20); `an_impulse_spreads_like_a_gaussian` (width within 10 % at σ 4, 12, 20, at 720 and 1080 rows); `a_flat_plane_stays_flat`; `borders_do_not_darken`; `mask_one_is_the_frame_mask_zero_is_the_background` (all three planes, 1 × 1, 2 × 2, 641 × 361); `the_band_is_monotone`; `refinement_follows_a_luma_edge`; `uniform_rows_are_copied`; proptest `composite_never_panics`.
  - `tests/backgrounds.rs`: `cover_fit_on_wider_taller_and_equal`; `a_still_converts_once_per_size`; `a_still_that_does_not_decode_is_an_error`; `a_huge_still_is_refused` (edge > 8192, or > 32,000,000 pixels, from the header, before decoding the pixels).
- [ ] **Step 3: Run** `cargo test -p flaxative-camera-fx` → FAIL.
- [ ] **Step 4: Implement**, following spec §9. No allocation per frame after the first of a size (scratch in `Blur` and in the caller). If Task 1 moved a parameter (the blur's downscale, half-resolution composite), follow the amended spec.
- [ ] **Step 5: Run** → PASS; gate.
- [ ] **Step 6: Commit** `feat(camera-fx): mask shaping, blur, composite and still backgrounds`.

### Camera backgrounds 4: `flaxative-camera-fx` — the bundled model and the segmenter

**Depends on:** 2, 3 · **Crates:** `flaxative-camera-fx` (and `packaging/`, `xtask` for the licence file, `docs/guides/licences.md`) · spec §3.2, §6, D1, D2

**Files:**
- Create: `crates/flaxative-camera-fx/assets/selfie_segmentation_256x256.onnx` (copied byte for byte from the original's checkout, never downloaded), `assets/NOTICE.txt` (the original's `models/NOTICE.txt`, plus the path it was copied from and the commit), `src/{model.rs,segment.rs}`, `tests/model.rs`, `packaging/licenses/mediapipe-selfie-segmentation/NOTICE.txt`
- Modify: `crates/flaxative-camera-fx/{Cargo.toml (flaxative-onnx, ort),src/lib.rs,README.md}`, `xtask/src/package.rs` (`stage_licenses` copies the new notice; its test in `xtask/tests/package.rs`), `docs/guides/licences.md` (an entry after Kokoro's), `.gitattributes` if the repository marks binaries there

**Interfaces:**
```rust
// model.rs
pub const MODEL: &[u8] = include_bytes!("../assets/selfie_segmentation_256x256.onnx");
pub const MODEL_SIZE: usize = 462_352;
pub const MODEL_SHA256: &str = "3241ac4ad8aa35bdaf33946776db29f7c283a413aa0b0dacb9483594b4531aad";
pub const INPUT_NAME: &str = "pixel_values";
pub const OUTPUT_NAME: &str = "alphas";
// segment.rs
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SegmentError { Runtime(String), Model(String), Run(String), Shape }
pub trait Segmenter: Send {
    fn segment(&mut self, input: &[f32], alphas: &mut [f32]) -> Result<(), SegmentError>;
}
pub struct OrtSegmenter { /* session, input buffer */ }     // Debug: "OrtSegmenter"
impl OrtSegmenter {
    /// `flaxative_onnx::init_runtime(library)`, the session from `MODEL`, one warm-up run.
    pub fn load(library: Option<&std::path::Path>) -> Result<Self, SegmentError>;
}
```

- [ ] **Step 1: Failing tests** in `tests/model.rs`: `the_model_is_the_pinned_file` (size and SHA-256 of `MODEL`; uses `sha2`, a dev-dependency already in the workspace); `the_notice_names_the_source_and_the_licence`; and, where `FLUXER_ORT_DYLIB` is set (else one printed skip line each): `the_model_loads_and_has_the_expected_tensors`, `output_is_256_square_in_0_to_1`, `two_runs_on_one_input_are_equal`, `a_wrong_input_length_is_an_error`, `a_missing_library_is_an_error` (a path that does not exist → `SegmentError::Runtime`, no panic), and `the_synthetic_figure_is_mostly_person` (the figure of spec §15: mean alpha inside the figure > 0.6, outside < 0.3) **only if Task 1, Step 4 says the model sees it**; otherwise leave the test out and say so in the README.
- [ ] **Step 2: Run** → FAIL.
- [ ] **Step 3: Implement.** The session from memory (or, if Task 1 found that impossible, from a file written once to the cache directory by the runtime: then `load` takes the model's path and the runtime writes `MODEL` there with its hash checked; say so in the README). The output tensor's shape is checked before it is read.
- [ ] **Step 4: Run** → PASS; `cargo deny check` green (no new crate); the package test sees the notice.
- [ ] **Step 5: Commit** `feat(camera-fx): the bundled selfie segmentation model and its ONNX session`.

### Camera backgrounds 5: `flaxative-camera-fx` — the processor

**Depends on:** 3 · **Crates:** `flaxative-camera-fx` · spec §5.5, §8.1, §10

**Files:**
- Create: `crates/flaxative-camera-fx/src/processor.rs`, `tests/processor.rs`
- Modify: `src/lib.rs`, `README.md`. If Task 4 has not merged, declare the `Segmenter` trait here in `segment.rs` exactly as Task 4's Interfaces say; the merge keeps one copy.

**Interfaces:**
```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum Mode { None, Blur, Custom }
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub struct FxConfig { pub mode: Mode, pub strength: u8 }
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum Health { Ok, Unavailable }
#[derive(Clone, Copy, Debug, PartialEq)] pub struct Timing { pub total_ms: f32, pub segmented: bool, pub mask_interval_ms: u32 }
pub struct Output { pub frame: VideoFrame, pub health: Health, pub timing: Timing }
pub const MIN_SEGMENT_INTERVAL_MS: u32 = 50;      // 100 if Task 1 said so
pub const MAX_SEGMENT_INTERVAL_MS: u32 = 200;
pub const MASK_KEPT_AFTER_FAILURE_FRAMES: u32 = 15;
pub const UNAVAILABLE_BLUR_PX: u32 = 20;
pub struct Processor { .. }                        // Debug hides buffers
impl Processor {
    pub fn new(segmenter: Box<dyn Segmenter>) -> Self;
    pub fn unavailable() -> Self;                  // no segmenter: fail closed from frame one
    pub fn configure(&mut self, config: FxConfig);
    pub fn set_background(&mut self, source: Option<Box<dyn BackgroundSource>>);
    /// `now` is monotonic time from the caller; `elapsed_ms` of the previous call feeds the governor.
    pub fn process(&mut self, frame: &VideoFrame, now: std::time::Duration) -> Output;
}
```
`process` with `Mode::None` returns the frame's own planes (the same `Arc`s). With an effect on it **never** returns the input's planes.

- [ ] **Step 1: Failing tests** in `tests/processor.rs`, with `FakeSegmenter` (a fixed disc; scripted failures and delays through a fake clock passed as `now`):
  - `none_returns_the_same_arcs`.
  - `before_the_first_mask_the_output_is_the_background_only` (blur: equals `Blur::apply` of the frame; custom: equals the source's frame).
  - `blur_keeps_the_person_and_blurs_the_rest`; `custom_shows_the_source_behind_the_person`.
  - `segmentation_runs_at_most_every_50_ms` (frames at 33 ms: inference on every second frame).
  - `a_failed_inference_keeps_the_mask_for_15_frames_then_full_blur` → `Health::Unavailable`, output equals the 20 px blur of the whole frame, for both modes.
  - `unavailable_processor_blurs_everything_from_the_first_frame`.
  - `a_custom_source_that_returns_none_is_unavailable`.
  - `a_size_change_resets_the_mask_and_shows_background_only_once`.
  - `switching_from_none_resets_the_mask`; `changing_strength_keeps_the_mask`.
  - `the_governor_doubles_and_halves` (median of 30 above 60 % of the interval → 100 → 200, never above; under 30 % for 300 frames → back).
  - `configure_none_after_unavailable_returns_raw_frames` (the user's explicit way back).
  - `reconfiguring_an_effect_retries_once` (a new `configure` with an effect clears the failure count).
  - proptest `no_output_equals_its_input_while_an_effect_is_on`: random sequences of noise frames (random sizes among three), scripted failures, configuration changes among `Blur` and `Custom`; no output's Y plane equals its input's.
  - `debug_shows_no_pixels`.
- [ ] **Step 2: Run** → FAIL. **Step 3: Implement.** **Step 4: Run** → PASS; gate.
- [ ] **Step 5: Commit** `feat(camera-fx): the processor (cadence, governor, never the raw frame)`.

### Camera backgrounds 6: `flaxative-core` — the settings, the ports and the gallery's rules

**Depends on:** 1 (verdict) · **Crates:** `flaxative-core`, with two one-line companions that make it **serialised**: `fluxer-proto` (`MAX_CUSTOM_BACKGROUNDS` and its default) and `flaxative-platform`'s tests (`tests/support/every_field_set.rs`, `tests/settings.rs`) · spec §5.1, §5.3, §5.5, §8.3, D6, D8

**Files:**
- Create: `crates/flaxative-core/src/voice/camera/backgrounds.rs`, `crates/flaxative-core/tests/{camera_backgrounds.rs,camera_background_settings.rs}`
- Modify: `crates/flaxative-core/src/voice/settings.rs` (`VideoSettings`, `VoiceSettingChange`, the stored keys at `:1155` and `:1395`), `voice/camera/{mod.rs,own.rs,ports.rs}`, `src/{effect.rs,event.rs,machine/…}` (the machine's voice state gains `backgrounds`), `crates/fluxer-proto/src/limits.rs` (`pub const MAX_CUSTOM_BACKGROUNDS: &str = "max_custom_backgrounds";`, `default_limit` → `Some(1.0)`), `crates/flaxative-platform/tests/support/every_field_set.rs`, `apps/flaxative/src/account_link.rs` (`effect_name`: `"camera_fx"`; the effect is otherwise ignored until Task 8), READMEs

**Interfaces:**
```rust
// voice/settings.rs
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum CameraBackground { None, Blur, Image(BackgroundId) }   // stored: "none" | "blur" | id
pub const BLUR_STRENGTH_DEFAULT: u8 = 50;
pub const BLUR_STRENGTH_MAX: u8 = 100;
// VideoSettings { .., pub background: CameraBackground, pub background_blur_strength: u8 }
// VoiceSettingChange::{CameraBackground(CameraBackground), BackgroundBlurStrength(u8)}
// voice/camera/backgrounds.rs
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)] pub struct BackgroundId(pub String); // Debug: short hash
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)] pub enum MediaKind { Static, Animated, Video }
#[derive(Clone, Debug, PartialEq, Eq)] pub struct BackgroundEntry { pub id: BackgroundId, pub created_at_ms: u64, pub kind: MediaKind }
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum FxMode { None, Blur, Custom }
#[derive(Clone, Debug, PartialEq, Eq)] pub struct FxConfig { pub mode: FxMode, pub strength: u8, pub image: Option<BackgroundId> }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)] pub enum FxState { #[default] Off, Ready, Unavailable }
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum ImportFailure { Unsupported, TooLarge, Failed }
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CameraFxCommand { Configure(FxConfig), List, Import { file: FileRef }, Replace { old: BackgroundId, file: FileRef }, Delete(BackgroundId) }
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CameraFxEvent { Listed(Vec<BackgroundEntry>), Imported { entry: BackgroundEntry, replaced: bool }, ImportFailed(ImportFailure), Deleted(BackgroundId), DeleteFailed, State(FxState) }
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackgroundAction { OpenGallery, CloseGallery, Select(CameraBackground), Add(FileRef), ConfirmReplace, CancelReplace, Remove(BackgroundId), DismissNotice }
pub enum GalleryNotice { Error(&'static str /* or String with {max} */), Toast(&'static str), ConfirmReplace }
pub struct Backgrounds { pub entries: Vec<BackgroundEntry>, pub gallery_open: bool, pub notice: Option<GalleryNotice>, pub fx: FxState, .. }
pub fn effective_background(settings: &VideoSettings, entries: &[BackgroundEntry]) -> CameraBackground; // unknown id → None
pub fn max_backgrounds(app: &App) -> u32;                      // Decision 7
pub const UNAVAILABLE: &str = "Background effects aren't available right now. Your camera is fully blurred until you choose \"No background\".";
```
`Effect::CameraFx(CameraFxCommand)`, `CoreEvent::CameraFx(CameraFxEvent)`, `UserAction::CameraBackground(BackgroundAction)`.

- [ ] **Step 1: Failing tests.**
  - `camera_background_settings.rs`: `defaults_are_none_and_50`; `stored_round_trip` (`none`, `blur`, an id; strength); `strength_is_clamped_on_load_and_on_change` (200 → 100; a text value → 50); `an_unknown_stored_id_reads_as_none_and_stays_stored`.
  - `camera_backgrounds.rs`: `configure_is_emitted_on_every_change_of_the_two_settings` (only while the capture is open: preview or on); `configure_precedes_start` (opening the preview, turning on from the shortcut, a device change: the effects list has `CameraFx(Configure)` before `Camera(Start)`); `nothing_is_configured_while_the_camera_is_closed`; `list_is_asked_at_login_and_when_the_gallery_opens`; `select_stores_the_id_and_closes_the_gallery`; `add_under_the_limit_imports`; `add_at_limit_one_asks_to_replace_then_replaces`; `add_at_a_higher_limit_shows_the_maximum_message` (with `{max}`); `imported_selects_the_new_background_and_toasts` (uploaded / replaced); `import_failures_show_their_messages` (the three); `remove_deletes_and_toasts`; `removing_the_selected_background_selects_none`; `delete_failed_shows_its_message`; `entries_above_a_lowered_limit_stay_selectable`; `listed_entries_are_newest_first`; `unavailable_is_noticed_once_per_camera_session` (preview line; a toast when live with the preview closed; not again until the camera closes); `the_limit_falls_back_to_one`; `debug_of_an_id_is_a_hash`.
  - `fluxer-proto`: `default_limit("max_custom_backgrounds") == Some(1.0)`.
- [ ] **Step 2: Run** → FAIL. **Step 3: Implement.** **Step 4: Run** → PASS, with the existing camera tests (`camera_own.rs`, `camera_ports.rs`) passing; where they compare whole effect lists, a `Configure(none)` before `Start` is the one expected change — list each changed assertion in the report.
- [ ] **Step 5:** Gate. **Commit** `feat(core): camera background settings, the gallery's rules and the effect ports`.

### Camera backgrounds 7: `flaxative-video` — the gallery's bus key

**Depends on:** 1 (verdict) · **Crates:** `flaxative-video` · spec §5.3, D15 · label `good-first-task`

**Files:** Modify `crates/flaxative-video/src/bus.rs` (`VideoKey::CameraBackground { id: String }`, documented: a custom background's thumbnail, published by the runtime's store, never sent to the room), its tests, `README.md`; any exhaustive `match` on `VideoKey` in the workspace (`grep -rn "VideoKey::" crates apps`).

- [ ] **Step 1: Failing test** `camera_background_keys_are_distinct_and_removable`. **Step 2:** FAIL → implement → PASS; the workspace builds. **Step 3:** Gate. **Commit** `feat(video): a bus key for camera background thumbnails`.

### Camera backgrounds 8: `apps/flaxative` — the effect's stage in the camera runtime

**Depends on:** 4, 5, 6 · **Crates:** `apps/flaxative` · spec §5.4, §5.5, §8.2, Review Focus 1–3

**Files:**
- Modify: `apps/flaxative/src/camera_rt.rs` (the module doc's diagram; `FrameFilter` and `Identity` are replaced by `FxStage`; `frame_sink` hands frames to it), `src/runtime.rs` (`Effect::CameraFx(Configure)` → `CameraRuntime::configure`; `CoreEvent::CameraFx(State)` back; a `with_segmenter_factory` hook beside `with_camera_backend` for tests), `src/account_link.rs`, `src/debug_info.rs` (a line "camera effects: ONNX Runtime <found | missing>", from `library_path().is_file()`, loading nothing), `Cargo.toml`, `README.md`
- Create: `apps/flaxative/tests/camera_backgrounds.rs`

**Interfaces:**
```rust
pub(crate) type SegmenterFactory = Arc<dyn Fn() -> Result<Box<dyn Segmenter>, SegmentError> + Send + Sync>;
pub(crate) struct FxStage { .. }
impl FxStage {
    pub(crate) fn new(factory: SegmenterFactory, sinks: Sinks, events: Sink) -> Self;
    /// Applied at once on the caller's thread (Decision 3). Starts the thread on the first effect.
    pub(crate) fn configure(&self, config: FxConfig, background: Option<Box<dyn BackgroundSource>>);
    /// From the capture thread: never blocks. `None` mode → the sinks directly.
    pub(crate) fn push(&self, frame: VideoFrame);
    pub(crate) fn capture_stopped(&self);          // drops the waiting frame, resets the mask
}
```
The stage's thread is named `flaxative-camera-fx`. Its body runs under `catch_unwind`: a panic sets the processor to `Processor::unavailable()` and reports `Unavailable`. The segmenter is made on that thread on the first effect; a factory error is `Processor::unavailable()`. Custom backgrounds are `None` until Task 9 (a `Custom` configuration without a source is `Unavailable`, by Task 5's rule).

- [ ] **Step 1: Failing tests** in `tests/camera_backgrounds.rs` (the fake camera; frames carry a marker: a 16 × 16 checker of pure black and white in a corner, which no blur leaves intact; `FakeSegmenter` injected through the factory):
  - `none_takes_todays_path` (the frame on the bus is the camera's `Arc`s; no stage thread exists).
  - `bus_and_room_get_the_same_frame` (published: the frame pushed to the voice session is the bus's).
  - `blur_reaches_the_bus_and_the_room` (marker gone from the background corner, the disc's centre intact).
  - `configure_then_start_never_lets_a_raw_frame_out` (every frame seen by either sink after `Configure(blur)` has no intact marker; run with the session factory delayed by 300 ms).
  - `a_change_while_live_takes_effect_by_the_next_frame` (strength; blur → none → blur).
  - `the_capture_thread_never_blocks` (a segmenter that sleeps 200 ms: `push` returns in under 2 ms each time).
  - `a_slow_segmenter_drops_frames_latest_wins` (outputs are fewer than inputs; timestamps strictly increase; the last input is the last output).
  - `a_failing_factory_ends_in_the_full_blur_and_one_unavailable_event`.
  - `a_panicking_segmenter_ends_in_the_full_blur`.
  - `stop_removes_the_bus_key_and_no_frame_follows` (the existing rule, with a frame in the mailbox).
  - `logs_hold_no_pixels_paths_or_ids` (captured log of a run).
  - With `FLUXER_ORT_DYLIB`: `the_real_segmenter_runs_end_to_end` (test pattern in, a frame out, `State(Ready)`).
- [ ] **Step 2: Run** `cargo test -p flaxative --features devserver --test camera_backgrounds` → FAIL.
- [ ] **Step 3: Implement.** The mailbox is a `Mutex<Option<VideoFrame>>` and a `Condvar` (a held lock is a pointer swap). The timing line every 10 s (spec §8.2).
- [ ] **Step 4: Run** → PASS, with `camera_runtime.rs` and `camera_acceptance.rs` unchanged and passing. Gate.
- [ ] **Step 5: Commit** `feat(camera): background effects run behind the frame seam, on their own thread`.

### Camera backgrounds 9: `apps/flaxative` — the store, thumbnails and still backgrounds

**Depends on:** 6, 7, 8 · **Crates:** `apps/flaxative` (and one accessor in `flaxative-platform`: `Paths::camera_backgrounds_dir()`, beside `natural_voice_dir`, **serialised**) · spec §7, §5.3, Review Focus 4

**Files:**
- Create: `apps/flaxative/src/camera_backgrounds_rt.rs`, `apps/flaxative/tests/camera_background_store.rs`
- Modify: `src/runtime.rs` (the remaining `CameraFxCommand`s; `Configure` with `image` resolves the entry to a `BackgroundSource`), `src/lib.rs`, `crates/flaxative-platform/src/paths.rs`, README

**Interfaces:**
```rust
pub(crate) struct BackgroundStore { .. }           // Debug: "BackgroundStore(<n> entries)"
impl BackgroundStore {
    pub(crate) fn open(dir: PathBuf) -> Self;      // reads index.toml, sweeps strays, drops entries without a file
    pub(crate) fn list(&self) -> Vec<BackgroundEntry>;
    pub(crate) fn import(&mut self, source: &FileSource, now_ms: u64) -> Result<BackgroundEntry, ImportFailure>;
    pub(crate) fn delete(&mut self, id: &BackgroundId) -> Result<(), ()>;
    pub(crate) fn bytes(&self, id: &BackgroundId) -> Option<(MediaKind, Arc<[u8]>)>;
    pub(crate) fn thumbnail(&self, id: &BackgroundId) -> Option<VideoFrame>;   // first frame, covering 320 × 180
}
pub(crate) fn sniff(head: &[u8]) -> Option<Sniffed>;   // Jpeg | Png | Gif | WebP { animated } | Mp4 | WebM
```
Import and thumbnails run on the blocking pool; events go back through the runtime's sink. Thumbnails are published on `VideoKey::CameraBackground { id }` after `Listed` and after `Imported`, and removed on `Deleted`. Until Tasks 12 and 13, an animated file plays its first frame and an MP4 or WebM is `ImportFailure::Unsupported`.

- [ ] **Step 1: Failing tests** in `tests/camera_background_store.rs` (a temporary directory; generated PNG, JPEG, GIF and WebP bytes from `image`; no network):
  - `import_list_delete_round_trip`; `the_index_survives_a_reopen`; `a_stray_file_is_swept_and_an_entry_without_a_file_is_dropped`; `a_torn_index_is_an_empty_gallery_not_a_panic`.
  - `import_refusals`: 10 MiB + 1 byte → `TooLarge` without reading it (a sparse file); text named `.png` → `Unsupported`; a PNG named `.txt` → accepted (bytes decide); a truncated JPEG → `Unsupported`; a 20,000 × 20,000 PNG header → `Unsupported` before decoding; an MP4 → `Unsupported` (until Task 13).
  - `files_are_private` (`#[cfg(unix)]`, mode 0600) and `ids_are_16_hex_digits`.
  - `delete_refuses_outside_the_folder` (an id with `..`, an id not in the index).
  - `thumbnails_appear_on_and_leave_the_bus`.
  - `a_custom_background_reaches_the_room` (fake camera, fake segmenter: the background's colour in the corner, the disc intact).
  - `a_selected_background_whose_file_is_gone_is_unavailable_not_raw`.
  - `replace_removes_the_old_one_only_after_the_new_one_is_stored`.
  - `logs_and_debug_hold_no_path_name_or_id`.
- [ ] **Step 2: Run** → FAIL. **Step 3: Implement** (Decisions 4, 5). **Step 4: Run** → PASS; gate.
- [ ] **Step 5: Commit** `feat(camera): the custom background store and still backgrounds`.

### Camera backgrounds 10: `flaxative-ui` — the Background row in Camera preview

**Depends on:** 6 · **Crates:** `flaxative-ui` · spec §3.6, §5.2, §5.5, D11

**Files:**
- Modify: `crates/flaxative-ui/src/screens/main/camera_preview.rs` (the module doc's drawing; `PreviewModel` gains `background: BackgroundRow`), `screens/settings/search_keywords.rs` (the row "Start camera test and configure effects" gains `["Background", "Blur", "Virtual background", "Camera effects"]`, marked as this client's own keywords), `tests/{screenshots.rs,screenshot_suite.rs,settings_search.rs}`, `docs/screenshots/README.md`
- Create: `crates/flaxative-ui/tests/camera_background_row.rs`

**Interfaces:**
```rust
pub const BACKGROUND: &str = "Background";                 // CameraPreviewModal.tsx:717
pub const CHANGE_BACKGROUND: &str = "Change background";   // :730
pub const BLUR_STRENGTH: &str = "Blur strength";           // :76
pub const RESET_SLIDER: &str = "Reset slider to default value";
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackgroundRow { pub slider: Option<u8>, pub unavailable: bool }
```
The slider is the settings' slider widget (0–100, step 1, the value as "50%"), sending `VoiceSettingChange::BackgroundBlurStrength` on every change; the reset button sends 50. "Change background" sends `BackgroundAction::OpenGallery`. `unavailable` draws `backgrounds::UNAVAILABLE` under the row in the modal's error colour.

- [ ] **Step 1: Failing tests** in `tests/camera_background_row.rs`: `the_row_is_in_both_uses_of_the_modal`; `the_slider_shows_only_for_blur`; `the_slider_sends_its_value_and_reset_sends_50`; `change_background_opens_the_gallery`; `the_unavailable_line_shows_when_the_store_says_so`; `the_row_is_there_while_initializing_and_on_error`; in `settings_search.rs`: `searching_background_finds_the_camera_test`.
- [ ] **Step 2: Scenes** (`CAMERA_BACKGROUND_SCREENS`): `camera_preview_background`, `camera_preview_blur`, `light_camera_preview_blur`, `camera_preview_effects_unavailable`. The picture in the scenes is a fixed frame on the bus. **Changed goldens** to list in the report: `camera_preview`, `camera_preview_initializing`, `camera_preview_error`, `settings_camera_test`.
- [ ] **Step 3–5:** FAIL → implement (dimensions from `CameraPreviewModal.module.css`, named in doc comments as the file's other constants are) → PASS → gate.
- [ ] **Step 6: Commit** `feat(ui): the Background row and blur strength in Camera preview`.

### Camera backgrounds 11: `flaxative-ui` — the "Choose background" gallery

**Depends on:** 6, 7, 10 · **Crates:** `flaxative-ui` · spec §3.6, §5.3

**Files:**
- Create: `crates/flaxative-ui/src/screens/main/background_gallery.rs`, `crates/flaxative-ui/tests/background_gallery.rs`
- Modify: `screens/main/{mod.rs,camera_preview.rs}` and `screens/settings/mod.rs` (the gallery is drawn over the preview in both places the preview is drawn), `app.rs` (dropped files go to the gallery while it is open; toasts), `theme/icons.rs` only if an icon is missing (`EyeSlash`, `Sparkle`, `Plus`, `Trash`, `ArrowsClockwise`, `Gif`, `Check`, `Image`: check first; a missing Phosphor SVG is vendored under the existing licence file), `tests/{screenshots.rs,screenshot_suite.rs}`, `docs/screenshots/README.md`

**Interfaces:**
```rust
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tile { None, Blur, Upload { replace: bool }, Custom { id: BackgroundId, kind: MediaKind } }
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Layout { One { custom: Option<BackgroundId> }, Grid }
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GalleryModel { pub layout: Layout, pub tiles: Vec<Tile>, pub selected: CameraBackground, pub count: u32, pub max: u32, pub upsell: Option<String>, pub notice: Option<NoticeView>, pub dropping: bool }
pub fn model(app: &App) -> Option<GalleryModel>;           // None while the gallery is closed
pub fn counter(count: u32, max: u32) -> String;            // "1 / 15 custom backgrounds", "1 / 1 custom background"
pub const ACCEPTED_EXTENSIONS: [&str; 7] = ["jpg", "jpeg", "png", "gif", "webp", "mp4", "webm"];
```
A custom tile is the `video` widget on `VideoKey::CameraBackground { id }` (cover); without a frame on the bus it shows "Failed to load" and "Try again" (which sends `BackgroundAction::OpenGallery` again, asking for the list). Upload: `Dialogs::pick_filtered(false, …)` through `Task::perform`, then `BackgroundAction::Add`. The GIF tile and the two GIF actions are **not** drawn by this task (Task 14).

- [ ] **Step 1: Failing tests** in `tests/background_gallery.rs`: `limit_one_empty_shows_the_placeholder_and_the_two_built_ins`; `limit_one_set_shows_replace_and_remove`; `the_grid_lists_built_ins_then_customs_newest_first`; `the_selected_tile_has_the_check`; `picking_a_tile_selects_and_closes`; `upload_opens_the_filtered_dialog_and_adds_the_file`; `a_drop_adds_only_the_first_file`; `trash_and_the_context_menu_remove`; `the_counter_is_singular_and_plural`; `the_upsell_shows_only_at_limit_one_where_premium_is_shown`; `the_replace_confirm_has_its_three_strings`; `every_error_and_toast_is_shown_with_its_text`; `a_tile_without_a_frame_says_failed_to_load`; `escape_closes_the_gallery_not_the_preview`.
- [ ] **Step 2: Scenes:** `background_gallery_one`, `background_gallery_one_set`, `background_gallery`, `light_background_gallery`, `background_gallery_drop`, `background_gallery_tile_failed`, `background_replace_confirm`. Thumbnails are test-pattern frames.
- [ ] **Step 3–5:** FAIL → implement (dimensions from `BackgroundImageGalleryModal.module.css`) → PASS → gate.
- [ ] **Step 6: Commit** `feat(ui): the Choose background gallery`.

### Camera backgrounds 12: animated backgrounds (GIF, animated WebP)

**Depends on:** 9 · **Crates:** `flaxative-camera-fx` then `apps/flaxative` — **serialised, two crates, one agent, two commits** · spec §3.5, §7, D9

**Files:**
- Create: `crates/flaxative-camera-fx/src/background/animated.rs`; tests added to `tests/backgrounds.rs`
- Modify: `apps/flaxative/src/camera_backgrounds_rt.rs` (kind `Animated` → `Animated::open(bytes)`), `tests/camera_background_store.rs`

**Interfaces:**
```rust
pub const MAX_FRAMES: usize = 300;
pub const MAX_TOTAL_PIXELS: u64 = 32_000_000;
pub const MAX_DURATION: Duration = Duration::from_secs(60);
pub const DELAY_MIN: Duration = Duration::from_millis(20);
pub const DELAY_MAX: Duration = Duration::from_secs(10);
pub struct Animated { .. }
impl Animated { pub fn open(bytes: Arc<[u8]>) -> Result<Self, BackgroundError>; }
impl BackgroundSource for Animated { .. }      // the frame at `at` modulo the total; decodes forward, reopens at the loop
pub fn webp_is_animated(head: &[u8]) -> bool;  // VP8X animation flag or an ANMF chunk
```
One scan at `open` reads delays and sizes and applies the limits (frames beyond a limit are cut off; the animation loops over what is kept). Playback decodes forward and keeps at most two frames; it never holds the whole animation.

- [ ] **Step 1: Failing tests:** `the_frame_at_a_time_follows_the_delays`; `delays_are_clamped` (0 → 20 ms; 30 s → 10 s); `it_loops_by_time_modulo_the_total`; `animation_limits` (301 frames → 300; total pixels; 60 s); `a_gif_with_100_000_declared_frames_does_not_hang` (generated, tiny); `memory_stays_bounded` (never more than two decoded frames alive: a counter in the test build); `webp_animation_flag`; `a_static_webp_is_a_still`; runtime: `an_animated_background_changes_between_frames`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate after each crate.
- [ ] **Step 5: Commit** `feat(camera-fx): animated GIF and WebP backgrounds`, then `feat(camera): animated custom backgrounds`.

### Camera backgrounds 13: video backgrounds (MP4, WebM)

**Depends on:** 12 · **Crates:** `apps/flaxative` · spec §3.5, §7, D9, Decision 6

**Files:** Modify `apps/flaxative/src/camera_backgrounds_rt.rs` (import accepts MP4 and WebM: opened once, one frame read, the duration checked ≤ 60 s; `VideoBackground`, a `BackgroundSource` over a looping, silent `Player`), `src/runtime.rs` (the player is opened when a video background is configured and the capture is open, closed when either ends), `tests/camera_background_store.rs`.

- [ ] **Step 1: Failing tests** (need `eval "$(cargo xtask ffmpeg env)"`; clips made by `crates/flaxative-media-playback/tests/support/clips.rs`'s encoder, as the playback tests make theirs): `an_mp4_is_imported_as_video_with_a_thumbnail`; `a_webm_is_imported_as_video` (if the support code cannot make a WebM, a committed fixture ≤ 20 kB of generated colour bars, its origin in `fixtures/media/README.md`); `a_61_second_video_is_unsupported`; `a_truncated_mp4_is_unsupported`; `the_video_plays_and_loops_behind_the_person`; `the_player_closes_with_the_camera_and_with_the_choice`; `no_audio_is_opened`; `a_video_that_stops_decoding_is_unavailable_not_raw`; `the_background_counts_as_one_player` (with `MAX_PLAYERS` − 1 other players open it still opens; one more message video is refused as today).
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(camera): looping video backgrounds`.

### Camera backgrounds 14: `flaxative-ui` — a GIF from the picker as a background

**Depends on:** 11, 12 · **Crates:** `flaxative-ui` · spec §3.6, §5.3, D10

**Files:** Modify `crates/flaxative-ui/src/screens/main/background_gallery.rs` (the provider's tile in the grid; "Replace with a GIF" and "or pick a GIF from {gifProviderName}" in the limit-1 layout), the GIF picker's select mode as #1568 uses it for a community icon (`grep -rn "keep_downloaded" crates/flaxative-ui/src`), `tests/background_gallery.rs`, scenes.

- [ ] **Step 1: Failing tests:** `the_gif_tile_is_named_after_the_provider`; `choosing_a_gif_downloads_it_and_adds_it` (through `ImageLoader::download` capped at 10 MiB and `LocalFiles::keep_downloaded`, then `BackgroundAction::Add`); `a_failed_download_shows_the_upload_error`; `without_a_gif_provider_the_tile_and_the_actions_are_absent`.
- [ ] **Step 2: Scenes:** `background_gallery_gif_tile` (replaces nothing; `background_gallery` and `background_gallery_one*` change: list them).
- [ ] **Step 3–5:** FAIL → implement → PASS → gate. **Commit** `feat(ui): pick a GIF as a camera background`.

### Camera backgrounds 15: end to end, acceptance checklist, parity and documents

**Depends on:** all · **Crates:** docs, and `apps/flaxative/tests` · spec §2, §13, §17

**Files:**
- Create: `docs/acceptance/camera-backgrounds.md` (spec §2's ten items as Charles's steps, each with what to look for and, where a test covers it, the test's name; items 2–4 and 10 are "Charles only")
- Modify: `apps/flaxative/tests/camera_acceptance.rs` (one scenario through the devserver: open the preview, choose "Blur", turn on, a second session receives a frame without the marker; choose a custom still; restart the runtime on the same profile directory and turn on: the first published frame is composited), `docs/parity/camera.md` (:56, :57, :77 and a "Deviations" paragraph with spec §17's six), `docs/parity/usersettings.md` (:209, :258), `docs/parity/settings.toml` (the two entries of spec §17; the note of the video section at :1336 loses nothing), `docs/superpowers/specs/2026-11-19-fluxer-native-camera-design.md` §15 (first row: "Built: see `2026-12-06-flaxative-camera-backgrounds-design.md`"), `docs/guides/licences.md` (checked, Task 4 wrote it), `CHANGELOG.md` (the line of Global Constraints), the READMEs of the two new crates (checked against what was built)

- [ ] **Step 1:** Write the scenario; `cargo test -p flaxative --features devserver --test camera_acceptance` → PASS.
- [ ] **Step 2:** Walk the checklist against the tests; every item names its test or says "Charles only".
- [ ] **Step 3:** `grep -rn "later (20)" docs/parity/camera.md | grep -i background` returns nothing; `cargo xtask parity-check` green.
- [ ] **Step 4:** Read the spec's *(unverified)* marks: each is settled by the spike's document, by a test, or stays in the checklist as Charles's. Amend the spec's §15 accordingly.
- [ ] **Step 5:** Gate. **Commit** `docs: camera backgrounds acceptance checklist and parity`. Report to the main session that `feat-camera-backgrounds` is ready to merge into `settings`, with the list of new and changed goldens.

---

## Self-review notes

- Spec coverage: §0 findings → Tasks 3 (constants), 4 (bundled model), 5 and 8 (fail closed, the stage), 9 (the store); §1/§2 → 15; §3 values → Global Constraints and Tasks 3, 6, 9, 10, 11, 12; §4 inventory → the Files lists; §5.1 → 6; §5.2 → 10; §5.3 → 6, 9, 11, 14; §5.4 → 8; §5.5 → 5, 6, 8, 10; §5.6 → 1, 3; §6.1 → 4; §6.2 → 2, 4; §7 → 9, 12, 13; §8.1 → 3, 4, 5; §8.2 → 8; §8.3 → 6; §9 → 3; §10 → 1, 5 (governor), 8 (timing line); §11 → the gate (Windows clippy), 4 (packaging); §12 → Global Constraints, 5, 8, 9; §13 → each task's tests, 10 and 11 (scenes); §14 → nothing built; §15 → 1, 4, 15; §16 D1–D15 → as cited per task; §17 → 15.
- Names used across tasks: `FxConfig`, `Mode`/`FxMode` (the crate's is `Copy` and has no image; the core's carries the id; Task 8 converts), `FxState`, `Health`, `Segmenter`, `OrtSegmenter`, `Processor`, `BackgroundSource`, `Planes`, `Still`, `Animated`, `VideoBackground`, `FxStage`, `SegmenterFactory`, `BackgroundStore`, `BackgroundId`, `BackgroundEntry`, `MediaKind`, `CameraBackground`, `CameraFxCommand`, `CameraFxEvent`, `BackgroundAction`, `Backgrounds`, `GalleryNotice`, `VideoKey::CameraBackground`, `CAMERA_BACKGROUND_SCREENS`.
- The spec's §8.1 sketch shows `Effect::Custom(Box<dyn BackgroundSource>)`; the plan splits it into `FxConfig` and `set_background` (Decision 2). The plan's shape is the one to build.
- What can be cut without breaking the rest: Tasks 12, 13, 14 (D9, D10). What cannot: Task 5's rule and Task 8's ordering, which are the feature's privacy property.
