# Screen share spikes

Findings of the spike tasks of the screen share plan
(`docs/superpowers/plans/2026-11-11-screenshare.md`), one section per spike task, cited by the
plan and later tasks as *spikes §n*. Each section says what was measured, on what, with which
commands, and what later tasks should build on.

## 1. LiveKit video publish/receive and codec facts (Screen share 2, #149)

SDK as pinned by `Cargo.lock`: `livekit` 0.10.1, `libwebrtc` 0.4.0, `webrtc-sys` 0.3.53,
`webrtc-sys-build` 0.3.21, prebuilt WebRTC tag `webrtc-a545de4`. Test:
`crates/fluxer-voice/tests/livekit_video_spike.rs` (it drives `livekit` directly; the session
has no video yet).

Machine for every run below: AMD Ryzen 9 9950X (16 cores / 32 threads), NVIDIA RTX 5090 on
`/dev/dri/renderD128`, AMD Radeon 610M iGPU on `/dev/dri/renderD129` (Mesa 26.2.6 radeonsi,
VAAPI H264/HEVC encode), libva 2.24, CachyOS (kernel 7.3), no CUDA toolkit. Server:
`livekit-server` v1.12.0 `--dev` on loopback.

### 1.1 Build defines of the prebuilt (`webrtc.ninja`, `desktop_capture.ninja`, `args.gn`)

| Define | Linux x64 | Windows x64 |
|---|---|---|
| `WEBRTC_USE_H264` | yes | yes |
| `RTC_USE_LIBAOM_AV1_ENCODER` | yes | yes |
| `RTC_DAV1D_IN_INTERNAL_DECODER_FACTORY` | yes | yes |
| `WEBRTC_USE_PIPEWIRE` | yes (both ninja files) | no |
| `WEBRTC_USE_X11` (`desktop_capture.ninja`) | yes | no |
| `RTC_ENABLE_VP9` | yes | yes |
| `RTC_ENABLE_H265` | yes | yes |
| `RTC_ENABLE_WIN_WGC` | no | yes |

`args.gn`, both: `rtc_use_h264 = true`, `enable_libaom = true`, `rtc_libvpx_build_vp9 = true`,
**`ffmpeg_branding = "Chrome"`** (the bundled FFmpeg has the H.264 decoder, see §1.3). Linux
adds `rtc_use_h265 = true`, `rtc_use_pipewire = true`, `rtc_use_x11 = true`.

Where they were read: Linux from the archive `webrtc-sys-build` unpacks into the target dir
(`$CARGO_TARGET_DIR/debug/build/scratch-*/out/livekit_webrtc/livekit/linux-x64-release-webrtc-a545de4/linux-x64-release/`).
Windows from the published archive
`https://github.com/livekit/rust-sdks/releases/download/webrtc-a545de4/webrtc-win-x64-release.zip`,
reading only its `webrtc.ninja`, `desktop_capture.ninja` and `args.gn` members (zip central
directory through HTTP range requests), not from the Windows runner's build log: that log shows
`webrtc-sys`'s cargo warnings but not the defines, and this task does not wait for CI runs.

### 1.2 Encoder backends (`encoder_backends`)

`VideoEncoderBackend::list_available()` and `PeerConnectionFactory::video_encoder_codecs(backend)`:

| Build / environment | `list_available()` | Auto | Software | Hardware | Vaapi | Nvenc | PreEncoded |
|---|---|---|---|---|---|---|---|
| Linux, libva headers present, `LIBVA_DRIVER_NAME` unset | Auto, Software, PreEncoded, Vaapi, Hardware | H264, VP8, AV1, VP9 | VP8, H264, AV1, VP9 | H264 | H264 | – | VP8, VP9, AV1, H264, H265 |
| same binary, `LIBVA_DRIVER_NAME=nvidia` (this desktop's session default) | Auto, Software, PreEncoded | VP8, H264, AV1, VP9 | VP8, H264, AV1, VP9 | – | – | – | VP8, VP9, AV1, H264, H265 |
| Linux, libva headers hidden at build time | Auto, Software, PreEncoded | VP8, H264, AV1, VP9 | VP8, H264, AV1, VP9 | – | – | – | VP8, VP9, AV1, H264, H265 |
| Windows (from source, not run) | Auto, Software, PreEncoded | VP8, H264, AV1, VP9 | VP8, H264, AV1, VP9 | – | – | – | VP8, VP9, AV1, H264, H265 |

- **No software H265 anywhere.** H265 appears only for `PreEncoded` (pass-through, every codec
  on every host by design) and would appear for NVENC.
- **VAAPI at build time:** with libva's pkg-config entry found, `webrtc-sys` compiles its VAAPI
  H264 encoder silently (libva is `dlopen`ed); without it the build log says
  `cargo:warning=libva not found; building without hardware accelerated video codecs`.
  The "without" build used a `PKG_CONFIG` wrapper that fails for `libva`/`libva-drm` and passes
  everything else to `/usr/bin/pkg-config`. The CI Linux job (`ubuntu:22.04`, `.forgejo/workflows/ci.yaml`)
  and the release job do not install `libva-dev`, so **CI and release builds have no VAAPI
  today**; Screen share 18/30 add the package.
- **VAAPI at run time:** the SDK tries `/dev/dri/renderD128` then `renderD129` only
  (`ws/src/vaapi/vaapi_display_drm.cpp:80`) and keeps the first whose driver offers H264
  `EncSlice`. libva honours `LIBVA_DRIVER_NAME`: forcing `nvidia` (nvidia-vaapi-driver, decode
  only) on both nodes makes VAAPI disappear from `list_available()` with no message. Unset, the
  NVIDIA node fails the check and the Radeon iGPU's radeonsi is used. Screen share 18 should
  report the backend actually listed, not assume it.
- **NVENC:** `cargo:warning=cuda.h not found; building without hardware accelerated video codec
  support for NVidia GPUs` (no CUDA toolkit here, none on CI). Not tested, as the spec says.
- **Windows:** the `webrtc-sys` Windows branch compiles no hardware encoder (VAAPI lines
  commented out, `ws/build.rs:155-167`), and `video_encoder_backend_list()` only adds hardware
  backends behind Apple/Android/Jetson/NVIDIA/VAAPI defines (`ws/src/video_encoder_factory.cpp:305-350`),
  so the row above is read from source. It was not run: `FLUXER_LIVEKIT_TESTS` is a Linux-runner
  variable and the Windows runner never runs this file.
- The **RTP sender capabilities** list `video/H265` although nothing can encode it: never use
  them as the encodable set; use `video_encoder_codecs(backend)`.

### 1.3 Reaching the factory; what a session decodes (`decode_probe`, matrix)

- The factory the rooms use is public: `livekit::rtc_engine::lk_runtime::LkRuntime::instance().pc_factory()`
  (`lk/src/rtc_engine/mod.rs:49` `pub mod lk_runtime`, `lk/src/rtc_engine/lk_runtime.rs:76,98`).
  `instance()` returns the live runtime if any room holds it, else creates one (same build, same
  capabilities). `livekit::webrtc` re-exports all of `libwebrtc`, so `fluxer-voice` needs no
  direct `libwebrtc` dependency. One caveat: `livekit::webrtc::enable_zero_playout_delay()` fails
  once a runtime exists, so a probe must not run before that call if it is ever made (it is not
  today).
- `get_rtp_receiver_capabilities(MediaType::Video)` on Linux: VP8; VP9 profiles 0, 1, 2, 3;
  H264 `42001f`, `42e01f`, `4d001f`, `f4001f` (packetization modes 0 and 1); AV1 profile 0; plus
  rtx, red, ulpfec, flexfec-03.
- **H264 decodes on Linux.** The decoder factory advertises H264 only after it has configured a
  real FFmpeg H.264 decoder once (`IsInternalH264DecoderAvailable`, `ws/src/video_decoder_factory.cpp:45-69`),
  and on `linux-x64-release` that probe succeeds (`ffmpeg_branding = "Chrome"`): frames arrived
  for H264 from both OpenH264 and VAAPI, decoder `FFmpeg`. This corrects spec §8.1 / §15 ("desktop
  prebuilts lack it"). Windows has the same `ffmpeg_branding` but was not run.
- **Consequence for Screen share 12/17 (Review Focus 3):** the decodable set is exactly the codec
  names in the receiver capabilities: the SDK's own probe already removes H264 when FFmpeg lacks
  it, so no bundled sample decode is needed. Reading them once at startup is enough.
- Every codec the sender could encode was decoded by the second session (table below): VP8, VP9,
  AV1 and H264. H265 could not be tried (nothing encodes it here).

### 1.4 Publish/receive matrix and CPU (`publish_receive_matrix`)

Session A publishes a `NativeVideoSource::new(.., is_screencast: true)` track with
`TrackSource::Screenshare`, `stream: "screen_share"`, `simulcast: false`, `video_encoding`
{3 Mbit/s at 720p, 6 Mbit/s at 1080p; 30 fps}, the given `video_codec` and `video_encoder`
backend; frames are I420 at 30 fps (moving 64-px bars over a texture with 2 bits of noise,
shifted 8 px per frame). Session B auto-subscribes and reads a `NativeVideoStream`. After the
first frame and 1 s of settling, 5 s are measured.

Columns: *encode ms/s* = Δ`totalEncodeTime` per second (wall time inside the encoder, not CPU);
*process CPU ms/s* = user + system time of the whole test process per second (`/proc/self/stat`),
which also includes B's decoding, both peer connections and frame generation (the test is a debug
build; libwebrtc is the release prebuilt). The VAAPI rows give that overhead: about
120–170 ms/s at 720p and 300–330 ms/s at 1080p, so a software encoder's own CPU is roughly the
row minus that. `hw` is the sender's `powerEfficientEncoder`; *limited by* is
`qualityLimitationReason`.

| codec | backend | size | frames pushed / encoded / received / decoded in 5 s | first frame | sent → received size | encoder | hw | limited by | encode ms/s | decoder | decode ms/s | process CPU ms/s | kbit/s |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| vp8 | Software | 1280×720 | 150 / 150 / 151 / 151 | 175 ms | 1280×720 → 1280×720 | libvpx | false | None | 63 | libvpx | 49 | 228 | 2793 |
| vp9 | Software | 1280×720 | 150 / 150 / 151 / 151 | 214 ms | 1280×720 → 1280×720 | libvpx | false | None | 157 | libvpx | 60 | 702 | 2914 |
| av1 | Software | 1280×720 | 150 / 151 / 150 / 150 | 216 ms | 1280×720 → 1280×720 | libaom | false | None | 104 | dav1d | 31 | 506 | 2945 |
| h264 | Software | 1280×720 | 150 / 61 / 61 / 61 | 399 ms | 1280×720 → 1280×720 | OpenH264 | false | None | 73 | FFmpeg | 15 | 110 | 2873 |
| vp8 | Software | 1920×1080 | 150 / 90 / 94 / 94 | 330 ms | 1920×1080 → 1920×1080 | libvpx | false | None | 66 | libvpx | 64 | 346 | 5471 |
| vp9 | Software | 1920×1080 | 150 / 151 / 156 / 157 | 419 ms | 1920×1080 → 1920×1080 | libvpx | false | None | 147 | libvpx | 53 | 724 | 4897 |
| av1 | Software | 1920×1080 | 150 / 142 / 149 / 149 | 491 ms | 1920×1080 → 1920×1080 | libaom | false | None | 228 | dav1d | 47 | 1716 | 5083 |
| h264 | Software | 1920×1080 | 150 / 46 / 49 / 49 | 816 ms | 1920×1080 → 1920×1080 | OpenH264 | false | None | 271 | FFmpeg | 42 | 410 | 5430 |
| h264 | Vaapi | 1280×720 | 150 / 150 / 150 / 150 | 711 ms | 1280×720 → 1280×720 | VAAPI H264 Encoder | true | None | 142 | FFmpeg | 73 | 174 | 2758 |
| h264 | Vaapi | 1920×1080 | 150 / 150 / 156 / 156 | 1247 ms | 1920×1080 → 1920×1080 | VAAPI H264 Encoder | true | None | 250 | FFmpeg | 177 | 332 | 6222 |
| h264 | Hardware | 1280×720 | 150 / 150 / 150 / 150 | 741 ms | 1280×720 → 1280×720 | VAAPI H264 Encoder | true | None | 112 | FFmpeg | 54 | 124 | 2742 |
| h264 | Hardware | 1920×1080 | 150 / 150 / 159 / 159 | 903 ms | 1920×1080 → 1920×1080 | VAAPI H264 Encoder | true | None | 249 | FFmpeg | 162 | 302 | 5929 |
| vp8 | Auto | 1280×720 | 151 / 151 / 151 / 151 | 269 ms | 1280×720 → 1280×720 | libvpx | false | None | 124 | libvpx | 93 | 456 | 2802 |
| vp9 | Auto | 1280×720 | 150 / 150 / 151 / 151 | 208 ms | 1280×720 → 1280×720 | libvpx | false | None | 188 | libvpx | 70 | 824 | 2895 |
| av1 | Auto | 1280×720 | 150 / 150 / 150 / 150 | 758 ms | 1280×720 → 1280×720 | libaom | false | None | 108 | dav1d | 29 | 518 | 2917 |
| h264 | Auto | 1280×720 | 150 / 150 / 150 / 150 | 506 ms | 1280×720 → 1280×720 | VAAPI H264 Encoder | true | None | 116 | FFmpeg | 46 | 92 | 2753 |

What it says:

- **Implementation names in the sender's stats** (`encoderImplementation`): `libvpx` (VP8, VP9),
  `libaom` (AV1), `OpenH264` (software H264), `VAAPI H264 Encoder`; `powerEfficientEncoder` is
  true only for VAAPI, so it is the `hardware` flag of `VoiceEvent::EncoderStats`. Receiver
  (`decoderImplementation`): `libvpx`, `dav1d`, `FFmpeg`; `powerEfficientDecoder` always false.
- **Auto picks VAAPI for H264** when it is listed, software for the rest.
- **Software CPU, minus the overhead above:** VP8 ≈ 0.1 core at 720p30 and ≈ 0.05 at 1080p
  (where it drops a third of the frames); VP9 ≈ 0.55 core at 720p30 and ≈ 0.4 core at 1080p30;
  AV1 ≈ 0.35 core at 720p30 and ≈ 1.4 cores at 1080p30 on this 9950X. A weaker CPU will not hold
  AV1 1080p30: the spec's 720p30 fallback (§15) stands, and Screen share 11's presets should cap
  software AV1 lower than VP9. These are single runs: the same software VP8 case measured 228
  and 456 ms/s of process CPU in two rows of the same run, so read them as ±0.2 core.
- **OpenH264 drops frames on its own**: 61 of 150 at 720p, 46 of 150 at 1080p, with
  `qualityLimitationReason` `None` (its rate control skips frames to hold the bitrate). Software
  H264 is the worst choice for screen content here, which agrees with the original ranking VP9
  first when H264 is not hardware (spec §3.4, §7.2).
- **Content matters a lot.** A first run with 6 bits of noise (close to incompressible;
  `FLUXER_SPIKE_NOISE_BITS=6`) fell to 2–18 decoded fps for every software codec at these
  bitrates (720p: VP8 33, VP9 89, AV1 17, H264 12 frames in 5 s; 1080p: 27, 68, 20, 12), and VAAPI
  to 18–21 fps: the encoders drop frames to hold `max_bitrate`, and `MaintainResolution` (the
  SDK's default for `Screenshare`) never lowers the size. That is the expected trade for text
  clarity, but it means bitrate, not CPU, limits fast-moving shares.
- **First frame** reached the viewer 0.2–0.8 s after `publish_track` returned for software codecs,
  0.5–1.2 s for VAAPI (encoder initialisation).
- The received size always equalled the sent size (no simulcast, no adaptive stream).

### 1.5 Commands

```text
tools/livekit-test-server.sh &          # or any livekit-server --dev; FLUXER_LIVEKIT_URL points elsewhere
export CARGO_TARGET_DIR=~/src/fluxer-native-target/ss-2
# 1.2, 1.3 (add `env LIBVA_DRIVER_NAME=nvidia` for the second row of 1.2):
env -u LIBVA_DRIVER_NAME FLUXER_LIVEKIT_TESTS=1 cargo test -p fluxer-voice \
    --test livekit_video_spike -- --ignored --nocapture --test-threads=1 encoder_backends decode_probe
# 1.4 (about 2 minutes; FLUXER_SPIKE_NOISE_BITS=6 for the near-incompressible run):
env -u LIBVA_DRIVER_NAME FLUXER_LIVEKIT_TESTS=1 cargo test -p fluxer-voice \
    --test livekit_video_spike -- --ignored --nocapture --test-threads=1 publish_receive_matrix
# 1.2 without libva headers, in a separate target dir (a different PKG_CONFIG rebuilds webrtc-sys):
#   pkg-config-no-libva: `case "$arg" in libva|libva-drm) exit 1;; esac` for each argument,
#   then `exec /usr/bin/pkg-config "$@"`
CARGO_TARGET_DIR=~/src/fluxer-native-target/ss-2-novaapi PKG_CONFIG=pkg-config-no-libva \
    FLUXER_LIVEKIT_TESTS=1 cargo test -p fluxer-voice --test livekit_video_spike \
    -- --ignored --nocapture encoder_backends
```

### 1.6 For later tasks

- Screen share 12/17: encodable = `video_encoder_codecs(backend)` for the backend "Encoder path"
  selects (Auto / Hardware / Software); `CodecCap.hardware` = the codec is in the `Hardware`
  backend's list. Decodable = codec names in `get_rtp_receiver_capabilities(Video)` (VP8, VP9,
  H264, AV1 on Linux x64). Never H265 on these builds.
- Screen share 17: `EncoderStats.implementation` / `hardware` come from the outbound-rtp stats'
  `encoderImplementation` / `powerEfficientEncoder`.
- Screen share 18: VAAPI needs `libva-dev` in the CI and release images; at run time it depends on
  `renderD128`/`renderD129` and on `LIBVA_DRIVER_NAME`; report what `list_available()` says.
- Screen share 11: software AV1 at 1080p30 costs over a core on a fast desktop CPU; OpenH264
  drops more than half the frames of screen content.
- Windows facts (backends, H264 decode) are from the archive and the SDK source, not from a run;
  Screen share 17's startup probe is the first thing that will report them on Windows.
## 4. wgpu video widget (Screen share 6, #153)

Code: `crates/fluxer-ui/src/widgets/{video.rs,video.wgsl}`; tests:
`crates/fluxer-ui/tests/video_widget.rs` and `video_widget_pattern_matches_golden` in
`tests/screenshots.rs`. iced 0.14.0 (`iced_wgpu` 0.14.0, `iced_widget` 0.14.2), wgpu 27.

Outcome: **the spike succeeded; the production path is the wgpu shader primitive**, with the
tiny-skia image fallback the spec names for machines without a GPU. No follow-up issue.

### 4.1 Does the `shader` primitive render offscreen?

Yes. `fluxer_ui::testing::render` (iced's `Headless` wgpu renderer, `screenshot`) runs
`Primitive::prepare`/`draw` like a window does: `iced_wgpu::Renderer::draw` prepares every
layer's primitives, renders them inside its render pass (viewport = the primitive's bounds,
scissor = bounds ∩ layer), and calls `Pipeline::trim` at the end of each frame, offscreen too.
The `*_wgpu` tests and the golden check the pixels.

Facts later tasks need:

- `iced::Renderer` is `fallback::Renderer<iced_wgpu::Renderer, iced_tiny_skia::Renderer>`. On
  the tiny-skia side `draw_primitive` only logs "Custom shader primitive is not supported" and
  draws nothing, so the widget matches on `iced::Renderer::{Primary, Secondary}` and draws an
  image itself on `Secondary`.
- `iced_wgpu::primitive::Renderer` (the trait with `draw_primitive`) is not reachable through
  `iced`'s public paths (`iced::widget::renderer` is hidden), so the widget hands its
  primitive to iced by drawing an inner `iced::widget::Shader` on the rectangle the frame
  covers. No `iced_wgpu` dependency is needed.
- iced requests devices with `max_bind_groups: 2`: the pipeline uses exactly two (planes +
  sampler, per-draw view uniform). Do not add a third.
- `Primitive::prepare` and `draw` see the same stored instance, so per-draw data (the uniform
  slot) is kept in an `AtomicUsize` on the primitive; slots are reused after `trim`.
- With the `web-colors` feature (the client's build) iced renders to non-sRGB formats; the
  shader still has an `fs_main_srgb` entry for an sRGB target.
- Within one layer iced_wgpu draws quads, then meshes, then primitives, then images and text.
  Anything meant to sit over a video (HUD, control pill) must be in a later layer, e.g. a
  later child of `stack!` (Screen share 23/24).
- `Offscreen::tiny_skia()` (`Headless::new(.., Some("tiny-skia"))`) renders without any
  adapter, so the fallback path is tested by the normal test run on every Linux machine.

### 4.2 Upload cost: 1080p I420 every frame

`cargo test --release -p fluxer-ui --test video_widget upload_1080p -- --ignored --nocapture`:
30 frames of a 1920x1080 test pattern into a 1280x720 offscreen window, each frame new (three
planes written with `queue.write_texture`), then the same frame again 30 times (no upload).
The times include the whole offscreen frame (render pass, copy to a buffer, map, read back),
which dominates; the difference is the upload.

| Adapter | With upload | Without | Upload share |
|---|---|---|---|
| NVIDIA RTX 5090 (Vulkan, iced's HighPerformance pick) | 1.6–3.2 ms | 1.1–2.7 ms | ≈ 0.5 ms |
| lavapipe, Mesa (Ubuntu 22.04 container, the CI reference) | 2.6 ms | 1.9 ms | ≈ 0.7 ms |

Machine: AMD Ryzen 9 9950X, RTX 5090, CachyOS. (Ranges are several runs; the machine was
building at the same time.) Conclusion: uploading a 1080p frame per display frame is cheap
on a GPU and acceptable even on a software adapter; no staging-buffer ring or NV12 texture
path is needed for 1080p30/60.

### 4.3 Memory per key

- wgpu: three `R8Unorm` textures of the frame's size and half size: width × height × 1.5
  bytes, so 3.0 MiB for 1080p, 1.3 MiB for 720p, 11.9 MiB for 4K. They exist once per key
  (not per widget), are recreated when the frame size changes and are dropped at the end of
  the first frame after the key left the `FrameBus`. A key that stays on the bus but is no
  longer drawn keeps its textures: the runtime removes keys of tracks it unsubscribes from.
  Frames larger than the device's `max_texture_dimension_2d` (2048 on GL downlevel) are
  downscaled on the CPU before upload.
- tiny-skia: one RGBA image per widget at the drawn size (4 bytes per drawn pixel), rebuilt
  only on a new generation or a new drawn size.
- Plus the frame on the bus itself (owned by `fluxer-video`, one per key).

### 4.4 Colour accuracy

`fallback_matches_wgpu_within_tolerance` renders frame 42 of a 640x360 pattern 1:1 on both
paths and compares with `fluxer_video::convert::i420_to_rgba` (libyuv's arithmetic): both
paths and their difference stay under 2 levels mean absolute error per channel, and the
pattern's counter reads back from both. The shader uses libyuv's constants in its fixed point
(`y * 257 * 18997 / 65536`, chroma in 1/64), so differences come only from rounding versus
libyuv's truncation and from bilinear chroma (libyuv repeats each chroma sample).

### 4.5 Redraws: why the subscription alone is not enough

`window::frames()` fires only on `RedrawRequested`, and iced requests a redraw after an update
or when a widget asks. A subscription that emits only when a generation moved therefore stops
the frame clock at the first display frame without a new video frame (any video slower than
the display), and nothing wakes it when the next frame arrives. So the widget itself, while
its key has a frame, asks for a redraw at most 16.7 ms (`video::POLL`) after each one; with
no key on the bus it asks for nothing, so an idle call does not spin. `redraw_subscription`
is kept as the spec's application-side signal (it emits once per frame in which a watched
key's generation moved) for views that must react to frames arriving. A wake-up from the
runtime when a frame is published (a notifier next to the `FrameBus`) would avoid redrawing
while a stream stalls; that is Screen share 21's call if it matters.
## 2. Linux screen capture through libwebrtc's `DesktopCapturer` (Screen share 4, #151)

SDK as pinned by `Cargo.lock`: `libwebrtc` 0.4.0 / `webrtc-sys` 0.3.53, prebuilt
`webrtc-a545de4` (defines `WEBRTC_USE_PIPEWIRE` and `WEBRTC_USE_X11`, *spikes §1.1*), feature
`glib-main-loop`. Code: `crates/fluxer-capture/src/desktop/` (`linux.rs`; shared part in `mod.rs`, §3.4); real-device tests:
`crates/fluxer-capture/tests/linux_real.rs`.

Machine: AMD Ryzen 9 9950X (32 threads), CachyOS (kernel 7.3), KDE Plasma on Wayland
(`kwin_wayland` with XWayland on `:0`), xdg-desktop-portal-kde, PipeWire. Two 3840×2160
outputs (`DP-3`, `DP-4`).

**Result: the baseline works; no fallback.** The PipeWire/portal path of `DesktopCapturer`
starts the portal correctly from a plain Rust process, and the X11 path captures real frames.
The `ashpd` + `pipewire` `portal.rs` fallback of spec §7.1 is not needed.

### 2.1 What `DesktopCapturer::new` does per session

A throwaway probe calling `DesktopCapturer::new(DesktopCapturerOptions::new(t))` for each
source type, then `get_source_list().len()`:

| Environment | `Screen` | `Window` | `Generic` |
|---|---|---|---|
| No session (`env -u DISPLAY -u WAYLAND_DISPLAY -u XDG_SESSION_TYPE`, as in the CI container) | `None` | `None` | `None` |
| KDE Wayland (`XDG_SESSION_TYPE=wayland`, `WAYLAND_DISPLAY` set) | `Some`, 1 source | `Some`, 1 source | `Some`, 1 source |
| XWayland as X11 (`env -u WAYLAND_DISPLAY XDG_SESSION_TYPE=x11`) | `Some`, 2 sources | `Some`, 3 sources | `None` |

- Without a session nothing panics or crashes: libwebrtc returns no capturer.
  `DesktopScreenCapturer::new()` does not get that far: it reads the session itself and
  returns `CaptureError::Unsupported("no Wayland or X11 display session")` (CI test
  `new_without_session_is_an_error_not_a_panic`).
- Under Wayland **every** source type goes to the portal (libwebrtc checks
  `XDG_SESSION_TYPE == wayland` and `WAYLAND_DISPLAY`, then prefers PipeWire for screens and
  windows too), each with one pseudo-source. So the backend decides the session exactly the
  way libwebrtc does (`DisplaySession::detect`) and on Wayland offers only
  `SourceChoice::SystemPicker` (`Generic`).
- `Generic` does not exist under X11 (`None`): there is no system picker there.

### 2.2 The portal from a Rust process with the GLib thread

`dbus-monitor --session` during `wayland_portal_capture_delivers_non_black_frames`: libwebrtc
calls `ScreenCast.CreateSession` (answered in 38 ms), then `SelectSources` with
`types = 3` (monitor | window), `cursor_mode = 2` (embedded; `set_include_cursor(true)`),
`persist_mode = 1` (for the session only, no restore token), answered, then `Start`, which
shows KDE's picker dialog. The responses are signals the GLib main loop dispatches, so the
loop libwebrtc's `glib-main-loop` feature starts on its own thread (only when
`WAYLAND_DISPLAY` is set, quit when the capturer drops) is enough: the app does not need to
run GLib on its main thread, and winit's event loop is not involved. Inside the winit app
itself this was not run (the app wires capture in Screen share 21); nothing in the path uses
the main thread.

Until the person picks, every `capture_frame()` yields libwebrtc's temporary error, so the
backend reports nothing (no `Started`, no `Stalled`) while the dialog is open; `start`
returns at once. Dropping the capturer with the dialog still open returns promptly (the
120 s run below ended at 120.01 s).

**Not verified on this machine: frames through the portal, and the end of a portal
session.** Both need a person to click in KDE's dialog (and later on the tray indicator), and
the agent that ran this task has no way to click; the 120 s
`wayland_portal_capture_delivers_non_black_frames` run timed out at the picker. What the code
assumes, from libwebrtc's `BaseCapturerPipeWire`: a cancelled picker and a stream the
compositor ends both turn into libwebrtc's permanent error, which the backend reports as
`Ended(Cancelled)` before the first frame and `Ended(SessionEnded)` after it (unit test
`portal_failure_is_cancelled_before_frames_and_session_ended_after` with a scripted grabber).
Run by hand on a desktop:

```text
FLUXER_CAPTURE_TESTS=1 cargo test --release -p fluxer-capture --test linux_real -- --ignored --nocapture wayland portal
```

Screen share 21's acceptance checklist should include this run.

### 2.3 Pixel format, pacing, CPU (X11 through XWayland)

`x11_lists_screens_and_windows_with_thumbnails`, release build:

```text
env -u WAYLAND_DISPLAY XDG_SESSION_TYPE=x11 FLUXER_CAPTURE_TESTS=1 \
    cargo test --release -p fluxer-capture --test linux_real -- --ignored --nocapture x11
```

- **Pixel format**: `DesktopFrame` is 4 bytes per pixel, BGRA in memory (libyuv's "ARGB"),
  rows `stride()` bytes apart, `data()` = `stride × height` bytes. libyuv `ARGBToI420`
  (`yuv_helper::argb_to_i420`) gives the same BT.601 limited-range values as
  `fluxer_video::convert::bgra_to_i420` within ±1 (unit test
  `bgra_frames_become_i420_at_target_size`); scaling is `I420Buffer::scale` (libyuv box
  filter) to the largest even size that fits the target, never upscaled.
- **Listing**: 2 screens (`DP-4`, `DP-3`, titled by output name) and 3 windows, each with a
  thumbnail (480×270 for screens, 480×246, 478×270, 432×270 for windows), in 55–75 ms in all.
  libwebrtc gives no pid or application name for a window.
- **Pacing**: `capture_frame()` is synchronous on both paths (the callback runs inside it), so
  a pull loop at the target rate delivers exactly that rate: 91 frames in 3.000 s at 30 fps.
- **CPU at 1080p30**: capturing a 3840×2160 output, converting and downscaling to 1920×1080 at
  30 fps took **15–18 % of one core** (process user + system time over 3 s; debug and release
  builds alike: the work is in libwebrtc and libyuv, which are always optimised).
- **XWayland caveat**: the screen frames from XWayland's root window are black (luma flat at
  16): Wayland surfaces are not in it. XWayland windows capture fine (luma mean 46, spread
  189). A real X11 session does not have this problem; under Wayland the backend uses the
  portal, not X11.
- `switch` from a screen to a window keeps the session (no `Ended`) and reports `Started`
  again with the window's size (1920×984) before its frames.

### 2.4 What later tasks build on

- Screen share 21: `default_backends()` returns `DesktopScreenCapturer` on a Linux desktop and
  `Unsupported` without a session. On Wayland show no in-app picker
  (`capabilities().in_app_picker == false`); `start(SystemPicker)` returns immediately and
  `Started` arrives only after the person picks, possibly much later; `Ended(Cancelled)`
  means the dialog was closed.
- Screen share 30: the `glib-main-loop` feature makes every binary that links
  `fluxer-capture` need `libgio-2.0.so.0`, `libgobject-2.0.so.0` and `libglib-2.0.so.0`
  (`readelf -d` of the test binary; `webrtc-sys` alone only uses the headers). They are on
  every Linux desktop, but they are new `NEEDED` entries for the AppImage's dependency check
  and `AppRun`.
- Screen share 14 (stream audio): window sources carry no pid on X11, so application audio
  cannot be matched by pid from a picked window there.

## 3. Windows screen capture (Screen share 5, #152)

Code: `crates/fluxer-capture/src/desktop/` (since the integration with Screen share 4: the
shared session machine in `mod.rs`, libwebrtc in `rtc.rs`, Windows in `win.rs`; see §3.4),
`crates/fluxer-capture/tests/windows_real.rs`. SDK: `libwebrtc` 0.4.0 / `webrtc-sys` 0.3.53,
prebuilt `webrtc-a545de4` (m137 headers).

Outcome: **built on libwebrtc's `DesktopCapturer` (the spec's baseline); no fallback built.**
**No Windows desktop was available to the implementer** (the task ran on a Linux machine), so
nothing below marked *unverified* was observed on Windows: the facts come from the SDK source
and the prebuilt's headers. The real-device tests exist and are `#[ignore]` +
`FLUXER_CAPTURE_TESTS=1`; whoever first runs them on Windows 10/11 should fill in the
*unverified* items here (tracked in #204). The Windows code was type-checked and linted on Linux with
`cargo clippy --target x86_64-pc-windows-msvc -p fluxer-capture --all-targets -- -D warnings`
(`DOCS_RS=1` skips webrtc-sys's native build; `CC/CXX/AR_x86_64_pc_windows_msvc` pointed at
stub scripts that write empty outputs, since only a check is needed); the Windows runner is
the first real build and link.

### 3.1 What the SDK does on Windows (read, not observed)

- `webrtc-sys/src/desktop_capturer.cpp` (`_WIN64`): Screen → `set_allow_wgc_screen_capturer(true)`;
  Window → `set_allow_wgc_window_capturer(true)` and
  `set_enumerate_current_process_windows(false)` (the list already omits this process's
  windows; `desktop/win.rs` also filters by owner pid); `set_allow_directx_capturer(true)` for
  both; `set_prefer_cursor_embedded(include_cursor)`.
- libwebrtc chooses: WGC where `IsWgcSupported`, else DXGI duplication (screens) or GDI. The
  SDK exposes no choice, no WGC fallback flag (`allow_wgc_capturer_fallback` stays false) and
  no zero-hertz mode.
- `capture_frame()` delivers **synchronously**: `wgc_capturer_win.h` "The callback that we
  deliver frames to, synchronously, before CaptureFrame returns"; DXGI and GDI capturers do
  the same. `desktop/rtc.rs` relies on it (the frame is converted in the callback into a slot, read after the call).
- Source ids: screens are libwebrtc screen ids, windows are `HWND`s (as `u64`). The
  backend's ids are `screen:<id>` / `window:<hwnd>`; the owner pid comes from
  `GetWindowThreadProcessId`, the app name from `QueryFullProcessImageNameW`.
- Screen titles from libwebrtc are device names, so screens are titled "Screen N" in list
  order, as Chromium's picker does.

### 3.2 Spike questions

| Question | Answer |
|---|---|
| Pixel format | BGRA (libwebrtc `DesktopFrame` is always 4 bytes per pixel, B,G,R,A; `kBytesPerPixel = 4`). Stride may exceed width × 4; libyuv reads it with its stride. *Unverified on hardware.* |
| Yellow WGC border | `DesktopCaptureOptions::wgc_require_border_` defaults to **false** in this prebuilt (`desktop_capture_options.h:310`), so libwebrtc asks WGC for a borderless session; Windows honours that only where borderless capture is allowed (Windows 11; Windows 10 shows the border). The SDK cannot change it either way. *Unverified on hardware.* If the border shows where it must not, that is the spec's trigger for the `wgc.rs` fallback. |
| Window minimise | `wgc_capture_session.h:136-140`: after a window is restored from minimised, the session waits for the first new frame; while minimised no new frame arrives → our `Stalled` after 3 s, `Resumed` on restore. Whether libwebrtc re-delivers the last frame instead (which would hide the stall) is *unverified*. |
| Window resize | WGC recreates its frame pool at the new size; frames come at the new size. The backend keeps them (scaled to fit the target) and, since the integration (§3.4), reports `Started` again with the new size first, as on Linux. *Unverified.* |
| Window closed | WGC `item_` Closed event → `ERROR_PERMANENT` → `Ended(SourceClosed)` (test `closing_captured_window_reports_ended`). *Unverified.* |
| Server Core (CI runner) | Not observed yet: the first Windows CI run of `server_core_reports_unsupported_or_lists_nothing_without_panicking` answers it. Either outcome passes: `new()` → `Unsupported`, or a capturer whose list is empty/an error and whose `start` errors without panicking. |
| CPU at 1080p30 | *Not measured* (no Windows machine). As implemented by Screen share 5 the per-frame work was one copy of the BGRA frame, an area downscale and BGRA→I420 in `fluxer-video` (scalar Rust); the integration (§3.4) replaced it with what Linux measured at 15–18 % of one core for 4K→1080p30 (§2.3): libyuv `ARGBToI420` and `I420Buffer::scale` straight from libwebrtc's frame, no copy. Measure with `screen_capture_delivers_frames` at 1920×1080/30 and Task Manager. |

### 3.3 For later tasks

- `DesktopScreenCapturer::new()` is cheap (it creates and drops one screen capturer); the
  runtime (Screen share 21) can call `default_backends()` at start-up.
- `list_sources(true)` opens one WGC session per source for its thumbnail (4 in parallel,
  ≤ 500 ms each): with many windows this takes a second or two and, on Windows 10, may flash
  the border on each window. Call it off the UI thread; refreshing it every second while the
  picker is open (spec §7.1) should be measured first.
- `window_audio` is `false` here; Screen share 15 decides application audio.

### 3.4 One backend for Linux and Windows (integration of Screen share 4 and 5)

Screen share 4 and 5 ran in parallel and each wrote `desktop.rs`. They are merged into one
`desktop` module; where they chose differently, one choice now holds on both OSes:

- **Structure** (Screen share 5's): `DesktopScreenCapturer` over an OS `Lister` and `Opener`,
  so the whole capturer (start, switch, update, stop, reap, thumbnails) is unit tested with
  scripted grabbers on both OSes, not just the capture loop.
- **Conversion** (Screen share 4's): libyuv in the frame callback, no BGRA copy, SIMD; with
  Screen share 5's crop of an odd last column or row before scaling (exact 2560×1440 →
  1920×1080 from a 2561×1441 window, and odd frames that fit keep every pixel unresampled).
- **Started** (Screen share 4's, the crate contract): again whenever the size changes; the
  encoder needs to know.
- **First-frame timeout** (Screen share 5's): 10 s for a listed source; never for the portal,
  whose picker may stay open (Screen share 4's `Cancelled`/`SessionEnded` mapping kept).
- **End of a session** (Screen share 5's review fix): the thread sets an `ended` flag before
  every `Ended` (`SourceClosed`, `Cancelled`, `SessionEnded`), so `start` right after
  `Ended` is never `AlreadyStarted`; Screen share 4's `reap` only checked that the thread had
  finished, which it has not while it drops the sink. Tested for a closed window and for a
  cancelled portal.
- **Thumbnails** (Screen share 5's, per OS): up to 500 ms per source, retried every 15 ms;
  four in parallel on Windows, one at a time on Linux (X11 answers at once, §2.3).

## 5. Linux hardware encoding: VAAPI against software (Screen share 18, #165)

Machine as §1 (Ryzen 9 9950X; VAAPI H264 encode on the Radeon 610M iGPU, `renderD129`,
Mesa 26.2.6 radeonsi; `renderD128` is the RTX 5090, whose nvidia-vaapi-driver only decodes;
no CUDA toolkit, so no NVENC). `webrtc-sys` 0.3.53 built with libva 2.24's headers; the
test binary is a debug build, libwebrtc the release prebuilt; `livekit-server` v1.12.0
`--dev` on loopback. Test: `crates/fluxer-voice/tests/hw_encoder.rs` (`FLUXER_HW_ENCODER_TESTS=1`).

**The machine was shared** with other agents' builds during every run (load average 13–44 on
32 threads), so CPU and frame rates are single, noisy runs: read CPU as ±30 % and the VAAPI
frame rates as a range (below).

### 5.1 What works

- `vaapi_reports_hardware_and_publishes` passes: the probe reports
  `[Av1, H264 (hardware), Vp9, Vp8]`; "Prefer hardware" publishes H264 through
  `VAAPI H264 Encoder` (`powerEfficientEncoder` true), "Prefer software" through `OpenH264`
  (false), and the second session decodes the test pattern from both (FFmpeg).
- The SDK already falls back on its own when a backend lacks the codec (`Create()` in
  `ws/src/video_encoder_factory.cpp`), so the old mapping (`PreferHardware` → `Hardware`
  always) produced the same encoders. What this task adds is choosing the backend from the
  probe's per-backend lists (`EncoderLists::choose`): no SDK fallback warning, and the
  publish log says beforehand which backend and whether it is hardware.
- Lazy loading: `webrtc-sys` dlopens `libva.so.2` / `libva-drm.so.2` in
  `VAAPIVideoEncoderFactory::IsSupported()` before using them, so a build with VAAPI starts on
  a machine without libva (the release workflow's `linux-clean` job starts the AppImage on a
  bare `ubuntu:22.04`).

### 5.2 Cost and quality (`vaapi_against_software_cost`)

1920×1080 from a 60-frame pool of the test pattern with noise in the bars (made before the
run, so feeding costs only the copies), published at the original's 1080p floors (4.5 Mbit/s
at 30 fps, 6 Mbit/s at 60), `MaintainResolution`; 3 s settling, then 5 s measured. Columns:
*enc fps* and *kbit/s* = the last `EncoderStats` of the window; *dec fps* = frames the viewer
received; *CPU* = user + system time of the whole process (sender, viewer's decoder, both peer
connections) per second; *PSNR* = mean luma PSNR of the bars of 30 received frames against
the frames sent (the counter row excluded). The idle feed (frames pushed, nothing published)
cost 22–70 ms/s.

2 bits of noise (screen-like: mostly flat, small texture):

| codec | Encoder path | fps | encoder | hw | enc fps | kbit/s | dec fps | CPU ms/s | PSNR dB |
|---|---|---|---|---|---|---|---|---|---|
| H264 | PreferHardware | 30 | VAAPI H264 Encoder | true | 13 | 1297 | 10.8 (27.2, 30.2 in two earlier runs) | 156–188 | 46.5 |
| H264 | PreferSoftware | 30 | OpenH264 | false | 30 | 338 | 30.0 | 248–404 | 46.4 |
| VP9 | PreferSoftware | 30 | libvpx | false | 29 | 1723 | 30.0 | 616–1022 | 45.6 |
| VP8 | PreferSoftware | 30 | libvpx | false | 30 | 997 | 30.0 | 458–694 | 45.1 |
| AV1 | PreferSoftware | 30 | libaom | false | 29 | 850 | 30.2 | 672–1040 | 46.5 |
| H264 | PreferHardware | 60 | VAAPI H264 Encoder | true | 40 | 6620 | 43.2 (41.6, 42.0) | 262–532 | 45.7 |
| H264 | PreferSoftware | 60 | OpenH264 | false | 47 | 601 | 47.2 (59.8, 60.0) | 412–1147 | 46.4 |
| VP9 | PreferSoftware | 60 | libvpx | false | 55 | 3109 | 55.6 (47.8, 60.0) | 1230–2296 | 45.5 |
| VP8 | PreferSoftware | 60 | libvpx | false | 60 | 2078 | 59.8 | 994–1514 | 43.4 |
| AV1 | PreferSoftware | 60 | libaom | false | 61 | 1725 | 60.0 | 1182–2252 | 46.4 |

6 bits of noise (close to incompressible; PSNR is then bounded by the noise itself, ≈ 24 dB
for every codec that keeps up, so it says nothing about the encoders):

| codec | Encoder path | fps | encoder | enc fps | kbit/s | dec fps | CPU ms/s |
|---|---|---|---|---|---|---|---|
| H264 | PreferHardware | 30 | VAAPI | 29 | 3782 | 28.8 | 156 |
| H264 | PreferSoftware | 30 | OpenH264 | 3 | 3750 | 2.4 | 176 |
| VP9 | PreferSoftware | 30 | libvpx | 30 | 4457 | 30.0 | 1072 |
| VP8 | PreferSoftware | 30 | libvpx | 29 | 4517 | 30.0 | 608 |
| AV1 | PreferSoftware | 30 | libaom | 19 | 4578 | 19.4 | 794 |
| H264 | PreferHardware | 60 | VAAPI | 25 | 6035 | 27.4 | 172 |
| H264 | PreferSoftware | 60 | OpenH264 | 4 | 5309 | 3.4 | 206 |
| VP9 | PreferSoftware | 60 | libvpx | 59 | 5722 | 60.0 | 1576 |
| VP8 | PreferSoftware | 60 | libvpx | 59 | 5961 | 60.0 | 1150 |
| AV1 | PreferSoftware | 60 | libaom | 26 | 4148 | 23.4 | 872 |

What it says:

- **CPU:** VAAPI H264 costs about the idle feed plus the viewer's decode: 0.15–0.2 core at
  1080p30, 0.25–0.5 at 1080p60, against 0.6–1.0 (VP9) and 0.7–1.0 (AV1) cores at 1080p30 and
  1.2–2.3 cores at 1080p60. Hardware encoding is worth it for CPU on this machine.
- **Quality at the same content:** equal within 1 dB (45.6–46.6 dB) for H264 (either), VP9
  and AV1 on screen-like content, except one VAAPI 1080p60 run at 43.1 dB; VP8 is 1–2 dB
  behind. VAAPI spends far more bits than
  OpenH264 for the same PSNR (1.3–6.6 Mbit/s against 0.3–0.6) — it uses the ceiling.
- **Frame rate is the iGPU's limit**, not the CPU's: the Radeon 610M (2 CUs) delivered
  1080p30 at 27–30 fps in two runs and 11 fps in the third (cause not found; the machine was
  heavily loaded), and 1080p60 at 40–43 fps in every run.
  A discrete AMD/Intel GPU should not have this limit; NVENC was not testable (no CUDA
  headers).
- **The viewer's FFmpeg H.264 decoder logs `illegal short term buffer state detected`** for
  VAAPI's stream, mostly at 1080p60 (22 lines in a 2-bit run, 1–4 in others); frames still
  decode and the pattern reads back. Not seen with OpenH264. Worth watching in the acceptance
  test with an Electron viewer; not acted on here.
- **OpenH264 collapses on noisy content** (2–4 fps at both rates, rate control skipping
  frames, as §1.4 found), which confirms the original's ranking: H264 first only when it is
  hardware (spec §3.4).
- Nothing here changes the defaults: "Encoder path" auto already gives VAAPI for H264 when it
  is listed, and codec negotiation (Screen share 12, spec §3.4) ranks H264 first only when the
  probe says hardware.

### 5.3 For later tasks

- **Screen share 12:** `CodecCapabilities.encode` marks H264 hardware by what the hardware
  backend lists, independent of "Encoder path" (it is sent once per process). With "Prefer
  software" the share uses OpenH264 while the ranking still treats H264 as hardware (first);
  the ranking should treat `hardware` as false when `EncodeParams.backend` is
  `PreferSoftware` (#231).
- **Screen share 30:** CI and release images now install `libva-dev` and check that
  `pkg-config` finds it; the AppImage needs no new runtime dependency (`libva` optional, as
  spec §12 says).
- Commands: `tools/livekit-test-server.sh &`, then
  `env -u LIBVA_DRIVER_NAME FLUXER_HW_ENCODER_TESTS=1 [FLUXER_HW_NOISE_BITS=6] cargo test -p fluxer-voice --test hw_encoder -- --ignored --nocapture --test-threads=1`.

## 6. Windows hardware H.264 through the pre-encoded path (Screen share 19, #166)

Code: `crates/fluxer-voice/src/mf_encoder.rs` (Windows, feature `mf-encoder`, off by default),
`rtc::pre_encoded` in `crates/fluxer-voice/src/rtc.rs` (the part shared by every OS),
`crates/fluxer-voice/tests/mf_encoder.rs` (`FLUXER_HW_ENCODER_TESTS=1`). SDK as §1
(`livekit` 0.10.1, `webrtc-sys` 0.3.53).

Outcome: **the encoder is built, but its exit condition could not be checked: the feature
stays off and Windows ships software-only (spec §16 Q2) until it is.** No Windows machine with
a GPU was available to the implementer (Linux desktop; the Windows CI runner has no GPU), so
`mft_found_and_encodes_pattern`, `keyframe_on_request`, `rate_control_within_20_percent` and
the interop test with the feature have **not run**. The Windows code is type-checked and linted
on Linux exactly as §3 describes (`cargo clippy --target x86_64-pc-windows-msvc -p fluxer-voice
--features mf-encoder --all-targets -- -D warnings`, `DOCS_RS=1`, stub `CC`/`CXX`/`AR`). The
SDK side of the path was observed on Linux (§6.2). Follow-up: run the three tests and the
interop test on Windows with NVIDIA, AMD and Intel GPUs, then decide whether the feature goes on
(#229).

### 6.1 What the SDK's pre-encoded path does (read in `webrtc-sys` 0.3.53)

- `NativeVideoSource::new_encoded(resolution)` + `capture_encoded_frame(EncodedVideoFrame { codec,
  payload, timestamp_us, frame_type, resolution, .. })`; publishing with
  `video_encoder: VideoEncoderBackend::PreEncoded` makes WebRTC use
  `PassthroughVideoEncoder` (`src/passthrough_video_encoder.cpp`), which forwards the bytes as
  they are. It is listed by `list_available()` on every build (§1.2), Windows included.
- **H.264 SDP**: the pass-through offers `profile-level-id=42e01f` (constrained baseline,
  level 3.1), `packetization-mode=1`; it matches negotiated formats by codec only. Hence the
  MFT is set to Baseline with no B-frames. Level 3.1 nominally ends at 1280×720; 1080p
  streams exceed what the SDP announces. FFmpeg (§6.2) and browsers decode them anyway, but a
  strict hardware decoder on a viewer might not: one of the things to watch on Windows.
- **Keyframes**: when WebRTC wants one (PLI/FIR, a new subscriber, reconfiguration) and the
  frame it is handed is a delta, the pass-through sets a request that
  `take_keyframe_request()` returns. It also tracks the chain: a delta after a gap (a frame
  WebRTC dropped before `Encode`) is not sent, deltas are held until the next keyframe, and a
  keyframe is requested. Every access unit therefore matters; nothing upstream may skip one
  silently, which is why the pump never drops an encoded unit and only drops raw frames.
- **Rate**: `SetRates` stores the allocation, `take_rate_control_request()` returns it once.
  The pass-through declares `has_trusted_rate_controller` (WebRTC's frame dropper stays off):
  the upstream encoder alone keeps the bitrate.
- **Statistics**: `encoderImplementation` is `"LiveKit pre-encoded passthrough"` and
  `powerEfficientEncoder` false, so `rtc.rs` reports the MFT's name and `hardware: true`
  itself.

### 6.2 The pre-encoded path observed on Linux (throwaway probe, not committed)

To see the SDK's half without Windows: a probe published H.264 from ffmpeg's `h264_nvenc`
(the RTX 5090 of §1; driver 620.70.06; ffmpeg 9.0.2; Baseline, no B-frames, AUD per frame,
640×360 at 30 fps, `fluxer-video`'s pattern) through `new_encoded` + `PreEncoded` to
`livekit-server` 1.12.0 on loopback, with `max_bitrate` 1.5 Mbit/s, and a viewer joining 2 s
after the publish. Two feeds: every frame an IDR, and one IDR at the start with an IDR from an
all-intra encode of the same frame substituted whenever `take_keyframe_request()` was true.

| feed | keyframe requests | rate requests | viewer | sender stats |
|---|---|---|---|---|
| all IDR | none (the frames already are keyframes) | 1.09 → 1.25 → 1.5 Mbit/s over 1 s, 29–30 fps | FFmpeg decoded 180/180, counters rising, first frame 8 ms after subscribing | `LiveKit pre-encoded passthrough`, power-efficient false, 1 PLI |
| one IDR + IDR on request | at the first frame after publishing (0.47 s: frames captured before the encoder existed were dropped, so the chain began on a delta) and 60 ms after the viewer subscribed (its PLI) | the same | decoded 178, the first frame 60 ms after subscribing, 1 keyframe decoded, none dropped | 2 keyframes encoded in 229 frames |

What follows for the encoder: requests come exactly when a real encoder would need to make a
keyframe (start, new viewer), and the rate requests never exceeded `max_bitrate` (WebRTC caps
them itself; the pump caps them again in case). A late viewer gets a picture as soon as the
keyframe it asked for is sent, so the MFT must turn a request into an IDR on the very next
frame (`CODECAPI_AVEncVideoForceKeyFrame` before `ProcessInput`; `keyframe_on_request`
checks it). The substituted-IDR feed showed drift in about a quarter of the counters (the
deltas after the substitute reference a different picture), an artefact of the probe, not of
the path.

### 6.3 The encoder as built (`mf_encoder.rs`)

- `MFTEnumEx(VIDEO_ENCODER, HARDWARE | SORTANDFILTER, out = H264)`; the first transform that
  opens is used, its friendly name reported (`hardware_h264_encoders()`, `available()` once
  per process). COM: the multithreaded apartment on the encoder thread; `MFStartup` once.
- Settings through `ICodecAPI` before the types (CBR, mean bitrate, low latency, GOP of 60 s,
  0 B-frames), output type H.264 Baseline with `MF_MT_AVG_BITRATE`, input type NV12 (or the
  transform's own NV12 entry if it refuses one built here).
- Hardware MFTs are asynchronous: unlocked, then driven by `METransformNeedInput` /
  `METransformHaveOutput` polled without blocking (1 s deadline per frame, 50 ms wait for the
  frame's own output; later output comes with the next frame).
- Output: Annex B (length-prefixed output rewritten), keyframe = `MFSampleExtension_CleanPoint`
  or an IDR slice; a keyframe without SPS/PPS gets the output type's
  `MF_MT_MPEG_SEQUENCE_HEADER` in front. Timestamps are the capture time (100 ns sample times).
- The rules around it are in `rtc::pre_encoded` and unit tested on every OS with a scripted
  encoder and sink: first frame and new sizes start on a keyframe, every request becomes one,
  WebRTC's rate within the share's ceiling (`set_limits` from `update_screen_encoding`), a 0
  target pauses encoding and keeps an owed keyframe, an encoder that cannot open for a size is
  not retried for it, frames go to one encoder thread latest-first.
- `codec_capabilities` adds `CodecCap { H264, hardware: true }` when the feature is on and
  `available()`; `publish_screen` takes the path for H.264 unless "Encoder path" is
  "prefer software".

### 6.4 To check on Windows (the follow-up)

```text
$env:FLUXER_HW_ENCODER_TESTS=1
cargo test -p fluxer-voice --features mf-encoder --test mf_encoder -- --ignored --nocapture
# with a livekit-server reachable (FLUXER_LIVEKIT_URL), the stream end to end:
$env:FLUXER_LIVEKIT_TESTS=1
cargo test -p fluxer-voice --features mf-encoder --test livekit_interop -- --ignored --test-threads=1 screen_share_pattern_arrives_for_each_encodable_codec
```

Unverified, in the order they are likely to bite: whether each vendor's MFT honours
`CODECAPI_AVEncVideoForceKeyFrame` on the next frame (`keyframe_on_request`); CBR accuracy at
screen-content bitrates and whether `CODECAPI_AVEncCommonMeanBitRate` changes apply mid-stream
(`rate_control_within_20_percent`); whether NV12 in system memory is accepted by all three
(some may want a D3D11 device manager, `MF_SA_D3D11_AWARE`, which this build does not set);
whether the first output carries SPS/PPS inline or only in the sequence header; CPU cost of the
I420 → NV12 copy at 1080p60. Exit as the plan says: keyframes on request and rate within 20 %
in the interop test, or the feature stays off.

### 6.5 Turned on without a hardware run (#229)

Charles, 2026-11-18: "Turn it on". The feature is on in every Windows build
(`apps/fluxer/Cargo.toml`; `cargo xtask package` names it too), so the Windows CI job
compiles, lints and runs every GPU-free test with it. **The MediaFoundation layer
(`mf_encoder.rs`) has still never run**: nothing in §6.4 is verified. What guards users:

- **Order** (#857's rule, `fluxer_core::voice::encoder_order`): the GPUs are the DXGI
  adapters (software ones left out), their kinds from wgpu's DirectX 12 adapters, the display
  GPU the adapter that drives the captured monitor (`fluxer_capture::display_of`: a window's
  nearest monitor, a screen's `HMONITOR` or display index, matched to DXGI outputs by GDI
  device name; else the primary monitor's adapter), the encoders the transforms `MFTEnum2`
  lists for each adapter's LUID (`MFT_ENUM_ADAPTER_LUID`; `MFTEnumEx` matched by vendor where
  that fails). The same INFO order line and `--debug-info` lines as on Linux, encoder `mft`;
  the "Encoding GPU" setting works the same way. Pure rules in `gpu::rules`, tested on Linux.
- **Self-test before first use** (`selftest.rs`, per transform and GPU and per resolution
  class = the lowest level of Table A-1 for size and frame rate): 6 pattern frames at the
  share's size, rate and bitrate, keyframes asked at 0 and 3 (up to 4 more frames to flush),
  bounded at 1.5 s. The output must pass `h264_check::check_stream` (Annex B and NAL header
  syntax, SPS and PPS first, SPS size = the share's, Baseline without CABAC, level at least the
  table's minimum, IDR first and at frame 3 with its SPS, keyframe flags honest, slices with
  sane headers in every unit, at most 4× the bitrate's budget plus a quarter raw frame per
  keyframe) and decode with FFmpeg's software decoder to the pattern (frame counters, and a
  mean difference per plane of at most 12). A failure (the check named in the WARN line), an
  error, a panic or the timeout makes the transform unusable at that class for the run; the
  next step or software takes over, and the one-time "Hardware encoder unavailable" notice
  names "Encoder path" → "Prefer software". Passes are remembered too.
- **During the share** (`rtc::pre_encoded::Pump`): an encoder error, no output for 2 s of
  capture time, or an access unit the per-unit checks reject (`h264_check::UnitChecker`; the
  unit is not sent) gives that transform up for the rest of the run; the next one starts on a
  keyframe; with none left the room republishes the video track on WebRTC's software encoder.
- **Level**: `MF_MT_MPEG2_LEVEL` = the table's minimum (#764), dropped if the transform
  refuses the output type with it.
- **Tested here**: the stream checks against real streams of OpenH264 (`h264enc`), NVENC and
  VAAPI (radeonsi), made by `tools/h264-fixtures/make.sh`, and broken variants of them; the
  Rust level table against `webrtc-sys`'s C++ one; the self-test with replayed real streams
  (pass, delayed output, each failure kind, a hang, a panic, results kept per run); the pump's
  fallbacks with scripted encoders; the Windows ordering rules. The Windows code (DXGI, wgpu,
  `MFTEnum2`, the monitor lookup, the room's software republish) is type-checked and linted
  only (`cargo clippy --target x86_64-pc-windows-msvc --workspace --all-targets -- -D
  warnings` from Linux: webrtc-sys's native build skipped with `DOCS_RS=1` in a first run,
  stub C/C++ compilers, FFmpeg's Windows binding `tools/ffmpeg/bindings/8.0.3-r1-win-x64.rs`);
  nothing of it was linked or run. The checklist for the first Windows users is
  `docs/acceptance/screenshare.md` item 10. #229 stays open until it has been run.
