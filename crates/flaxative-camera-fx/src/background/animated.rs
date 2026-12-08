//! An animated background: a GIF or an animated WebP, played by time (spec §3.5, §7, §10).
//!
//! `open` scans the file's structure once without decoding a pixel: the canvas, and each
//! frame's delay, clamped to [`DELAY_MIN`]–[`DELAY_MAX`]. The limits cut the animation short
//! rather than refuse it (spec §7: "a file beyond them plays its first frames up to the
//! limit"): at most [`MAX_FRAMES`] frames, [`MAX_TOTAL_PIXELS`] canvas pixels over all kept
//! frames and [`MAX_DURATION`]. The frame shown at `at` is the one whose time span holds
//! `at` modulo the kept frames' total, as the original's `…CustomFrameSource.ts:180-200`.
//!
//! Playback decodes forward. `image`'s frame iterators are not `Send`, so a small thread of
//! the background's own (`flaxative-camera-bg`) owns the decoder: it decodes the frames in
//! order, reopening the file at the end of what is kept, and hands each one over a channel
//! with no buffer. The source holds the frame it shows; the thread holds at most the next
//! one, blocked until it is wanted: two decoded frames at most, never the whole animation.
//! The thread ends when the source is dropped (its next hand-over fails).

use std::io::Cursor;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::Duration;

use image::codecs::gif::GifDecoder;
use image::codecs::webp::WebPDecoder;
use image::{AnimationDecoder, Frames, ImageDecoder, ImageResult, Limits, RgbaImage};

use super::{BackgroundError, BackgroundSource, MAX_EDGE, MAX_PIXELS, covered, frame_size_ok};
use crate::Planes;

/// The most frames kept (the original's `MAX_ANIMATED_IMAGE_FRAMES`,
/// effects `WebCameraEffectCustomFrameSource.ts:12`).
pub const MAX_FRAMES: usize = 300;

/// The most canvas pixels over all the kept frames (`MAX_ANIMATED_IMAGE_AGGREGATE_PIXELS`,
/// `WebCameraEffectCustomFrameSource.ts:13`; a frame counts its whole canvas, `:497-504`).
pub const MAX_TOTAL_PIXELS: u64 = 32_000_000;

/// The longest the kept frames last (`MAX_ANIMATED_IMAGE_DURATION_MICROSECONDS`,
/// `WebCameraEffectCustomFrameSource.ts:14`).
pub const MAX_DURATION: Duration = Duration::from_secs(60);

/// The shortest a frame is shown (`MIN_ANIMATED_FRAME_DURATION_MICROSECONDS`,
/// `WebCameraEffectCustomFrameSource.ts:15`): a delay of 0 is 20 ms.
pub const DELAY_MIN: Duration = Duration::from_millis(20);

/// The longest a frame is shown (`MAX_ANIMATED_FRAME_DURATION_MICROSECONDS`,
/// `WebCameraEffectCustomFrameSource.ts:16`). The original refuses a longer delay; here it is
/// clamped (plan Task 12).
pub const DELAY_MAX: Duration = Duration::from_secs(10);

/// Whether a WebP's chunks (as far as `bytes` go) say it is animated: the `VP8X` header's
/// animation flag, or an `ANMF` frame (spec §3.5). `false` for anything that is not a WebP.
pub fn webp_is_animated(bytes: &[u8]) -> bool {
    const ANIMATION_FLAG: u8 = 0x02;
    if bytes.get(0..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WEBP") {
        return false;
    }
    let mut animated = false;
    walk_webp(bytes, |fourcc, payload| {
        match fourcc {
            b"VP8X" if payload.first().is_some_and(|f| f & ANIMATION_FLAG != 0) => {
                animated = true;
            }
            b"ANMF" => animated = true,
            _ => {}
        }
        !animated
    });
    animated
}

/// Calls `chunk(fourcc, payload)` for each chunk of a WebP after its `RIFF…WEBP` header, the
/// last one cut to what `bytes` hold, until `chunk` says stop. A size that runs past the end of
/// the numbers ends the walk.
fn walk_webp(bytes: &[u8], mut chunk: impl FnMut(&[u8], &[u8]) -> bool) {
    let mut at = 12usize;
    while let Some(header) = bytes.get(at..at.saturating_add(8)) {
        let (fourcc, size) = header.split_at(4);
        let size = size
            .try_into()
            .map(u32::from_le_bytes)
            .map_or(usize::MAX, |size| size as usize);
        let start = at.saturating_add(8);
        let end = start.saturating_add(size).min(bytes.len());
        if !chunk(fourcc, bytes.get(start..end).unwrap_or_default()) {
            return;
        }
        // Chunks are padded to an even size.
        let Some(next) = start
            .checked_add(size)
            .and_then(|at| at.checked_add(size % 2))
        else {
            return;
        };
        at = next;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    Gif,
    WebP,
}

/// What `open` learns from the file's structure.
struct Timeline {
    format: Format,
    size: (u32, u32),
    /// The end of each kept frame, from the start of the animation.
    ends: Vec<Duration>,
}

/// Keeps frames while they fit in the limits.
struct Keeper {
    max_frames: usize,
    ends: Vec<Duration>,
}

impl Keeper {
    /// For a canvas already checked to be at most [`MAX_PIXELS`] (not zero).
    fn new(size: (u32, u32)) -> Self {
        let pixels = (u64::from(size.0) * u64::from(size.1)).max(1);
        let by_pixels = usize::try_from(MAX_TOTAL_PIXELS / pixels).unwrap_or(MAX_FRAMES);
        Keeper {
            max_frames: MAX_FRAMES.min(by_pixels).max(1),
            ends: Vec::new(),
        }
    }

    /// Adds a frame shown for `delay`; `false` when no more frames are kept.
    fn push(&mut self, delay: Duration) -> bool {
        if self.ends.len() >= self.max_frames {
            return false;
        }
        let delay = delay.clamp(DELAY_MIN, DELAY_MAX);
        let end = self.ends.last().copied().unwrap_or_default() + delay;
        if end > MAX_DURATION {
            return false;
        }
        self.ends.push(end);
        self.ends.len() < self.max_frames
    }
}

/// The canvas is something to decode: not empty, within [`MAX_EDGE`] and [`MAX_PIXELS`].
fn check_canvas(width: u32, height: u32) -> Result<(u32, u32), BackgroundError> {
    if width == 0 || height == 0 {
        return Err(BackgroundError::Undecodable);
    }
    if width > MAX_EDGE || height > MAX_EDGE || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(BackgroundError::TooLarge { width, height });
    }
    Ok((width, height))
}

/// The bytes of a GIF colour table whose size `packed` gives.
fn colour_table(packed: u8) -> usize {
    3usize << ((packed & 0x07) + 1)
}

/// A reader over the scanned bytes that never reads past the end.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let out = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(out)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).and_then(|b| b.first().copied())
    }

    fn u16(&mut self) -> Option<u16> {
        self.take(2)
            .and_then(|b| b.try_into().ok())
            .map(u16::from_le_bytes)
    }

    /// Skips a GIF image after its separator: the descriptor, its own colour table, the LZW
    /// code size and the data; `None` when the bytes end first.
    fn image(&mut self) -> Option<()> {
        self.take(8)?;
        let packed = self.u8()?;
        if packed & 0x80 != 0 {
            self.take(colour_table(packed))?;
        }
        self.u8()?;
        self.sub_blocks()
    }

    /// Skips a chain of data sub-blocks up to its terminator; `None` when the bytes end first.
    fn sub_blocks(&mut self) -> Option<()> {
        loop {
            let n = self.u8()?;
            if n == 0 {
                return Some(());
            }
            self.take(usize::from(n))?;
        }
    }
}

/// A GIF's canvas (its logical screen) and the delays of its whole frames, as far as the
/// limits keep them. A frame cut short by the end of the file is not counted.
fn scan_gif(bytes: &[u8]) -> Result<Timeline, BackgroundError> {
    let mut r = Reader { bytes, at: 0 };
    match r.take(6) {
        Some(b"GIF87a" | b"GIF89a") => {}
        _ => return Err(BackgroundError::Unsupported),
    }
    let (Some(width), Some(height), Some(packed)) = (r.u16(), r.u16(), r.u8()) else {
        return Err(BackgroundError::Undecodable);
    };
    let size = check_canvas(u32::from(width), u32::from(height))?;
    if r.take(2).is_none() || (packed & 0x80 != 0 && r.take(colour_table(packed)).is_none()) {
        return Err(BackgroundError::Undecodable);
    }
    let mut keeper = Keeper::new(size);
    let mut delay_cs = 0u16;
    loop {
        match r.u8() {
            // A graphic control extension sets the next image's delay.
            Some(0x21) => {
                let Some(label) = r.u8() else { break };
                if label == 0xF9 {
                    let Some(block) = r.u8().and_then(|n| r.take(usize::from(n))) else {
                        break;
                    };
                    if let Some(delay) = block.get(1..3).and_then(|d| d.try_into().ok()) {
                        delay_cs = u16::from_le_bytes(delay);
                    }
                }
                if r.sub_blocks().is_none() {
                    break;
                }
            }
            // An image: its descriptor, its own colour table, its data.
            Some(0x2C) => {
                if r.image().is_none() {
                    break;
                }
                let more = keeper.push(Duration::from_millis(u64::from(delay_cs) * 10));
                delay_cs = 0;
                if !more {
                    break;
                }
            }
            // The trailer, the end of the bytes, or something that is not a GIF block.
            _ => break,
        }
    }
    if keeper.ends.is_empty() {
        return Err(BackgroundError::Undecodable);
    }
    Ok(Timeline {
        format: Format::Gif,
        size,
        ends: keeper.ends,
    })
}

fn u24(bytes: &[u8]) -> Option<u32> {
    match bytes {
        [a, b, c, ..] => Some(u32::from_le_bytes([*a, *b, *c, 0])),
        _ => None,
    }
}

/// An animated WebP's canvas (from `VP8X`) and the delays of its whole `ANMF` frames, as far
/// as the limits keep them. A WebP that is not animated is [`BackgroundError::Unsupported`]
/// (a still: [`super::Still`]).
fn scan_webp(bytes: &[u8]) -> Result<Timeline, BackgroundError> {
    if bytes.get(0..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WEBP") {
        return Err(BackgroundError::Unsupported);
    }
    if !webp_is_animated(bytes) {
        return Err(BackgroundError::Unsupported);
    }
    let mut result: Result<Option<Keeper>, BackgroundError> = Ok(None);
    let mut size = (0, 0);
    walk_webp(bytes, |fourcc, payload| {
        let keeper = match &mut result {
            Ok(keeper) => keeper,
            Err(_) => return false,
        };
        match fourcc {
            b"VP8X" => {
                let canvas = (
                    payload.get(4..7).and_then(u24),
                    payload.get(7..10).and_then(u24),
                );
                let (Some(w), Some(h)) = canvas else {
                    result = Err(BackgroundError::Undecodable);
                    return false;
                };
                match check_canvas(w + 1, h + 1) {
                    Ok(canvas) => {
                        size = canvas;
                        *keeper = Some(Keeper::new(canvas));
                    }
                    Err(error) => {
                        result = Err(error);
                        return false;
                    }
                }
                true
            }
            b"ANMF" => {
                let Some(keeper) = keeper else {
                    // A frame before the canvas.
                    result = Err(BackgroundError::Undecodable);
                    return false;
                };
                // The header is 16 bytes; a frame's data follows. A chunk cut short ends it.
                let Some(duration) = payload.get(12..15).and_then(u24) else {
                    return false;
                };
                if payload.len() <= 16 {
                    return false;
                }
                keeper.push(Duration::from_millis(u64::from(duration)))
            }
            _ => true,
        }
    });
    let ends = match result? {
        Some(keeper) if !keeper.ends.is_empty() => keeper.ends,
        _ => return Err(BackgroundError::Undecodable),
    };
    Ok(Timeline {
        format: Format::WebP,
        size,
        ends,
    })
}

/// How many decoded frames are alive, and the most there ever were.
#[derive(Default)]
struct Counter {
    alive: AtomicUsize,
    peak: AtomicUsize,
}

/// A decoded frame, counted while it is alive.
struct Held {
    rgba: RgbaImage,
    counter: Arc<Counter>,
}

impl Held {
    fn new(rgba: RgbaImage, counter: &Arc<Counter>) -> Self {
        let alive = counter.alive.fetch_add(1, Ordering::SeqCst) + 1;
        counter.peak.fetch_max(alive, Ordering::SeqCst);
        Held {
            rgba,
            counter: Arc::clone(counter),
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.counter.alive.fetch_sub(1, Ordering::SeqCst);
    }
}

/// What the decoding thread hands over.
enum Message {
    /// The frame at this index of the animation.
    Frame(usize, Held),
    /// Only this many frames decode (the rest of the file is broken): the animation is
    /// shorter, and the next frame is the first again.
    Shortened(usize),
}

fn frames_of(bytes: &Arc<[u8]>, format: Format) -> ImageResult<Frames<'static>> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_EDGE);
    limits.max_image_height = Some(MAX_EDGE);
    let cursor = Cursor::new(Arc::clone(bytes));
    Ok(match format {
        Format::Gif => {
            let mut decoder = GifDecoder::new(cursor)?;
            decoder.set_limits(limits)?;
            decoder.into_frames()
        }
        Format::WebP => {
            let mut decoder = WebPDecoder::new(cursor)?;
            decoder.set_limits(limits)?;
            decoder.into_frames()
        }
    })
}

/// The decoding thread: frames `0..count` in order, again and again, each handed over and
/// waited for; it ends when the source is gone or when not even the first frame decodes.
fn decode(
    bytes: &Arc<[u8]>,
    format: Format,
    mut count: usize,
    counter: &Arc<Counter>,
    out: &SyncSender<Message>,
) {
    loop {
        let mut index = 0;
        if let Ok(frames) = frames_of(bytes, format) {
            for frame in frames {
                if index >= count {
                    break;
                }
                let Ok(frame) = frame else { break };
                let held = Held::new(frame.into_buffer(), counter);
                if out.send(Message::Frame(index, held)).is_err() {
                    return;
                }
                index += 1;
            }
        }
        if index == 0 {
            return;
        }
        if index < count {
            count = index;
            if out.send(Message::Shortened(count)).is_err() {
                return;
            }
        }
    }
}

/// A GIF or an animated WebP as a background (spec §3.5).
pub struct Animated {
    size: (u32, u32),
    ends: Vec<Duration>,
    frames: Receiver<Message>,
    /// The frame shown last, with its index.
    current: Option<(usize, Held)>,
    /// Its planes at the last size asked for.
    cached: Option<(usize, Planes)>,
    counter: Arc<Counter>,
}

impl std::fmt::Debug for Animated {
    // Sizes and counts only: never pixels (spec §12).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Animated")
            .field("width", &self.size.0)
            .field("height", &self.size.1)
            .field("frames", &self.ends.len())
            .field("duration_ms", &self.duration().as_millis())
            .finish_non_exhaustive()
    }
}

impl Animated {
    /// Scans `bytes` (a GIF or an animated WebP) and decodes its first frame. The canvas is
    /// checked against [`MAX_EDGE`] and [`MAX_PIXELS`] from the header, before any pixel is
    /// decoded ([`BackgroundError::TooLarge`]); a file that is neither is
    /// [`BackgroundError::Unsupported`] (a WebP that is not animated is a still); a file
    /// with no whole frame, or whose first frame does not decode, is
    /// [`BackgroundError::Undecodable`].
    pub fn open(bytes: Arc<[u8]>) -> Result<Self, BackgroundError> {
        let timeline = if bytes.starts_with(b"GIF") {
            scan_gif(&bytes)?
        } else {
            scan_webp(&bytes)?
        };
        let counter = Arc::new(Counter::default());
        let (sender, frames) = sync_channel(0);
        let count = timeline.ends.len();
        let format = timeline.format;
        let thread_counter = Arc::clone(&counter);
        std::thread::Builder::new()
            .name("flaxative-camera-bg".to_owned())
            .spawn(move || decode(&bytes, format, count, &thread_counter, &sender))
            .map_err(|_| BackgroundError::Undecodable)?;
        let mut animated = Animated {
            size: timeline.size,
            ends: timeline.ends,
            frames,
            current: None,
            cached: None,
            counter,
        };
        if animated.show(Duration::ZERO).is_none() {
            return Err(BackgroundError::Undecodable);
        }
        Ok(animated)
    }

    /// The canvas in pixels.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// The frames kept (the limits cut the rest off).
    pub fn frame_count(&self) -> usize {
        self.ends.len()
    }

    /// One loop of the kept frames, their delays clamped.
    pub fn duration(&self) -> Duration {
        self.ends.last().copied().unwrap_or_default()
    }

    /// The most decoded frames that were alive at once, the decoding thread's included (for
    /// the tests of the memory bound: at most two).
    #[doc(hidden)]
    pub fn peak_frames_held(&self) -> usize {
        self.counter.peak.load(Ordering::SeqCst)
    }

    /// The index of the frame shown at `at`: `at` modulo the loop, in the frames' spans.
    fn index_at(&self, at: Duration) -> usize {
        let total = self.duration().as_nanos();
        if total == 0 {
            return 0;
        }
        let position = Duration::from_nanos(u64::try_from(at.as_nanos() % total).unwrap_or(0));
        self.ends
            .partition_point(|end| *end <= position)
            .min(self.ends.len().saturating_sub(1))
    }

    /// Makes the frame at `at` the current one, taking frames from the decoding thread until
    /// it comes (they come in order, looping). `None` when the thread has ended.
    fn show(&mut self, at: Duration) -> Option<&Held> {
        let mut wanted = self.index_at(at);
        loop {
            if self
                .current
                .as_ref()
                .is_some_and(|(index, _)| *index == wanted)
            {
                return self.current.as_ref().map(|(_, held)| held);
            }
            // Dropped before the next is taken: two decoded frames at most.
            self.current = None;
            match self.frames.recv().ok()? {
                Message::Frame(index, held) => self.current = Some((index, held)),
                Message::Shortened(count) => {
                    self.ends.truncate(count);
                    self.cached = None;
                    wanted = self.index_at(at);
                }
            }
        }
    }
}

impl BackgroundSource for Animated {
    fn frame(&mut self, at: Duration, width: u32, height: u32) -> Option<Planes> {
        if !frame_size_ok(width, height) {
            return None;
        }
        let index = self.index_at(at);
        if let Some((cached, planes)) = &self.cached
            && *cached == index
            && self
                .current
                .as_ref()
                .is_some_and(|(shown, _)| shown == cached)
            && (planes.width(), planes.height()) == (width, height)
        {
            return Some(planes.clone());
        }
        let planes = covered(&self.show(at)?.rgba, width, height)?;
        let shown = self.current.as_ref().map(|(index, _)| *index)?;
        self.cached = Some((shown, planes.clone()));
        Some(planes)
    }
}
