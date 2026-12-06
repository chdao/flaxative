# Windows hardware encoder: why nightly 377 failed, and the rebuild (#888, #229)

Nightly 2026.1118.377 turned on `fluxer-voice/mf-encoder` (PR #873). On real Windows machines:
"Windows cannot stream anymore, everything kinda hangs"; "very slow to start and the stream is
very blocky". No log from a failing machine exists. This note is the diagnosis from reading the
code against Microsoft's documentation, and what replaced it. Line numbers are those of
`origin/textchat` at 01f10c870, before the rebuild.

"Certain" means wrong by the documentation or by plain reading of the code; "plausible" means
it can explain the symptom but only a real machine says whether it did.

## 1. Slow start, and "everything kinda hangs" after joining

- **Certain: hardware discovery ran in the join path and held the voice session.** After the
  first `Connected`, the session awaited `room.codec_capabilities()`
  (`crates/fluxer-voice/src/session.rs:1145`). With the feature on, the codec probe called
  `mf_encoder::available()` (`rtc.rs:1755`: `MFStartup`, `MFTEnumEx` over every hardware
  transform) and `gpu::encoder_gpus()` (`rtc.rs:1764`), whose Windows scan
  (`gpu.rs:681-714`) enumerated DXGI, ran `MFTEnum2` per adapter and made a wgpu DirectX 12
  instance and enumerated its adapters (`gpu.rs:661-679`), which creates a D3D12 device per
  adapter. While that call is pending "no room event is handled and no remote audio is played"
  (`session.rs:447`, #931). How long it took on the testers' machines is not known
  (plausible: seconds on a laptop with two GPUs).
- **Certain: COM and MediaFoundation were started on whatever thread came first** — a tokio
  worker or a blocking-pool thread (`mf_encoder.rs:118-131`): `CoInitializeEx` without
  `CoUninitialize`, one `MFStartup` per process without `MFShutdown`. Microsoft: "call
  MFShutdown once for every previous call to MFStartup"
  (<https://learn.microsoft.com/en-us/windows/win32/api/mfapi/nf-mfapi-mfstartup>). Not a hang
  by itself; it put COM apartments on runtime threads nobody owned.

## 2. Hang when a share starts

- **Certain: the publish path did hardware work inline, then waited for the self-tests.**
  `publish_screen` called `gpu::install_order` inline (`rtc.rs:778`), which on Windows did the
  whole scan above on the async runtime's thread if the probe had not; then
  `mf_encoder::available()` inline (`rtc.rs:784`); then awaited
  `spawn_blocking(windows_encoder::plan)` (`rtc.rs:792`), which re-enumerated the transforms of
  each GPU (`mf_encoder.rs:287-319`) and self-tested them one after another, up to 1.5 s each
  (`selftest.rs:37`), stopping at the first pass. The session awaited all of it: no audio, no
  events, for as long as it took.
- **Certain: a self-test that timed out left its thread inside the driver** holding the
  transform (`selftest.rs:158-195`), and the next step (or the share's own encoder, which opened
  the transform again on its thread) went to the same driver. Plausible: that is the hang.
- **Certain: the asynchronous transform was polled, not driven by its events.** `next_event`
  spun on `GetEvent(MF_EVENT_FLAG_NO_WAIT)` with 500 µs sleeps (`mf_encoder.rs:906-938`), and
  every frame waited up to 50 ms for its output (`mf_encoder.rs:79`, `865-902`). Microsoft's
  model is `BeginGetEvent`/`EndGetEvent`
  (<https://learn.microsoft.com/en-us/windows/win32/medfound/asynchronous-mfts>); Chromium
  drives hardware transforms that way. With a pipelined transform (output of frame N after
  frame N+1 goes in), every frame waited the full 50 ms: at most 20 frames a second through the
  share's single-slot thread. Plausible: drivers differ in pipeline depth.
- **Plausible: no D3D11 device manager.** Hardware transforms are D3D11-aware
  (`MF_SA_D3D11_AWARE`); Microsoft says the client "is not required" to give one
  (<https://learn.microsoft.com/en-us/windows/win32/medfound/mf-sa-d3d11-aware>), so system
  memory is allowed, but it is the path drivers test least, and Chromium gives one.

## 3. Blocky picture

- **Certain: the transform's frame rate never followed the input's, and the bitrate was not
  scaled for it.** `set_rate` (`mf_encoder.rs:812-835`) changed only the sample duration;
  the transform keeps the frame rate of its output type, and encoders take no new type
  mid-stream ("Encoders should only accept an input type that matches the currently configured
  output type",
  <https://learn.microsoft.com/en-us/windows/win32/medfound/handling-stream-changes>). A rate
  control that budgets `bitrate / 60` per frame and gets 30 frames a second (a screen capture
  delivers frames when the screen changes; the 50 ms waits above cap it at 20) produces half
  or a third of the target: blocky, under its bitrate. Chromium's MediaFoundation encoder
  scales the bitrate by `configured / requested` frame rate for exactly this
  (`AdjustBitrateToFrameRate`, crbug 1295815).
- Checked and **right**: the bitrate unit (bits per second, `VT_UI4`,
  <https://learn.microsoft.com/en-us/windows/win32/codecapi/avenccommonmeanbitrate-property>),
  CBR (`VT_UI4` 0) and the other properties set before the output type, the output type before
  the input type, low latency as `VT_BOOL`, no B-frames, the full target at open (not a start
  value), WebRTC's `SetRates` applied.
- **Plausible:** no `AVEncCommonMaxBitRate` or `AVEncCommonBufferSize`, so the driver's own
  buffer; Baseline profile on NVIDIA's transform, which Chromium skips for constrained Baseline
  (crbug 1088650, reason not public).
- For comparison, the software encoder Windows users get now (OpenH264 inside WebRTC) on the
  self-test's pattern (§6): at 1920x1080 60 fps and 6 Mbit/s it keeps the rate by dropping
  frames (70 of 120 encoded); at 2560x1440 60 fps, 37 of 120. Without frame dropping it
  overshoots to 140 % and 195 %. That is the "software is blocky and slow at 1080p60"
  complaint.

## 4. A self-test that passed bad output

**Certain.** Six frames of `fluxer_video`'s colour bars (`selftest.rs:31`), flat areas any
encoder compresses to almost nothing; the picture check accepted a mean difference of 12 per
plane (`h264_check.rs:928`); the size check had only an upper bound (`h264_check.rs:835-841`:
four times the budget). A stream at a tenth of its bitrate, blocky, passed.

## 5. What replaced it

- **Nothing at start-up or in the join path.** The codec probe no longer touches
  MediaFoundation, DXGI or wgpu on Windows. Discovery (`fluxer_voice::hwenc`) starts on a
  background thread the first time a share that may use hardware is published, bounded at
  15 s; self-tests run one at a time on another thread, bounded at 20 s each; verdicts are kept
  for the run and on disk (`<cache>/hardware-encoders.txt`), keyed by client version, adapter
  PCI ids, driver version, transform and resolution class.
- **The publish path waits at most 250 ms** (`hwenc::PUBLISH_WAIT`) inside `spawn_blocking`:
  encoders that passed at the share's class are used in the GPU order; anything not found or
  not tested yet goes to software for this share and is tested for the next one
  (`RoomEvent::CodecsChanged` → the session reports the codecs again).
- **The transform** (`crates/fluxer-mf`): its own thread owns COM, `MFStartup`/`MFShutdown`,
  the D3D11 device and DXGI device manager (given to D3D11-aware transforms, NV12 textures with
  `D3D11_BIND_VIDEO_ENCODER`, flushed; system memory otherwise), and the transform. Events come
  through `BeginGetEvent` and an `IMFAsyncCallback`; input is given only against
  `METransformNeedInput`, one `ProcessOutput` per `METransformHaveOutput`
  (`fluxer_mf::driver`, tested against a fake transform that enforces those rules). Opening is
  bounded at 5 s, each frame by about a frame interval, closing at 2 s; a stuck thread is left
  behind, never waited for.
- **Rate control** (`fluxer_mf::rate`): CBR, mean and max bitrate, half a second of buffer, low
  latency, no B-frames, one temporal layer, the display-remoting scenario, a 60 s GOP (keyframes
  on request through `AVEncVideoForceKeyFrame` just before the frame's `ProcessInput`). On every
  WebRTC rate change and whenever the measured input frame rate moves by a tenth, the bitrate
  given is the target scaled by `configured fps / actual fps` (at most ×8). No QP bounds: a
  maximum QP makes a CBR encoder overshoot on hard content.
- **Run-time fallback**: an encoder error, two seconds without output, or a unit the stream
  checks reject gives the encoder up for the run; the next one or software takes over, with
  the existing one-time notice.
- **Shipping**: compiled into Windows builds (the diagnostic needs it), used only with
  "Prefer hardware (experimental)" until `hwenc::WINDOWS_HARDWARE_BY_DEFAULT` is flipped.

## 6. The self-test, and how its floor was derived

About two seconds at the share's real size, frame rate and bitrate: half a second of warm-up,
one second at the full rate with a keyframe asked for half-way, one second at half the rate
announced as WebRTC would. The frames are `selftest::pattern::DetailPattern`: scrolling text
(3 px a frame) and a moving grainy picture, hard to encode, so an encoder that does not apply
its bitrate shows it in the picture. Fails on: bitrate outside 80–120 % of the target in either
phase, sustained frame rate under 95 % of the share's, first output over 1 s, the requested IDR
not exactly at its frame or later than 200 ms, PSNR under the floor, any stream check
(parameter sets, Baseline, level, sizes), an error or a stall.

The PSNR floor is software x264 (`-profile baseline -preset veryfast -tune zerolatency`, VBV at
the target with half a second of buffer) on the same pattern, fitted
`PSNR ≈ 28.63 + 6.77·log2(bits per pixel per frame) + 1.10·log2(pixels)`, minus 3 dB:

| size | fps | bitrate | x264 PSNR (dB) | fit | floor |
|---|---|---|---|---|---|
| 320x180 | 30 | 100 k | 17.5 | 18.2 | 15.2 |
| 320x180 | 30 | 400 k | 33.1 | 31.7 | 28.7 |
| 1280x720 | 30 | 1.5 M | 21.1 | 22.0 | 19.0 |
| 1280x720 | 30 | 3 M | 27.1 | 28.7 | 25.7 |
| 1920x1080 | 60 | 3 M | 15.8 | 15.3 | 12.3 |
| 1920x1080 | 60 | 6 M | 22.5 | 22.1 | 19.1 |
| 1920x1080 | 60 | 12 M | 29.1 | 28.9 | 25.9 |
| 2560x1440 | 60 | 6 M | 18.0 | 17.4 | 14.4 |
| 2560x1440 | 60 | 12 M | 24.1 | 24.2 | 21.2 |

x264 rather than OpenH264 because OpenH264 does not hold both the rate and the frame rate on
this content (§3), so "its PSNR at that bitrate" has no single value; x264 is a little better
than OpenH264, which the 3 dB margin allows for. The low absolute numbers are the pattern's:
it is meant to be hard.

The self-test's own tests replay x264 streams of the plan (`tools/h264-fixtures/make-selftest.sh`):
the good one passes (bitrate 103 % and 107 %, PSNR 32.5 dB against a floor of 29.6); the one
encoded the way the old transform behaved at half the frame rate fails on bitrate (47 %); a
starved one fails on bitrate (39 %, 44 %) and PSNR (21.3 dB).

## 7. Vendor encoders

- **NVENC through `webrtc-sys` (as on Linux): not now.** NVENC is compiled only in
  `build.rs`'s Linux arm (`third_party/webrtc-sys/build.rs:183`, `:295-326`); the sources are
  webrtc-sys's own C++ (no libwebrtc rebuild), and `NvEncoder.cpp` already loads
  `nvEncodeAPI64.dll` with `LoadLibrary` on Windows. Missing for Windows: the NVENC probe uses
  `dlopen`/`dlsym` (`nvidia_encoder_factory.cpp:19,128-140`); every `cu*` call goes through
  Linux implib trampolines (`build.rs:499`); it needs CUDA's `cuda.h`, which is under NVIDIA's
  proprietary licence and cannot be vendored (`nvEncodeAPI.h` is MIT; the NvCodec sample
  wrappers are under NVIDIA's EULA, as on Linux today); it uses a CUDA context only (no D3D11
  path). Work: a Windows arm in `build.rs`, a `cu*` function table loaded from `nvcuda.dll`
  (or FFmpeg's MIT `dynlink_cuda.h` instead of `cuda.h`), a `_WIN32` probe, `_WIN32` for
  `WIN32` in two files, the NVDEC decoder left out, and MSVC compile fixes no one can see
  without a Windows build: about 5–6 files, 150–300 lines, untestable here. Follow-up: #1106.
- **AMD AMF, Intel QSV**: no sources in the tree. On Windows both drivers register
  MediaFoundation hardware transforms (AMD's `AMDh264Encoder`, Intel's Quick Sync MFT), which
  the fixed MediaFoundation path drives like NVIDIA's (Chromium does the same); Intel's want
  the temporal layer count said explicitly, which `rate::initial_settings` does.

## 8. What only a real machine can say

`flaxative.exe --check-hardware-encoder` on each tester's machine (NVIDIA, AMD, Intel; a hybrid
laptop): per candidate at 1080p60 and 1440p60, the time to open and to the first output, the
sustained frame rate, produced against target bitrate in both phases, PSNR against the floor,
keyframe latency, and whether it ran asynchronous with D3D11 input; plus which encoder
"Prefer hardware" would use. Then a real share with "Prefer hardware (experimental)" and the
log lines `voice: MediaFoundation encoder opened`, `voice: hardware encoder self-test …` and
`voice: screen share encoder opened`.

## 9. The crash on the Windows CI runner (exit code 255), 2026-11-21

`fluxer-mf`'s `tests/software_mft.rs` against Microsoft's software `H264 Encoder MFT` on the
CI runner: run 438 refused the flush before streaming (`E_FAIL`, made non-fatal); run 439
encoded all 60 frames (the keyframe asked at frame 15 came at 16); run 440, with no change to
the encoder, ended the test process with exit code 255 about 0.8 s in, twice, with no panic
and no test result line.

- **Found and fixed, certain:** the encoder thread released the transform, its `ICodecAPI`,
  its activation object and the D3D11 device *after* `MFShutdown` and `CoUninitialize`
  (`run` in `win/encoder.rs` dropped the session at the end of the function, after the
  apartment). When the encoder thread is the last thread in COM's multithreaded apartment,
  `CoUninitialize` may unload the transform's DLL, and the releases then call into unmapped
  code. That would crash at the end of a test, not 0.8 s in, so it explains a crash but not
  this one's timing.
- **Not reproduced elsewhere:** the code as it was on `textchat` ran 60 times under Wine
  (headless, Wine's software H.264 transform, with the rate-control settings made optional
  for the run since Wine refuses them), all three tests passing each time. The rebuilt code
  with the stress tests (1080p, sizes off the macroblock grid, a keyframe on every frame, rate
  changes in a row, drops mid-stream, two encoders at once, open/close loops) ran 65 times:
  no crash, no crash-reporter line. Wine's encoder gives no output at 64x64 (that size was
  replaced by 176x144), and in 6 of the 65 runs Wine killed the process *after* every test
  had passed and the results were printed, at process exit; not seen with the old, smaller
  test set. Wine is not Microsoft's encoder.
- **Ruled out by reading:** a panic unwinding out of the event callback (a synchronous
  transform has none, and it is now caught); the input buffer size (exactly
  `width × height × 3/2` NV12, stride = width); `ProcessOutput`'s sample handling (each
  `MFT_OUTPUT_DATA_BUFFER` field taken back exactly once); two threads calling the same
  transform (only its own thread does). An abort from Rust exits with `0xC0000409`, an
  unhandled exception with its own code: 255 is an exit code someone chose, which the crash
  reporter now catches at process detach.
- **What the next run shows if it happens again:** every encoder step on stdout as it
  happens (`fluxer-mf step: input (frame 14)`), and on stderr either
  `fluxer-mf: first-chance exception 0x… at 0x…; this thread: …; last encoder step: …`, or
  `fluxer-mf: unhandled exception …`, or `fluxer-mf: the process exits during an encoder
  step; …` for an exit with an encoder call in progress.
- **The product cannot be taken down by it any more:** every self-test, the client's and
  `--check-hardware-encoder`'s, runs in a child process; a child that dies is the verdict
  "crashed" with its exit status and last lines.
