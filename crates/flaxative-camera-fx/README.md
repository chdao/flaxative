# flaxative-camera-fx

Camera backgrounds (issue #993, spec `docs/superpowers/specs/2026-12-06-flaxative-camera-backgrounds-design.md`):
the pixels of background blur and custom backgrounds, on the CPU, in I420, and the selfie model
that finds the person. It does no file or network I/O (it takes bytes and frames; the model is
compiled in), has no `unsafe`, and never panics on a frame or a file: a frame of another
format, with planes too short for its size, or a background of another size is an error. No
`Debug` output shows a pixel.

## What it does

- `input` (spec §9.1): `model_input(&frame, &mut out)`: an I420 frame (any strides, any size)
  to the selfie model's input, `MODEL_INPUT_LEN` = 3 × 256 × 256 floats, NCHW RGB in 0..=1,
  stretched to 256 × 256 as the original stretches (bilinear), BT.601 limited → full.
- `mask` (spec §3.3): the original's constants (`VOID_MAX` … `GUIDE_RANGE_FALLOFF`, each with
  its line in the original's `WebCameraEffectMask.ts`). `MaskState::{new, reset, shape}`:
  `shape(&alphas, &mut mask)` is the original's `writeShapedMask` (speckles, holes, core
  growth, the band, the temporal blend with the previous mask) and gives its bytes exactly:
  it computes in `f64` as JavaScript does and keeps the previous mask in `f32` as the
  original's `Float32Array`. The neighbourhood comes from per-row sums and maxima (camera
  backgrounds spike §3); a mean within 1e-9 of a threshold is summed again in the original's
  order. A NaN from the model is taken as 0. `refined_alpha(&mask, &Guide, x, y, w, h)`: the
  refiner shader's alpha of one luma pixel (a joint bilateral filter over the 3 × 3 nearest
  texels, guided by the Y plane, inside the band 0.004–0.996; `step(0.5)` outside).
- `blur` (spec §3.4, §9.4): `blur_pixels(strength)` (`round(4 + s/100 × 16)`: 4, 12, 20 px at
  0, 50, 100). `Blur::apply(&frame, sigma_px) -> Planes`: each plane scaled down by 4 (by 2
  below 720 rows), three box passes (Kovesi's widths for the deviation less the spread the
  scaling adds) and up to two 3-tap passes for the variance the odd box widths cannot reach,
  then scaled back up bilinearly. Integer arithmetic (a reciprocal instead of a division, the
  scale-up horizontal on the small rows then vertical in `u16`). A point spreads within 6 % of
  the Gaussian's width at 4, 12 and 20 px, 360 to 1080 rows (`tests/pixels.rs`).
- `composite` (spec §9.5): `Compositor::composite(&frame, &background, &mask) -> VideoFrame`:
  `out = bg + alpha × (frame − bg)` on Y, U, V, the alpha refined per luma pixel, chroma with
  the alpha of its even luma pixel. Rows whose mask is all 0 or all 255 are copied; inside a
  row, pixels whose four coarse texels agree skip the sample (spike §3). `alpha()` is the last
  frame's alpha plane. `composite(..)` is the same with a compositor made for the call.
- `background` (spec §3.4, §7): `BackgroundSource::frame(at, width, height) -> Option<Planes>`
  (the processor fails closed on `None`). `cover((w, h), (W, H)) -> CoverRect`: scale
  `max(W/w, H/h)`, centred, cropped. `Still::decode(&bytes)`: JPEG, PNG, GIF (first frame) or
  WebP, sniffed from the bytes; the size is read from the header first and an edge over
  `MAX_EDGE` (8192) or more than `MAX_PIXELS` (32,000,000) is `BackgroundError::TooLarge`
  before any pixel is decoded; else `Unsupported` or `Undecodable`. A `Still` converts to
  I420 once per frame size (cover fit, triangle filter, `flaxative_video::convert`).
  `Animated::open(Arc<[u8]>)` (spec §3.5, §7, §10): a GIF or an animated WebP
  (`webp_is_animated(&bytes)`: the `VP8X` animation flag or an `ANMF` chunk; a WebP that is not
  animated is `Unsupported`, a still). One scan of the file's structure, no pixel decoded,
  reads the canvas (checked as a still's header) and each frame's delay, clamped to
  `DELAY_MIN`–`DELAY_MAX` (20 ms – 10 s); frames beyond `MAX_FRAMES` (300), `MAX_TOTAL_PIXELS`
  (32,000,000 canvas pixels over the kept frames) or `MAX_DURATION` (60 s) are cut off and the
  animation loops over what is kept. `frame(at, ..)` shows the frame whose span holds `at`
  modulo the loop. Playback decodes forward on a thread of the source's own
  (`flaxative-camera-bg`, because `image`'s frame iterators are not `Send`), which reopens the
  file at the loop and hands each frame over a channel without a buffer: the frame shown and
  the next one are the only decoded frames alive (the decoders' own canvas aside), never the
  whole animation; the thread ends with the source. Frames that stop decoding shorten the
  loop to those before them.
- `model` and `segment` (spec §3.2, §6): `MODEL`, the bundled MediaPipe selfie model
  (Apache-2.0, 462,352 bytes, `MODEL_SHA256`), copied byte for byte from the original and
  compiled in (`assets/`, with its `NOTICE.txt`); nothing is downloaded. `Segmenter` is the
  seam (`segment(&input, &mut alphas)`, 3 × 256² floats in, 256² out, else
  `SegmentError::Shape`). `OrtSegmenter::load(library)` loads ONNX Runtime through
  `flaxative_onnx::init_runtime`, builds the session from memory (`commit_from_memory`, no
  file) with `flaxative_onnx::session_builder()`, checks the `pixel_values` and `alphas`
  tensors and runs once on zeros; a missing library is `SegmentError::Runtime`, never a
  panic. The output's shape (`[1, 1, 256, 256]`) is checked before it is read. `Debug` is
  `OrtSegmenter`.
- `processor` (spec §5.5, §8.1, §10): `Processor::new(Box<dyn Segmenter>)` or
  `Processor::unavailable()` (no segmenter); `configure(FxConfig { mode, strength })` with
  `Mode::{None, Blur, Custom}`; `set_background(Option<Box<dyn BackgroundSource>>)`;
  `process(&frame, now) -> Output { frame, health, timing }`. It is the only code that
  decides what a frame becomes. `None` returns the frame itself (the same planes). With an
  effect on, no output is the input: a frame that arrives without a mask is the background
  only (the first mask serves from the next frame); an inference runs at most every
  `MIN_SEGMENT_INTERVAL_MS` (50); a failed inference keeps the last mask for
  `MASK_KEPT_AFTER_FAILURE_FRAMES` (15) frames, then the whole frame is blurred at
  `UNAVAILABLE_BLUR_PX` (20) with `Health::Unavailable` until the next `configure` with an
  effect (one retry per choice, no timer). No segmenter, a custom source that gives nothing
  (not latched) or a frame of the wrong size, and a frame that cannot be read (black at its
  size) are `Unavailable` too; frames of another format are converted to I420 first. The
  governor: when the median of the last 30 frames' own time is above 60 % of the median
  frame interval (from `now`), the mask interval doubles (50 → 100 → 200 ms, then 30 new
  frames before the next judgement); under 30 % for 300 frames in a row, it halves.
  `Timing { total_ms, segmented, mask_interval_ms }` is for the log; `with_clock` replaces
  the monotonic clock that measures `total_ms` (tests). `Debug` shows the configuration
  and the state, no pixel. Tests: `tests/processor.rs` (a fake
  segmenter and a fake clock; the proptest `no_output_equals_its_input_while_an_effect_is_on`).
- `Planes`: tightly packed I420 planes in `Arc`s with their size; `to_frame(timestamp)`
  shares them, `from_frame` copies a strided frame (and shares a tight one).

`Blur` and `Compositor` keep their scratch between frames: after the first frame of a size,
nothing is allocated except the output planes while the previous output is still held (they
are reused when it was dropped).

## How to use it

```text
let mut segmenter = OrtSegmenter::load(Some(&flaxative_onnx::library_path()))?;
let mut input = vec![0.0; MODEL_INPUT_LEN];
model_input(&frame, &mut input)?;
segmenter.segment(&input, &mut alphas)?;
mask_state.shape(&alphas, &mut mask)?;            // at most every 50 ms
let background = blur.apply(&frame, blur_pixels(strength))?;   // or a source's frame
let out = compositor.composite(&frame, &background, &mask)?;
```

Or, with the cadence, the governor and the fail-closed rule:

```text
let mut processor = Processor::new(Box::new(segmenter));   // or Processor::unavailable()
processor.configure(FxConfig { mode: Mode::Blur, strength: 50 });
let Output { frame, health, timing } = processor.process(&camera_frame, now);
```

Tests: `tests/mask.rs` (`mask_matches_the_original` against `fixtures/camera_fx/mask/*.json`,
written by the original's code under node, `tools/camera-fx`; reset; never panics, NaN and
infinities included); `tests/pixels.rs` (the model's input, strides and odd sizes; blur width,
flatness, borders; composite at mask 0 and 1 on all planes from 1 × 1 to 641 × 361, the band,
refinement at a luma edge, the compositor against `refined_alpha`, copied rows, mismatches,
proptest); `tests/backgrounds.rs` (cover fit, conversion once per size, refusals, `Debug`; animations:
the frame at a time, clamped delays, the loop, the limits, a GIF of 100,000 frames, at most two
decoded frames alive, truncated files, the WebP flag, an animated WebP made by hand);
`tests/model.rs` (the pinned file and its notices; with `FLUXER_ORT_DYLIB`, which `cargo xtask
ci` sets, else a skip line each: the tensors, outputs in 0..=1, two equal runs, wrong lengths,
a missing library, uniform noise is not a person, and `the_synthetic_figure_is_mostly_person`:
spec §15's figure in three colourings at three sizes, mean alpha inside > 0.6 and outside
< 0.3; it measures 0.88–1.00 and 0.005–0.175, as the spike did).

Timings (release, the spike's measure, 2026-12-07 under a load of 55 on 32 threads, so not
comparable with the spike's quiet-ish numbers): 720p model input 0.46–0.56 ms, shaping
0.37–0.40 ms, blur at 50 1.33–1.39 ms, composite 1.34–1.71 ms; the spike's probe, run
beside it under the same load, 0.55, 0.50, 1.25 and 3.19 ms. Not yet confirmed on a quiet
machine (camera backgrounds spec §18.2).

## What it depends on

`flaxative-video` (frames, conversions), `flaxative-onnx` and `ort` (the model's session),
`image` (decoding stills and animations), `thiserror`; `proptest` and `sha2` for tests. No new external dependency.
