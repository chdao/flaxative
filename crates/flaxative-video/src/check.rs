//! Frame consistency checks (#589): is every row of a frame from the same picture, and is
//! its top strip black while the rest is not?
//!
//! Two tools:
//!
//! - [`SolidSequence`] and [`check_sequence_frame`]: a test source whose frame `n` is one
//!   solid colour, [`PALETTE`]`[n % 7]`, and the check that every horizontal band of a frame
//!   shows the same palette colour. A frame mixed from two pictures (a strip of another frame,
//!   a partly written buffer, a partly decoded picture) has bands of two colours, or black
//!   ones. Solid colours survive any lossy coding and scaling, so a mismatch is never noise.
//! - [`top_strip_black`] and [`FrameCheck`]: the same question for real content, as far as it
//!   can be asked of a single frame: the top fifth is black (every sample at video black) while
//!   the rest of the frame is not. [`FrameCheck`] counts such frames and says when to log, for
//!   the `FLUXER_FRAME_CHECK=1` runtime switch of the capture and receive paths.
//! - [`black_band`] and [`BandCheck`]: a full-width band of black rows inside a frame, with
//!   picture above and below it (the black band of #589: a frame read while the compositor was
//!   still drawing it), for the same switch.

use crate::convert::{BGRA, Order, RGBA, rgb_to_y, yuv_to_rgb};
use crate::frame::{FrameData, VideoFrame, half};

/// The colours of [`SolidSequence`], as `R, G, B`: far apart, none near black or white.
/// Seven, a prime, so that a frame mixed from pictures `k` apart shows two different colours
/// for every `k` below 7 and tells `k` apart (a two-frame queue mixes `n` and `n + 2`).
pub const PALETTE: [[u8; 3]; 7] = [
    [220, 40, 40],
    [40, 200, 60],
    [40, 70, 220],
    [230, 220, 40],
    [210, 50, 200],
    [40, 210, 210],
    [240, 130, 40],
];

/// How many horizontal bands [`check_sequence_frame`] compares; the top two are the top
/// fifth.
pub const BANDS: u32 = 10;

/// Bands `[0, TOP_BANDS)` are the top fifth.
const TOP_BANDS: usize = 2;

/// Frames of one solid [`PALETTE`] colour each, frame `n` with colour `n % 7`.
#[derive(Clone, Copy, Debug)]
pub struct SolidSequence {
    pub width: u32,
    pub height: u32,
}

impl SolidSequence {
    /// The palette index of frame `n`.
    pub fn colour_of(n: u32) -> usize {
        (n % PALETTE.len() as u32) as usize
    }

    /// Frame `n` as I420 (libyuv's BT.601 limited range, as capture would produce it).
    pub fn frame(&self, n: u32) -> VideoFrame {
        let (w, h) = (self.width.max(2), self.height.max(2));
        let [r, g, b] = PALETTE[Self::colour_of(n)].map(i32::from);
        let y = rgb_to_y(r, g, b);
        let u = ((112 * b - 74 * g - 38 * r + 0x8000) >> 8) as u8;
        let v = ((112 * r - 94 * g - 18 * b + 0x8000) >> 8) as u8;
        let chroma = (half(w) * half(h)) as usize;
        VideoFrame::i420(
            w,
            h,
            i64::from(n) * 1_000_000 / 30,
            vec![y; (w * h) as usize],
            vec![u; chroma],
            vec![v; chroma],
        )
    }

    /// Frame `n` as tightly packed BGRA (what a screen capture source delivers).
    pub fn bgra(&self, n: u32) -> VideoFrame {
        let (w, h) = (self.width.max(2), self.height.max(2));
        let [r, g, b] = PALETTE[Self::colour_of(n)];
        let px = [b, g, r, 255];
        let data = px.repeat((w * h) as usize);
        VideoFrame::bgra(w, h, i64::from(n) * 1_000_000 / 30, data)
    }
}

/// What one band of a frame shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Band {
    /// A [`PALETTE`] colour, by index.
    Colour(usize),
    /// Video black.
    Black,
    /// Anything else: no palette colour is close (a band mixed from two pictures, or not
    /// this source at all).
    Other,
}

/// What [`check_sequence_frame`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verdict {
    /// Each band, top first.
    pub bands: Vec<Band>,
}

impl Verdict {
    /// Every band shows the same palette colour.
    pub fn consistent(&self) -> bool {
        match self.bands.first() {
            Some(Band::Colour(c)) => self.bands.iter().all(|b| *b == Band::Colour(*c)),
            _ => false,
        }
    }

    /// Some band of the top fifth is black while the bands below show a colour.
    pub fn black_top(&self) -> bool {
        self.bands[..TOP_BANDS.min(self.bands.len())].contains(&Band::Black)
            && self.bands[TOP_BANDS.min(self.bands.len())..]
                .iter()
                .all(|b| matches!(b, Band::Colour(_)))
    }

    /// The colour of the frame below the top fifth, when that part is one colour.
    pub fn rest(&self) -> Option<usize> {
        let rest = &self.bands[TOP_BANDS.min(self.bands.len())..];
        match rest.first() {
            Some(Band::Colour(c)) if rest.iter().all(|b| *b == Band::Colour(*c)) => Some(*c),
            _ => None,
        }
    }
}

/// The `R, G, B` of pixel (`x`, `y`) of a valid frame, whatever its format.
fn rgb_at(frame: &VideoFrame, x: u32, y: u32) -> [u8; 3] {
    let (x, y) = (x as usize, y as usize);
    let packed = |data: &[u8], stride: u32, order: Order| {
        let p = y * stride as usize + x * 4;
        order.rgb(&data[p..p + 4])
    };
    match &frame.data {
        FrameData::I420 {
            y: py,
            u,
            v,
            strides,
        } => yuv_to_rgb(
            py[y * strides[0] as usize + x],
            u[(y / 2) * strides[1] as usize + x / 2],
            v[(y / 2) * strides[2] as usize + x / 2],
        ),
        FrameData::Nv12 { y: py, uv, strides } => {
            let c = (y / 2) * strides[1] as usize + (x / 2) * 2;
            yuv_to_rgb(py[y * strides[0] as usize + x], uv[c], uv[c + 1])
        }
        FrameData::Bgra { data, stride } => packed(data, *stride, BGRA),
        FrameData::Rgba { data, stride } => packed(data, *stride, RGBA),
    }
}

/// The luma of pixel (`x`, `y`) of a valid frame.
fn luma_at(frame: &VideoFrame, x: u32, y: u32) -> u8 {
    let (x, y) = (x as usize, y as usize);
    match &frame.data {
        FrameData::I420 { y: py, strides, .. } => py[y * strides[0] as usize + x],
        FrameData::Nv12 { y: py, strides, .. } => py[y * strides[0] as usize + x],
        _ => {
            let [r, g, b] = rgb_at(frame, x as u32, y as u32).map(i32::from);
            rgb_to_y(r, g, b)
        }
    }
}

/// Classifies one band from the samples taken in it.
fn classify(samples: &[[u8; 3]]) -> Band {
    if samples.is_empty() {
        return Band::Other;
    }
    let n = samples.len() as u32;
    let mean = [0, 1, 2].map(|c| samples.iter().map(|s| u32::from(s[c])).sum::<u32>() / n);
    // A band mixed from two colours has samples far from its mean.
    let spread = samples
        .iter()
        .map(|s| {
            (0..3)
                .map(|c| u32::from(s[c]).abs_diff(mean[c]))
                .max()
                .unwrap_or(0)
        })
        .max()
        .unwrap_or(0);
    if spread > 60 {
        return Band::Other;
    }
    if mean.iter().all(|&c| c < 40) {
        return Band::Black;
    }
    let distance = |p: &[u8; 3]| -> u32 {
        (0..3)
            .map(|c| u32::from(p[c]).abs_diff(mean[c]))
            .max()
            .unwrap_or(u32::MAX)
    };
    let (best, d) = PALETTE
        .iter()
        .enumerate()
        .map(|(i, p)| (i, distance(p)))
        .min_by_key(|&(_, d)| d)
        .unwrap_or((0, u32::MAX));
    if d <= 50 {
        Band::Colour(best)
    } else {
        Band::Other
    }
}

/// Checks a frame of a [`SolidSequence`]: the colour of each of [`BANDS`] horizontal bands,
/// from a grid of samples inside the band (away from its edges, where a lossy codec may
/// blend two bands of a mixed frame). `None` for a malformed frame or one smaller than
/// 16 × 40.
pub fn check_sequence_frame(frame: &VideoFrame) -> Option<Verdict> {
    frame.validate().ok()?;
    let (w, h) = (frame.width, frame.height);
    if w < 16 || h < BANDS * 4 {
        return None;
    }
    let bands = (0..BANDS)
        .map(|band| {
            let (top, bottom) = (band * h / BANDS, (band + 1) * h / BANDS);
            let margin = (bottom - top) / 4;
            let rows = (top + margin)..(bottom - margin).max(top + margin + 1);
            let step_y = (rows.len() as u32 / 4).max(1);
            let step_x = (w / 32).max(1);
            let samples: Vec<[u8; 3]> = rows
                .step_by(step_y as usize)
                .flat_map(|y| {
                    (w / 16..w - w / 16)
                        .step_by(step_x as usize)
                        .map(move |x| (x, y))
                })
                .map(|(x, y)| rgb_at(frame, x, y))
                .collect();
            classify(&samples)
        })
        .collect();
    Some(Verdict { bands })
}

/// Luma at or below this is black (video black is 16).
const BLACK_LUMA: u8 = 24;

/// Whether the top fifth of `frame` is black while the rest is not: every sample of the top
/// fifth at video black, and at least one sample in twenty below it clearly brighter. A
/// frame that is black all over, or malformed, is not. Samples a sparse grid (about 2 000
/// pixels), so it is cheap enough for every frame.
pub fn top_strip_black(frame: &VideoFrame) -> bool {
    if frame.validate().is_err() {
        return false;
    }
    let (w, h) = (frame.width, frame.height);
    if w < 8 || h < 10 {
        return false;
    }
    let strip = h / 5;
    let step_x = (w / 40).max(1);
    let rows_top = (strip / 10).max(1);
    let top_black = (0..strip).step_by(rows_top as usize).all(|y| {
        (0..w)
            .step_by(step_x as usize)
            .all(|x| luma_at(frame, x, y) <= BLACK_LUMA)
    });
    if !top_black {
        return false;
    }
    let rows_rest = ((h - strip) / 40).max(1);
    let (mut bright, mut total) = (0u32, 0u32);
    for y in (strip..h).step_by(rows_rest as usize) {
        for x in (0..w).step_by(step_x as usize) {
            total += 1;
            if luma_at(frame, x, y) > 40 {
                bright += 1;
            }
        }
    }
    total > 0 && bright * 20 >= total
}

/// Counts frames whose top strip is black while the rest is not ([`top_strip_black`]): the
/// runtime side of #589, switched on with `FLUXER_FRAME_CHECK=1` by the callers.
#[derive(Debug, Default)]
pub struct FrameCheck {
    /// Frames observed.
    pub frames: u64,
    /// Of those, frames with a black top strip.
    pub black_top: u64,
    /// Times a black top strip appeared after a frame without one (a flicker).
    pub flickers: u64,
    previous_black: bool,
}

/// What [`FrameCheck::observe`] asks the caller to log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckReport {
    /// This frame's top strip is black and the previous frame's was not.
    BlackTopAppeared,
    /// Periodic totals (every 600 frames while any black top was seen).
    Totals,
}

impl FrameCheck {
    /// The environment switch the callers read.
    pub const ENV: &'static str = "FLUXER_FRAME_CHECK";

    /// Whether `FLUXER_FRAME_CHECK` is set to something other than `0` or empty.
    pub fn enabled() -> bool {
        std::env::var_os(Self::ENV).is_some_and(|v| !v.is_empty() && v != "0")
    }

    /// Looks at one frame; says what to log, if anything.
    pub fn observe(&mut self, frame: &VideoFrame) -> Option<CheckReport> {
        self.frames += 1;
        let black = top_strip_black(frame);
        let appeared = black && !self.previous_black;
        self.previous_black = black;
        if black {
            self.black_top += 1;
        }
        if appeared {
            self.flickers += 1;
            return Some(CheckReport::BlackTopAppeared);
        }
        (self.black_top > 0 && self.frames.is_multiple_of(600)).then_some(CheckReport::Totals)
    }
}

/// The fewest black rows [`black_band`] calls a band.
pub const MIN_BAND_ROWS: u32 = 2;

/// The first band of black rows inside `frame`: `(first row, rows)`, at least
/// [`MIN_BAND_ROWS`] rows whose every sample (48 across the width) is at video black, with a row
/// that is not black right above and right below it, and less than half the frame. A black top
/// or bottom edge is not a band ([`top_strip_black`] looks at the top). Every row is looked at
/// (about 50 samples each), cheap enough for every frame.
pub fn black_band(frame: &VideoFrame) -> Option<(u32, u32)> {
    if frame.validate().is_err() {
        return None;
    }
    let (w, h) = (frame.width, frame.height);
    if w < 8 || h < 2 * MIN_BAND_ROWS + 2 {
        return None;
    }
    let step_x = (w / 48).max(1) as usize;
    let black = |y: u32| {
        (0..w)
            .step_by(step_x)
            .all(|x| luma_at(frame, x, y) <= BLACK_LUMA)
    };
    let mut start: Option<u32> = None;
    let mut seen_picture = false;
    for y in 0..h {
        if black(y) {
            if seen_picture && start.is_none() {
                start = Some(y);
            }
        } else {
            if let Some(first) = start.take() {
                let rows = y - first;
                if rows >= MIN_BAND_ROWS && rows < h / 2 {
                    return Some((first, rows));
                }
            }
            seen_picture = true;
        }
    }
    None
}

/// Counts frames with a [`black_band`] and says when to log (#589): the runtime side, switched
/// on with `FLUXER_FRAME_CHECK=1` by the callers, next to [`FrameCheck`].
#[derive(Debug, Default)]
pub struct BandCheck {
    /// Frames observed.
    pub frames: u64,
    /// Of those, frames with a black band.
    pub banded: u64,
    previous: bool,
}

impl BandCheck {
    /// Looks at one frame: `Some((first row, rows))` when it has a black band and the frame
    /// before had none (one log line per appearance, not per frame).
    pub fn observe(&mut self, frame: &VideoFrame) -> Option<(u32, u32)> {
        self.frames += 1;
        let band = black_band(frame);
        let appeared = band.is_some() && !self.previous;
        self.previous = band.is_some();
        if band.is_some() {
            self.banded += 1;
        }
        band.filter(|_| appeared)
    }
}

/// Gray-coded bits of the counter in every row of a [`RowCounter`] frame.
pub const ROW_COUNTER_BITS: u32 = 12;
/// Cells per row: each bit, then its complement.
const ROW_CELLS: u32 = ROW_COUNTER_BITS * 2;
/// The grey levels of a [`RowCounter`] cell (`R = G = B`): neither is black, so a row that
/// was never written (zeroed memory) reads as [`RowRead::Black`].
const ROW_DARK: u8 = 60;
const ROW_LIGHT: u8 = 230;

/// Frames in which **every row** carries the frame's number (#589): the row is
/// [`ROW_CELLS`] grey cells, the Gray-coded counter `n mod 4096` (most significant bit first),
/// each bit followed by its complement. A row therefore names its frame by itself, so a frame
/// can be checked row by row ([`read_rows`]): rows of two pictures, or rows never written, are
/// found wherever they are and whatever the two pictures' distance. Gray code changes one
/// cell pair per frame, which keeps the stream cheap to encode; the cells are wide and flat,
/// so they survive lossy coding.
#[derive(Clone, Copy, Debug)]
pub struct RowCounter {
    pub width: u32,
    pub height: u32,
}

impl RowCounter {
    /// The Gray code a row of frame `n` carries.
    pub fn code_of(n: u32) -> u32 {
        let c = n % (1 << ROW_COUNTER_BITS);
        c ^ (c >> 1)
    }

    /// The counter (`n mod 4096`) of a Gray code.
    pub fn counter_of(code: u32) -> u32 {
        let mut n = code;
        let mut shift = code >> 1;
        while shift != 0 {
            n ^= shift;
            shift >>= 1;
        }
        n
    }

    /// Whether cell `cell` of a row with `code` is light.
    fn light(code: u32, cell: u32) -> bool {
        let bit = (code >> (ROW_COUNTER_BITS - 1 - cell / 2)) & 1 == 1;
        bit == cell.is_multiple_of(2)
    }

    /// The cell of column `x` in a row `width` pixels wide.
    fn cell_at(x: u32, width: u32) -> u32 {
        (u64::from(x) * u64::from(ROW_CELLS) / u64::from(width.max(1))) as u32
    }

    /// The grey level of each column of a row of frame `n`.
    fn levels(&self, n: u32) -> Vec<u8> {
        let code = Self::code_of(n);
        let w = self.width.max(2);
        (0..w)
            .map(|x| {
                if Self::light(code, Self::cell_at(x, w)) {
                    ROW_LIGHT
                } else {
                    ROW_DARK
                }
            })
            .collect()
    }

    /// One row of frame `n` as BGRA; every row of the frame is this row.
    pub fn bgra_row(&self, n: u32) -> Vec<u8> {
        self.levels(n)
            .into_iter()
            .flat_map(|g| [g, g, g, 255])
            .collect()
    }

    /// Frame `n` as tightly packed BGRA (what a screen capture source delivers).
    pub fn bgra(&self, n: u32) -> VideoFrame {
        let (w, h) = (self.width.max(2), self.height.max(2));
        let row = self.bgra_row(n);
        VideoFrame::bgra(w, h, i64::from(n) * 1_000_000 / 60, row.repeat(h as usize))
    }

    /// Frame `n` as I420 (libyuv's BT.601 limited range, as capture would produce it).
    pub fn frame(&self, n: u32) -> VideoFrame {
        let (w, h) = (self.width.max(2), self.height.max(2));
        let row: Vec<u8> = self
            .levels(n)
            .into_iter()
            .map(|g| rgb_to_y(i32::from(g), i32::from(g), i32::from(g)))
            .collect();
        let chroma = (half(w) * half(h)) as usize;
        VideoFrame::i420(
            w,
            h,
            i64::from(n) * 1_000_000 / 60,
            row.repeat(h as usize),
            vec![128; chroma],
            vec![128; chroma],
        )
    }
}

/// What one row of a [`RowCounter`] frame says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RowRead {
    /// The row carries this counter (`n mod 4096`).
    Counter(u32),
    /// Every cell is at video black: a row that was never written.
    Black,
    /// No valid code: a row blended from two pictures, or not this source.
    Other,
}

/// What [`read_rows`] found: one [`RowRead`] per row, top first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowsVerdict {
    pub rows: Vec<RowRead>,
}

impl RowsVerdict {
    /// The counter every row carries, when they all carry the same one.
    pub fn whole(&self) -> Option<u32> {
        match self.rows.first() {
            Some(&RowRead::Counter(c)) if self.rows.iter().all(|r| *r == RowRead::Counter(c)) => {
                Some(c)
            }
            _ => None,
        }
    }

    /// The rows as runs `(first row, rows, what)`, top first.
    pub fn runs(&self) -> Vec<(usize, usize, RowRead)> {
        let mut runs: Vec<(usize, usize, RowRead)> = Vec::new();
        for (i, row) in self.rows.iter().enumerate() {
            match runs.last_mut() {
                Some((_, len, what)) if what == row => *len += 1,
                _ => runs.push((i, 1, *row)),
            }
        }
        runs
    }

    /// The counter of the bottom row, if it has one: the picture most of a frame torn from
    /// the top comes from.
    pub fn bottom(&self) -> Option<u32> {
        match self.rows.last() {
            Some(&RowRead::Counter(c)) => Some(c),
            _ => None,
        }
    }

    /// Whether the top rows are black while the bottom row carries a counter.
    pub fn black_top(&self) -> bool {
        self.rows.first() == Some(&RowRead::Black) && self.bottom().is_some()
    }

    /// A short description of the runs, for logs: `0..216=1234 216..1080=1232`.
    pub fn describe(&self) -> String {
        self.runs()
            .iter()
            .map(|(start, len, what)| {
                let what = match what {
                    RowRead::Counter(c) => c.to_string(),
                    RowRead::Black => "black".to_owned(),
                    RowRead::Other => "?".to_owned(),
                };
                format!("{start}..{}={what}", start + len)
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Reads every row of a [`RowCounter`] frame in any format: two samples per cell, away from
/// the cell's edges. `None` for a malformed frame or one narrower than 4 px per cell.
pub fn read_rows(frame: &VideoFrame) -> Option<RowsVerdict> {
    frame.validate().ok()?;
    let w = frame.width;
    if w < ROW_CELLS * 4 {
        return None;
    }
    // The levels' luma: dark 68, light 213; black is 16.
    let (dark_max, light_min, black_max) = (120u8, 160u8, 40u8);
    let columns: Vec<[u32; 2]> = (0..ROW_CELLS)
        .map(|cell| {
            let (start, end) = (
                (u64::from(cell) * u64::from(w) / u64::from(ROW_CELLS)) as u32,
                (u64::from(cell + 1) * u64::from(w) / u64::from(ROW_CELLS)) as u32,
            );
            let quarter = (end - start) / 4;
            [start + quarter, end - 1 - quarter]
        })
        .collect();
    let rows = (0..frame.height)
        .map(|y| {
            let mut code = 0u32;
            let (mut valid, mut black) = (true, true);
            for (cell, xs) in columns.iter().enumerate() {
                let l = xs.map(|x| luma_at(frame, x, y));
                black &= l.iter().all(|&v| v <= black_max);
                let light = l.iter().all(|&v| v >= light_min);
                let dark = l.iter().all(|&v| v <= dark_max);
                if !(light || dark) {
                    valid = false;
                }
                if cell % 2 == 0 {
                    code = (code << 1) | u32::from(light);
                } else if light == ((code & 1) == 1) {
                    // The complement cell must differ from its bit.
                    valid = false;
                }
            }
            if black {
                RowRead::Black
            } else if valid {
                RowRead::Counter(RowCounter::counter_of(code))
            } else {
                RowRead::Other
            }
        })
        .collect();
    Some(RowsVerdict { rows })
}

/// One hash per row of a frame's luma (I420, NV12) or pixels (BGRA, RGBA), for
/// [`SpliceCheck`]. `None` for a malformed frame.
pub fn row_hashes(frame: &VideoFrame) -> Option<Vec<u64>> {
    frame.validate().ok()?;
    let (plane, stride, bytes) = match &frame.data {
        FrameData::I420 { y, strides, .. } => {
            (y.as_ref(), strides[0] as usize, frame.width as usize)
        }
        FrameData::Nv12 { y, strides, .. } => {
            (y.as_ref(), strides[0] as usize, frame.width as usize)
        }
        FrameData::Bgra { data, stride } | FrameData::Rgba { data, stride } => {
            (data.as_ref(), *stride as usize, frame.width as usize * 4)
        }
    };
    Some(
        (0..frame.height as usize)
            .map(|row| {
                let line = &plane[row * stride..row * stride + bytes];
                // FNV-1a over 8-byte words: cheap, and two rows that differ anywhere differ
                // here with overwhelming likelihood.
                let mut h: u64 = 0xcbf2_9ce4_8422_2325;
                let (words, rest) = line.as_chunks::<8>();
                for w in words {
                    h ^= u64::from_le_bytes(*w);
                    h = h.wrapping_mul(0x0000_0100_0000_01b3);
                }
                for &b in rest {
                    h ^= u64::from(b);
                    h = h.wrapping_mul(0x0000_0100_0000_01b3);
                }
                h
            })
            .collect(),
    )
}

/// A frame of a real stream that looks torn (#589): its top rows are those of a **later**
/// frame and the rows below are not, the way a frame read while the next picture is written
/// into it from the top comes out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Splice {
    /// The first row below the later picture's rows.
    pub row: usize,
    /// Rows above it, all of them a later frame's and not the frame before's (`row` itself).
    pub later_rows: usize,
    /// Rows from `row` down that changed and match no later frame.
    pub rest_rows: usize,
}

/// Finds frames whose top comes from a later frame ([`Splice`]) in a sequence of real
/// frames, by comparing row hashes ([`row_hashes`]) of each frame `m` with the frame before
/// it (`b`) and the two after it (`l1`, `l2`); so it answers two frames late. A row of `m`
/// is *later* when it equals `l1` or `l2` but not `b`, and *static* when all four agree. A
/// frame is a splice when its first [`SpliceCheck::MIN_ROWS`] rows or more are all later
/// (a tear replaces a whole band from row 0), no row below them is, and at least as many rows
/// below changed. An update near the top that leaves the first rows alone, or a repeated
/// frame, is not one; content whose top rows, across the whole width, change one frame
/// before the rest still looks like one, so it is a strong hint, not a proof. It sees tears
/// only where the content moves.
#[derive(Debug, Default)]
pub struct SpliceCheck {
    history: std::collections::VecDeque<Vec<u64>>,
    /// Frames judged (each one two frames after it was observed).
    pub judged: u64,
    /// Of those, splices.
    pub splices: u64,
}

impl SpliceCheck {
    /// Later rows at the top and changed rows below them a splice needs at least.
    pub const MIN_ROWS: usize = 4;

    /// Takes the next frame; returns the splice found in the frame two before it, if any.
    /// A size change starts over.
    pub fn observe(&mut self, frame: &VideoFrame) -> Option<Splice> {
        let hashes = row_hashes(frame)?;
        if self.history.back().is_some_and(|h| h.len() != hashes.len()) {
            self.history.clear();
        }
        self.history.push_back(hashes);
        if self.history.len() > 4 {
            self.history.pop_front();
        }
        let (Some(b), Some(m), Some(l1), Some(l2)) = (
            self.history.front(),
            self.history.get(1),
            self.history.get(2),
            self.history.get(3),
        ) else {
            return None;
        };
        self.judged += 1;
        let splice = Self::judge(b, m, l1, l2);
        if splice.is_some() {
            self.splices += 1;
        }
        splice
    }

    fn judge(b: &[u64], m: &[u64], l1: &[u64], l2: &[u64]) -> Option<Splice> {
        let is_static = |r: usize| m[r] == b[r] && m[r] == l1[r] && m[r] == l2[r];
        let is_later = |r: usize| m[r] != b[r] && (m[r] == l1[r] || m[r] == l2[r]);
        let row = (0..m.len()).take_while(|&r| is_later(r)).count();
        if row < Self::MIN_ROWS {
            return None;
        }
        let mut rest = 0;
        for r in row..m.len() {
            if is_later(r) {
                return None;
            }
            if !is_static(r) {
                rest += 1;
            }
        }
        (rest >= Self::MIN_ROWS).then_some(Splice {
            row,
            later_rows: row,
            rest_rows: rest,
        })
    }
}

/// The runtime checks of `FLUXER_FRAME_CHECK` on one stream of frames (#589): a black top
/// strip ([`FrameCheck`]), a top from a later frame ([`SpliceCheck`]) and a black band inside
/// the frame ([`BandCheck`]), with totals every
/// [`StreamCheck::TOTALS_EVERY`] frames.
#[derive(Debug, Default)]
pub struct StreamCheck {
    pub black: FrameCheck,
    pub splice: SpliceCheck,
    pub band: BandCheck,
}

/// What [`StreamCheck::observe`] asks the caller to log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamReport {
    /// This frame's top strip is black and the previous frame's was not.
    BlackTopAppeared,
    /// The frame two before this one has the top of a later frame.
    Splice(Splice),
    /// This frame has a band of black rows inside it and the previous frame had none.
    BlackBand { row: u32, rows: u32 },
    /// Periodic totals.
    Totals,
}

impl StreamCheck {
    /// Frames between two totals.
    pub const TOTALS_EVERY: u64 = 600;

    /// Looks at one frame; says what to log, if anything.
    pub fn observe(&mut self, frame: &VideoFrame) -> Vec<StreamReport> {
        let mut reports = Vec::new();
        if self.black.observe(frame) == Some(CheckReport::BlackTopAppeared) {
            reports.push(StreamReport::BlackTopAppeared);
        }
        if let Some(splice) = self.splice.observe(frame) {
            reports.push(StreamReport::Splice(splice));
        }
        if let Some((row, rows)) = self.band.observe(frame) {
            reports.push(StreamReport::BlackBand { row, rows });
        }
        if self.black.frames.is_multiple_of(Self::TOTALS_EVERY) {
            reports.push(StreamReport::Totals);
        }
        reports
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert;
    use crate::scale;

    /// Frame `a` with its top `rows` rows replaced by those of frame `b` (I420).
    fn spliced(a: &VideoFrame, b: &VideoFrame, rows: u32) -> VideoFrame {
        let (
            FrameData::I420 {
                y: ay,
                u: au,
                v: av,
                ..
            },
            FrameData::I420 {
                y: by,
                u: bu,
                v: bv,
                ..
            },
        ) = (&a.data, &b.data)
        else {
            unreachable!()
        };
        let (w, cw) = (a.width as usize, half(a.width) as usize);
        let (r, cr) = (rows as usize, half(rows) as usize);
        let mix = |top: &[u8], rest: &[u8], cut: usize| [&top[..cut], &rest[cut..]].concat();
        VideoFrame::i420(
            a.width,
            a.height,
            0,
            mix(by, ay, r * w),
            mix(bu, au, cr * cw),
            mix(bv, av, cr * cw),
        )
    }

    #[test]
    fn every_frame_of_the_sequence_is_consistent_in_every_format() {
        let seq = SolidSequence {
            width: 320,
            height: 180,
        };
        for n in 0..12 {
            for frame in [
                seq.frame(n),
                seq.bgra(n),
                convert::to_rgba(&seq.frame(n)).unwrap(),
                scale::area_downscale(&seq.frame(n), 100, 60),
            ] {
                let verdict = check_sequence_frame(&frame).unwrap();
                assert!(verdict.consistent(), "{n}: {verdict:?}");
                assert_eq!(verdict.rest(), Some(SolidSequence::colour_of(n)));
                assert!(!verdict.black_top());
                assert!(!top_strip_black(&frame));
            }
        }
    }

    #[test]
    fn every_row_of_a_row_counter_frame_names_its_frame() {
        let seq = RowCounter {
            width: 320,
            height: 90,
        };
        for n in [0, 1, 2, 3, 4094, 4095, 4096, 12_345] {
            for frame in [
                seq.frame(n),
                seq.bgra(n),
                convert::to_rgba(&seq.frame(n)).unwrap(),
            ] {
                let verdict = read_rows(&frame).unwrap();
                assert_eq!(
                    verdict.whole(),
                    Some(n % 4096),
                    "{n}: {}",
                    verdict.describe()
                );
                assert!(!verdict.black_top());
            }
        }
        for code in 0..4096 {
            assert_eq!(RowCounter::code_of(RowCounter::counter_of(code)), code);
        }
    }

    #[test]
    fn a_row_counter_frame_torn_or_half_written_is_found_to_the_row() {
        let seq = RowCounter {
            width: 320,
            height: 90,
        };
        // Rows 0..36 of frame 7 over frame 5: the 2-frame queue's signature.
        let torn = spliced(&seq.frame(5), &seq.frame(7), 36);
        let verdict = read_rows(&torn).unwrap();
        assert_eq!(verdict.whole(), None);
        assert_eq!(
            verdict.runs(),
            vec![(0, 36, RowRead::Counter(7)), (36, 54, RowRead::Counter(5))]
        );
        assert_eq!(verdict.describe(), "0..36=7 36..90=5");
        let black = VideoFrame::i420(
            320,
            90,
            0,
            vec![16; 320 * 90],
            vec![128; 160 * 45],
            vec![128; 160 * 45],
        );
        let verdict = read_rows(&spliced(&seq.frame(9), &black, 20)).unwrap();
        assert!(verdict.black_top(), "{}", verdict.describe());
        assert_eq!(verdict.bottom(), Some(9));
    }

    #[test]
    fn a_frame_whose_top_is_a_later_frame_is_a_splice() {
        let seq = RowCounter {
            width: 320,
            height: 90,
        };
        // Pulls of pictures 0, 1, then 2 read while 4 was written into its top, then 3, 4.
        let torn = spliced(&seq.frame(2), &seq.frame(4), 30);
        let mut check = SpliceCheck::default();
        let found: Vec<Option<Splice>> =
            [seq.frame(0), seq.frame(1), torn, seq.frame(3), seq.frame(4)]
                .iter()
                .map(|f| check.observe(f))
                .collect();
        // Judged two frames late: frame 1 (whole) when 3 comes, the torn one when 4 comes.
        assert_eq!(found[..4], [None, None, None, None]);
        assert_eq!(
            found[4],
            Some(Splice {
                row: 30,
                later_rows: 30,
                rest_rows: 60,
            })
        );
        assert_eq!((check.judged, check.splices), (2, 1));
    }

    #[test]
    fn whole_moving_or_static_frames_are_no_splice() {
        let seq = RowCounter {
            width: 320,
            height: 90,
        };
        let mut check = SpliceCheck::default();
        for n in 0..12 {
            assert_eq!(check.observe(&seq.frame(n)), None, "moving {n}");
        }
        let mut check = SpliceCheck::default();
        for _ in 0..6 {
            assert_eq!(check.observe(&seq.frame(7)), None, "static");
        }
        // A frame repeated (no new picture this tick) is not a splice either.
        let mut check = SpliceCheck::default();
        for n in [0, 1, 1, 2, 3, 3, 4] {
            assert_eq!(check.observe(&seq.frame(n)), None, "repeat {n}");
        }
    }

    #[test]
    fn a_small_update_near_the_top_over_moving_content_is_no_splice() {
        // Rows 2..10 change once (a clock) and stay; rows 0..2 never change; rows 10.. move
        // every frame (a video).
        let seq = RowCounter {
            width: 320,
            height: 90,
        };
        let frame = |n: u32, clock: u32| {
            spliced(
                &spliced(&seq.frame(n), &seq.frame(1000 + clock), 10),
                &seq.frame(2000),
                2,
            )
        };
        let mut check = SpliceCheck::default();
        for (n, clock) in [(0, 0), (1, 0), (2, 1), (3, 1), (4, 1), (5, 1)] {
            assert_eq!(check.observe(&frame(n, clock)), None, "{n}");
        }
    }

    #[test]
    fn stream_check_reports_black_tops_splices_and_totals() {
        let seq = RowCounter {
            width: 320,
            height: 90,
        };
        let mut check = StreamCheck::default();
        let torn = spliced(&seq.frame(2), &seq.frame(4), 30);
        let mut reports = Vec::new();
        for frame in [seq.frame(0), seq.frame(1), torn, seq.frame(3), seq.frame(4)] {
            reports.extend(check.observe(&frame));
        }
        assert_eq!(reports.len(), 1, "{reports:?}");
        assert!(matches!(
            reports[0],
            StreamReport::Splice(Splice { row: 30, .. })
        ));
        for n in 5..StreamCheck::TOTALS_EVERY as u32 {
            reports = check.observe(&seq.frame(n));
        }
        assert_eq!(reports, [StreamReport::Totals]);
        assert_eq!((check.splice.splices, check.black.black_top), (1, 0));
    }

    #[test]
    fn a_strip_of_another_frame_or_black_is_found() {
        let seq = SolidSequence {
            width: 320,
            height: 180,
        };
        let torn = spliced(&seq.frame(1), &seq.frame(0), 36);
        let verdict = check_sequence_frame(&torn).unwrap();
        assert!(!verdict.consistent(), "{verdict:?}");
        assert!(!verdict.black_top());
        let black = VideoFrame::i420(
            320,
            180,
            0,
            vec![16; 320 * 180],
            vec![128; 160 * 90],
            vec![128; 160 * 90],
        );
        let black_top = spliced(&seq.frame(2), &black, 36);
        let verdict = check_sequence_frame(&black_top).unwrap();
        assert!(!verdict.consistent());
        assert!(verdict.black_top(), "{verdict:?}");
        assert!(top_strip_black(&black_top));
        assert!(!top_strip_black(&black), "all black is not a black top");
    }

    #[test]
    fn frame_check_counts_flickers() {
        let seq = SolidSequence {
            width: 64,
            height: 60,
        };
        let black = VideoFrame::i420(
            64,
            60,
            0,
            vec![16; 64 * 60],
            vec![128; 32 * 30],
            vec![128; 32 * 30],
        );
        let bad = spliced(&seq.frame(0), &black, 12);
        let mut check = FrameCheck::default();
        let reports: Vec<_> = [
            seq.frame(0),
            bad.clone(),
            bad,
            seq.frame(1),
            spliced(&seq.frame(2), &black, 12),
        ]
        .iter()
        .map(|f| check.observe(f))
        .collect();
        assert_eq!(
            reports,
            [
                None,
                Some(CheckReport::BlackTopAppeared),
                None,
                None,
                Some(CheckReport::BlackTopAppeared)
            ]
        );
        assert_eq!((check.frames, check.black_top, check.flickers), (5, 3, 2));
    }

    /// `frame` with rows `[from, to)` set to video black (I420).
    fn blacked(frame: &VideoFrame, from: usize, to: usize) -> VideoFrame {
        let FrameData::I420 { y, u, v, .. } = &frame.data else {
            unreachable!()
        };
        let (w, cw) = (frame.width as usize, half(frame.width) as usize);
        let (mut y, mut u, mut v) = (y.to_vec(), u.to_vec(), v.to_vec());
        y[from * w..to * w].fill(16);
        u[from / 2 * cw..to / 2 * cw].fill(128);
        v[from / 2 * cw..to / 2 * cw].fill(128);
        VideoFrame::i420(frame.width, frame.height, 0, y, u, v)
    }

    #[test]
    fn a_black_band_inside_a_frame_is_found() {
        // #589: picture above and below, a band of black rows near the top (rows 52-77 of a
        // 3440x1440 frame fitted to 1920x802, about 1.8 % of the height).
        let seq = RowCounter {
            width: 480,
            height: 200,
        };
        let banded = blacked(&seq.frame(7), 8, 12);
        assert_eq!(black_band(&banded), Some((8, 4)));
        assert_eq!(black_band(&seq.frame(7)), None);
        // A black top or bottom edge, or a whole black frame, is not a band.
        assert_eq!(black_band(&blacked(&seq.frame(7), 0, 40)), None);
        assert_eq!(black_band(&blacked(&seq.frame(7), 160, 200)), None);
        assert_eq!(black_band(&blacked(&seq.frame(7), 0, 200)), None);
        // One black row is noise, not a band.
        assert_eq!(black_band(&blacked(&seq.frame(7), 50, 51)), None);
        // The same in RGBA.
        let rgba = convert::to_rgba(&banded).unwrap();
        assert_eq!(black_band(&rgba), Some((8, 4)));
    }

    #[test]
    fn stream_check_reports_a_black_band_when_it_appears() {
        let seq = RowCounter {
            width: 480,
            height: 200,
        };
        let mut check = StreamCheck::default();
        let mut reports = Vec::new();
        for n in 0..5 {
            let frame = seq.frame(n);
            let frame = if (1..3).contains(&n) {
                blacked(&frame, 20, 30)
            } else {
                frame
            };
            reports.extend(check.observe(&frame));
        }
        assert_eq!(reports, [StreamReport::BlackBand { row: 20, rows: 10 }]);
        assert_eq!((check.band.frames, check.band.banded), (5, 2));
    }
}
