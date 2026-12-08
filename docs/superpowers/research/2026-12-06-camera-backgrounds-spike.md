# Camera backgrounds spike: model speed and composite cost (plan Task 1)

## Verdict

**Go.** Every target of spec §10 is met at 2 intra-op threads, with room to spare, and under
load (§2). The plan proceeds as written; `MIN_SEGMENT_INTERVAL` stays 50 ms and no value of
the spec changes.

| Step (1280 × 720, 2 intra-op threads) | Target (median) | Measured (median) | Met |
|---|---|---|---|
| Model input (720p I420 → 256 × 256 RGB floats) | ≤ 0.5 ms | 0.31–0.33 ms | yes |
| Inference, 2 intra-op threads | ≤ 5 ms | 1.10–1.15 ms alone; about 2 ms inside the frame loop | yes |
| Mask shaping (256 × 256) | ≤ 0.5 ms | 0.29 ms (0.55 ms as a straight transcription, §3) | yes |
| Blur (quarter resolution, three box passes), strength 50 | ≤ 1 ms | 0.77–0.78 ms | yes |
| Composite with refinement | ≤ 2 ms | 1.61–1.66 ms | yes |
| **A frame with inference** | **≤ 8 ms, p95 ≤ 12 ms** | **5.23–5.32 ms, p95 6.35–6.62 ms** | yes |
| **A frame without** | **≤ 3 ms** | **2.49–2.52 ms** (p95 3.05–3.27 ms) | yes |
| 1920 × 1080, a frame with inference | ≤ 12 ms | 8.17–8.35 ms (p95 9.19–9.52 ms) | yes |

Ranges are over the repeated series (§2, §3). No "Stop" condition is near: inference is
about a thirteenth of the 15 ms limit, and the 720p composite is about a quarter of 6 ms.

The *(unverified)* items of spec §15 that the spike settles:

- **Speed**: measured, above. The spec's budget holds on the dev machine.
- **The model's graph on ONNX Runtime 1.32** loads and runs, with the tensors of spec §3.2
  (§1).
- **`commit_from_memory` with `load-dynamic`** in `ort` 2.0.0-rc.10 works: the session is
  built from the model's bytes, no temporary file is needed (§1). Task 4 builds
  `OrtSegmenter` from `MODEL` in memory, as planned.
- **Session memory** is small: about 11 MB for the session and 8 MB more after the first run,
  on top of 20 MB for the runtime library (§1). "A few megabytes" was about right for the
  session itself.
- **The synthetic figure is segmented as a person** (§4): Task 4 keeps
  `the_synthetic_figure_is_mostly_person`.

What stays unverified: mask quality on a real person (no portrait was used; nothing was
downloaded, §4) and the factor of four for slower machines (spec §15).

## 1. The machine, the files and the session

Measured 2026-12-07 between 00:08 and 00:16 (EST) on the Linux dev machine (AMD Ryzen 9
9950X, 16 cores / 32 threads, 60 GB RAM), release build, by the probe on branch
`cb-1-spike-code` (`spike/probe`, a standalone binary; not merged).

| File | Bytes | SHA-256 |
|---|---|---|
| `selfie_segmentation_256x256.onnx`, copied from the original's checkout at `ba98441b4` (`fluxer_app/src/features/voice/utils/camera-effects/models/`) | 462,352 | `3241ac4ad8aa35bdaf33946776db29f7c283a413aa0b0dacb9483594b4531aad` (matches spec §0 and the original's `NOTICE.txt`) |
| `libonnxruntime.so.1`, ONNX Runtime 1.32.0 as `cargo xtask ffmpeg env` fetches it (`onnxruntime-1.32.0-r2`, `FLUXER_ORT_DYLIB`) | 34,824,680 | `4213d6d8c42ac4754865849cb139d31fc39127db6a326babf90bbc81a6eb52fc` (the read aloud spike's library) |

Nothing was downloaded for the spike: the model came from the fork checkout, the library from
the project's own pinned archive.

Session: `ort` 2.0.0-rc.10 (`load-dynamic`), `ort::init_from(<library>).commit()`, then
`Session::builder()` with optimisation level 3, `with_intra_threads(n)`,
`with_inter_threads(1)`, `with_intra_op_spinning(false)`, **`commit_from_memory(&bytes)`**:
it works; the fallback to a file was never taken.

| Tensor | Name | Type | Shape |
|---|---|---|---|
| input | `pixel_values` | float32 | `[batch_size, 3, 256, 256]` (`-1` for the batch) |
| output | `alphas` | float32 | `[batch_size, 1, 256, 256]` |

These are spec §3.2's. A run on a `[1, 3, 256, 256]` input returns `[1, 1, 256, 256]`; the
probe checks the shape before reading.

| What | Two process runs |
|---|---|
| Runtime initialisation (`init_from(...).commit()`, loads the library) | 11.7, 9.9 ms |
| Session from memory (read the file, build, optimise) | 8.3, 6.5 ms |
| First run (the warm-up, on zeros) | 2.1 ms |
| RSS: process start → after the runtime → after the session → after one run | 3 → 23 → 34 → 42 MB; 2 → 23 → 34 → 41 MB |

An all-zero input gives an all-zero mask (0.0000 to 0.0000).

## 2. Inference timing (Step 2)

One warm-up, then 300 runs on one noise input (uniform 0..1), per process; three series, the
thread counts interleaved. `cpu/run` is the process's CPU time per run.

**Load.** The machine was shared with other agents' builds. The 1-minute load was 4.6–4.7
during these series (32 threads), so they are slightly above the plan's bar of 4; the pixel
and frame series of §3 ran at a 1-minute load of 7–10. **Every number in this document is
therefore under load.** The load did not fall under 4 while the spike ran (00:05–00:16: 4.3 at the
lowest, 9–10 at the end), and the spike did not wait longer for it: every target is met with
a wide margin under load, so a quiet machine can only add to the margin.

| Intra-op threads | Median | p95 | Max | CPU per run | Load (1 min) |
|---|---|---|---|---|---|
| 1 | 1.539 / 1.536 / 1.630 ms | 1.655 / 1.616 / 1.663 ms | 2.11 / 1.91 / 2.09 ms | 1.53–1.60 ms | 4.6–4.7 |
| **2** | **1.150 / 1.152 / 1.098 ms** | **1.320 / 1.458 / 1.299 ms** | 2.08 / 1.82 / 2.06 ms | 1.80–1.93 ms | 4.6–4.7 |
| 3 | 1.052 / 1.047 / 1.100 ms | 1.257 / 1.195 / 1.720 ms | 1.59 / 2.25 / 2.06 ms | 2.13–2.40 ms | 4.6–4.7 |

Inference is about four times under the 5 ms target. A third thread gains almost nothing
(about 0.1 ms) for more CPU, so it is no remedy worth having; one thread costs 0.4 ms more
and less CPU. The spec's 2 threads stay.

Inside the frame loop (§3), after the frame's planes have gone through the cache, an
inference costs about 2 ms (a frame with inference minus a frame without, less the input and
the shaping): still well under 5 ms.

## 3. The pixel prototype (Step 3)

Straight-line safe Rust for spec §9's steps on I420 (tight strides), on a test-pattern frame
(colour bars over a gradient, with noise) and a disc mask (radius 90 texels centred at
(128, 150), a ramp of 3 texels: 1,708 texels inside the refinement band, 70 % of the mask rows
mixed). 300 frames per step, single thread (the effect's thread); medians, two series each.

| Step | 640 × 360 | 1280 × 720 | 1920 × 1080 |
|---|---|---|---|
| Model input (bilinear stretch, BT.601 limited → full) | 0.31–0.32 ms | 0.31–0.32 ms | 0.32 ms |
| Mask shaping (256², spec §3.3) | 0.29–0.34 ms | 0.29 ms | 0.29 ms |
| Blur, strength 0 (4 px) | 0.42–0.43 ms (÷2, boxes 3, 3, 5) | 0.62–0.63 ms (÷4, boxes 1, 1, 3) | 1.38–1.39 ms |
| Blur, strength 50 (12 px) | 0.47–0.48 ms (÷2, boxes 11, 11, 13) | 0.77–0.78 ms (÷4, boxes 5, 5, 7) | 1.70–1.75 ms |
| Blur, strength 100 (20 px) | 0.47–0.48 ms (÷2, boxes 19, 19, 21) | 0.77–0.78 ms (÷4, boxes 9, 9, 11) | 1.72 ms |
| Composite with refinement | 0.49–0.51 ms | 1.61–1.66 ms | 3.61–3.73 ms |
| Composite at half resolution, scaled up (the "Stop" fallback) | 0.81–0.83 ms | 2.92–3.05 ms | 6.50–6.77 ms |
| A frame without inference (blur 50 + composite) | 0.98 ms | 2.37–2.46 ms | 5.18–5.58 ms |

Whole frames, three series each: the real model on every second frame (input, inference,
shaping), blur at 50 and the composite on every frame, 2 intra-op threads.

| Size | A frame with inference: median (p95, max) | A frame without: median (p95) | Load (1 min) |
|---|---|---|---|
| 640 × 360 | 3.43–3.98 ms (4.40–5.01, ≤ 5.93) | 0.98–1.03 ms (1.05–1.24) | 9.9–10.2 |
| **1280 × 720** | **5.23–5.32 ms** (6.35–6.62, ≤ 10.30) | **2.49–2.52 ms** (3.05–3.27) | 9.9–10.2 |
| **1920 × 1080** | **8.17–8.35 ms** (9.19–9.52, ≤ 13.25) | 5.56–5.57 ms (6.12–6.67) | 9.9–10.2 |

At 30 fps (33.3 ms a frame) a 720p frame takes 2.5–5.3 ms, 8–16 % of the frame interval,
far under the governor's 60 %; at 1080p 5.6–8.3 ms, 17–25 %. The governor would not move the
interval on this machine.

**Correctness of the prototype** (`cb1-probe check`): the faster mask shaping gives the same
bytes as a line-by-line transcription of spec §3.3 (five random frames in a row, 0 differing
bytes of 65,536 each); a flat plane stays flat through the blur at 641 × 361 and 1280 × 720;
a mask of all 255 returns the frame and a mask of all 0 the background, all three planes.

**What made the difference** (for Task 3; none of it changes the spec). The first
transcription missed four targets at 720p (blur 2.67 ms, composite 2.57 ms, a frame without
5.26 ms, shaping 0.55 ms). Four changes, all safe Rust and none specific to a CPU, brought
them under:

- **Blur.** A division per output pixel in the box passes cost more than the passes
  themselves: multiplying by a 16-bit reciprocal of the box width instead (`(acc × m +
  32768) >> 16`) took the 720p blur from 1.11 to 0.77 ms. The scale-up back to full size is
  done horizontally on the small rows first and vertically at full size second, in `u16`, so
  the full-size pass is two rows mixed with one weight and vectorises (2.67 → 1.11 ms before
  the reciprocal).
- **Composite.** Per row pair of the mask, each texel column is classed as all 0, all 255 or
  mixed; output pixels under an all-0 or all-255 column take 0 or 255 without the bilinear
  sample or the band test. Rows whose alphas are all 0 or all 255 copy the background or the
  frame (spec §9.5), and the chroma rows follow their luma row's class. The blend is
  `(b × (255 − a) + f × a + 128)` divided by 255 with `(t + (t >> 8)) >> 8`, all in `u16`,
  so it vectorises. 2.57 → 1.61 ms.
- **Mask shaping.** The 3 × 3 neighbourhood from per-row sums and maxima of three over a
  clamped, edge-padded copy, instead of nine clamped reads per texel. 0.55 → 0.29 ms, the
  same bytes.

**The half-resolution composite is not a remedy.** Refinement only runs inside the band
(a few percent of the pixels); the cost is in the blend of every pixel of the mixed rows,
which half resolution does not remove, and scaling the alpha up adds a pass. Measured, it is
slower than the full-resolution composite at every size (2.9–3.1 ms against 1.6 ms at 720p).
Had the composite been too slow, a narrower skip of uniform spans would have been the lever,
not half resolution.

## 4. A look at a mask (Step 4)

**No portrait.** The optional CC0 portrait was not used: nothing was to be downloaded, and
the repository holds no picture of a person. Edge quality on a real person stays Charles's
acceptance items 2–4 (spec §15).

**The synthetic figure** of Task 4 / spec §15: an ellipse head (centre (0.5 W, 0.36 H),
radii 0.11 W and 0.16 H) on a neck and a trapezoid torso (from 0.56 H to the bottom edge,
half-widths 0.14 W at the top and 0.32 W at the bottom), flat colours, over a coarse noise
texture (8 × 8 blocks of random colour, channels 0.25–0.85, plus up to 0.15 of fine noise). Run through the
probe's model input and the model; the mean `alphas` inside and outside the figure on the
256 × 256 grid:

| Colours | 640 × 360 | 256 × 256 | 360 × 480 |
|---|---|---|---|
| skin (0.87, 0.67, 0.55), blue shirt | inside 0.886, outside 0.005 | 0.959 / 0.006 | 0.990 / 0.015 |
| darker skin (0.45, 0.30, 0.22), red shirt | 0.997 / 0.008 | 0.996 / 0.005 | 0.995 / 0.017 |
| grey head (0.6), dark grey torso (0.3) | 0.879 / 0.006 | 0.988 / 0.040 | 0.978 / 0.175 |

Controls: uniform noise as the input → mean 0.000; the colour-bar test pattern → 0.001.

**The model answers "person" for the figure**, well beyond Task 4's bar (inside > 0.6,
outside < 0.3) in all nine cases. The torso comes out solid (≈ 1.0); in the landscape frame
the head is weaker (grey, about 0.5–0.8 in its middle, the stretch to 256 × 256 squashes it),
which is what brings "inside" down to 0.88. Task 4 keeps
`the_synthetic_figure_is_mostly_person`; a landscape frame with the skin-and-blue-shirt
colours is the closest to the camera's case and passes with a wide margin. The figure and its
raw mask are on `cb-1-spike-code` (`spike/probe/figure/`).

## 5. What this means for the plan

- Task 4: `OrtSegmenter::load` builds the session with `commit_from_memory` (no cache file).
  `the_synthetic_figure_is_mostly_person` stays.
- Task 3: the targets hold for an implementation of the shape of §3; a direct transcription
  of the formulas with a division per pixel does not meet them at 720p. The blur's downscale
  (÷4 from 720 rows, ÷2 below) and the full-resolution composite stay as the spec has them.
- Task 5: `MIN_SEGMENT_INTERVAL` stays 50 ms; the governor stays (spec §10), for slower
  machines.
- The spec is not amended.
