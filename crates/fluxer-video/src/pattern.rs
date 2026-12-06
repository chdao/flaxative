//! A moving test pattern whose frames carry their own number, for the fake capture backend,
//! the devserver and end-to-end video tests.
//!
//! Layout: the top quarter is a row of 18 cells, a white and a black sync cell followed by the
//! frame counter's 16 bits (most significant first, white = 1); the rest is eight colour bars
//! that move 8 px to the right per frame. The cells are large, so the counter survives
//! blurring, downscaling and lossy coding: [`read_counter`] reads it back from any format.
//!
//! The camera look ([`TestPattern::camera`], Camera spec §5.1) keeps the counter row and
//! draws, below it on a dark blue-grey ground, a face-sized skin-coloured oval in the middle
//! and a red block on the left only: the picture is not left-right symmetric, so
//! [`is_mirrored`] tells a mirrored frame from an unmirrored one, and a camera frame from the
//! screen share's bars (for which it answers `None`).

use crate::convert::{BGRA, Order, RGBA, rgb_to_u, rgb_to_v, rgb_to_y};
use crate::frame::{FrameData, VideoFrame, half};

/// Sync cells and counter bits in the counter row.
const SYNC_CELLS: u32 = 2;
const COUNTER_BITS: u32 = 16;
const CELLS: u32 = SYNC_CELLS + COUNTER_BITS;
/// How far the bars move per frame, in pixels.
const BAR_STEP: u64 = 8;
/// Limited-range black and white.
const Y_BLACK: u8 = 16;
const Y_WHITE: u8 = 235;

/// The classic colour bars (white, yellow, cyan, green, magenta, red, blue, black), as
/// libyuv's `ARGBToI420` turns them into Y, U, V.
const BARS: [[u8; 3]; 8] = [
    [235, 128, 128],
    [210, 16, 145],
    [169, 165, 16],
    [144, 54, 34],
    [107, 201, 221],
    [82, 90, 239],
    [41, 239, 110],
    [16, 128, 128],
];

/// The camera look's colours as Y, U, V (limited range): the ground, the face and the
/// left-hand marker (the bars' red).
const CAMERA_GROUND: [u8; 3] = [50, 150, 118];
const CAMERA_FACE: [u8; 3] = [170, 110, 150];
const CAMERA_MARKER: [u8; 3] = [82, 90, 240];

/// Generates test-pattern frames of one size.
#[derive(Clone, Debug)]
pub struct TestPattern {
    width: u32,
    height: u32,
    look: Look,
}

/// What a [`TestPattern`] draws below its counter row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    /// Moving colour bars (the screen share's pattern).
    Bars,
    /// The camera look: an oval and a marker on the left.
    Camera,
}

/// Where the camera look's shapes are, for a frame of one size.
struct CameraLayout {
    strip: u32,
    /// Centre and radii of the oval, in pixels.
    centre: (i64, i64),
    radii: (i64, i64),
    /// The marker's columns and rows, `[start, end)`.
    marker_x: (u32, u32),
    marker_y: (u32, u32),
}

impl CameraLayout {
    fn new(width: u32, height: u32) -> Self {
        let strip = strip_rows(height);
        let body = height - strip.min(height);
        let ry = i64::from(body) * 2 / 5;
        CameraLayout {
            strip,
            centre: (i64::from(width / 2), i64::from(strip + body / 2)),
            radii: (ry * 3 / 4, ry),
            marker_x: (width / 16, width * 5 / 16),
            marker_y: (strip + body * 3 / 8, strip + body * 5 / 8),
        }
    }

    /// The Y, U, V of pixel (`x`, `y`) below the counter row.
    fn pixel(&self, x: u32, y: u32) -> [u8; 3] {
        let (dx, dy) = (i64::from(x) - self.centre.0, i64::from(y) - self.centre.1);
        let (rx, ry) = (self.radii.0.max(1), self.radii.1.max(1));
        if dx * dx * ry * ry + dy * dy * rx * rx <= rx * rx * ry * ry {
            CAMERA_FACE
        } else if (self.marker_x.0..self.marker_x.1).contains(&x)
            && (self.marker_y.0..self.marker_y.1).contains(&y)
        {
            CAMERA_MARKER
        } else {
            CAMERA_GROUND
        }
    }
}

/// Rows `[0, strip)` hold the counter.
fn strip_rows(height: u32) -> u32 {
    (height / 4).max(1)
}

/// The cell range `[start, end)` of cell `i` in a row of `width` pixels.
fn cell(i: u32, width: u32) -> (u32, u32) {
    let w = u64::from(width);
    (
        (u64::from(i) * w / u64::from(CELLS)) as u32,
        (u64::from(i + 1) * w / u64::from(CELLS)) as u32,
    )
}

impl TestPattern {
    /// A pattern of `width` × `height` pixels (at least 1 × 1). The counter is readable from
    /// frames at least 36 px wide and 8 px high.
    pub fn new(width: u32, height: u32) -> Self {
        TestPattern {
            width: width.max(1),
            height: height.max(1),
            look: Look::Bars,
        }
    }

    /// The camera look at `width` × `height` (at least 1 × 1): the same counter row over a
    /// face-sized oval and a marker on the left only, so mirroring shows. [`read_counter`]
    /// reads its counter and [`is_mirrored`] its orientation from frames at least 64 px wide
    /// and 32 px high.
    pub fn camera(width: u32, height: u32) -> Self {
        TestPattern {
            look: Look::Camera,
            ..TestPattern::new(width, height)
        }
    }

    /// Frame number `n` as I420, timestamped at `n` × 1/30 s. The counter holds `n`
    /// modulo 65 536.
    pub fn frame(&self, n: u32) -> VideoFrame {
        let (w, h) = (self.width, self.height);
        let strip = strip_rows(h);
        let counter = n % (1 << COUNTER_BITS);

        // Per column: the counter row's luma and the bars' Y, U, V.
        let shift = (u64::from(n) * BAR_STEP) % u64::from(w);
        let bar = |x: u32| {
            let pos = (u64::from(x) + u64::from(w) - shift) % u64::from(w);
            BARS[(pos * 8 / u64::from(w)) as usize]
        };
        let mut counter_row = vec![Y_BLACK; w as usize];
        for i in 0..CELLS {
            let white = match i {
                0 => true,
                1 => false,
                _ => counter >> (CELLS - 1 - i) & 1 == 1,
            };
            let (start, end) = cell(i, w);
            if white {
                counter_row[start as usize..end as usize].fill(Y_WHITE);
            }
        }
        let camera = (self.look == Look::Camera).then(|| CameraLayout::new(w, h));
        // The Y, U, V below the counter row.
        let body = |x: u32, y: u32| match &camera {
            Some(layout) => layout.pixel(x, y),
            None => bar(x),
        };
        let bar_row: Vec<u8> = (0..w).map(|x| bar(x)[0]).collect();

        let mut y = Vec::with_capacity((w * h) as usize);
        for row in 0..h {
            if row < strip {
                y.extend_from_slice(&counter_row);
            } else if camera.is_some() {
                y.extend((0..w).map(|x| body(x, row)[0]));
            } else {
                y.extend_from_slice(&bar_row);
            }
        }
        let (cw, ch) = (half(w), half(h));
        let mut u = Vec::with_capacity((cw * ch) as usize);
        let mut v = Vec::with_capacity((cw * ch) as usize);
        for crow in 0..ch {
            for ccol in 0..cw {
                if crow * 2 < strip {
                    u.push(128);
                    v.push(128);
                } else {
                    let [_, cu, cv] = body(ccol * 2, crow * 2);
                    u.push(cu);
                    v.push(cv);
                }
            }
        }
        VideoFrame::i420(w, h, i64::from(n) * 1_000_000 / 30, y, u, v)
    }
}

/// Reads the frame counter of a [`TestPattern`] frame, after any scaling, blurring or lossy
/// coding that keeps the cells recognisable. `None` when the frame is malformed, too small or
/// does not show the pattern (the sync cells are not white and black).
pub fn read_counter(frame: &VideoFrame) -> Option<u32> {
    frame.validate().ok()?;
    let (w, h) = (frame.width, frame.height);
    if w < CELLS * 2 || h < 8 {
        return None;
    }
    let luma = |x: u32, y: u32| u32::from(sample(frame, x, y)[0]);
    let strip = strip_rows(h);
    let rows = (strip / 4)..(strip * 3 / 4).max(strip / 4 + 1);
    let mean = |i: u32| {
        let (start, end) = cell(i, w);
        let quarter = (end - start) / 4;
        let cols = (start + quarter)..(end - quarter).max(start + quarter + 1);
        let (mut sum, mut n) = (0u32, 0u32);
        for y in rows.clone() {
            for x in cols.clone() {
                sum += luma(x, y);
                n += 1;
            }
        }
        sum / n.max(1)
    };
    let mid = u32::from(Y_BLACK) + (u32::from(Y_WHITE) - u32::from(Y_BLACK)) / 2;
    let margin = (u32::from(Y_WHITE) - u32::from(Y_BLACK)) / 4;
    if mean(0) < mid + margin || mean(1) > mid - margin {
        return None;
    }
    let mut counter = 0u32;
    for i in SYNC_CELLS..CELLS {
        counter = counter << 1 | u32::from(mean(i) > mid);
    }
    Some(counter)
}

/// The Y, U, V of pixel (`x`, `y`) of a validated frame, in any format (packed pixels are
/// converted as `bgra_to_i420` converts them, without subsampling).
fn sample(frame: &VideoFrame, x: u32, y: u32) -> [u8; 3] {
    let (x, y) = (x as usize, y as usize);
    let packed = |data: &[u8], stride: u32, order: Order| {
        let p = y * stride as usize + x * 4;
        let [r, g, b] = order.rgb(&data[p..p + 4]).map(i32::from);
        [rgb_to_y(r, g, b), rgb_to_u(r, g, b), rgb_to_v(r, g, b)]
    };
    match &frame.data {
        FrameData::I420 {
            y: py,
            u: pu,
            v: pv,
            strides,
        } => {
            let c = (y / 2) * strides[1] as usize + x / 2;
            let cv = (y / 2) * strides[2] as usize + x / 2;
            [py[y * strides[0] as usize + x], pu[c], pv[cv]]
        }
        FrameData::Nv12 {
            y: py, uv, strides, ..
        } => {
            let c = (y / 2) * strides[1] as usize + (x / 2) * 2;
            [py[y * strides[0] as usize + x], uv[c], uv[c + 1]]
        }
        FrameData::Bgra { data, stride } => packed(data, *stride, BGRA),
        FrameData::Rgba { data, stride } => packed(data, *stride, RGBA),
    }
}

/// Whether a [`TestPattern::camera`] frame is shown mirrored (left-right flipped): `Some(false)`
/// when the marker is on the left, `Some(true)` when it is on the right, `None` when the frame
/// is malformed, smaller than 64 × 32, or not the camera look (the screen share's bars, a
/// solid colour). Survives scaling, conversion and lossy coding, like [`read_counter`]; for
/// tests (Camera spec §5.1): what is sent is never mirrored, the own tile and the preview are.
pub fn is_mirrored(frame: &VideoFrame) -> Option<bool> {
    frame.validate().ok()?;
    let (w, h) = (frame.width, frame.height);
    if w < 64 || h < 32 {
        return None;
    }
    let layout = CameraLayout::new(w, h);
    let row = (layout.marker_y.0 + layout.marker_y.1) / 2;
    let column = (layout.marker_x.0 + layout.marker_x.1) / 2;
    // The mean Y, U, V of a small box around (x, row).
    let half_w = (w / 64).max(1);
    let half_h = ((h - layout.strip) / 32).max(1);
    let mean = |x: u32| {
        let mut sum = [0u32; 3];
        let mut n = 0u32;
        for yy in row - half_h..=row + half_h {
            for xx in x - half_w..=x + half_w {
                let px = sample(frame, xx, yy);
                for k in 0..3 {
                    sum[k] += u32::from(px[k]);
                }
                n += 1;
            }
        }
        sum.map(|s| (s / n) as u8)
    };
    let near = |got: [u8; 3], want: [u8; 3]| {
        got.iter()
            .zip(want)
            .map(|(a, b)| u32::from(a.abs_diff(b)))
            .sum::<u32>()
            < 48
    };
    if !near(mean(w / 2), CAMERA_FACE) {
        return None;
    }
    let (left, right) = (mean(column), mean(w - 1 - column));
    match (
        near(left, CAMERA_MARKER) && near(right, CAMERA_GROUND),
        near(right, CAMERA_MARKER) && near(left, CAMERA_GROUND),
    ) {
        (true, false) => Some(false),
        (false, true) => Some(true),
        _ => None,
    }
}
