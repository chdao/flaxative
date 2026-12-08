//! Custom backgrounds (spec §3.4, §3.5, §7, §9.4): what the effect draws behind the person.
//!
//! A [`BackgroundSource`] answers the background for a time and a frame size as I420 planes
//! already covering the frame ([`cover`]: scaled to cover, centred, cropped, as the original's
//! canvas renderer draws it, effects `WebCameraEffectCanvasRenderer.ts:276-285`). [`Still`]
//! is a picture decoded once and converted once per frame size; [`Animated`] is a GIF or an
//! animated WebP played by time, decoded forward a frame at a time.

use std::time::Duration;

use flaxative_video::VideoFrame;
use flaxative_video::convert::to_i420;
use image::RgbaImage;
use image::imageops::{self, FilterType};

use crate::Planes;

mod animated;
mod still;

pub use animated::{
    Animated, DELAY_MAX, DELAY_MIN, MAX_DURATION, MAX_FRAMES, MAX_TOTAL_PIXELS, webp_is_animated,
};
pub use still::Still;

/// The longest edge of a background picture, read from its header before decoding (spec §7).
pub const MAX_EDGE: u32 = 8192;

/// The most pixels of a background picture (a frame of one, spec §7).
pub const MAX_PIXELS: u64 = 32_000_000;

/// The largest frame edge a source converts to (the original's frame limit is 4096,
/// `WebCameraEffectProtocol.ts:46`); a larger frame gets no background.
pub const MAX_FRAME_EDGE: u32 = 8192;

/// Why a background file cannot be used. It names a kind, never bytes, a name or a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BackgroundError {
    /// Not a JPEG, PNG, GIF or WebP picture (for [`Animated`]: not a GIF or an animated WebP).
    #[error("not a supported picture")]
    Unsupported,
    /// An edge over [`MAX_EDGE`] or more than [`MAX_PIXELS`] pixels, read from the header.
    #[error("the picture is too large ({width}x{height})")]
    TooLarge { width: u32, height: u32 },
    /// The header was fine but the pixels do not decode.
    #[error("the picture does not decode")]
    Undecodable,
}

/// The background behind the person.
pub trait BackgroundSource: Send {
    /// The background at `at` (time since it was set) as I420 covering `width × height`;
    /// `None` when there is none to give (the processor then fails closed, spec §5.5).
    fn frame(&mut self, at: Duration, width: u32, height: u32) -> Option<Planes>;
}

/// The part of a source picture that covers the destination: `x, y, width, height` in the
/// source's pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CoverRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Cover fit: `scale = max(W / w, H / h)`, centred, the overflow cropped. The rectangle has
/// the destination's aspect ratio (rounded to whole pixels, at least one) and lies inside the
/// source. A source of no size gives an empty rectangle.
pub fn cover(src: (u32, u32), dst: (u32, u32)) -> CoverRect {
    let (sw, sh) = src;
    let (dw, dh) = dst;
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 {
        return CoverRect {
            x: 0,
            y: 0,
            width: sw,
            height: sh,
        };
    }
    let rounded = |num: u64, den: u64| (num + den / 2) / den;
    let (width, height) = if u64::from(dw) * u64::from(sh) >= u64::from(dh) * u64::from(sw) {
        // The destination is wider: the whole width, the middle rows.
        let h = rounded(u64::from(dh) * u64::from(sw), u64::from(dw)).clamp(1, u64::from(sh));
        (sw, h as u32)
    } else {
        let w = rounded(u64::from(dw) * u64::from(sh), u64::from(dh)).clamp(1, u64::from(sw));
        (w as u32, sh)
    };
    CoverRect {
        x: (sw - width) / 2,
        y: (sh - height) / 2,
        width,
        height,
    }
}

/// `rgba` covering `width × height`: cropped to the destination's aspect ratio, resampled
/// (triangle filter) and converted to BT.601 limited-range I420 as the rest of the client
/// converts (`flaxative_video::convert`).
pub(crate) fn covered(rgba: &RgbaImage, width: u32, height: u32) -> Option<Planes> {
    let rect = cover(rgba.dimensions(), (width, height));
    let cropped = imageops::crop_imm(rgba, rect.x, rect.y, rect.width, rect.height);
    let resized = imageops::resize(&*cropped, width, height, FilterType::Triangle);
    let frame = VideoFrame::rgba(width, height, 0, resized.into_raw());
    to_i420(&frame)
        .ok()
        .and_then(|i420| Planes::from_frame(&i420).ok())
}

/// Whether a source can give a frame of `width × height` at all.
pub(crate) fn frame_size_ok(width: u32, height: u32) -> bool {
    width != 0 && height != 0 && width <= MAX_FRAME_EDGE && height <= MAX_FRAME_EDGE
}
