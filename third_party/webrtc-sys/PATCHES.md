# Changes against `webrtc-sys` 0.3.53

The published package (`webrtc-sys-0.3.53.crate`, sha256
`dbfe2c11c98bfd4839242abf9a4b8ddb16a7ff3cbf87416f40928a06886eb5c7`, upstream
[livekit/rust-sdks](https://github.com/livekit/rust-sdks), path `webrtc-sys/`) with the changes
below. Line numbers name the published files. See `../README.md` for how to upgrade. Every
change in a source file is marked `fluxer-native patch (PATCHES.md)`.

## NVENC H.264 above 720p30, and "Prefer hardware" that sends nothing (#764)

Measured on an RTX 5090 (driver 620.70) with `tools/capture-consistency/run.sh --chain` (#589,
#763); the numbers are in #764's pull request.

### The level and the profile of the NVENC H.264 encoder

`NvidiaVideoEncoderFactory` offers H.264 as `profile-level-id=42e01f` (Constrained Baseline,
level 3.1) with `level-asymmetry-allowed=1` (`src/nvidia/nvidia_encoder_factory.cpp:230`), and
`NvidiaH264EncoderImpl` configured NVENC with the level of the negotiated format
(`src/nvidia/h264_encoder_impl.cpp:101`). Level 3.1 admits at most 108 000 macroblocks per
second (1280×720 at 30 fps), so for 1280×720 at 60 fps, 1920×1080 at 60 fps and anything larger
`nvEncInitializeEncoder` failed with error 8 (`NV_ENC_ERR_INVALID_PARAM`; FFmpeg's `h264_nvenc`
names it "Invalid Level"). libwebrtc then switched to OpenH264 when the backend was "auto", and
sent nothing at all when it was "hardware" (next section). Its profile was never set:
`nv_profile_guid_` (`src/nvidia/h264_encoder_impl.h:80`) is not initialised anywhere, and at
1280×720 at 30 fps, the one size that started, NVENC produced a **High** profile stream under a
Constrained Baseline negotiation.

- `include/livekit/h264_level.h` (new): `livekit_ffi::h264_minimum_level_idc(width, height,
  fps, max_bitrate_bps, high_profile)`, the lowest level of Table A-1 of ITU-T H.264 whose
  limits admit the stream (macroblocks per frame and per second, each side at most
  Sqrt(MaxFS × 8) macroblocks, the bitrate with the profile's cpbBrVclFactor), as the SPS's
  `level_idc`; 0 when no level does. This is how Chromium's hardware encoders choose the level
  (`media/video/h264_level_limits.cc`, `FindValidH264Level`) instead of using the offer's:
  with `level-asymmetry-allowed=1` a sender may send a higher level than it offers to receive.
  1920×1080 at 60 fps is 4.2, 2560×1440 at 60 fps 5.1.
- `src/nvidia/h264_encoder_impl.cpp`:
  - `:8`: includes `livekit/h264_level.h` (and `<cstring>`, `:4`).
  - Before the constructor (`:78`): `H264ProfileToNvEncProfileGuid` (the NVENC profile of a
    negotiated H.264 profile; NVENC's Baseline is Constrained Baseline) and
    `NvEncH264ProfileName` (for the log).
  - Constructor (`:101`): sets `nv_profile_guid_` from the negotiated profile; the level is no
    longer taken from the format.
  - `InitEncode`, before the profile is applied (`:218`): the level is
    `h264_minimum_level_idc(codec_.width, codec_.height, codec_.maxFramerate,
    codec_.maxBitrate × 1000, High or not)`, or NVENC's own choice (`AUTOSELECT`) when no
    level of the table fits. The `NV_ENC_LEVEL_H264_*` values are the `level_idc` values.
  - Before `CreateEncoder` (`:236`): one `LS_INFO` line with what `nvEncInitializeEncoder` is
    given (`NVIDIA H264 NVENC config: …`: size, frame rate, profile, level and the SDP's
    `profile-level-id`, rate control mode, average and maximum bitrate, VBV, GOP, IDR period).
- H.265 and AV1 are unchanged: their encoders never set a level from the SDP
  (`src/nvidia/h265_encoder_impl.cpp` keeps the preset's, which is NVENC's automatic choice;
  `src/nvidia/av1_encoder_impl.cpp:178` asks for `NV_ENC_LEVEL_AV1_AUTOSELECT`). AV1 NVENC
  started and was received at 1920×1080 and 2560×1440 at 60 fps; for H.265 only FFmpeg's
  `hevc_nvenc` with the automatic level was checked at those sizes (the test share of H.265
  was published as VP8, see #764's pull request).
- Unit tests: `src/h264_level.rs` (new, `#[cfg(test)]` in `src/lib.rs` after `helper`, listed in
  `build.rs` after `src/packet_trailer.rs`, `:58`): a cxx bridge to the function and a table of
  sizes, frame rates and bitrates against Table A-1.

### "Prefer hardware" falls back to software when the hardware encoder breaks

`FixedVideoEncoderSelector` (`src/rtp_sender.cpp:91`), which a sender gets for any backend but
"auto", answered `OnEncoderBroken` (`:112`) by asking for its backend again. That is right for
the pre-encoded pass-through, which must not fall back, but a hardware encoder that cannot
encode the stream only breaks again, and libwebrtc then sends no video at all (0 frames in 30 s
at 1280×720 at 60 fps with NVENC).

- `IsHardwareBackend` (new, before the class): `Hardware`, `Nvenc`, `Vaapi`, `VideoToolbox`.
- `OnEncoderBroken`: when the backend is a hardware one and the encoder that broke is the one
  asked for explicitly, the selector asks for `Software` (tagged as the other backends are) and
  logs `Video encoder backend … failed for …; falling back to the software encoder`. From then
  on it never asks for the hardware backend again: `fell_back_` (new member, after
  `requested_`, `:136`) keeps `OnCurrentEncoder` (`:97`) and `SelectEncoder` (`:126`) from
  requesting it on the next bitrate or resolution change. If the software encoder breaks too,
  it returns nothing and libwebrtc's own fallback (the next negotiated codec) decides. The
  first break of the untagged encoder libwebrtc starts with still asks for the preferred
  backend explicitly, as upstream does. Pre-encoded is unchanged.
- `encoder_selector_trace_for_test(backend name)` (new, after the anonymous namespace, before
  `RtpSender::RtpSender`, `:143`; declared in `include/livekit/rtp_sender.h` before
  `_shared_rtp_sender`, `:80`): drives a selector through break, break, bitrate, resolution,
  break and returns what it asked for at each step.
- Unit tests (`src/rtp_sender.rs`, new `mod tests`): `fixed_selector_falls_back_from_broken_hardware`
  and `fixed_selector_keeps_asking_for_pre_encoded`.

The application finds out which encoder runs from the sender's statistics
(`encoderImplementation`, `powerEfficientEncoder`); `flaxative-voice` logs it and `flaxative-core`
tells a "Prefer hardware" user once.

### NVDEC's probe printed to stdout

`src/nvidia/nvidia_decoder_factory.cpp:157` wrote `Nvidia Decoder is supported.` to
`std::cout` whenever the build has the NVIDIA codecs and the host an NVIDIA GPU, ahead of
`fluxer --debug-info`'s report (and failing the package test that reads it). It goes to the
log (`RTC_LOG(LS_INFO)`) instead.

### A dump of the H.264 stream, for measurements

`src/video_encoder_factory.cpp`, before `VideoEncoderWrapper` (`:712`): `H264Dump`. With
`FLUXER_H264_DUMP=<file>` set, `VideoEncoderWrapper::OnEncodedImage` (`:794`) appends every
H.264 access unit any encoder of the process produces to `<file>` (Annex B), so that `ffprobe`
can read the SPS (profile, level) of what was sent. Off unless the variable is set; the
measurement test `crates/flaxative-voice/tests/sender_consistency.rs` documents it.

## VAAPI encoding on AMD and Intel, and the order of the hardware encoders (#857)

Measured on this repository's development machine: an AMD Radeon 610M (the integrated GPU of a
Ryzen 9 9950X, Mesa 26.2 radeonsi, `/dev/dri/renderD129`) next to an RTX 5090 that drives the
monitors (`renderD128`, `LIBVA_DRIVER_NAME=nvidia` set system-wide), with
`tools/capture-consistency/run.sh --chain`; the numbers are in #857's pull request. Intel
(iHD, i965) uses the same code with another driver and is untested.

### The VAAPI H.264 encoder

`src/vaapi/vaapi_h264_encoder_wrapper.{h,cpp}`, `src/vaapi/h264_encoder_impl.{h,cpp}`:

- **Level.** `render_sequence` wrote `level_idc = 41` (4.1) whatever the stream: 1920×1080 at
  60 fps (4.2) and 2560×1440 at 60 fps (5.1) were announced below their level. radeonsi does
  not refuse that (unlike NVENC, #764), so the encoder started; a strict decoder may not.
  `Initialize` (new last parameter `max_bitrate`) now computes the level once with
  `vaapi_h264_level_idc` (new, `include/livekit/h264_level.h`: `h264_minimum_level_idc` of
  #764, or 6.2 when no level of Table A-1 fits; VAAPI has no automatic choice) from the size,
  the frame rate and the codec's maximum bitrate (`h264_encoder_impl.cpp` `InitEncode` passes
  `codec_.maxBitrate`), kept in `VA264Config::level_idc` (new).
- **Garbage every 5 s: picture order count.** `Log2MaxPicOrderCntLsb` was 8 while
  `MaxPicOrderCntLsb` was `2 << 8` (and `MaxFrameNum` `2 << 16` for 16 bits). From the
  256th frame after each IDR frame (every 300 frames at 60 fps) on, where the 8-bit
  `pic_order_cnt_lsb` wraps, the stream from radeonsi carried every `frame_num` twice
  (FFmpeg: "illegal short term buffer state detected"), and a viewer decoded garbage until the
  next IDR frame: 105–158 frames of 60 s unreadable at every size measured, 1 frame in 7
  dropped or broken. Making the constants consistent (`1 << log2`) did not stop it (measured);
  `Log2MaxPicOrderCntLsb` is now 16, which the 5-s IDR period (at most 600 frames) never
  wraps, and both maxima are `1 << log2`. `frame_num` wraps at `MaxFrameNum` (`>=`, was `>`).
  `calc_poc` kept its state in function statics shared by every encoder of the process; it
  is in the context now (`VA264Context::poc_msb_ref`, `poc_lsb_ref`).
- **Entropy coding.** `Initialize` set CABAC for every profile; the factory offers only
  Constrained Baseline (`42e01f`), which has CAVLC only (A.2.1). CABAC now only for Main and
  High.
- **Rate control.** The frame rate was never given to the driver (no
  `VAEncMiscParameterTypeFrameRate`; the SPS timing said 30 fps), radeonsi's CBR padded every
  frame with filler data up to its target (WebRTC counted that as overshoot and dropped
  frames: 2079–2412 of 3118–3661 frames received), and new rates from WebRTC reached the
  driver only with the next IDR frame. Now: `render_frame_rate` (new) after the sequence
  parameters; `time_scale = 2 × fps`, `num_units_in_tick = 1`; `disable_bit_stuffing`; and
  `render_rate_control` (new) gives the bitrate and frame rate again with the next frame after
  `UpdateRates` changed them (`VA264Context::rates_changed`, new).
- **A frame that fails to encode** returned `WEBRTC_VIDEO_CODEC_ERROR`, which WebRTC takes as
  "drop this frame": a broken encoder sent nothing, frame after frame. It returns
  `WEBRTC_VIDEO_CODEC_ENCODER_FAILURE` now, which asks the sender's encoder selector for
  another encoder (next section).
- `InitEncode` logs what the encoder was given (`VAAPI H264 config: …`: size, frame rate,
  profile, level and the SDP's `profile-level-id`, bitrates, render node and driver).
- H.265 and AV1: this crate has no VAAPI encoder for them (`VAAPIVideoEncoderFactory` offers
  H.264 only, although radeonsi here encodes HEVC); unchanged.

### Which render node, with which driver

`src/vaapi/vaapi_display_drm.{h,cpp}`: `va_open_display_drm` tried `/dev/dri/renderD128`,
then `renderD129`, with libva's default driver only. With `LIBVA_DRIVER_NAME=nvidia` (NVIDIA's
VA-API decoder, which has no encode entry point) both failed and VAAPI was "unavailable" on a
machine whose AMD GPU encodes. Now `VaapiDisplayDrm::Open(device)` (new; `Open()` calls it with
no device) opens that render node, or the first of `/dev/dri/renderD128`…`renderD191` whose
driver encodes H.264, each with the default driver first and then with the driver of the
node's kernel driver (`/sys/class/drm/renderDN/device/driver`: `amdgpu`/`radeon` → radeonsi,
`i915`/`xe` → iHD, i965, `nouveau` → nouveau) through `vaSetDriverName`. `device()` and
`driver()` (new) say what was opened. `VaapiH264EncoderWrapper(device)` and
`VAAPIH264EncoderWrapper(env, format, device)` (new constructors) encode on a given node;
`VAAPIVideoEncoderFactory::Create` takes it from the format's `x-fluxer-vaapi-device`
parameter, else from the application's order (below), else the first that encodes.

### The order of the hardware encoders; software last

A sender with backend "auto" had no encoder selector, and libwebrtc created its first encoder
from the first implementation of the negotiated codec, which is the factory's order (NVENC,
then VAAPI); one that broke fell back to the next negotiated codec. "hardware" asked for the
first hardware encoder again (#764 made it fall back to software). The application now decides
the order (the GPU the display is on first, then the others, discrete before integrated, or a
GPU the user picked) and the sender walks it:

- `include/livekit/hw_encoder_order.h`, `src/hw_encoder_order.cpp`, `src/hw_encoder_order.rs`
  (new; `build.rs` lists both after `src/packet_trailer_av1.cpp` and `src/h264_level.rs`,
  `src/lib.rs` has `pub mod hw_encoder_order` after `helper`): `set_hardware_encoder_order`
  (`nvenc`, `vaapi:<render node>`; empty: no hardware encoder), `clear_hardware_encoder_order`,
  `nvenc_encoder_available`, `vaapi_h264_encoder_driver(render node)`, and for the C++ side
  `HardwareEncoderOrder()` and the hardware encoders the factory found with their codecs
  (`SetFactoryHardwareEncoders`, `FactoryHardwareEncoders`).
- `src/video_encoder_factory.cpp`: `InternalFactory` records its hardware encoders and codecs
  (end of the constructor). `GetImplementations` lists, when an order is set, its backends
  first in its order, then the software encoder, then the hardware encoders the order left
  out; so libwebrtc's first encoder is the order's first. `CreateInOrder` (new, declared in
  `include/livekit/video_encoder_factory.h`) does the same for an untagged format.
- `src/rtp_sender.cpp`: `OrderedVideoEncoderSelector` (new), which
  `set_video_encoder_backend` gives a sender with backend "auto" or "hardware" (upstream:
  none for "auto", `FixedVideoEncoderSelector` for "hardware"): when an encoder breaks (cannot
  start, or `ENCODER_FAILURE` mid-share), it asks for the next encoder of the order that
  encodes the codec (tagged with its backend and, for VAAPI, its render node), then for the
  software encoder; when that breaks too, libwebrtc's own fallback (the next negotiated codec)
  decides. Without an order set it walks the factory's hardware encoders. It logs `Hardware
  encoder … failed for …; trying …` / `; falling back to the software encoder`.
  `FixedVideoEncoderSelector` stays for "software", "nvenc", "vaapi", "videotoolbox" and
  "preencoded".
- Unit tests: `rtp_sender::tests::ordered_selector_*` (through
  `ordered_selector_trace_for_test`, new, declared in `include/livekit/rtp_sender.h`) and
  `h264_level::tests::vaapi_level_is_the_minimum_level_or_the_highest`.

## The level table, shared with `flaxative-voice` (#229)

- `src/lib.rs`: `h264_level` is `pub mod` (was `#[cfg(test)] mod`), so that `flaxative-voice`'s
  Rust port of Table A-1 (`h264_check::minimum_level_idc`, the stream checks of the Windows
  hardware encoder's self-test) is tested against `h264_minimum_level_idc` on a grid of sizes,
  frame rates and bitrates (`h264_check::tests::minimum_level_is_the_one_webrtc_sys_uses`,
  Linux). The bridge was already compiled in every build (`build.rs`); nothing else changes.

## MemFd instead of DMA-BUF for the PipeWire screen capturer (#589)

libwebrtc's PipeWire capturer (`SharedScreenCastStreamPrivate`) offers the compositor DMA-BUF
modifiers whenever EGL works, and reads each DMA-BUF (`EglDrmDevice::ImageFromDmaBuf`: EGL
import, `glReadPixels`) as soon as PipeWire hands it over. It negotiates no
`SPA_META_SyncTimeline`, so KWin (`ScreenCastStream::record`) queues the buffer right after
drawing into it, without waiting for its GPU, and the ordering is left to implicit sync, which
the NVIDIA driver does not give. The capture then reads a frame the compositor is still
drawing: black rows where it had cleared and not yet painted. Measured with
`tools/capture-consistency/run.sh --dmabuf` and `DMABUF_SOURCE_SYNC=none` on an RTX 5090: 127
of 601 frames (3440×1440 fitted to 1920×802) had black rows; with MemFd, none.

- `include/livekit/pipewire_capture.h`, `src/pipewire_capture.cpp` (new, Linux):
  `set_pipewire_dmabuf(bool)` and `pipewire_dmabuf()`, a process-wide switch (default `true`,
  upstream's behaviour), and `new_memfd_screencast_stream()`: a `SharedScreenCastStream` made
  with `CreateWithEglDmaBuf` and an `EglDmaBuf` subclass that has no device, so
  `GetRenderDevice()` is null, `BuildFullFormat` lists no modifier and the stream accepts
  MemFd buffers only (`OnStreamParamChanged`: no modifier, `SPA_DATA_MemFd` alone).
- `src/pipewire_capture.rs` (new, Linux; `pub mod` in `src/lib.rs` after `hw_encoder_order`;
  in `build.rs`'s bridges): the cxx bridge of the switch.
- `src/desktop_capturer.cpp`, `new_desktop_capturer`: with `WEBRTC_USE_PIPEWIRE`, when the
  switch is off, the options get that stream (`set_screencast_stream`) in place of
  `DesktopCaptureOptions::CreateDefault()`'s.
- `build.rs`, Linux: compiles `src/pipewire_capture.cpp`; `add_egl_headers` (new) copies
  `EGL/egl.h`, `EGL/eglext.h`, `EGL/eglplatform.h`, `KHR/khrplatform.h`, `GL/gl.h`,
  `GL/glext.h` and `gbm.h` from libwebrtc's own sysroot (`include/build/linux/debian_bullseye_*`)
  into `OUT_DIR/egl-headers` and adds that directory: `egl_dmabuf.h` includes them and the
  build hosts have no EGL, GL or GBM development package. Nothing else includes them.

`flaxative-capture` turns the switch off while the NVIDIA kernel driver is loaded
(`desktop::linux::portal_dmabuf`).

## The synthetic audio device is initialised again after the voice engine terminated it (#931)

The prebuilt libwebrtc (`webrtc-a545de4`) reference-counts its media engine per peer
connection: `ConnectionContext::AddRefMediaEngine` calls `MediaEngine::Init()` on the first
reference and `ReleaseMediaEngine` calls `Terminate()` on the last
(`pc/connection_context.h`; each `PeerConnection` holds a `MediaEngineReference`, the factory
none). `WebRtcVoiceEngine::Terminate()` stops playout, unregisters the transport and calls
`AudioDeviceModule::Terminate()`; `Init()` calls `AudioDeviceModule::Init()` and registers the
transport again. The ADM is `AdmProxy`. Its `Terminate()` terminated the `SyntheticAudioDevice`,
which destroys the task queue whose 10 ms task is the only caller of `NeedMorePlayData`, and
its `Init()` was a no-op ("the sub ADMs are initialized at creation time"). So once a process
closed the factory's last peer connection (leaving a room in which nothing was received; a
room that had received audio keeps a reference past the leave), no remote track of any later
room received audio until the factory was made again: `AudioState` started playout
(`InitPlayout`, `StartPlayout`) on a device that pulls nothing. Shown by the ADM trace of the
investigator's #931 reproducer, not kept in the repo (`StopPlayout`, `StopRecording`,
`RegisterAudioCallback(nullptr)`, `Terminate` at the leave; `Init`, `RegisterAudioCallback`,
`InitPlayout`, `StartPlayout` at the next join; no pull from then on), and by `flaxative-voice`'s
interop test `a_voice_is_heard_after_leaving_a_room_where_nothing_was_received`, which fails
without this patch. Same code on every desktop platform. The platform ADM is created only
through `AcquirePlatformAdm` (the SDK's `PlatformAudio`), which Fluxer never uses: in Fluxer
the synthetic device is the only one, on Windows too.

**For upstream (livekit/rust-sdks, `webrtc-sys/src/adm_proxy.cpp`)**: `webrtc-sys` 0.3.54
and 0.3.55 still have the no-op `Init()` against a `Terminate()` that terminates the sub
ADMs, so every application of the SDK that closes the factory's last peer connection and
opens another (leave a room, join one) hears no remote audio from then on, unless something
else holds a peer connection. What to send: the `Init()`/`RestartTerminatedDevices()` part
(with the replay of the cached platform state) and the transport check of the synthetic
pump; not the test switch, nor the controller hooks, which only serve this application's
in-call recovery. The libwebrtc fork's `m150_release` head holds a factory-wide engine
reference instead ("Deliberately diverge from upstream CL 410860"), which hides the bug
with a newer prebuilt; the `AdmProxy` contract (an `Init()` after `Terminate()` works) is
worth fixing either way.

- `include/livekit/adm_proxy.h`, `src/adm_proxy.cpp`:
  - `AdmProxy::RestartTerminatedDevices()` (new, public; on the worker thread through
    `RestartTerminatedDevicesOnWorker`, new, private): `Init()` the synthetic device if it is
    not `Initialized()`, and the platform ADM if it exists and is not (as stock WebRTC's voice
    engine does with a platform ADM it terminated), then replays onto it the cached state a
    new platform ADM gets (transport, device selection, observer, stereo). Idempotent: does
    nothing to devices that run. Returns how many it initialised, -1 on a failure.
  - `AdmProxy::ReplayPlatformAdmState()` (new, private): the replay that was the tail of
    `EnsurePlatformAdmCreated()`, moved unchanged into a method of its own, which both call.
  - `AdmProxy::Init()`: calls `RestartTerminatedDevices()` (was `return 0`).
  - `set_adm_init_restarts_devices(bool)` (new, after the class; a process-wide atomic,
    `true` by default): `false` makes `Init()` the published no-op again. For tests only:
    it brings about the stalled device, so that the recovery below can be tested.
- `src/audio_device_controller.cpp`, `init_playout` and `start_playout` (`:209`, `:213`):
  `RestartTerminatedDevices()` first. The voice engine never goes through the controller, so
  this is the recovery an application asks for in a call when its subscribed tracks receive
  nothing (`PeerConnectionFactoryExt::start_playout` of `libwebrtc`; `flaxative-voice` does).
  It does nothing to a device that runs.
- `src/synthetic_audio_device.cpp`, the pump in `Init()` (`:58`): pulls only with a transport
  (`playing_ && audio_transport_`, was `playing_`): the engine unregisters it when it
  terminates the device, which can now be initialised again before the transport is back.
- `src/audio_device_controller.rs`: the cxx bridge of `set_adm_init_restarts_devices`
  (a second `extern "C++"` block including `livekit/adm_proxy.h`).

## NVDEC hands each frame over at once, and once (#366)

`NvidiaH264DecoderImpl::Decode` (`src/nvidia/h264_decoder_impl.cpp:125`) and
`NvidiaH265DecoderImpl::Decode` (`src/nvidia/h265_decoder_impl.cpp:106`) gave NVIDIA's parser
each access unit without `CUVID_PKT_ENDOFPICTURE` and fed the same access unit again
(`do { … } while (nFrameReturned == 0)`) until a frame came out. Without the flag the parser
decodes a picture only when the next one starts, so every frame came out of the next `Decode`
call, under the previous frame's RTP timestamp, the first picture was decoded twice (once per
feed) and the last one never came out: one frame of delay on every NVDEC-decoded H.264 and
H.265 stream, and a picture that waits for the next one when the sharer's screen stops
changing. Any access unit the parser did not finish at once was fed and decoded twice. In
November (before #764, when NVENC sent High under a Constrained Baseline negotiation) the
interop measurement showed 72 distinct pictures of 152 received and NVDEC's "Decode Error
occurred for picture N" ten times; with today's NVENC stream the old code delivers all of them,
one call late. Measured on an RTX 5090 with `src/nvdec_loopback.rs` (below): without this
patch every frame of the 180 came out one call late, for Constrained Baseline, High and H.265.

- Both `Decode`s: one call to `NvDecoder::Decode` with `CUVID_PKT_ENDOFPICTURE` (WebRTC hands
  over one whole access unit; `NvDecoder::Decode` adds `CUVID_PKT_TIMESTAMP` itself), inside a
  `try` (an `NVDECException` returns `WEBRTC_VIDEO_CODEC_ERROR` instead of unwinding through
  WebRTC). When NVDEC reports a picture decoded with an error, the frame is still handed over,
  a warning is logged and `Decode` returns `WEBRTC_VIDEO_CODEC_OK_REQUEST_KEYFRAME`, so the
  receiver asks the sender for a key frame instead of showing a broken picture until the next
  one.
- `src/nvidia/h265_decoder_impl.cpp`, before decoding: at each key frame after the first,
  `setReconfigParams(nullptr, nullptr)`, as the H.264 decoder does when the SPS size changes.
  Without it `NvDecoder::ReconfigureDecoder` keeps the first size and scales every later
  picture to it (a 960×540 share after a 1280×720 one came out at 1280×720). When the size
  stays, nothing is reconfigured.
- `src/nvidia/NvCodec/NvCodec/NvDecoder/NvDecoder.{h,cpp}`: `HandlePictureDisplay` (`:601`)
  counts a picture `cuvidGetDecodeStatus` reports as an error (`m_nDecodeErrors`, new, after
  `m_nPicNumInDecodeOrder`, `.h:334`) instead of printing it to stdout;
  `GetDecodeErrorCount()` (new, after `GetVideoFormatInfo`, `.h:177`) reads it.
  `NvidiaH264DecoderImpl::DecodeErrorCount()` and `NvidiaH265DecoderImpl::DecodeErrorCount()`
  (new, after `GetDecoderInfo` in the headers, before `RegisterDecodeCompleteCallback` in the
  sources) give it to the tests.
- `include/livekit/nvdec_loopback.h`, `src/nvdec_loopback.cpp`, `src/nvdec_loopback.rs`
  (new; `build.rs` lists them after `src/hw_encoder_order.*`, `src/lib.rs` has
  `pub mod nvdec_loopback` after `hw_encoder_order`): `nvdec_loopback_for_test(codec, steps)`
  encodes a numbered pattern with NVENC (H.264 Constrained Baseline as the factory offers it,
  H.264 High, or H.265; the encoder starts again at each step, so a step can change the size)
  and decodes every access unit with one NVDEC decoder, recording which `Decode` call handed
  over which frame, with its timestamp, size and the number read from the picture. Tests
  `nvdec_loopback::tests::nvdec_*_hands_over_each_frame_once_and_at_once` (1280×720, then
  960×540, then 1280×720): each access unit gives exactly its own frame in its own call, no
  decode error. They need an NVIDIA GPU and a build with `CUDA_HOME`, and run only with
  `FLUXER_HW_DECODER_TESTS=1` (not in CI):

```text
FLUXER_HW_DECODER_TESTS=1 CUDA_HOME=… cargo test --lib \
    --manifest-path third_party/webrtc-sys/Cargo.toml nvdec -- --test-threads=1
```

## Build: tested on its own, outside the workspace

Nothing in the library changes. The package's unit tests (upstream's and the ones above) run
with `cargo test --lib --manifest-path third_party/webrtc-sys/Cargo.toml`, step `vendored-tests`
of `cargo xtask ci` (Linux only, like the other vendored crates).

- `.gitattributes` (new): `* -text`, so that git keeps the published files byte for byte
  (`libwebrtc/prefixed-jni/gradlew.bat` has CRLF line endings, which the repository's
  `eol=lf` would rewrite).
- `rustfmt.toml` (new): upstream's formatting (`edition = "2021"`,
  `use_small_heuristics = "Max"`), the same as `../livekit/rustfmt.toml`; the published sources
  are formatted with it.
- `LICENSE` (new): the Apache License 2.0 text (a copy of `../livekit/LICENSE`). The package
  declares `license = "Apache-2.0"` but ships no licence file.
- `PATCHES.md` (this file).

The package's `Cargo.toml`, `Cargo.lock`, `Cargo.toml.orig`, `.cargo_vcs_info.json` and
everything else stay as published.
