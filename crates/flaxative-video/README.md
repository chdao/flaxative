# flaxative-video

## What it does

Video frames for the native client: the frame type every other crate exchanges, colour conversions, downscaling, a moving test pattern that carries its frame number, preview thumbnails as JPEG, and the `FrameBus` that carries the latest frame of each video to the views (Screen share spec §4, §3.6, §8). It does no I/O and knows nothing of capture APIs, LiveKit or iced.

| Module | What |
|---|---|
| `frame` | `VideoFrame { width, height, timestamp_us, data: FrameData }`. `FrameData::{I420 { y, u, v, strides }, Nv12 { y, uv, strides }, Bgra { data, stride }, Rgba { data, stride }}`: planes are `Arc<[u8]>`, so `Clone` copies no pixels; strides are bytes per row (`u32`); 4:2:0 chroma planes are `(width + 1) / 2` × `(height + 1) / 2`. Constructors `VideoFrame::{i420, nv12, bgra, rgba}` build tightly packed frames. `validate()` checks the size and that every plane is large enough. |
| `convert` | `bgra_to_i420`, `i420_to_rgba`, `nv12_to_i420`, and `to_i420` / `to_rgba` from any format. BT.601 limited range, bit-exact with libyuv's `ARGBToI420` and `I420ToABGR` (checked against the prebuilt libwebrtc). Camera formats (Camera spec §5.1, §7.4): `yuyv_to_i420(width, height, stride, &bytes, timestamp_us)` (packed 4:2:2, chroma rows averaged as libyuv's `YUY2ToI420`); `mjpeg_to_i420(&jpeg, timestamp_us)` (`zune-jpeg` to Y, Cb, Cr, subsampled to 4:2:0 and brought to limited range; 4:2:2, 4:2:0, 4:4:4 and greyscale sources; a frame without Huffman tables, as UVC cameras send them, gets the standard ones of ITU T.81 Annex K; at most 7680 × 4320; a frame that does not decode is `FrameError::Undecodable`, never a panic); `full_to_limited_range(&mut frame)` (luma 0–255 → 16–235, chroma → 16–240, on I420 and NV12, copying a shared plane first). `PREFER_UNCOMPRESSED` (`false`): what camera mode selection reads, set by the MJPEG cost measured in Camera spikes §4. |
| `scale` | `area_downscale(&frame, max_w, max_h)`: box-filter downscale that keeps the aspect ratio and gives even dimensions. YUV frames come out as I420, packed frames stay packed. A frame that fits is returned as it is. |
| `pattern` | `TestPattern::new(w, h).frame(n)`: a counter row (two sync cells and 16 bits of `n`) over eight moving colour bars, as I420. `read_counter(&frame)` reads `n` back from any format, after scaling, blurring or lossy coding. `TestPattern::camera(w, h)`: the camera look, the same counter row over a face-sized oval and a red block on the left only (not left-right symmetric); `is_mirrored(&frame)` answers `Some(false)` / `Some(true)` for it, after scaling, conversion or lossy coding, and `None` for anything else (the bars, a malformed frame, smaller than 64 × 32), so tests tell a mirrored frame from an unmirrored one and a camera from a share. |
| `examples/pattern_yuv.rs` | Writes pattern frames as raw I420 to stdout: the input of `tools/h264-fixtures/make.sh`, which encodes the H.264 streams `flaxative-voice`'s stream checks are tested with (#229). With `camera` after the frame count, the camera look. |
| `check` | Frame consistency (#589). `SolidSequence { width, height }.frame(n)` / `.bgra(n)`: frame `n` is one solid `PALETTE[n % 7]` colour; `check_sequence_frame(&frame)` gives the colour of each of ten bands (`Verdict::consistent()`, `black_top()`), so a frame mixed from two pictures is found after any lossy coding. `top_strip_black(&frame)`: the top fifth is video black while the rest is not; `FrameCheck` counts such frames and flickers for the `FLUXER_FRAME_CHECK=1` switch of capture and receive (`FrameCheck::enabled()` reads that variable, the one piece of process state this crate looks at). `RowCounter { width, height }.frame(n)` / `.bgra(n)` / `.bgra_row(n)`: every row of frame `n` carries the Gray-coded `n mod 4096` in 24 grey cells; `read_rows(&frame)` reads each row back (`RowsVerdict::whole()`, `runs()`, `black_top()`), so a frame of two pictures is found to the row, with the two pictures' numbers. For real content: `row_hashes(&frame)` and `SpliceCheck`, which flags a frame whose top rows are a later frame's (a tear from the top, judged two frames late); `StreamCheck` runs `FrameCheck` and `SpliceCheck` together for the runtime switch. |
| `jpeg` | `preview_jpeg(&frame)`: a stream preview within the original's budget (longest side ≤ 640 px, quality 70 → 55 → 40, then the size × 0.8 per attempt down to 160 px, at most 6 attempts, ≤ 1 000 000 bytes). `preview_jpeg_with(&frame, &PreviewBudget)` takes other limits. |
| `bus` | `FrameBus` and `VideoKey::{Remote { sid }, LocalCapture, Preview { stream_key }, Source { id }, Media { id }, LocalCamera, DevicePreview, CameraBackground { id }}`; `Media` carries the frames of a playing video attachment, video embed or GIFV (`flaxative-media-playback`), by the store's player id; `LocalCamera` the own camera, live or in the camera preview (remote cameras are `Remote { sid }`); `DevicePreview` the capture device selected in the share picker's Devices tab, never sent to the room; `CameraBackground { id }` a custom camera background's still thumbnail in the background gallery, published by the runtime's background store, never sent to the room (its `Debug` shows the id as a short hash). |

## How to use it

```text
// Producer (capture callback, LiveKit receive task, preview download):
bus.publish(VideoKey::Remote { sid }, frame);

// View: redraw only when the generation moved since the last draw.
if bus.generation(&key) != Some(last_drawn) {
    if let Some((generation, frame)) = bus.get(&key) { /* upload, remember generation */ }
}

// Track gone:
bus.remove(&key);
```

- **One frame per key.** A publish replaces the previous frame (which is dropped); nothing is ever queued for the UI, so a slow view only skips frames.
- **Generations** come from one counter for the whole bus and only grow: a view compares the generation it last drew with `generation(&key)` and re-uploads only when it moved. A key that is removed and published again gets a new, larger generation, never one a view still holds.
- **Readers never wait for writers.** Each key has two slots and an atomic index; a writer fills the spare slot and flips the index, so `get` holds a read lock only for an `Arc` clone and never contends with a writer unless two publishes land inside that clone. Adding or removing a key takes a map-wide write lock (rare: once per track). `tests/bus.rs` publishes at 1 kHz from one thread while another reads for 2 s, and asserts monotonic generations and that no read or write was blocked for 5 ms or more (on Linux it subtracts the thread's on-CPU and run-queue time from `/proc/thread-self/schedstat`, so preemption on a loaded machine does not count as blocking; elsewhere it tolerates three slow calls).
- **Malformed frames** (planes shorter than the size and strides need) are an error from every conversion and the JPEG encoder, and pass through `area_downscale` unchanged: a bad frame from a decoder or capture API never panics the client. The same holds for a camera's bytes: `yuyv_to_i420` checks the size and stride against the buffer, and `mjpeg_to_i420` returns `Undecodable` for anything `zune-jpeg` rejects (a proptest feeds it random bytes).
- **Camera fixtures.** `fixtures/media/camera_frame_422.jpg` and `camera_frame_420.jpg` are frame 5 of `TestPattern::camera(1920, 1080)` (never a photograph), encoded by FFmpeg's MJPEG encoder with the standard Huffman tables, so `tests/camera_formats.rs` can strip them as cameras do:

  ```text
  cargo run -q -p flaxative-video --example pattern_yuv -- 1920 1080 6 camera > camera.yuv
  for s in 422 420; do
    ffmpeg -f rawvideo -pix_fmt yuv420p -color_range tv -s 1920x1080 -i camera.yuv \
      -vf "select=eq(n\,5),scale=in_range=tv:out_range=pc,format=yuvj${s}p" \
      -frames:v 1 -c:v mjpeg -huffman default -q:v 3 camera_frame_$s.jpg
  done
  ```

  The MJPEG cost measurement (Camera spikes §4) is a test run by hand:
  `cargo test --release -p flaxative-video --test camera_formats -- --ignored --nocapture measure`.

The conversions are the reference for the video widget's shader (spec §8.2): libyuv's integer arithmetic, so CPU and GPU paths and libwebrtc's own conversions agree. Note that libyuv's limited-range round trip (RGB → I420 → RGB) is not lossless: greys come back within 2 levels, colours within 2 levels on average, but up to 3 levels of red and 5 of blue on some saturated colours. `tests/convert.rs` asserts exactly libyuv's bounds.

## What it depends on

- `image` (workspace, `jpeg` feature): the JPEG encoder of `jpeg` (and the decoder in tests).
- `zune-jpeg` 0.5 (already in the tree through `image`): the MJPEG decoder of `convert::mjpeg_to_i420`, a direct dependency so the output colour space can be YCbCr.
- `thiserror`. In tests, `proptest`.

Nothing else: no OS library, no LiveKit, no iced (Screen share plan, Global Constraints). Who depends on it: `flaxative-capture` (frames out of capture), `flaxative-voice` (frames in and out of LiveKit), `flaxative-ui` (the video widget reads the `FrameBus`), `apps/flaxative` (owns the bus and the preview uploader).
