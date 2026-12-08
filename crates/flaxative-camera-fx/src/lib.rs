//! Camera backgrounds for Flaxative (issue #993): the pixels of background blur and custom
//! backgrounds, on the CPU, in I420.
//!
//! - [`input`]: a camera frame to the selfie model's input (256 × 256 RGB floats).
//! - [`mask`]: the original client's mask shaping (speckles, holes, core growth, the band and
//!   the temporal blend) and its edge refinement, with the original's constants.
//! - [`blur`]: the blurred background (three box passes at a quarter or half of the size).
//! - [`composite`]: the person over the background, alpha refined at full resolution.
//! - [`background`]: custom backgrounds ([`background::BackgroundSource`]), cover fitting,
//!   still pictures ([`background::Still`]) and animated GIF and WebP
//!   ([`background::Animated`]).
//! - [`model`] and [`segment`]: the bundled selfie model and its ONNX session
//!   ([`segment::OrtSegmenter`] behind the [`segment::Segmenter`] trait).
//! - [`processor`]: what each frame becomes (cadence, governor, never the raw frame).
//!
//! No file or network I/O (the model is compiled in): everything takes bytes and frames. No `unsafe`. A frame that is
//! malformed, of another format or of a size that does not match is an error, never a panic.
//!
//! See `README.md` in this crate for what it does, how to use it and what it depends on.

#![forbid(unsafe_code)]

use std::fmt;
use std::sync::Arc;

use flaxative_video::{FrameData, FrameError, VideoFrame};

pub mod background;
pub mod blur;
pub mod composite;
pub mod input;
pub mod mask;
pub mod model;
pub mod processor;
pub mod segment;

/// The edge of the selfie model's square input and output (`SEG_INPUT_EDGE`, effects
/// `WebSelfieSegmenter.ts:35`).
pub const EDGE: usize = 256;

/// Texels of the model's output and of a shaped mask (`SEG_INPUT_PIXELS`,
/// `WebSelfieSegmenter.ts:38`).
pub const MASK_LEN: usize = EDGE * EDGE;

/// Why a frame, a mask or a background cannot be used together.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PixelError {
    #[error(transparent)]
    Frame(#[from] FrameError),
    /// The background is not the frame's size.
    #[error("a {background_width}x{background_height} background for a {width}x{height} frame")]
    SizeMismatch {
        width: u32,
        height: u32,
        background_width: u32,
        background_height: u32,
    },
    /// A mask or a model output that is not [`MASK_LEN`] long.
    #[error("{len} mask texels, expected {MASK_LEN}")]
    MaskLength { len: usize },
}

/// Tightly packed I420 planes and their size: the blurred background, a custom background
/// at the frame's size, a composited frame. The planes are `Arc`s, so a `Planes` becomes a
/// [`VideoFrame`] ([`Planes::to_frame`]) without copying a pixel.
#[derive(Clone, PartialEq, Eq)]
pub struct Planes {
    width: u32,
    height: u32,
    y: Arc<[u8]>,
    u: Arc<[u8]>,
    v: Arc<[u8]>,
}

impl fmt::Debug for Planes {
    // Sizes only: never pixels (spec §12).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Planes")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

/// Columns (or rows) of a 4:2:0 chroma plane for `n` luma columns (or rows).
pub(crate) fn half(n: u32) -> u32 {
    n.div_ceil(2)
}

/// A plane of `len` zero bytes, allocated once, straight into its `Arc`.
pub(crate) fn zeroed(len: usize) -> Arc<[u8]> {
    std::iter::repeat_n(0u8, len).collect()
}

/// `slot` as a writable plane of `len` bytes: reused when nobody else holds it (the caller
/// dropped the previous result), else a fresh one. Never copies the old pixels.
pub(crate) fn writable(slot: &mut Arc<[u8]>, len: usize) -> &mut [u8] {
    if slot.len() != len || Arc::get_mut(slot).is_none() {
        *slot = zeroed(len);
    }
    Arc::make_mut(slot)
}

impl Planes {
    /// Planes of a `width × height` frame from tightly packed rows. `None` when a plane's
    /// length is not the size's, or the size is zero.
    pub fn new(width: u32, height: u32, y: Vec<u8>, u: Vec<u8>, v: Vec<u8>) -> Option<Self> {
        let planes = Planes {
            width,
            height,
            y: y.into(),
            u: u.into(),
            v: v.into(),
        };
        planes.is_consistent().then_some(planes)
    }

    /// Planes of one flat colour, `(y, u, v)`.
    pub fn filled(width: u32, height: u32, (y, u, v): (u8, u8, u8)) -> Option<Self> {
        let (w, h) = (width as usize, height as usize);
        let (cw, ch) = (half(width) as usize, half(height) as usize);
        Planes::new(
            width,
            height,
            vec![y; w * h],
            vec![u; cw * ch],
            vec![v; cw * ch],
        )
    }

    /// A copy of an I420 frame's planes, tightly packed. A frame that is already tightly
    /// packed is shared, not copied.
    pub fn from_frame(frame: &VideoFrame) -> Result<Self, FrameError> {
        let src = I420Ref::of(frame)?;
        let (w, h, cw, ch) = (src.w, src.h, src.cw, src.ch);
        let FrameData::I420 { y, u, v, .. } = &frame.data else {
            return Err(FrameError::WrongFormat {
                expected: flaxative_video::PixelFormat::I420,
                found: frame.format(),
            });
        };
        let tight = |plane: &Arc<[u8]>, stride: usize, row: usize, rows: usize| {
            if stride == row && plane.len() == row * rows {
                Arc::clone(plane)
            } else {
                let mut out = Vec::with_capacity(row * rows);
                for r in 0..rows {
                    out.extend_from_slice(&plane[r * stride..r * stride + row]);
                }
                out.into()
            }
        };
        Ok(Planes {
            width: frame.width,
            height: frame.height,
            y: tight(y, src.ys, w, h),
            u: tight(u, src.us, cw, ch),
            v: tight(v, src.vs, cw, ch),
        })
    }

    /// The planes as a frame (shared, not copied).
    pub fn to_frame(&self, timestamp_us: i64) -> VideoFrame {
        let cw = half(self.width);
        VideoFrame {
            width: self.width,
            height: self.height,
            timestamp_us,
            data: FrameData::I420 {
                y: Arc::clone(&self.y),
                u: Arc::clone(&self.u),
                v: Arc::clone(&self.v),
                strides: [self.width, cw, cw],
            },
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// The luma plane, `width × height` bytes.
    pub fn y(&self) -> &[u8] {
        &self.y
    }

    /// The blue-difference plane, `⌈width / 2⌉ × ⌈height / 2⌉` bytes.
    pub fn u(&self) -> &[u8] {
        &self.u
    }

    /// The red-difference plane, `⌈width / 2⌉ × ⌈height / 2⌉` bytes.
    pub fn v(&self) -> &[u8] {
        &self.v
    }

    /// Whether `other` holds the very same planes (not a copy): what "converted once" means.
    pub fn shares_planes_with(&self, other: &Planes) -> bool {
        Arc::ptr_eq(&self.y, &other.y)
            && Arc::ptr_eq(&self.u, &other.u)
            && Arc::ptr_eq(&self.v, &other.v)
    }

    fn is_consistent(&self) -> bool {
        let (w, h) = (self.width as usize, self.height as usize);
        let (cw, ch) = (half(self.width) as usize, half(self.height) as usize);
        w > 0
            && h > 0
            && self.y.len() == w * h
            && self.u.len() == cw * ch
            && self.v.len() == cw * ch
    }
}

/// The planes of a validated I420 frame, with their strides as `usize`.
pub(crate) struct I420Ref<'a> {
    pub w: usize,
    pub h: usize,
    pub cw: usize,
    pub ch: usize,
    pub y: &'a [u8],
    pub u: &'a [u8],
    pub v: &'a [u8],
    pub ys: usize,
    pub us: usize,
    pub vs: usize,
}

impl<'a> I420Ref<'a> {
    /// The frame's planes, after [`VideoFrame::validate`]: every row the size needs is inside
    /// its plane, so row slices `[r * stride .. r * stride + width]` cannot fail.
    pub fn of(frame: &'a VideoFrame) -> Result<Self, FrameError> {
        let FrameData::I420 { y, u, v, strides } = &frame.data else {
            return Err(FrameError::WrongFormat {
                expected: flaxative_video::PixelFormat::I420,
                found: frame.format(),
            });
        };
        frame.validate()?;
        Ok(I420Ref {
            w: frame.width as usize,
            h: frame.height as usize,
            cw: half(frame.width) as usize,
            ch: half(frame.height) as usize,
            y,
            u,
            v,
            ys: strides[0] as usize,
            us: strides[1] as usize,
            vs: strides[2] as usize,
        })
    }

    #[inline]
    pub fn y_row(&self, r: usize) -> &'a [u8] {
        &self.y[r * self.ys..r * self.ys + self.w]
    }

    #[inline]
    pub fn u_row(&self, r: usize) -> &'a [u8] {
        &self.u[r * self.us..r * self.us + self.cw]
    }

    #[inline]
    pub fn v_row(&self, r: usize) -> &'a [u8] {
        &self.v[r * self.vs..r * self.vs + self.cw]
    }
}
