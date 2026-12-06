# flaxative-mf

## What it does

MediaFoundation's H.264 encoder transforms on Windows, for the screen share's hardware encoder
(#229, rebuilt for #888), and the rules that drive them:

| Module | What |
|---|---|
| `rate` (pure) | What the transform is told: CBR at the target, half a second of buffer, low latency, no B-frames, one temporal layer, the display-remoting scenario, a long GOP (`initial_settings`, before the output type), the bitrate on every rate change scaled for the frame rate actually delivered (`encoder_bitrate`, `rate_settings`: the transform's frame rate is fixed when it opens), keyframes on request (`keyframe_setting`). `FrameRateMeter` measures the input's frame rate from timestamps. Each rule cites Microsoft's documentation. |
| `driver` (pure) | How a transform is driven: `AsyncDriver` for asynchronous (hardware) transforms (input only against `METransformNeedInput`, one `ProcessOutput` per `METransformHaveOutput`, a bounded input queue that drops the oldest frame and keeps a keyframe request), `sync_encode` for synchronous ones, `PendingTimes` (outputs carry their frame's time). Tested against fake transforms that enforce the documented rules. |
| `Encoder` (Windows) | One transform on a thread of its own, which owns COM's multithreaded apartment, `MFStartup`/`MFShutdown`, the D3D11 device and DXGI device manager it gives a D3D11-aware transform (NV12 textures; system memory otherwise), and the transform. Events arrive through `BeginGetEvent` and an `IMFAsyncCallback`. `open` waits at most `bounds::OPEN`, `encode` at most the caller's wait, drop at most `bounds::CLOSE`; a thread stuck in a driver is left behind, never waited for. |
| `diag` | What the encoder threads are doing (#888): each MediaFoundation call is preceded by a step (`startup`, `activate`, `set output type`, `input`, `output`, `set rates`, `keyframe`, `close`, `shutdown`, …) kept per thread and for the process. `install_crash_reporter()` (Windows) prints a fatal exception's code and address with the steps in progress to stderr, and says so if the process exits during an encoder step; `set_trace(true)` prints every step to stdout as it happens. |
| `adapters`, `transforms`, `windows_build` (Windows) | DXGI adapters (LUID, PCI ids, driver version, outputs), the H.264 encoder transforms (hardware per adapter with `MFTEnum2`, software with `MFTEnumEx`), the Windows build number. Off Windows they find nothing and `Encoder::open` fails with `MfError::Unsupported`. |

Nothing runs at load: no enumeration, no global start-up.

## How to use it

```text
let encoder = Encoder::open(&EncoderSpec { luid: Some(luid), name, hardware: true },
                            Settings { width: 1920, height: 1080, fps: 60, bitrate_bps: 6_000_000 })?;
let outputs = encoder.encode(nv12, time_hns, keyframe, Duration::from_millis(16))?;
encoder.set_rates(webrtc_target_bps, measured_fps)?;
```

`flaxative-voice` wraps it as the screen share's pre-encoded encoder (`mf_encoder`), self-tests it
(`selftest`) and decides when it is used (`hwenc`).

Its own crate so that the Windows code type-checks on any machine:
`cargo clippy -p flaxative-mf --all-targets --target x86_64-pc-windows-msvc -- -D warnings`.
`tests/software_mft.rs` runs the real MediaFoundation path on Windows CI with Microsoft's
software H.264 transform when the runner has it (and says so when it has none), with every
step traced and the crash reporter on, then under stress: 1080p and sizes that are not whole
macroblocks, a keyframe on every frame, rate changes in a row, drops mid-stream, two encoders
at once, open and close in a loop.

## What it depends on

`windows` (DXGI, D3D11, MediaFoundation, COM, the registry) and `windows-core` (`#[implement]`
of the event callback), on Windows only; `thiserror`, `tracing`.
