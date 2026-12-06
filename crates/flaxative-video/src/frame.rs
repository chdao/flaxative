//! The video frame every crate exchanges.

use std::sync::Arc;

use thiserror::Error;

/// One picture: its size, when it was taken, and its pixels.
///
/// `Clone` is cheap: the planes are reference-counted, so a frame can be handed to the
/// encoder, the `FrameBus` and a preview at once without copying pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    /// Capture or receive time in microseconds, on whatever clock the producer uses.
    pub timestamp_us: i64,
    pub data: FrameData,
}

/// The pixels of a [`VideoFrame`]. Strides are in bytes per row.
///
/// Chroma planes of `I420` and `Nv12` have `(width + 1) / 2` columns and `(height + 1) / 2`
/// rows; `Bgra` and `Rgba` have four bytes per pixel in that byte order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrameData {
    /// Planar 4:2:0, the format of decoded video and of the encoders' input.
    /// `strides` are those of `y`, `u` and `v`.
    I420 {
        y: Arc<[u8]>,
        u: Arc<[u8]>,
        v: Arc<[u8]>,
        strides: [u32; 3],
    },
    /// Semi-planar 4:2:0 (interleaved `u`, `v`), what hardware decoders and some capture
    /// paths produce. `strides` are those of `y` and `uv`.
    Nv12 {
        y: Arc<[u8]>,
        uv: Arc<[u8]>,
        strides: [u32; 2],
    },
    /// Packed `B, G, R, A` bytes (libyuv calls it ARGB), what screen capture produces.
    Bgra { data: Arc<[u8]>, stride: u32 },
    /// Packed `R, G, B, A` bytes, what image widgets take.
    Rgba { data: Arc<[u8]>, stride: u32 },
}

/// The pixel layout of a [`FrameData`], without the pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PixelFormat {
    I420,
    Nv12,
    Bgra,
    Rgba,
}

/// Why a frame cannot be used.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum FrameError {
    #[error("the frame has no pixels ({width}x{height})")]
    Empty { width: u32, height: u32 },
    #[error("expected a {expected:?} frame, got {found:?}")]
    WrongFormat {
        expected: PixelFormat,
        found: PixelFormat,
    },
    #[error("plane {plane} is too small for a {width}x{height} frame")]
    PlaneTooSmall {
        plane: usize,
        width: u32,
        height: u32,
    },
    /// A compressed frame (a camera's MJPEG) that does not decode. The reason is the decoder's
    /// message; it never holds pixels.
    #[error("the compressed frame does not decode: {reason}")]
    Undecodable { reason: String },
}

impl FrameData {
    /// The layout of these pixels.
    pub fn format(&self) -> PixelFormat {
        match self {
            FrameData::I420 { .. } => PixelFormat::I420,
            FrameData::Nv12 { .. } => PixelFormat::Nv12,
            FrameData::Bgra { .. } => PixelFormat::Bgra,
            FrameData::Rgba { .. } => PixelFormat::Rgba,
        }
    }
}

/// Columns (or rows) of a 4:2:0 chroma plane for `n` luma columns (or rows).
pub(crate) fn half(n: u32) -> u32 {
    n.div_ceil(2)
}

/// Whether a plane of `len` bytes holds `rows` rows of `row_bytes` at `stride`.
fn plane_fits(len: usize, stride: u32, row_bytes: u32, rows: u32) -> bool {
    if stride < row_bytes {
        return false;
    }
    if rows == 0 {
        return true;
    }
    let needed = u64::from(stride) * u64::from(rows - 1) + u64::from(row_bytes);
    len as u64 >= needed
}

impl VideoFrame {
    /// A tightly packed I420 frame (strides equal to the plane widths).
    pub fn i420(
        width: u32,
        height: u32,
        timestamp_us: i64,
        y: Vec<u8>,
        u: Vec<u8>,
        v: Vec<u8>,
    ) -> Self {
        let cw = half(width);
        VideoFrame {
            width,
            height,
            timestamp_us,
            data: FrameData::I420 {
                y: y.into(),
                u: u.into(),
                v: v.into(),
                strides: [width, cw, cw],
            },
        }
    }

    /// A tightly packed NV12 frame.
    pub fn nv12(width: u32, height: u32, timestamp_us: i64, y: Vec<u8>, uv: Vec<u8>) -> Self {
        VideoFrame {
            width,
            height,
            timestamp_us,
            data: FrameData::Nv12 {
                y: y.into(),
                uv: uv.into(),
                strides: [width, half(width) * 2],
            },
        }
    }

    /// A tightly packed BGRA frame.
    pub fn bgra(width: u32, height: u32, timestamp_us: i64, data: Vec<u8>) -> Self {
        VideoFrame {
            width,
            height,
            timestamp_us,
            data: FrameData::Bgra {
                data: data.into(),
                stride: width * 4,
            },
        }
    }

    /// A tightly packed RGBA frame.
    pub fn rgba(width: u32, height: u32, timestamp_us: i64, data: Vec<u8>) -> Self {
        VideoFrame {
            width,
            height,
            timestamp_us,
            data: FrameData::Rgba {
                data: data.into(),
                stride: width * 4,
            },
        }
    }

    /// The layout of this frame's pixels.
    pub fn format(&self) -> PixelFormat {
        self.data.format()
    }

    /// Checks that the size is not zero and every plane holds the rows its stride and the
    /// frame size need. Every function of this crate checks this before reading pixels, so a
    /// malformed frame is an error, never a panic.
    pub fn validate(&self) -> Result<(), FrameError> {
        let (w, h) = (self.width, self.height);
        if w == 0 || h == 0 {
            return Err(FrameError::Empty {
                width: w,
                height: h,
            });
        }
        let too_small = |plane| FrameError::PlaneTooSmall {
            plane,
            width: w,
            height: h,
        };
        let (cw, ch) = (half(w), half(h));
        let Some(packed_row) = w.checked_mul(4) else {
            return Err(too_small(0));
        };
        match &self.data {
            FrameData::I420 { y, u, v, strides } => {
                if !plane_fits(y.len(), strides[0], w, h) {
                    return Err(too_small(0));
                }
                if !plane_fits(u.len(), strides[1], cw, ch) {
                    return Err(too_small(1));
                }
                if !plane_fits(v.len(), strides[2], cw, ch) {
                    return Err(too_small(2));
                }
            }
            FrameData::Nv12 { y, uv, strides } => {
                if !plane_fits(y.len(), strides[0], w, h) {
                    return Err(too_small(0));
                }
                if !plane_fits(uv.len(), strides[1], cw * 2, ch) {
                    return Err(too_small(1));
                }
            }
            FrameData::Bgra { data, stride } | FrameData::Rgba { data, stride } => {
                if !plane_fits(data.len(), *stride, packed_row, h) {
                    return Err(too_small(0));
                }
            }
        }
        Ok(())
    }
}
