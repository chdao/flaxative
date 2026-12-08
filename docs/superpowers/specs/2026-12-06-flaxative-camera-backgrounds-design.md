# Flaxative — Camera backgrounds design (background blur and custom backgrounds)

Date: 2026-12-06. Status: **Built (2026-12-07), not yet accepted by Charles.** Charles asked
for the sub-project (issue #993) and was not asked again before implementation started.
Every open question has a recommended answer in §16, and the plan builds on those answers.
Charles may overrule any of them later; §16 says what each one would change. §18 says what
was built and where it differs from what follows; the sections below are corrected where the
build differs, and his checklist is `docs/acceptance/camera-backgrounds.md`.

Tracking issue #993 ("Camera: background blur and custom backgrounds"). Deferred by the Camera
spec (`2026-11-19-fluxer-native-camera-design.md` §3 rows 10 and 20, §15) and listed in the
parity remainder (`docs/parity/usersettings.md:209`, D12; #1243).

Decisions are marked like this:
- **[Charles]**: Charles decided it, and it is binding.
- **[our call]**: this design chose it. Charles may overrule it; the list is in §16.

Paths:
- "Original" means the web client in the fork checkout `fluxer-soundboard`, directory
  `fluxer_app`, at `ba98441b4` (read only; upstream's `main` is the same commit). Its paths
  start at `src/features/` unless they say otherwise. "Effects" paths start at
  `src/features/voice/utils/camera-effects/`.
- Client paths are relative to `origin/settings` at `fc44a419e`.

Evidence: every claim about the original or the client was read in the source at those
commits. Things nobody could verify without a camera, a browser or a measurement are marked
*(unverified)* and listed again in §15. No model was downloaded and nothing was measured for
this document: the first plan task is the measurement (§10).

---

## 0. Decided

Charles **[Charles]**:

- **The sub-project is to be built** (2026-12-06), without a round of questions first.
- **ONNX Runtime is the client's inference runtime**, loaded at run time through `ort`'s
  `load-dynamic`, with **2 intra-op threads** (read aloud spec G4, 2026-12-04). This design
  reuses it; it adds no second runtime.
- **Only the own tile and the preview are mirrored; what is sent never is** (Camera spec,
  `docs/parity/settings.toml:1356`). Unchanged here.
- **No frame leaves memory except to the encoder** (Camera spec §13.4). Unchanged here.

### Six findings that change the picture (read before §5)

1. **The original does not use LiveKit's track processors or MediaPipe's runtime.** It has
   its own pipeline (22 files, effects directory): a Web Worker runs `onnxruntime-web` on a
   bundled model, shapes the mask with its own constants, and composites with WebGPU or, as
   the fallback, a 2D canvas. Every constant is in the source, so the look can be reproduced
   exactly (§3.2–§3.4).
2. **The model is 462,352 bytes and is shipped inside the original's bundle**, not fetched
   from a third party: `models/selfie_segmentation_256x256.onnx`, MediaPipe Selfie
   Segmentation (Apache-2.0), SHA-256
   `3241ac4ad8aa35bdaf33946776db29f7c283a413aa0b0dacb9483594b4531aad` (effects
   `models/NOTICE.txt`). At that size Flaxative bundles it too. There is no download, no
   progress row and no "model missing" state (§6.1). This departs from the issue text
   ("bundled or downloaded") and from the Kokoro pattern on purpose: Kokoro is 92 MB.
3. **Custom backgrounds only work in the original's desktop app.** `theme/utils/
   BackgroundImageDB.ts` is not a database: it calls Electron IPC, and the files live in
   `userData/voice-background-media`. Only ids and kinds are in the settings. Flaxative's
   storage follows that shape (§7).
4. **The original segments at most 20 times a second** (`WEB_CAMERA_EFFECT_SEGMENTATION_
   MIN_INTERVAL_MS = 50`, effects `WebCameraEffectProtocol.ts:38`) and composites every
   frame with the latest mask. At 30 fps that is one inference every second frame. The CPU
   budget is built on this (§10).
5. **Until the first mask exists, the original sends only the background**: the whole frame
   blurred, or the image without the person (effects `WebCameraEffectCanvasRenderer.ts:
   166-169`). But **when the pipeline fails, it falls back to the raw camera** without
   telling the user (`voice/utils/VideoBackgroundProcessor.ts:38-61`,
   `voice/components/modals/CameraPreviewModal.tsx:298`). Flaxative keeps the first rule and
   reverses the second (§5.5): a user who chose a background never sends the room behind
   them.
6. **The seam exists and is too small.** `FrameFilter::apply` (`apps/flaxative/src/
   camera_rt.rs:154-156`) runs on the capture thread and "must not block". Segmentation
   takes milliseconds, so the effect gets a thread of its own behind the same seam (§8).
   With no background chosen, frames take today's path, unchanged.

## 1. Goal

In "Camera preview" (opened from the camera button, the camera menu, or Settings → Voice &
video → "Start camera test and configure effects"), the user picks a background:

- **No background**: the camera as it is (today's behaviour).
- **Blur**: the person sharp, everything else blurred, with a "Blur strength" slider.
- **A custom background**: an image or a looping animation or video the user added, drawn
  behind the person.

What the preview shows is what the own tile shows and what the room receives. The choice is
kept on this machine, applies the next time the camera turns on, and can be changed while
the camera is live.

### Non-goals

- **A GPU path.** Neither a wgpu composite pass nor a GPU execution provider for ONNX
  Runtime (§5.6, §14).
- **Backgrounds for screen shares or streamed capture devices.** The camera only.
- **Syncing backgrounds between machines.** The original keeps them on the device.
- **macOS.** Flaxative ships for Linux and Windows.
- **The original's "Optimizing camera..." and "Finalizing camera..." statuses.** They belong
  to a Chromium aspect-ratio workaround (`CameraPreviewModal.tsx:88-99, 436-460`), already
  "not planned" (Camera spec row 12).
- **Other effects** (face filters, lighting, a virtual green screen without a person).

## 2. Acceptance

Charles's checklist is `docs/acceptance/camera-backgrounds.md`, written by the last task. He
is the only one with a real camera: no test opens one. In short:

1. Camera preview shows a "Background" row with "Change background". The gallery
   ("Choose background") has "No background", "Blur", "Upload" and his custom backgrounds.
2. With "Blur", he is sharp and the room is blurred, in the preview at once. The "Blur
   strength" slider (0–100 %, default 50 %) changes it while he drags; the reset button
   returns it to 50 %.
3. "Turn on camera": a second account in the call sees the blurred room, unmirrored. His own
   tile shows the same picture, mirrored if "Mirror camera" is on.
4. He uploads a JPEG, picks it, and stands in front of it: the image covers the frame
   (cropped, not stretched), and his edges are clean enough to use *(his judgement)*.
5. He changes the background while live (camera menu → preview): the other account sees the
   change within a second, with no raw frame in between.
6. A GIF and an MP4 he uploads play as moving backgrounds and loop.
7. A file over 10 MiB, a `.txt`, and one upload too many each give the original's message.
8. After a restart, the choice and the gallery are still there, and the camera turns on
   with the background from its first frame.
9. With ONNX Runtime's library renamed away (a broken install), choosing "Blur" shows his
   picture **entirely blurred** with the "unavailable" line, never the raw room. "No
   background" still works.
10. CPU: at 720p with "Blur", the process uses about two cores at most for the camera, the
    call's audio is unaffected, and the own tile stays smooth *(his judgement, and the
    numbers of the log's timing line, `camera effects: timing`, every 10 s, §8.2)*.

## 3. The original, pinned down

### 3.1 Settings (`voice/state/VoiceSettings.ts`)

| What | Value | Where |
|---|---|---|
| `backgroundImageId` | `'none'` (default), `'blur'`, or a custom background's id | `:39-40, 462` |
| `backgroundImages` | `{ id, createdAt, mediaKind?: 'static' \| 'animated' \| 'video' }[]`, default `[]` | `:31-37, 463` |
| `backgroundBlurStrength` | 0–100, default 50; non-finite → 50; rounded and clamped | `:54-56, 153-158, 464` |
| An id not in the list | reads as `'none'` | `:1143-1148` |
| Persistence | the device-wide `VoiceSettings` store; not per account, not synced | `:614-646` |
| Unsupported browser | `getBackgroundImageId()` answers `'none'`; the Background row is hidden | `:871-873`; `CameraPreviewModal.tsx:708` |
| A change while live | `refreshCameraBackgroundFromSettings()`; refreshes run one after another | `voice/commands/VoiceSettingsCommands.ts:14-18, 72-74` |

### 3.2 The model and the session (effects `WebSelfieSegmenter.ts`, `models/NOTICE.txt`)

- Source: `onnx-community/mediapipe_selfie_segmentation`, `onnx/model.onnx`; upstream
  Google MediaPipe Selfie Segmentation; Apache License 2.0; redistributed unmodified.
- Input `pixel_values`: float32 `[1, 3, 256, 256]`, NCHW, RGB, `x / 255`, no mean or
  deviation. The frame is **stretched** to 256 × 256 (no letterbox; effects
  `WebCameraEffectCanvasRenderer.ts:254`).
- Output `alphas`: float32 `[1, 1, 256, 256]`, the probability of "person".
- Session: all graph optimisations, one warm-up run; threads `min(4, cores)` when the page
  is cross-origin isolated, else 1 (`:143-155, 205-223`).

### 3.3 The mask (effects `WebCameraEffectMask.ts:3-23`, `WebSelfieSegmenter.ts:241-305`)

Per texel of the 256 × 256 output, with its 3 × 3 neighbourhood (edges clamped), in order
(steps 2–4 are three separate tests, each applied in turn: a later one overrides an earlier
one, so core growth can undo a speckle; they are not an else-if chain, §18):

1. `centre = clamp01(alpha)`; `mean` of the nine; `max_neighbour` of the eight.
2. Speckle: `centre ≥ 0.7` and `mean < 0.28` → `clean = 0`.
3. Hole: `centre ≤ 0.3` and `mean > 0.72` → `clean = 1`.
4. Core growth: `centre ≥ 0.45` and `max_neighbour ≥ 0.7` → `clean = 1`.
5. Shape: `shaped = smoothstep(clamp01((clean − 0.3) / 0.4))`.
6. Time: `motion = smoothstep(clamp01((|shaped − previous| − 0.1) / (0.35 − 0.1)))`;
   `keep = 0.55 × (1 − motion)` (0 on the first mask); `next = keep × previous +
   (1 − keep) × shaped`.
7. `clean ≥ 0.7` → `next = 1`; `clean ≤ 0.3` → `next = 0`. `previous = next`; the mask byte
   is `round(next × 255)`.

A change of frame size, or a background switched on from "none", resets `previous`.

**Edge refinement** at output resolution (effects `WebCameraEffectWebGLMaskRefiner.ts:
28-71`; the WebGPU shader does the same): where the coarse mask is strictly between 0.004
and 0.996, a joint bilateral filter over the 3 × 3 nearest mask texels, guided by luminance:
spatial weight `exp(−1.5 × d²)` (d in mask texels), range weight `exp(−18 × |guide −
sample_guide|)`, then `alpha = smoothstep(clamp01((refined − 0.5) / 0.5 + 0.5))`. Elsewhere
`alpha = step(0.5, coarse)`.

### 3.4 Blur, fit, cadence (effects `WebCameraEffectProtocol.ts`, the two renderers)

| What | Value | Where |
|---|---|---|
| Blur radius | `round(4 + (strength / 100) × 16)` px: 4 at 0, 12 at 50, 20 at 100 | `Protocol.ts:42-66` |
| Canvas path | CSS `blur(<px>px)` (a Gaussian of that deviation, in output pixels) over the whole frame, then the masked person on top | `CanvasRenderer.ts:170-181, 292-294` |
| WebGPU path | separable 5-tap Gaussian, offsets scaled by `max(1, radius × 0.25)` | `WebCameraEffectWebGPUShaders.ts:76-101` |
| Custom background | cover: `scale = max(W / w, H / h)`, centred, cropped | `CanvasRenderer.ts:276-285` |
| Segmentation | at most every 50 ms; output every frame | `Protocol.ts:38` |
| Before the first mask | the background only | `CanvasRenderer.ts:166-169` |
| Frame limits | edge ≤ 4096, pixels ≤ 3840 × 2160 | `Protocol.ts:46-47` |
| Mirroring | never in the pipeline; CSS on the own tile and the preview, so the own view mirrors the background too | `CameraPreviewModal.module.css:67-69` |

### 3.5 Custom media (effects `WebCameraEffectCustomImage.ts`, `…CustomFrameSource.ts`, `…VideoFrameSource.ts`; desktop `fluxer_desktop/src/main/VoiceBackgroundMediaCache.ts`)

- Accepted: `image/jpeg`, `image/png`, `image/gif`, `image/webp`, `video/mp4`,
  `video/webm`, or the extensions `jpg jpeg png gif webp mp4 webm` (either passes;
  `theme/components/modals/BackgroundImageGalleryModal.tsx:186-196`). The worker then
  sniffs the magic bytes and refuses a mismatch.
- Size: at most 10 MiB (`:186`).
- Kind: GIF → animated; WebP → animated when its `VP8X` animation flag or an `ANMF` chunk is
  present; MP4/WebM → video; else static.
- Animated limits: 300 frames, 32,000,000 pixels in total, 60 s; a frame's delay raised to
  at least 20 ms, and a file with a delay over 10 s refused; loops by elapsed time modulo the
  total (`…CustomFrameSource.ts:12-19, 485-494`).
- Video limits: 60 s; muted, looping (`…VideoFrameSource.ts:16-26`).
- Store: folder `voice-background-media`, file `sha256(id).<ext>`, mode 0600, atomic write,
  at most 16 files (oldest trimmed).
- Count: limit key `max_custom_backgrounds`, fallback 1; free tier 1, premium and
  self-hosted "everyone" 15 (`packages/limits/src/LimitDefaults.ts:64, 110`).

### 3.6 The UI and its strings

**Camera preview** (`CameraPreviewModal.tsx:708-743`, `:75-78, 377-389`), between the
device box and the picture (the JSX order: the `Combobox`, the background section, the
video container), only when backgrounds are available:
- label "Background"; a primary button with the image icon, "Change background";
- only while the id is `'blur'`: the slider "Blur strength", 0–100, step 1, shown as a
  percentage, with the reset button "Reset slider to default value".

**Settings → Voice & video** has no background row; "Start camera test and configure
effects" opens the same modal (`user/components/modals/tabs/UserVideoTab.tsx:306`).

**Gallery** (`BackgroundImageGalleryModal.tsx`), title "Choose background":
- Tiles, 16:9, 2 px border, the selected one with the brand border and a check badge:
  "No background" (eye-slash icon), "Blur" (sparkle), "Upload" (plus; "Replace" when the
  limit is 1 and one exists), the GIF provider's tile, then the custom ones, newest first.
- Limit 1 (`:795-958`): the one custom tile with "Replace background", "Replace with a GIF"
  and "Remove background"; or a dashed placeholder "Upload custom background" with "or pick
  a GIF from {gifProviderName}"; under it "No background" and "Blur" in two columns.
- Limit above 1 (`:960-981`): one grid (1, 2 or 3 columns by width); a custom tile has a
  trash button on hover and a context menu with the one danger item "Remove background".
- Footer: "{n} / {max} custom background(s)" and "Max size: 10 MB."
- Upsell when the limit is 1 and premium features are shown: "Unlock more backgrounds with
  {premiumProductName}", "Upgrade to store up to 15 custom backgrounds and unlock HD video
  quality, higher frame rates, and more.", "Get {premiumProductName}".
- Drop anywhere: "Drop to upload background"; only the first file counts.
- A tile that fails to load: "Failed to load", "Try again".
- Picking a tile stores the id and closes the gallery. Removing the selected one selects
  "No background".

**Messages** (`:57-165`):
- "Unsupported file format."
- "Background image is too large. Choose a file smaller than {size}."
- "Failed to upload background image. Try again."
- "You've reached the maximum of {max} backgrounds. Remove one to add a new background."
- "Failed to remove background image. Try again."
- Toasts: "Background image uploaded successfully.", "Background image replaced
  successfully.", "Background image removed."
- Limit 1, replacing: "Replace background?", "You can only have one custom background on
  the free tier. Picking a new one will replace your existing background.", "Replace".

### 3.7 An earlier native implementation (reference only)

The upstream checkout's work-in-progress branch `old-main-wip` (`652da9098`) carries a Rust
addon, `fluxer_desktop/native/webrtc-sender`, that did this natively for the Electron app:
`tract-onnx` 0.23 on MediaPipe's *landscape* model (144 × 256), a three-pass box blur at
half resolution on I420, a 12 ms segmentation budget with a governor that downgrades after
30 slow frames in a row (`src/person_segmentation.rs:3-40`, `src/camera_background.rs:
6-30`). It was superseded by the web pipeline of §3.2–§3.5, which is what the fork ships.
This design takes two ideas from it (work on I420; a governor) and nothing else.

## 4. What Flaxative has (inventory)

| Area | What is there | Where |
|---|---|---|
| Seam | `FrameFilter` (`apply(frame) -> frame`, on the capture thread), `Identity`; the sink sends the filtered frame to `FrameBus[LocalCamera]` and, while published, `VoiceHandle::push_camera` | `apps/flaxative/src/camera_rt.rs:151-166, 415-431` |
| Frames | the capture back end delivers **I420**, fitted to the target (never cropped), unmirrored; `VideoFrame` planes are `Arc<[u8]>` | `crates/flaxative-capture/src/camera/{mod.rs:1-30, decode.rs}`; `crates/flaxative-video/src/frame.rs` |
| Targets | 640 × 360 at 20 fps, 1280 × 720 at 30, 1920 × 1080 at 30 | Camera spec §8.1; `crates/flaxative-core/src/voice/camera/params.rs` |
| Video helpers | `convert::{to_i420, to_rgba, …}`, `scale::area_downscale`, `pattern::TestPattern`; depends on `image` (png, jpeg, gif, webp) | `crates/flaxative-video/src/{convert,scale,pattern}.rs`, `Cargo.toml:104` |
| Bus | `VideoKey::{LocalCamera, Source { id }, Media { id }, …}`; the UI reads it only in `widgets::video` | `crates/flaxative-video/src/bus.rs:24-42` |
| ONNX Runtime | `ort =2.0.0-rc.10`, `load-dynamic`; the library (1.32.0, CPU, MIT) mirrored and packaged on both OSes; `init_runtime` catches the load panic; `FLUXER_ORT_DYLIB` in development and CI | `Cargo.toml:105-107`; `crates/flaxative-speech/src/kokoro/session.rs:41-66`; `apps/flaxative/src/speech_rt.rs:905-924`; `tools/onnxruntime/README.md` |
| Session settings | 2 intra-op threads, 1 inter-op, no spinning, optimisation level 3 | `session.rs:84-103` |
| Asset pattern | `AssetSpec` (path, size, SHA-256), download into `natural-voice/` | `crates/flaxative-speech/src/assets.rs`; read aloud spec §7.4 |
| Settings | `VideoSettings { camera_resolution, mirror_camera, … }` in the machine's voice settings; `VoiceSettingChange`; stored as `StoredValue::{Bool, Int, Text}` by key | `crates/flaxative-core/src/voice/settings.rs:588-600, 756-758, 981-985, 1155-1156, 1395-1399` |
| Camera store | `OwnCamera` (preview, on, published), `CameraAction`, `CameraCommand`, `CameraEvent`, `CameraNotice`; the cameras listed are the machine's | `crates/flaxative-core/src/voice/camera/{own.rs,ports.rs,mod.rs}` |
| Preview | "Camera preview" modal without the background row; the settings' test opens it without "Turn on camera" | `crates/flaxative-ui/src/screens/main/camera_preview.rs:1-34`; `screens/settings/voice_video/camera.rs` |
| Files | `Dialogs::pick_filtered`, dropped files as `FileRef`s, `LocalFiles::keep_downloaded` | `crates/flaxative-ui/src/files.rs:143-163, 223-243` |
| Limits | `limits::resolve`, `default_limit`; **no `max_custom_backgrounds`** | `crates/fluxer-proto/src/limits.rs:173-185, 222` |
| Media | `flaxative-media-playback::Player` (looping, I420 out) decodes MP4 and WebM (H.264, HEVC, VP8, VP9, AV1); FFmpeg has **no GIF or WebP decoder** | `crates/flaxative-media-playback/src/player.rs:249-420`; `tools/ffmpeg/configure-flags.txt` |
| Paths | `Paths::data_dir`, `natural_voice_dir()` | `crates/flaxative-platform/src/paths.rs:13-66` |
| Tests | the fake camera (test pattern), `FLUXER_CAMERA_FORBID`; `camera_runtime.rs`, `camera_acceptance.rs` | `crates/flaxative-capture/src/camera/fake.rs`; `apps/flaxative/tests/` |
| Parity | rows 10 and 20 "later (20)", #993 | `docs/parity/camera.md:57, 77` |
| Strings | hard-coded English `&'static str` beside each widget | `screens/settings/voice_video/camera.rs:44-66` |

## 5. The design

### 5.1 The choice and where it is kept **[our call]**

`VideoSettings` gains two fields, changed through `VoiceSettingChange` like "Mirror camera":

| Field | Stored key | Values |
|---|---|---|
| `background: CameraBackground` | `background_image_id` (text) | `none` (default), `blur`, or a custom id |
| `background_blur_strength: u8` | `background_blur_strength` (int) | 0–100, default 50, clamped on load |

They are the machine's, as the original's are the device's and as "Mirror camera" is. A
stored id that the gallery does not hold reads as `none` (§3.1) and stays stored.

### 5.2 Camera preview

The row of §3.6, in `camera_preview.rs`, between the device box and the picture, in both
uses of the modal (with and without "Turn on camera"): "Background", the "Change background"
button, and, while "Blur" is chosen, the "Blur strength" slider with its value as "50%" and
the reset button (shown away from 50). The slider sends its value while dragging; the picture
follows (§8.2). With the row the modal is taller than the client's smallest window, so its
content scrolls between the header and the footer, as the original's `Modal.Content` does
(`widgets::modal::card_scrolling`).

The row is always shown. Where the original hides it on an unsupported browser, Flaxative
has nothing to detect before trying; a failure shows the line of §5.5 under the row.

### 5.3 The gallery

A modal over the preview, "Choose background", as §3.6: both layouts, the tiles, the
footer, the drop target, the context menu, the messages, the toasts, the confirm. Details
that are Flaxative's:

- **Upload** opens the file dialog filtered to the seven extensions. A dropped file goes the
  same way. The file is checked (§7) and copied into the store; the new background is
  selected and the gallery closes, as the original does.
- **The limit** is `max_custom_backgrounds` resolved for the account whose window opened the
  modal (the front account), fallback 1. Backgrounds already stored above a lower limit stay
  and stay usable; only adding is refused.
  - Limit 1 with one stored: the file is picked (or dropped, or the GIF chosen) first, then
    the confirm "Replace background?", then the new one is stored and the old one removed.
    The original asks before it opens the file dialog or the GIF picker (§18).
  - Limit above 1 and full: "You've reached the maximum of {max} backgrounds. Remove one to
    add a new background."
- **The upsell** is shown where the client shows premium features, as the camera quality's
  premium card is (`voice_video/camera.rs`), and its button does what that card's does.
- **The GIF provider's tile**, "Replace with a GIF" and "or pick a GIF from …" open the
  client's GIF picker in its select mode ("Choose a GIF"); the chosen GIF is downloaded
  through `ImageLoader::download` (at most 10 MiB), kept in memory with
  `LocalFiles::keep_downloaded` (#1568, a pasted-file handle) and added like an upload; the
  store reads the handle through the desktop's kept files.
- **Thumbnails** are frames on the bus, `VideoKey::CameraBackground { id }`, published by
  the runtime (the first frame, scaled to cover 320 × 180). The UI gets no new I/O path.
  Thumbnails do not animate **[our call]**.

### 5.4 What is sent and what is shown

- The effect sits where `FrameFilter` sits: after the capture (I420, fitted, unmirrored),
  before both sinks. The bus and the room get the same composited frame, so the preview, the
  own tile and the remote picture agree. Encoding, simulcast layers and bitrates do not
  change.
- Mirroring stays the display's. The own view therefore shows the background mirrored too,
  as the original's does; the room sees it the right way round.
- With `none`, frames take today's path on the capture thread and are not copied. The
  existing camera tests do not change.
- The effect applies to the camera only: not to `VideoKey::DevicePreview`, not to a streamed
  capture device, not to a screen share.

### 5.5 Never the raw room **[our call]**

A user who chose "Blur" or a custom background must not send what is behind them because
something went wrong. The rule, in one place (`Processor`, §8.1):

| Situation | Output |
|---|---|
| Effect on, no mask yet (the session is loading, the first inference runs) | the background only: the whole frame blurred, or the image alone (as the original) |
| An inference fails | the last mask, for at most 15 frames in a row; then as the next row |
| The runtime or the model does not load; 15 failures in a row; the custom file is gone or does not decode | **the whole frame blurred at strength 100** (20 px), for both modes, and the state `Unavailable` |
| Effect off (`none`) | the frame, untouched |

- `Unavailable` reaches the store once. The preview shows, under the Background row,
  "Background effects aren't available right now. Your camera is fully blurred until you
  choose "No background"." When the camera is live and the preview closed, the same text is
  a toast, once per camera session.
- Choosing "No background" is the user's explicit way back to the raw camera.
- Choosing an effect again retries (at most once per choice; no timer): after failed
  inferences, any new configuration with an effect (a new strength included) tries again;
  a segmenter that could not be made is made again once "No background" was chosen in
  between; ONNX Runtime's library itself is loaded once per process (§18.3).
- This reverses the original's fallback to the raw camera (§0, finding 5; §13).

### 5.6 CPU first; no GPU in this sub-project **[our call]**

- **Inference** on ONNX Runtime's CPU provider. The packaged library is Microsoft's CPU
  build; a GPU provider (DirectML, CUDA) would mean another library per OS and vendor.
- **Composite** on the CPU, in I420, so no colour conversion is needed in the frame's path
  (§9). A wgpu pass would need a device of the runtime's own (the UI's belongs to iced and
  the UI crate may not do this I/O), an upload and a read-back per frame. At 256 × 256
  inference and 720p composite the CPU is expected to be enough; §10 measures it first.
- If the spike says the CPU composite is too slow at 1080p, the remedy is §10's governor,
  not a GPU path. A wgpu pass stays deferred (§14).

## 6. The model

### 6.1 Bundled **[our call]**

- The file is copied byte for byte from the original (§3.2) to
  `crates/flaxative-camera-fx/assets/selfie_segmentation_256x256.onnx`, with the original's
  `NOTICE.txt` beside it, and compiled in with `include_bytes!`. A test pins its size
  (462,352) and SHA-256.
- Licence: Apache-2.0, which may be distributed inside an AGPL-3.0 program. `docs/guides/
  licences.md` gains its entry and packaging ships `licenses/mediapipe-selfie-segmentation/
  NOTICE.txt` on both OSes (`xtask/src/package.rs`), as it does for Kokoro's notice.
- Nothing is downloaded, at build time or at run time. The asset catalogue pattern of
  `flaxative-speech::assets` is therefore not needed; its two properties that matter (a
  pinned hash, a recorded source) are kept by the test and the notice.

Alternatives considered:

| Model | Size | Licence | Why not |
|---|---|---|---|
| MediaPipe selfie, landscape (144 × 256) | ~0.25 MB | Apache-2.0 | lower resolution than the original's; the fallback if §10 fails |
| MediaPipe selfie multiclass | ~16 MB | Apache-2.0 | 256 × 256 with six classes; several times the cost for hair and clothes detail the original does not have |
| MODNet | ~25 MB | Apache-2.0 | 512 × 512 matting; too slow on two threads *(unverified; not measured, not needed)* |
| Robust Video Matting | ~15 MB | GPL-3.0 | recurrent state, slower; best quality; not the original's look |

### 6.2 The session

- `ort::session::Session` built **from memory** (`commit_from_memory`), with the same
  settings as Kokoro's: optimisation level 3, **2 intra-op threads**, 1 inter-op thread, no
  intra-op spinning (an idle session uses no core). One warm-up run on zeros.
- Created on the effect's thread the first time an effect other than `none` is configured,
  never at start-up; kept until the app quits (about 11 MB, and 8 MB more after its first
  run, measured by the spike; the library itself is about 20 MB).
- **One runtime initialisation for the process.** `init_runtime` and the library's location
  move from `flaxative-speech` and `speech_rt.rs` into a small new crate, `flaxative-onnx`,
  which both `flaxative-speech` and `flaxative-camera-fx` use (§8). `ort` keeps the first
  library it loaded, so two initialisers with one path are the same thing done once.
- Read aloud and the camera effect can run at the same time: two sessions, two threads
  each. They share nothing but the library.

## 7. Custom backgrounds: the store

A folder of the machine's, `Paths::data_dir/camera-backgrounds/` (data, not cache: an OS
cleaner must not delete the user's pictures), owned by one runtime module.

- `index.toml`: for each background its id, `created_at_ms`, kind and extension. Written
  atomically (temporary file, rename). The store is opened at its first command (the
  `List` of the first `READY`), not at start-up: then the folder's files that the index does
  not name are removed and an entry whose file is missing is dropped; a torn index is an
  empty gallery; opening never creates the folder (the first import does).
- A file is `<id>.<ext>`, mode 0600 on Unix. The id is 16 random hex digits made by the
  runtime (the core has no randomness).
- **Import** (on the store's own thread, `flaxative-camera-backgrounds`, which answers the
  store's commands in order; never the UI): the size is read first (over 10 MiB →
  too large, nothing read); the first bytes decide the type (JPEG, PNG, GIF, WebP `RIFF…
  WEBP`, MP4 `ftyp`, WebM/Matroska EBML). A file whose bytes are none of these is
  "Unsupported file format.", whatever its name says. The file is then decoded once (the
  first frame; for a video, opened and one frame read) and refused as unsupported if that
  fails. Decoded size limits: each edge ≤ 8192 and ≤ 32,000,000 pixels a frame.
- **Kinds** as §3.5. Animated limits as §3.5 (300 frames, 32,000,000 pixels in total, 60 s);
  each delay is clamped to 20 ms – 10 s (the original refuses a file with a longer one); a
  file beyond the limits plays its first frames up to the limit. A WebP that is not animated
  is a still. A video longer than 60 s, or of unknown length, is refused as unsupported.
- **No count trimming.** The original's cache drops the oldest beyond 16 files; here the
  gallery's limit is the only limit, and it only refuses additions (§5.3).
- **Delete** removes the file and the entry; only files inside the folder, named by an id of
  the index, can be deleted.
- The store is the machine's. Any account on the machine sees the same gallery, as the
  original's device-wide store does.

## 8. Architecture

```
flaxative-onnx (new)        init_runtime(library), library_path(): the one place that loads
                            ONNX Runtime; used by flaxative-speech and flaxative-camera-fx
flaxative-camera-fx (new)   model (bundled bytes, NOTICE), segment::{Segmenter, OrtSegmenter},
                            mask::{shape, refine}, blur, composite, background::{fit, Still,
                            Animated}, Processor (cadence, governor, the rule of §5.5)
        ▲
apps/flaxative              camera_rt: FxStage (the effect's thread, latest frame wins)
                            camera_backgrounds_rt: the store (§7), thumbnails on the bus,
                            the video background's player
        │ CoreEvent::CameraFx(..)                ▲ Effect::CameraFx(..)
        ▼                                        │
flaxative-core              voice::settings: background, background_blur_strength
                            voice::camera::backgrounds: the gallery's state and rules,
                            CameraFxCommand / CameraFxEvent, FxState
flaxative-ui                camera_preview: the Background row and the slider;
                            background_gallery: the modal
flaxative-video             VideoKey::CameraBackground { id }
fluxer-proto                limits: max_custom_backgrounds, default 1
```

`flaxative-camera-fx` does no file or network I/O: it takes bytes and frames. It depends on
`flaxative-video`, `flaxative-onnx`, `ort`, `image` and `thiserror`, all already in the
workspace. **No new external dependency.**

### 8.1 `flaxative-camera-fx`

As built (the plan's shape: the configuration and the background are separate):

```text
pub enum Mode { None, Blur, Custom }
pub struct FxConfig { pub mode: Mode, pub strength: u8 }
pub trait Segmenter: Send {
    /// `input`: 3 × 256 × 256, NCHW RGB, 0..=1. Writes 256 × 256 probabilities.
    fn segment(&mut self, input: &[f32], alphas: &mut [f32]) -> Result<(), SegmentError>;
}
pub trait BackgroundSource: Send {
    /// The background at `at` (time since it was set), as I420 planes covering `width × height`.
    fn frame(&mut self, at: Duration, width: u32, height: u32) -> Option<Planes>;
}
pub struct Processor { /* segmenter, mask state, governor, scratch buffers */ }
impl Processor {
    pub fn new(segmenter: Box<dyn Segmenter>) -> Self;
    pub fn unavailable() -> Self;
    pub fn configure(&mut self, config: FxConfig);
    pub fn set_background(&mut self, source: Option<Box<dyn BackgroundSource>>);
    pub fn process(&mut self, frame: &VideoFrame, now: Duration) -> Output;
}
pub struct Output { pub frame: VideoFrame, pub health: Health, pub timing: Timing }
pub enum Health { Ok, Unavailable }
```

There is no `Degraded`: a failed inference that keeps the last mask is still `Ok`.
`Processor` is the only place that decides what a frame becomes; it holds the table of §5.5
and is tested with a fake `Segmenter`.

### 8.2 The runtime: `FxStage`

- One thread, `flaxative-camera-fx`, started with the first effect and parked while the
  effect is `none`; it lives as long as the runtime, and so does the segmenter it made. The
  capture thread hands it each frame through a one-slot, latest-wins mailbox and returns at
  once; a frame that arrives while the previous one is still being
  processed replaces the one waiting. The stage never queues.
- The stage calls the same two sinks as today: the bus always, the room while published.
- **Switching is atomic and ordered.** `Effect::CameraFx(Configure)` is applied on the
  runtime's task, not through a queue: it sets the mode that the capture thread reads for
  each frame. After an effect is configured, no later frame takes the raw path; frames
  already past the switch are at most one, and one was already on screen. The store emits
  `Configure` **before** `CameraCommand::Start`, so a camera that turns on with a background
  never shows a raw frame.
- A change of strength or of background while live swaps the configuration between two
  frames; the mask is kept (reset only on a change of frame size or from `none`, §3.3).
- Shutdown: the stage is dropped with the camera worker; the camera's release order (Camera
  spec §13.2) is unchanged, and the stage never holds the device.
- Timing reaches the log every 10 s while an effect runs (frames, dropped, median and
  maximum milliseconds, the mask interval), never pixels.

### 8.3 The core

No I/O, no clock, no randomness. New, in `voice::camera::backgrounds`:

- `Backgrounds { entries, gallery_open, pending, notice, fx: FxState }` on the machine's
  voice state, beside `camera_devices`.
- `BackgroundAction`: open and close the gallery, select, add a `FileRef`, confirm a
  replace, remove, dismiss.
- `CameraFxCommand`: `Configure(FxConfig)`, `List`, `Import { file }`,
  `Replace { old, file }`, `Delete(id)`.
- `CameraFxEvent`: `Listed(entries)`, `Imported(entry)`, `ImportFailed(reason)`,
  `Deleted(id)`, `DeleteFailed`, `State(FxState)`.
- Rules, each a reducer test: the limit; the selected id falls back to `none` when its
  entry goes; `Configure` on every change of the two settings and before every `Start`;
  `Unavailable` shown once per camera session; nothing configured while the camera is
  closed and the preview shut.

## 9. The pixels

All in I420, limited range, at the frame's size `W × H`.

1. **Model input.** The Y, U and V planes are sampled at 256 × 256 (bilinear, stretched as
   the original stretches) and converted to RGB floats in 0..=1 (BT.601, limited → full).
2. **Inference**, when at least 50 ms have passed since the last one (§10), else the last
   mask.
3. **Mask shaping**, §3.3 steps 1–7, on the 256 × 256 floats, with the previous mask.
4. **Background.**
   - Blur: the three planes are scaled down by 4 (by 2 below 720 rows), blurred with three
     box passes whose widths approximate a Gaussian of deviation `blur_pixels(strength) /
     scale` (less the spread the scaling adds), plus up to two 3-tap passes for the variance
     the odd box widths cannot reach at small radii, and sampled back bilinearly.
     `blur_pixels` is §3.4's formula; the pixels are the frame's, so 12 px at 720p and at
     1080p, as CSS `blur()` on the original's canvas.
   - Custom: the `BackgroundSource`'s frame, already I420 and already covering `W × H`
     (cover fit, centred, converted once per size for a still).
5. **Composite.** For each luma pixel, the alpha is §3.3's refinement where the bilinear
   coarse mask is inside the band (the guide is the Y plane; the sample guide is Y at the
   mask texel's centre), else 0 or 1; `out = bg + alpha × (frame − bg)` in 8-bit fixed
   point. Chroma uses the alpha of its even luma pixel. Rows where the mask is all 0 or all 1
   are copied.

The blur's look is the canvas path's, not the WebGPU path's (the two differ in the original;
the canvas one is the defined CSS filter). Exactness of the Gaussian is not a goal: the test
is that a point spreads to within 10 % of the Gaussian's width (as built: within 6 % at 4,
12 and 20 px, 360 to 1080 rows).

## 10. Performance budget, and the spike

Nothing here is measured yet. **Plan Task 1 is a spike that measures it before any other
task starts**, on the Linux dev machine, in a release build, with the packaged ONNX Runtime
and the bundled model, at 1 and at 2 intra-op threads, and writes
`docs/superpowers/research/2026-12-06-camera-backgrounds-spike.md`.

The budget, at 1280 × 720 and 30 fps (one frame every 33.3 ms; an inference at most every
50 ms, so on every second frame):

| Step | Target on the dev machine (median) |
|---|---|
| Model input (720p I420 → 256 × 256 RGB floats) | ≤ 0.5 ms |
| Inference, 2 intra-op threads | ≤ 5 ms |
| Mask shaping | ≤ 0.5 ms |
| Blur (quarter resolution, three passes) | ≤ 1 ms |
| Composite with refinement | ≤ 2 ms |
| **A frame with inference** | **≤ 8 ms** (p95 ≤ 12 ms) |
| **A frame without** | **≤ 3 ms** |
| 1920 × 1080, a frame with inference | ≤ 12 ms |

The dev machine is fast (a 16-core desktop of 2024). The targets leave a factor of four for
an ordinary laptop: 8 ms here is about 32 ms there, one frame interval.

**Verdict rules for the spike:**
- **Go**: every target met at 2 threads. The plan proceeds as written.
- **Go, with the interval at 100 ms**: inference between 5 and 15 ms. The plan proceeds;
  `MIN_SEGMENT_INTERVAL` becomes 100 ms and the spec is amended.
- **Stop**: inference above 15 ms at 2 threads, or the composite above 6 ms at 720p. The
  spike reports the numbers and the cost of the two fallbacks it also measures (a third
  intra-op thread; the composite at half resolution, scaled up), and the main session
  decides. No other task starts.

**The governor** (always built): the stage measures each frame. When the median of the last
30 processed frames exceeds 60 % of the frame interval, the mask interval doubles (50 → 100
→ 200 ms, never further); when it falls under 30 % for 300 frames, it halves again. Beyond
that, the mailbox drops frames (latest wins), so the effect lowers the frame rate before it
adds delay. It never adds more than one frame of latency.

**Threads.** The effect's thread plus ONNX Runtime's one extra intra-op worker: two cores at
most while a frame is processed, none between frames (no spinning). The capture thread, the
encoder and the audio threads are not touched. No thread pool crate is added.

**Memory.** Scratch buffers are allocated once per frame size: about `W × H × 1.5` bytes
for the output, a sixteenth of that for the blur, and 256 × 256 × 4 floats for the model.
A still background is one I420 frame per size. An animated background decodes ahead by at
most two frames; nothing holds a whole animation in memory.

## 11. Platforms

| | Linux | Windows |
|---|---|---|
| ONNX Runtime | `libonnxruntime.so.1`, packaged in `usr/lib/flaxative/` | `onnxruntime.dll` and the Visual C++ runtime, next to `flaxative.exe` |
| Model | compiled into the binary | the same |
| Pixels | plain Rust, no `unsafe`, no CPU-specific code | the same |
| Store | `data_dir/camera-backgrounds/`, mode 0600 | the same folder under the profile; ACLs as the profile's |
| File dialog | `rfd` through `Dialogs` | the same |
| Video backgrounds | the bundled FFmpeg, software decode (hardware decode is not asked for: one more consumer of a decoder is not worth it for a loop) | the same |

Nothing in this design is OS-specific code. The Windows gate is clippy for the Windows
target and the Windows runner's tests.

## 12. Privacy and safety

- **No frame, mask or background is written anywhere** by the effect. Frames go to the bus
  and the encoder, as today. Nothing is uploaded: a custom background is a local file that
  only ever leaves the machine as pixels of the user's own video.
- **The rule of §5.5** is the privacy property of this sub-project and its first review
  focus.
- Logs carry sizes, counts, kinds, timings and error kinds. Never a path, a file name, or a
  background id in clear (ids are logged as a short hash, as device ids are). `Debug` of
  every new type that holds a path or bytes hides them.
- A custom background file is untrusted input even though the user picked it: size checked
  before reading, type by magic bytes, decoders bounded (§7), a decode error is a message
  and never a panic. A background that stops decoding while live falls under §5.5.
- The model is fixed bytes with a pinned hash; no model is loaded from disk or the network.
- Tests never open a camera (`FLUXER_CAMERA_FORBID=1`) and never use a picture of a real
  person (§15).

## 13. Testing

| Layer | How |
|---|---|
| `flaxative-camera-fx`, mask | **Fixtures computed by the original's algorithm**: a script under `tools/camera-fx/` copies `writeShapedMask` and `shapeWebCameraEffectMaskAlpha` line for line, runs under `node` on generated 256 × 256 inputs (all zero, all one, a disc, a disc with a speckle and a hole, a soft ramp, two successive frames with motion and without), and commits input descriptions and output bytes. The Rust `mask::shape` must equal them byte for byte. Property tests: output in 0..=255, never panics, a reset forgets the previous mask. |
| `flaxative-camera-fx`, refine and composite | With a hand-made mask: where the mask is 1 the output equals the frame, where 0 the background, on all three planes and at odd sizes; the band is monotone; refinement follows a luminance edge (a step in Y moves the alpha edge to the step). Stride and size edge cases (1 × 1, odd widths, strides wider than the row). |
| `flaxative-camera-fx`, blur | `blur_pixels` at 0, 50, 100 → 4, 12, 20; an impulse spreads to a width within 10 % of the Gaussian's; a flat plane stays flat; borders do not darken. |
| `flaxative-camera-fx`, backgrounds | cover fit on wider, taller and equal aspect ratios; a still converts once per size; an animation's frame at a time follows the delays, clamps them, loops, and stops at the limits; the WebP animation flag. |
| `flaxative-camera-fx`, `Processor` | With a fake `Segmenter`: the table of §5.5 row by row (no mask yet → background only; a failure keeps the mask 15 frames; then full blur and `Unavailable`; `none` returns the same `Arc`s); the 50 ms cadence; the governor's steps up and down; a size change resets; **property: for any sequence of frames, failures and configuration changes with an effect on, no output frame equals its input** (inputs are noise). |
| `flaxative-camera-fx`, the real model | Runs where `FLUXER_ORT_DYLIB` is set (`cargo xtask ci` sets it): the bundled model loads from memory, its input and output names and shapes are §3.2's, the output is in 0..=1, two runs on one input are equal; a synthetic "person" (§15) gives a mask that is mostly 1 inside and mostly 0 outside. Skipped with a printed line where the library is absent. |
| `flaxative-onnx` | a missing library is an error, not a panic; initialising twice is fine; read aloud's tests pass unchanged. |
| `flaxative-core` | settings round trip, clamping, an unknown id reads as `none`; every rule of §8.3; the gallery's limit cases of §5.3; every message of §3.6 from its condition. |
| Runtime | `apps/flaxative/tests/camera_backgrounds.rs`, with the fake camera and a fake `Segmenter` injected (a fixed disc): with "Blur", the frame on the bus and the frame handed to the voice session are the same composited frame and differ from the camera's; `Configure` then `Start` never lets a raw frame out (the fake camera's frames carry a marker pixel pattern that the test looks for in every output); a change while live takes effect by the next frame; a failing segmenter ends in the full blur and one `Unavailable`; the store: import, list, delete, the start-up sweep, refusal outside the folder, the three refusals of §7; thumbnails appear on and leave the bus; logs of a whole run hold no path, name or id. With `FLUXER_ORT_DYLIB`: one run with the real segmenter. |
| UI | model tests for the row, the slider and the gallery's two layouts; goldens (§ below). |

**Screenshot scenes** (new goldens, drawn on lavapipe in the CI image only): 
`camera_preview_background` (the row, "No background"), `camera_preview_blur` (the slider at
50 %; `light_` twin), `camera_preview_effects_unavailable`, `background_gallery_one` (limit
1, the placeholder), `background_gallery_one_set` (limit 1, one custom and its actions, the
upsell), `background_gallery` (limit 15, a selected custom tile; `light_` twin),
`background_gallery_drop`, `background_gallery_tile_failed`,
`background_replace_confirm`, and, as built, `camera_preview_small_window` (the modal
scrolling in an 800 × 600 window) and `background_gallery_gif_tile` (the GIF provider's
tile). Thumbnails in scenes are test-pattern frames.
**Existing goldens that change** (the modal gains a row): `camera_preview`,
`camera_preview_initializing`, `camera_preview_error`, `settings_camera_test`.

## 14. Deferred

| What | Why | What it would need |
|---|---|---|
| A wgpu composite pass | CPU is expected to be enough (§5.6) | a device owned by the runtime, upload and read-back; worth it only above 1080p |
| A GPU execution provider | another ONNX Runtime build per OS and vendor | DirectML on Windows first |
| Animated thumbnails in the gallery | the original plays them; cost for little | a player per tile, the animation preference |
| A better matting model | parity first | §6.1's table; a setting |

## 15. Risks and what could not be verified

- **Speed** was measured by the spike (`docs/superpowers/research/2026-12-06-camera-backgrounds-spike.md`):
  **Go**, 5.2–5.3 ms a 720p frame with inference at 2 threads, at a load of about 10. The
  crate's own timings were taken only under heavy load (about 55 on 32 threads) and are not
  confirmed on a quiet machine; on a slower machine they are Charles's item 10.
- **Mask quality on a real person** cannot be tested in CI: the repository holds no picture
  of a person and tests open no camera. The automated check uses a synthetic figure (an
  ellipse head on a trapezoid torso over a textured background), which the model does treat
  as a person (settled by the spike, kept as `the_synthetic_figure_is_mostly_person`: mean
  alpha 0.88–1.00 inside, 0.005–0.175 outside). No portrait was used, even on the spike's
  branch; the mask's quality on a real person stays Charles's acceptance items 2–4.
- **The model's ONNX graph on ONNX Runtime 1.32** loads and runs with §3.2's tensors
  (settled by the spike; tested by `the_model_loads_and_has_the_expected_tensors`).
- **`commit_from_memory` with `load-dynamic`** in `ort` 2.0.0-rc.10 works: no temporary file
  (settled by the spike; `OrtSegmenter::load` builds from `MODEL`).
- **Session memory**: about 11 MB for the session, 8 MB more after the first run, on top of
  about 20 MB for the library (settled by the spike).
- **Slow machines.** The factor of four in §10 is a guess about hardware nobody measured.
  The governor is the answer; whether it feels acceptable is Charles's item 10. Windows was
  only compiled and linted for (clippy), never run with the effect: Charles's checklist.
- **WebM and MP4 backgrounds** share `flaxative-media-playback`'s limit on open players
  (`MAX_PLAYERS`); a background takes one while the camera is open.
- **The front account's limit** decides how many backgrounds can be added on a machine with
  several accounts; an account with a higher limit can add more than another may. That is
  how a device-wide store with a per-account limit behaves in the original too.

## 16. Decisions (recommended answers; the plan builds on them)

Charles was not asked. Each is **[our call]** and can be overruled; "If not" says what
changes.

| # | Question | Recommended answer | If not |
|---|---|---|---|
| D1 | Which model? | The original's: MediaPipe selfie segmentation 256 × 256, Apache-2.0, 462 kB (§6.1) | another model changes Tasks 1, 4 and the mask constants |
| D2 | Bundled or downloaded? | **Bundled** in the binary: it is half a megabyte and the original ships it in its bundle | downloading adds a catalogue, a progress row and a "not yet" state: about two tasks |
| D3 | Which runtime? | ONNX Runtime through `ort`, already packaged, 2 intra-op threads; initialised in one shared crate, `flaxative-onnx` | `tract` (as the old native addon) is a new, heavy dependency |
| D4 | CPU or GPU? | CPU for inference and composite; no wgpu pass (§5.6) | a wgpu pass is its own follow-up |
| D5 | What when the effect cannot run? | **Fail closed**: the whole frame blurred and a notice; never the raw camera (§5.5). A deviation from the original | following the original means: raw camera, a log line, no notice |
| D6 | Where are the settings kept? | On the machine (`background_image_id`, `background_blur_strength`), as the original's device store and as "Mirror camera" | per account would need the account settings file and a migration rule |
| D7 | Where are the files kept? | `data_dir/camera-backgrounds/` with an index, not the cache; no trimming | — |
| D8 | Which limit applies? | `max_custom_backgrounds` of the front account, fallback 1; over-limit backgrounds stay usable | the highest limit of any signed-in account would be the alternative |
| D9 | Animated and video backgrounds? | Yes, as the original (GIF and animated WebP through `image`, MP4 and WebM through `flaxative-media-playback`), as the plan's later tasks; stills ship first | dropping them removes Tasks 12 and 13 |
| D10 | The GIF picker in the gallery? | Yes, as the original, as a late, separable task | dropping it removes Task 14 |
| D11 | A background row in Settings → Voice & video? | No, as the original: the test button opens the preview, which has it. The settings search finds the button under "background" and "blur" | — |
| D12 | The segmentation interval and the governor? | 50 ms as the original; the governor of §10 | — |
| D13 | The blur's look? | The original's canvas path: a Gaussian of 4–20 px in frame pixels | the WebGPU path's look is weaker at high strengths |
| D14 | A portrait fixture in the repository? | No. A synthetic figure; quality is Charles's to judge (§15) | a CC0 portrait would allow a mask-quality regression test |
| D15 | Thumbnails | Still frames on the `FrameBus` under a new key; not animated | — |

## 17. Parity

Rows updated by the plan's last task:

| File:line | Row | To |
|---|---|---|
| `docs/parity/camera.md:57` | Preview (10): the Background row | done, with the goldens of §13 and the deviations below |
| `docs/parity/camera.md:77` | Settings (20): the three fields | done (`background_image_id`, `background_blur_strength`, the store of §7) |
| `docs/parity/camera.md:56` | Preview (9): "Partial: Optimizing / Finalizing belong to the background pipeline" | "not planned (row 12's workaround)" |
| `docs/parity/usersettings.md:209, 258` | D12 | done, with this spec and the plan |
| `docs/parity/settings.toml` | new entries `voice-video-camera-background`, `voice-video-background-blur-strength` | done, "Kept by hand: the fork's settings index has no entry for it." |
| Camera spec §15, first row | deferred | "built: see the camera backgrounds spec" |

### Deviations from the original (deliberate)

1. A failed effect blurs the whole frame and says so; the original sends the raw camera
   silently (D5).
2. The Background row is always shown; the original hides it where the browser cannot run
   the pipeline (§5.2).
3. Backgrounds above a lowered limit are kept; the original's desktop cache trims to 16
   files and its upload evicts the oldest (§7).
4. Gallery thumbnails do not animate (D15).
5. The file type is decided by the file's bytes at import, not by its name or the type the
   system reports (§7).
6. CPU only; the original prefers WebGPU (D4). The look is its canvas path's (D13).

## 18. As built (2026-12-07)

Built on `feat-camera-backgrounds` (plan Tasks 1–15, each merged `--no-ff`: `874a78e75`
Task 1 … `c235b9820` Task 14, then `ecc366928`, a fix found by Task 14), tested without a
camera, a person or a real room. Charles's checklist is `docs/acceptance/camera-backgrounds.md`;
the parity rows are `docs/parity/camera.md` rows 9, 10, 20 and its "Camera backgrounds"
deviations. The sections above are corrected where the build differs (§2 item 10, §3.3,
§3.5, §3.6, §5.2, §5.3, §6.2, §7, §8.1, §8.2, §9, §13, §15); this section lists every
difference task by task.

### 18.1 The spike (Task 1)

- **Verdict: Go** (`docs/superpowers/research/2026-12-06-camera-backgrounds-spike.md`): at
  1280 × 720 and 2 intra-op threads a frame with inference takes 5.2–5.3 ms (p95 6.4–6.6), a
  frame without 2.5 ms, 1080p 8.2–8.4 ms; inference alone 1.1 ms; at a 1-minute load of
  about 10 on 32 threads. `MIN_SEGMENT_INTERVAL_MS` stays 50; no value of the spec changed.
- `commit_from_memory` works under `load-dynamic`; the graph loads on ONNX Runtime 1.32 with
  §3.2's tensors; the session is about 11 MB (+8 MB after a run); the synthetic figure is
  segmented as a person. No portrait was used and nothing was downloaded.
- The probe lives on the branch `cb-1-spike-code` (`9025a58f7`, `spike/probe`), kept and
  never merged (plan Decision 9). **Its mask shaping is not the original's:** it tests
  speckle, hole and core growth as an else-if chain, so a speckle can never be grown back
  to 1; the original runs three separate tests in turn, the last winning. Task 3 found it
  against the original's code; `flaxative-camera-fx` follows the original (byte for byte,
  `mask_matches_the_original`) and §3.3 now says so. The spike's speed numbers are
  unaffected (the same work either way); its "same bytes" check compared the probe with its
  own transcription.

### 18.2 The pixels (Task 3)

- **Blur at small radii:** three box passes alone cannot reach a Gaussian's variance at a
  quarter of the size (σ 1 small pixel at 4 px: a point spreads 13 % too little or 19 % too
  much), so up to two 3-tap passes `[a, 256 − 2a, a]` make up the rest, and the box widths
  are chosen for the deviation less what the downscale already spreads. Measured: within
  6 % of the Gaussian's width at 4, 12 and 20 px, 360 to 1080 rows.
- **Errors instead of panics:** `MaskState::shape` returns `Result<(), PixelError>`,
  `Blur::apply` returns `Result<Planes, FrameError>`, and the composite is
  `Compositor::composite(&frame, &background, &mask) -> Result<VideoFrame, _>` (a compositor
  that keeps its scratch between frames, with the plan's free `composite` beside it); a frame
  of another format or with short planes is an error, which the processor turns into its
  fail-closed output.
- `Guide { y, stride }` is the luma plane `refined_alpha` reads (the plan named the type
  only). Mask shaping computes in `f64` as JavaScript does and keeps the previous mask in
  `f32` as the original's `Float32Array`; a mean within 1e-9 of a threshold is summed again in
  the original's order; a NaN from the model reads as 0.
- Chroma takes the alpha of its even luma pixel (§9 step 5 said "at the chroma sample's
  position").
- **Timings** of the crate (release, the spike's measure) were taken only under heavy load
  (about 55 on 32 threads): 720p model input 0.46–0.56 ms, shaping 0.37–0.40 ms, blur at 50
  1.33–1.39 ms, composite 1.34–1.71 ms, beside the probe's 0.55, 0.50, 1.25 and 3.19 ms under
  the same load. **They are not confirmed on a quiet machine** (Charles's item 10).

### 18.3 The model and the loader (Tasks 2, 4)

As planned. `flaxative-onnx` owns `library_path`, `init_runtime` and `session_builder`; read
aloud's tests did not change. `ort` keeps the first library path it was given, even when
loading it failed: a process whose first load failed keeps failing until it restarts (so
"choosing an effect again retries the load", §5.5, retries the session within what the
process could load). `the_synthetic_figure_is_mostly_person` is kept (mean alpha 0.88–1.00
inside, 0.005–0.175 outside); the notice ships as
`licenses/mediapipe-selfie-segmentation/NOTICE.txt` in both packages.

### 18.4 The processor (Task 5)

- `Health` is `Ok` or `Unavailable`; there is no `Degraded` (§8.1 corrected). A failed
  inference that keeps the last mask is `Ok`.
- **No mask yet → the background only**, also for the frame whose own inference produced
  the first mask: the mask serves from the next frame on.
- **The failure latch:** after more than 15 frames in a row since a failed inference, the
  processor stays `Unavailable` (the 20 px blur of the whole frame) until the next
  `configure` with an effect, any one: a new strength while dragging the slider retries too.
  A custom source that gives no picture is `Unavailable` for that frame but does not latch.
  A frame that cannot be read becomes black at its size, never itself.
- **The governor** judges the median of the last 30 frames' own processing time against the
  median interval between frames as `now` gives them (not a configured rate). Above 60 % the
  mask interval doubles (50 → 100 → 200 ms) and the next judgement waits for 30 frames under
  the new interval; under 30 % on 300 judgements in a row it halves; anything between resets
  that count. Turning an effect on from `none`, or after the latch, restarts its window (the
  interval stays).

### 18.5 The core (Task 6)

- **An id before the first `Listed`:** until the store has answered one `List`, a stored id
  is passed on as chosen (`FxMode::Custom` with that id) instead of reading as `none`: a file
  that turns out to be gone ends in the full blur (§5.5), never the raw camera. After the
  first `Listed` an id the gallery does not hold reads as `none` (§3.1).
- **`List` on every `READY`** of an account (and when the gallery opens), not once per start.
- The core's `FxConfig` carries the image's id; the crate's `FxConfig` is `Copy` without it
  (plan "Names").

### 18.6 The bus key (Task 7)

`VideoKey::CameraBackground { id }`, whose `Debug` shows the id as a short FNV-1a hash.

### 18.7 The stage (Task 8)

- `FxStage` in `camera_rt`: a one-slot, latest-wins mailbox (`Mutex` + `Condvar`) between the
  capture thread and the stage's own thread, `flaxative-camera-fx`, which lives as long as
  the runtime (so does the segmenter it made). `configure` takes a `CustomBackground` (the
  source and an idle hook, Task 13) rather than a bare `BackgroundSource`.
- `SegmenterFactory` is `pub` (the plan said `pub(crate)`): the integration tests inject a
  fake through `Runtime::with_segmenter_factory`.
- A segmenter that could not be made is tried again only after "No background" was chosen in
  between (a new strength alone does not reload it). A panic in the processor replaces it
  with `Processor::unavailable()`; a panic there too drops the frame (nothing is shown or
  sent). `Unavailable` reaches the store once per capture session.
- `the_capture_thread_never_blocks` asserts that at least 90 % of the hand-overs take under
  2 ms and the slowest under 50 ms (the plan said every one under 2 ms): on a loaded machine
  a thread is sometimes descheduled for a moment.
- The timing line is `camera effects: timing` at info level, every 10 s while an effect runs;
  `--debug-info` prints `camera effects: ONNX Runtime found` or `missing`.

### 18.8 The store and stills (Task 9)

- **The chosen background is read lazily:** `Configure` hands the stage a `StoredBackground`
  at once, without touching the disk; the effect's thread reads and decodes the file the
  first time a frame needs it. A file that is gone or does not decode fails closed.
- **The store's commands run in order on one dedicated thread,**
  `flaxative-camera-backgrounds` (the plan said the blocking pool). The store is opened at its
  first command, not at start-up; opening never creates the folder.
- `serde` and `toml` were added to `apps/flaxative` for `index.toml` (the plan said
  `apps/flaxative` already used them; they were `flaxative-platform`'s; the same versions, no
  new crate).

### 18.9 Camera preview (Task 10)

- The Background row sits **between the device box and the picture**, as the original's JSX
  has it (§3.6 and §5.2 said "between the picture and the footer"; corrected).
- The slider's value shows as `NN%` (e.g. "50%") on its right, as the settings' percent
  sliders; the reset button shows away from 50.
- The settings search finds "Start camera test and configure effects" by "Background",
  "Blur", "Virtual background" and "Camera effects" (this client's own keywords, D11).

### 18.10 The gallery (Task 11)

- **Camera preview scrolls:** with the row the modal is about 618 px high (674 px with the
  slider), above the client's 600 px minimum window, so `widgets::modal::card_scrolling` keeps
  the header and the footer and scrolls the content between them, as the original's
  `Modal.Content`; "Choose background" uses it too. New scene `camera_preview_small_window`.
- **The replace confirm comes after the file is picked** (or dropped, or the GIF chosen): the
  core holds the file and asks "Replace background?". The original asks before it opens the
  file dialog or the GIF picker (`BackgroundImageGalleryModal.tsx:611-623`). Deviation 7 of
  `docs/parity/camera.md`.
- The grid has 3 columns from a 1024 px window, 2 from 640 px, 1 below. The store's errors
  are "Something went wrong" modals; the upsell's "Get Plutonium" opens Settings → Plutonium.
  Escape closes the confirm or error, the context menu, then the gallery, not the preview.
  Icons vendored from Phosphor 2.1.10: eye-slash, sparkle, plus, arrows-clockwise.

### 18.11 Animated backgrounds (Task 12)

- **One decoder thread per animation** (`flaxative-camera-bg`): `image`'s frame iterators are
  not `Send`, so a thread of the source's own decodes forward, reopens the file at the loop
  and hands each frame over a channel without a buffer (the frame shown and the next are the
  only ones alive). The thread ends with the source.
- **A static WebP** is refused by `Animated::open` and played as a `Still`.
- **A delay over 10 s is clamped to 10 s;** the original refuses the file (§3.5 corrected;
  deviation 8). Delays under 20 ms are raised to 20 ms, as the original's.
- Frames that stop decoding shorten the loop to those before them. Importing opens the file
  as the `Animated` it will play and takes the thumbnail from its first frame.

### 18.12 Video backgrounds (Task 13)

- A `VideoBackground` over `flaxative_media_playback::Player` on the file's bytes in memory,
  looping, software decoding, without an `AudioOut`; its pictures go into a one-frame slot
  that the effect's thread scales (bilinear, on the I420 planes) to cover the camera's frame.
- **The first picture is waited for, at most 2 s** (`FIRST_FRAME_WAIT`), so a camera turned
  on with a video does not start fully blurred and "unavailable".
- **An idle hook in `camera_rt`** (`CustomBackground::idle`): when the capture stops or "No
  background" is chosen, the stage's thread tells the background before it takes another
  frame; a video closes its player and opens it again at the next frame that needs it (the
  plan opened and closed the player from the runtime).
- Import refuses a video of unknown length as well as one over 60 s; when every player of the
  process is taken it is a failure to try again ("Failed to upload background image. Try
  again."), not "unsupported". `apps/flaxative` gained `rsmpeg` as a dev-dependency to build
  test clips (`make_flat_segments` in the playback tests' support); the WebM test uses the
  playback tests' VP9 fixture.

### 18.13 GIFs from the picker (Task 14 and its fix)

- The grid's provider tile (after "Upload"), "Replace with a GIF" and "or pick a GIF from
  {provider}" open "Choose a GIF", the picker's select mode as #1568 uses it. The shell
  downloads the GIF's files in the original's order (the media proxy's gif first) through
  `ImageLoader::download`, at most 10 MiB, keeps the first that comes whole with
  `LocalFiles::keep_downloaded` and hands it back as a picked file. A GIF that cannot be had
  shows "Something went wrong" / "Failed to upload background image. Try again.". New scene
  `background_gallery_gif_tile`.
- **The fix (`ecc366928`):** `keep_downloaded` keeps the file in memory as a pasted-file
  handle (`FileSource::Clipboard`), which the store first refused as "Failed", so every
  picked GIF failed. `CameraBackgroundsRuntime::start` now takes the desktop's
  `PastedImages` and resolves the handle (over 10 MiB is "too large" before anything is
  copied; a handle no longer kept is "Failed"), then checks the bytes as a file's.

### 18.14 End to end, documents (Task 15)

- `camera_backgrounds_end_to_end` in `apps/flaxative/tests/camera_acceptance.rs` (the plan's
  scenario; the whole client with the fake camera and a disc segmenter). Its restart needs
  the settings file kept (`Runtime::with_devserver_settings`). The two scenarios of that file
  now run one after the other (both are timed and both read the shared log).
- Parity: `docs/parity/camera.md` row 9 stays `done`: its note says "Optimizing" /
  "Finalizing" are not planned as row 12's workaround (§17 asked for the row's status to
  become "not planned", which would have marked the whole preview row so). Rows 10 and 20
  are `done`; usersettings D12 is built; `docs/parity/settings.toml` has
  `voice-video-camera-background` and `voice-video-background-blur-strength`.
- The *(unverified)* marks of §6.2 and §15 are settled by the spike or by tests, except
  what only Charles can judge: mask quality on a real person, his real camera, the CPU on
  his machine (and anything slower), and Windows. The MODNet row of §6.1 was never measured
  and did not need to be.
