//! A camera's modes and which one to ask for (Camera spec §7.3); the fit of a frame to the
//! target. Pure, tested on every OS.
//!
//! The rule, for a target size and rate: among the device's usable modes, the smallest size
//! that covers the target in both dimensions at the target rate or more, with the target's
//! aspect ratio preferred (the presets are 16:9, so 16:9 is preferred); an uncompressed
//! layout (NV12, YUYV, …, then the other colour layouts) when it offers that size and rate,
//! else MJPEG, else grey ([`PixelLayout::rank`]). If nothing covers
//! the target, the largest mode with the target's aspect ratio, else the largest, at the
//! target rate where it reaches it. Frames larger than the target are scaled down to fit it
//! ([`fit`]), never cropped: a 4:3 camera is sent 4:3. Frames faster than the target are
//! dropped by the back end's [`crate::Pacer`].
//!
//! Nothing assumes a webcam: any size, aspect ratio and rate is a mode, and a target equal
//! to a mode selects it (capture cards, owner decision of 2026-11-19).

use std::cmp::Reverse;

use flaxative_video::VideoFrame;
use flaxative_video::scale::area_downscale;

use super::CameraTarget;

/// How a mode's pixels are laid out in the buffers the device delivers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PixelLayout {
    /// Packed 4:2:2, `Y0 U Y1 V` (V4L2 `YUYV`, Media Foundation `YUY2`).
    Yuyv,
    /// Packed 4:2:2, `U Y0 V Y1` (`UYVY`; common on capture cards).
    Uyvy,
    /// Packed 4:2:2, `Y0 V Y1 U` (`YVYU`).
    Yvyu,
    /// Packed 4:2:2, `V Y0 U Y1` (V4L2 `VYUY`).
    Vyuy,
    /// Semi-planar 4:2:0 (`NV12`).
    Nv12,
    /// Semi-planar 4:2:0 with V before U (`NV21`).
    Nv21,
    /// Planar 4:2:0 (V4L2 `YU12`, Media Foundation `I420` / `IYUV`).
    I420,
    /// Planar 4:2:0 with the V plane before the U plane (`YV12`).
    Yv12,
    /// Semi-planar 4:2:0 in 16-bit little-endian samples holding 10 bits at the top
    /// (`P010`; HDR capture cards). Read at 8 bits.
    P010,
    /// Luma only, 8 bits (V4L2 `GREY`, Media Foundation `Y800`): a grey picture.
    Grey,
    /// Packed `R, G, B` bytes (V4L2 `RGB3`).
    Rgb24,
    /// Packed `B, G, R` bytes (V4L2 `BGR3`, Media Foundation `RGB24`).
    Bgr24,
    /// Packed `B, G, R, X` bytes, the fourth ignored (V4L2 `XR24`, Media Foundation `RGB32`
    /// and `ARGB32`).
    Bgrx,
    /// 8-bit raw Bayer sensor data in the given 2 × 2 colour order (V4L2 `BA81`, `GBRG`,
    /// `GRBG`, `RGGB`), demosaiced per 2 × 2 block.
    Bayer(BayerOrder),
    /// Motion JPEG, one JPEG per frame (`MJPG`).
    Mjpeg,
    /// Any other layout, by its FourCC (little-endian, as V4L2 and Media Foundation store
    /// it). Listed, never chosen: [`super::decode`] cannot read it (an H.264 camera, Bayer,
    /// #999).
    Other(u32),
}

/// The colours of a Bayer 2 × 2 block, top-left, top-right, bottom-left, bottom-right.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BayerOrder {
    /// `B G / G R` (V4L2 `BA81`).
    Bggr,
    /// `G B / R G`.
    Gbrg,
    /// `G R / B G`.
    Grbg,
    /// `R G / G B`.
    Rggb,
}

impl BayerOrder {
    /// Where red and blue are in the block (0 top-left, 1 top-right, 2 bottom-left, 3
    /// bottom-right); green is in the other two.
    #[must_use]
    pub fn red_blue(self) -> (usize, usize) {
        match self {
            BayerOrder::Bggr => (3, 0),
            BayerOrder::Gbrg => (2, 1),
            BayerOrder::Grbg => (1, 2),
            BayerOrder::Rggb => (0, 3),
        }
    }
}

/// Media Foundation's RGB subtypes are D3D format numbers, not FourCCs
/// (`MFVideoFormat_RGB24` is `D3DFMT_R8G8B8`, 20; `ARGB32` 21; `RGB32` 22).
const MF_RGB24: [u8; 4] = [20, 0, 0, 0];
const MF_ARGB32: [u8; 4] = [21, 0, 0, 0];
const MF_RGB32: [u8; 4] = [22, 0, 0, 0];

impl PixelLayout {
    /// The layout of a FourCC as V4L2 (`v4l2_fourcc`) and Media Foundation (the first field
    /// of the `MFVideoFormat_*` GUID) give it.
    #[must_use]
    pub fn from_fourcc(fourcc: u32) -> PixelLayout {
        match &fourcc.to_le_bytes() {
            b"YUYV" | b"YUY2" => PixelLayout::Yuyv,
            b"UYVY" => PixelLayout::Uyvy,
            b"YVYU" => PixelLayout::Yvyu,
            b"VYUY" => PixelLayout::Vyuy,
            b"NV12" => PixelLayout::Nv12,
            b"NV21" => PixelLayout::Nv21,
            b"YU12" | b"I420" | b"IYUV" => PixelLayout::I420,
            b"YV12" => PixelLayout::Yv12,
            b"P010" => PixelLayout::P010,
            b"GREY" | b"Y800" => PixelLayout::Grey,
            b"RGB3" => PixelLayout::Rgb24,
            b"BGR3" | &MF_RGB24 => PixelLayout::Bgr24,
            b"XR24" | &MF_RGB32 | &MF_ARGB32 => PixelLayout::Bgrx,
            b"BA81" => PixelLayout::Bayer(BayerOrder::Bggr),
            b"GBRG" => PixelLayout::Bayer(BayerOrder::Gbrg),
            b"GRBG" => PixelLayout::Bayer(BayerOrder::Grbg),
            b"RGGB" => PixelLayout::Bayer(BayerOrder::Rggb),
            b"MJPG" => PixelLayout::Mjpeg,
            _ => PixelLayout::Other(fourcc),
        }
    }

    /// Whether [`super::decode::to_i420`] reads this layout.
    #[must_use]
    pub fn is_decodable(self) -> bool {
        !matches!(self, PixelLayout::Other(_))
    }

    /// Whether the frames are raw pixels (no decoding cost).
    #[must_use]
    pub fn is_uncompressed(self) -> bool {
        !matches!(self, PixelLayout::Mjpeg | PixelLayout::Other(_))
    }

    /// Which of two modes of the same size and rate to ask for, lowest first: the YUV
    /// layouts encoders take with the least work (YUYV, UYVY, NV12, I420), then the other
    /// colour layouts (a swizzle or an RGB conversion), then MJPEG, then raw Bayer (its
    /// colour is coarser), then grey (a device that offers colour in any form is never
    /// captured grey). Unusable layouts last.
    #[must_use]
    pub fn rank(self) -> u8 {
        match self {
            PixelLayout::Yuyv | PixelLayout::Uyvy | PixelLayout::Nv12 | PixelLayout::I420 => 0,
            PixelLayout::Yvyu
            | PixelLayout::Vyuy
            | PixelLayout::Nv21
            | PixelLayout::Yv12
            | PixelLayout::P010
            | PixelLayout::Rgb24
            | PixelLayout::Bgr24
            | PixelLayout::Bgrx => 1,
            PixelLayout::Mjpeg => 2,
            PixelLayout::Bayer(_) => 3,
            PixelLayout::Grey => 4,
            PixelLayout::Other(_) => 5,
        }
    }

    /// Whether the layout is packed RGB, which Media Foundation stores bottom-up unless the
    /// type says otherwise.
    #[must_use]
    pub fn is_rgb(self) -> bool {
        matches!(
            self,
            PixelLayout::Rgb24 | PixelLayout::Bgr24 | PixelLayout::Bgrx
        )
    }

    /// The bytes of a `width`-pixel row (of the luma plane for the planar layouts) at the
    /// minimum stride; 0 for MJPEG and unknown layouts.
    #[must_use]
    pub fn min_stride(self, width: u32) -> u32 {
        match self {
            PixelLayout::Yuyv | PixelLayout::Uyvy | PixelLayout::Yvyu | PixelLayout::Vyuy => {
                width.div_ceil(2).saturating_mul(4)
            }
            PixelLayout::Nv12
            | PixelLayout::Nv21
            | PixelLayout::I420
            | PixelLayout::Yv12
            | PixelLayout::Grey
            | PixelLayout::Bayer(_) => width,
            PixelLayout::P010 => width.saturating_mul(2),
            PixelLayout::Rgb24 | PixelLayout::Bgr24 => width.saturating_mul(3),
            PixelLayout::Bgrx => width.saturating_mul(4),
            PixelLayout::Mjpeg | PixelLayout::Other(_) => 0,
        }
    }
}

/// The time between two frames, in seconds, as a fraction (V4L2 and Media Foundation give
/// rates as fractions: 30000/1001 frames per second is an interval of 1001/30000 s).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FrameInterval {
    pub numerator: u32,
    pub denominator: u32,
}

impl FrameInterval {
    /// The interval of `fps` frames per second.
    #[must_use]
    pub const fn fps(fps: u32) -> FrameInterval {
        FrameInterval {
            numerator: 1,
            denominator: fps,
        }
    }

    /// Whether the interval is a rate at all (neither part zero).
    #[must_use]
    pub fn is_valid(self) -> bool {
        self.numerator != 0 && self.denominator != 0
    }

    /// The rate in thousandths of a frame per second (0 for an invalid interval).
    #[must_use]
    pub fn millihertz(self) -> u64 {
        if !self.is_valid() {
            return 0;
        }
        u64::from(self.denominator) * 1000 / u64::from(self.numerator)
    }

    /// The rate rounded to whole frames per second (0 for an invalid interval).
    #[must_use]
    pub fn rounded_fps(self) -> u32 {
        ((self.millihertz() + 500) / 1000) as u32
    }

    /// Whether this rate reaches `fps`, within 1 % (29.97 reaches 30).
    #[must_use]
    pub fn reaches(self, fps: u32) -> bool {
        self.is_valid()
            && u64::from(self.denominator) * 100 >= u64::from(fps) * u64::from(self.numerator) * 99
    }
}

/// One mode a device offers: layout, size and rate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Mode {
    pub layout: PixelLayout,
    pub width: u32,
    pub height: u32,
    pub interval: FrameInterval,
}

impl Mode {
    /// Whether the mode can be captured: a layout [`super::decode`] reads, a size and a rate.
    #[must_use]
    pub fn is_usable(&self) -> bool {
        self.layout.is_decodable() && self.width > 0 && self.height > 0 && self.interval.is_valid()
    }

    fn area(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    fn covers(&self, target: CameraTarget) -> bool {
        self.width >= target.width && self.height >= target.height
    }
}

/// Whether `width` × `height` has the aspect ratio of `aw` × `ah`, within 1 %.
fn same_aspect(width: u32, height: u32, (aw, ah): (u32, u32)) -> bool {
    let a = u64::from(width) * u64::from(ah);
    let b = u64::from(aw) * u64::from(height);
    a.abs_diff(b) * 100 <= b
}

/// The mode to ask for, for `target`, among `modes` (spec §7.3; the rule is in the module's
/// documentation). `prefer_uncompressed` (`flaxative_video::convert::PREFER_UNCOMPRESSED`, spec
/// §7.4) first looks for the smallest uncompressed mode that covers the size at any rate.
/// `None` when no mode is usable.
#[must_use]
pub fn choose(modes: &[Mode], target: CameraTarget, prefer_uncompressed: bool) -> Option<Mode> {
    let aspect = if target.width > 0 && target.height > 0 {
        (target.width, target.height)
    } else {
        (16, 9)
    };
    let usable = || modes.iter().filter(|m| m.is_usable());
    let other_aspect = |m: &Mode| !same_aspect(m.width, m.height, aspect);
    if prefer_uncompressed
        && let Some(mode) = usable()
            .filter(|m| m.layout.rank() < PixelLayout::Mjpeg.rank() && m.covers(target))
            .min_by_key(|m| {
                (
                    other_aspect(m),
                    m.area(),
                    m.layout.rank(),
                    Reverse(m.interval.millihertz()),
                )
            })
    {
        return Some(*mode);
    }
    if let Some(mode) = usable()
        .filter(|m| m.covers(target) && m.interval.reaches(target.fps))
        .min_by_key(|m| {
            (
                other_aspect(m),
                m.area(),
                m.layout.rank(),
                m.interval.millihertz(),
            )
        })
    {
        return Some(*mode);
    }
    usable()
        .min_by_key(|m| {
            (
                other_aspect(m),
                Reverse(m.area()),
                !m.interval.reaches(target.fps),
                m.layout.rank(),
                Reverse(m.interval.millihertz()),
            )
        })
        .copied()
}

/// The mode a stream captures from a device, and the target to start the capture with
/// ([`choose_for_stream`], capture card spec §4.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StreamMode {
    /// The device's mode the stream runs at.
    pub mode: Mode,
    /// What to hand [`super::CameraCapturer::start`]: the mode's size when it fits in the
    /// stream's box (a target equal to a mode selects that mode), else the box (the frames
    /// are scaled down into it, never cropped); at the stream's rate, or the mode's when the
    /// mode is slower.
    pub target: CameraTarget,
}

/// The device mode to capture for a stream whose box is `max_width` × `max_height` at `fps`
/// frames per second (capture card spec §4.2). `None` when no mode is usable (the share
/// does not start).
///
/// [`choose`] is the camera's rule (the smallest mode that covers the target): for a 1440p60
/// box it would take a card's 4K mode and scale it down, never its 1080p60. A stream's rule:
///
/// 1. The usable modes whose rate reaches `fps`; if none does, those with the highest rate
///    (rate before size: a game at 30 is worse than a smaller picture at 60).
/// 2. Of those, the largest that fits inside the box, 16:9 first; if every one is larger
///    than the box, the smallest (scaled down into it, never cropped).
/// 3. Ties: an uncompressed layout before MJPEG ([`PixelLayout::rank`]), then the lowest rate that reaches `fps`
///    (fewer frames to drop), then the device's order.
///
/// The [`StreamMode::target`] selects the mode through the back ends' [`choose`]: a target
/// equal to a mode selects a mode of that size at a rate that reaches the target's.
#[must_use]
pub fn choose_for_stream(
    modes: &[Mode],
    max_width: u32,
    max_height: u32,
    fps: u32,
) -> Option<StreamMode> {
    let fps = fps.max(1);
    let usable: Vec<&Mode> = modes.iter().filter(|m| m.is_usable()).collect();
    let fastest = usable.iter().map(|m| m.interval.millihertz()).max()?;
    let candidates: Vec<&Mode> = if usable.iter().any(|m| m.interval.reaches(fps)) {
        usable
            .into_iter()
            .filter(|m| m.interval.reaches(fps))
            .collect()
    } else {
        // The highest rate, within 1 % (29.97 and 30 are one rate).
        usable
            .into_iter()
            .filter(|m| m.interval.millihertz() * 100 >= fastest * 99)
            .collect()
    };
    let not_16_9 = |m: &Mode| !same_aspect(m.width, m.height, (16, 9));
    // Rule 3: uncompressed first, then the lowest rate that reaches `fps`, else the fastest.
    let tie = |m: &Mode| {
        let rate = m.interval.millihertz();
        (
            m.layout.rank(),
            if m.interval.reaches(fps) {
                rate
            } else {
                u64::MAX - rate
            },
        )
    };
    let fits = |m: &Mode| m.width <= max_width && m.height <= max_height;
    let mode = if candidates.iter().any(|m| fits(m)) {
        candidates
            .iter()
            .filter(|m| fits(m))
            .min_by_key(|m| (not_16_9(m), Reverse(m.area()), tie(m)))
    } else {
        candidates
            .iter()
            .min_by_key(|m| (not_16_9(m), m.area(), tie(m)))
    };
    let mode = **mode?;
    let fps = fps.min(reached_fps(mode.interval));
    let target = if fits(&mode) {
        CameraTarget {
            width: mode.width,
            height: mode.height,
            fps,
        }
    } else {
        CameraTarget {
            width: max_width,
            height: max_height,
            fps,
        }
    };
    Some(StreamMode { mode, target })
}

/// The highest whole rate `interval` [reaches](FrameInterval::reaches), at least 1:
/// 59.94 reaches 60, 29.6 only 29.
fn reached_fps(interval: FrameInterval) -> u32 {
    let rounded = interval.rounded_fps();
    if interval.reaches(rounded) {
        rounded.max(1)
    } else {
        rounded.saturating_sub(1).max(1)
    }
}

/// The size a `width` × `height` frame has after [`fit`]: unchanged when it fits in the
/// target, else the largest even size with its aspect ratio that does (at least 2 × 2).
#[must_use]
pub fn fitted_size(width: u32, height: u32, target: CameraTarget) -> (u32, u32) {
    let (tw, th) = (target.width.max(2), target.height.max(2));
    if width <= tw && height <= th {
        return (width, height);
    }
    let (w, h) = (u64::from(width), u64::from(height));
    let (mw, mh) = (u64::from(tw), u64::from(th));
    let (dw, dh) = if w * mh >= h * mw {
        (mw, h * mw / w)
    } else {
        (w * mh / h, mh)
    };
    let even = |n: u64| ((n & !1).max(2)) as u32;
    (even(dw), even(dh))
}

/// `frame` scaled down to fit in the target, keeping its aspect ratio (so never cropped);
/// a frame that already fits is returned as it is, sharing its planes. A frame larger than
/// the target comes out as I420 of [`fitted_size`].
#[must_use]
pub fn fit(frame: &VideoFrame, target: CameraTarget) -> VideoFrame {
    area_downscale(frame, target.width.max(2), target.height.max(2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fourccs_map_to_layouts() {
        let fourcc = |s: &[u8; 4]| u32::from_le_bytes(*s);
        assert_eq!(PixelLayout::from_fourcc(fourcc(b"YUYV")), PixelLayout::Yuyv);
        assert_eq!(PixelLayout::from_fourcc(fourcc(b"YUY2")), PixelLayout::Yuyv);
        assert_eq!(PixelLayout::from_fourcc(fourcc(b"UYVY")), PixelLayout::Uyvy);
        assert_eq!(PixelLayout::from_fourcc(fourcc(b"NV12")), PixelLayout::Nv12);
        assert_eq!(PixelLayout::from_fourcc(fourcc(b"YU12")), PixelLayout::I420);
        assert_eq!(
            PixelLayout::from_fourcc(fourcc(b"MJPG")),
            PixelLayout::Mjpeg
        );
        let h264 = fourcc(b"H264");
        assert_eq!(PixelLayout::from_fourcc(h264), PixelLayout::Other(h264));
        assert!(!PixelLayout::Other(h264).is_decodable());
        assert!(!PixelLayout::Mjpeg.is_uncompressed());
    }

    /// #999: the other raw layouts V4L2 and Media Foundation cameras offer.
    #[test]
    fn more_fourccs_map_to_layouts() {
        let fourcc = |s: &[u8; 4]| u32::from_le_bytes(*s);
        for (code, layout) in [
            (b"YVYU", PixelLayout::Yvyu),
            (b"VYUY", PixelLayout::Vyuy),
            (b"NV21", PixelLayout::Nv21),
            (b"YV12", PixelLayout::Yv12),
            (b"P010", PixelLayout::P010),
            (b"GREY", PixelLayout::Grey),
            (b"Y800", PixelLayout::Grey),
            (b"RGB3", PixelLayout::Rgb24),
            (b"BGR3", PixelLayout::Bgr24),
            (b"XR24", PixelLayout::Bgrx),
            (b"BA81", PixelLayout::Bayer(BayerOrder::Bggr)),
            (b"GBRG", PixelLayout::Bayer(BayerOrder::Gbrg)),
            (b"GRBG", PixelLayout::Bayer(BayerOrder::Grbg)),
            (b"RGGB", PixelLayout::Bayer(BayerOrder::Rggb)),
        ] {
            assert_eq!(PixelLayout::from_fourcc(fourcc(code)), layout, "{code:?}");
            assert!(layout.is_decodable() && layout.is_uncompressed());
        }
        // Media Foundation's RGB subtypes are D3D format numbers.
        assert_eq!(PixelLayout::from_fourcc(20), PixelLayout::Bgr24);
        assert_eq!(PixelLayout::from_fourcc(21), PixelLayout::Bgrx);
        assert_eq!(PixelLayout::from_fourcc(22), PixelLayout::Bgrx);
        // Still unknown: H.264 cameras, 10-bit Bayer.
        for code in [b"H264", b"BG10"] {
            let other = fourcc(code);
            assert_eq!(PixelLayout::from_fourcc(other), PixelLayout::Other(other));
        }
        assert_eq!(PixelLayout::Bgrx.min_stride(5), 20);
        assert_eq!(PixelLayout::Rgb24.min_stride(5), 15);
        assert_eq!(PixelLayout::Yvyu.min_stride(5), 12);
        assert_eq!(PixelLayout::P010.min_stride(5), 10);
        assert_eq!(PixelLayout::Grey.min_stride(5), 5);
    }

    /// #999: at one size and rate, the four usual YUV layouts first, the other colour ones
    /// before MJPEG, and grey only when nothing else covers the target.
    #[test]
    fn new_layouts_rank_after_the_usual_ones_and_grey_last() {
        let target = CameraTarget {
            width: 1280,
            height: 720,
            fps: 30,
        };
        let at = |layout| Mode {
            layout,
            width: 1280,
            height: 720,
            interval: FrameInterval::fps(30),
        };
        let pick = |layouts: &[PixelLayout]| {
            let modes: Vec<Mode> = layouts.iter().map(|&l| at(l)).collect();
            choose(&modes, target, false).map(|m| m.layout)
        };
        use PixelLayout::{Bayer, Bgrx, Grey, Mjpeg, Nv12};
        assert_eq!(pick(&[Bgrx, Nv12]), Some(Nv12));
        assert_eq!(pick(&[Mjpeg, Bgrx]), Some(Bgrx));
        assert_eq!(pick(&[Grey, Mjpeg]), Some(Mjpeg));
        let bayer = Bayer(BayerOrder::Rggb);
        assert_eq!(pick(&[bayer, Mjpeg]), Some(Mjpeg));
        assert_eq!(pick(&[Grey, bayer]), Some(bayer));
        assert_eq!(pick(&[Grey]), Some(Grey));
        assert_eq!(
            choose(&[at(Grey), at(Mjpeg)], target, true).map(|m| m.layout),
            Some(Mjpeg)
        );
    }

    #[test]
    fn intervals() {
        let ntsc = FrameInterval {
            numerator: 1001,
            denominator: 30000,
        };
        assert_eq!(ntsc.rounded_fps(), 30);
        assert!(ntsc.reaches(30));
        assert!(!ntsc.reaches(31));
        assert!(FrameInterval::fps(60).reaches(30));
        assert!(!FrameInterval::fps(15).reaches(30));
        let zero = FrameInterval {
            numerator: 0,
            denominator: 30,
        };
        assert!(!zero.is_valid());
        assert_eq!(zero.millihertz(), 0);
        assert!(!zero.reaches(0));
    }

    #[test]
    fn fitted_size_matches_the_scaler() {
        let target = CameraTarget {
            width: 1280,
            height: 720,
            fps: 30,
        };
        for (w, h) in [(1920, 1080), (1280, 960), (721, 1281), (3840, 1080)] {
            let frame = flaxative_video::pattern::TestPattern::new(w, h).frame(0);
            let fitted = fit(&frame, target);
            assert_eq!((fitted.width, fitted.height), fitted_size(w, h, target));
        }
    }

    /// A mode at a whole rate.
    fn m(layout: PixelLayout, width: u32, height: u32, fps: u32) -> Mode {
        Mode {
            layout,
            width,
            height,
            interval: FrameInterval::fps(fps),
        }
    }

    fn target(width: u32, height: u32, fps: u32) -> CameraTarget {
        CameraTarget { width, height, fps }
    }

    use PixelLayout::{Mjpeg, Nv12, Yuyv};

    #[test]
    fn choose_for_stream_prefers_1080p60_over_4k_in_a_1440p60_box() {
        // Spec §4.2: the camera's rule would pick 4K; a stream takes the largest mode
        // inside the box that reaches the rate.
        let modes = [
            m(Mjpeg, 3840, 2160, 30),
            m(Mjpeg, 3840, 2160, 60),
            m(Mjpeg, 1920, 1080, 60),
            m(Mjpeg, 1280, 720, 60),
        ];
        let stream = choose_for_stream(&modes, 2560, 1440, 60).unwrap();
        assert_eq!(stream.mode, m(Mjpeg, 1920, 1080, 60));
        assert_eq!(stream.target, target(1920, 1080, 60));
    }

    #[test]
    fn rate_wins_over_size() {
        let modes = [m(Mjpeg, 1920, 1080, 30), m(Mjpeg, 1280, 720, 60)];
        let stream = choose_for_stream(&modes, 1920, 1080, 60).unwrap();
        assert_eq!(stream.mode, m(Mjpeg, 1280, 720, 60));
        assert_eq!(stream.target, target(1280, 720, 60));
    }

    #[test]
    fn choose_for_stream_nothing_at_the_rate_takes_the_fastest() {
        // A 1080p30-only card under a 60 FPS stream: its fastest mode, at its own rate.
        let modes = [
            m(Yuyv, 1920, 1080, 5),
            m(Mjpeg, 1920, 1080, 30),
            m(Mjpeg, 1280, 720, 30),
        ];
        let stream = choose_for_stream(&modes, 2560, 1440, 60).unwrap();
        assert_eq!(stream.mode, m(Mjpeg, 1920, 1080, 30));
        assert_eq!(stream.target, target(1920, 1080, 30));
    }

    #[test]
    fn choose_for_stream_ntsc_rates_reach_their_round_rate() {
        let ntsc = |width, height| Mode {
            layout: Mjpeg,
            width,
            height,
            interval: FrameInterval {
                numerator: 1001,
                denominator: 60000,
            },
        };
        let stream = choose_for_stream(&[ntsc(1920, 1080)], 2560, 1440, 60).unwrap();
        assert_eq!(stream.target, target(1920, 1080, 60));
        // Slower than the stream: the target asks for a rate the mode reaches.
        let slow = Mode {
            interval: FrameInterval {
                numerator: 1001,
                denominator: 29600,
            },
            ..ntsc(1920, 1080)
        };
        let stream = choose_for_stream(&[slow], 2560, 1440, 60).unwrap();
        assert!(slow.interval.reaches(stream.target.fps), "{stream:?}");
        assert_eq!(stream.target.fps, 29);
    }

    #[test]
    fn choose_for_stream_only_larger_than_the_box_takes_the_smallest_scaled_into_it() {
        let modes = [m(Mjpeg, 3840, 2160, 30), m(Mjpeg, 2560, 1440, 30)];
        let stream = choose_for_stream(&modes, 1280, 720, 30).unwrap();
        assert_eq!(stream.mode, m(Mjpeg, 2560, 1440, 30));
        assert_eq!(stream.target, target(1280, 720, 30));
    }

    #[test]
    fn choose_for_stream_only_smaller_than_the_box_takes_the_largest() {
        let modes = [m(Mjpeg, 640, 480, 60), m(Mjpeg, 1280, 720, 60)];
        let stream = choose_for_stream(&modes, 2560, 1440, 60).unwrap();
        assert_eq!(stream.mode, m(Mjpeg, 1280, 720, 60));
        assert_eq!(stream.target, target(1280, 720, 60));
    }

    #[test]
    fn choose_for_stream_no_usable_mode_is_none() {
        let h264 = PixelLayout::Other(u32::from_le_bytes(*b"H264"));
        assert_eq!(choose_for_stream(&[], 1920, 1080, 60), None);
        assert_eq!(
            choose_for_stream(&[m(h264, 1920, 1080, 60)], 1920, 1080, 60),
            None
        );
        // A usable mode next to an unusable one is still chosen.
        let stream = choose_for_stream(
            &[m(h264, 1920, 1080, 60), m(Yuyv, 640, 480, 30)],
            1920,
            1080,
            60,
        )
        .unwrap();
        assert_eq!(stream.mode, m(Yuyv, 640, 480, 30));
    }

    #[test]
    fn choose_for_stream_uncompressed_wins_ties_then_the_lowest_rate_that_reaches() {
        let modes = [
            m(Mjpeg, 1920, 1080, 60),
            m(Nv12, 1920, 1080, 120),
            m(Nv12, 1920, 1080, 60),
        ];
        let stream = choose_for_stream(&modes, 1920, 1080, 60).unwrap();
        assert_eq!(stream.mode, m(Nv12, 1920, 1080, 60));
        // Under a 30 FPS stream, 60 is still the lowest rate that reaches it.
        let stream = choose_for_stream(&modes, 1920, 1080, 30).unwrap();
        assert_eq!(stream.mode, m(Nv12, 1920, 1080, 60));
        assert_eq!(stream.target, target(1920, 1080, 30));
    }

    #[test]
    fn choose_for_stream_prefers_16_9_inside_the_box() {
        let modes = [m(Yuyv, 1440, 1080, 60), m(Yuyv, 1280, 720, 60)];
        let stream = choose_for_stream(&modes, 1920, 1080, 60).unwrap();
        assert_eq!(stream.mode, m(Yuyv, 1280, 720, 60));
        // Without a 16:9 mode, the largest that fits.
        let modes = [m(Yuyv, 1440, 1080, 60), m(Yuyv, 640, 480, 60)];
        let stream = choose_for_stream(&modes, 1920, 1080, 60).unwrap();
        assert_eq!(stream.mode, m(Yuyv, 1440, 1080, 60));
    }

    mod properties {
        use proptest::prelude::*;

        use super::super::*;

        fn layout() -> impl Strategy<Value = PixelLayout> {
            prop_oneof![
                Just(PixelLayout::Yuyv),
                Just(PixelLayout::Uyvy),
                Just(PixelLayout::Nv12),
                Just(PixelLayout::I420),
                Just(PixelLayout::Bgrx),
                Just(PixelLayout::Grey),
                Just(PixelLayout::Mjpeg),
                Just(PixelLayout::Other(u32::from_le_bytes(*b"H264"))),
            ]
        }

        fn interval() -> impl Strategy<Value = FrameInterval> {
            prop_oneof![
                prop::sample::select(vec![5u32, 10, 15, 24, 25, 30, 50, 60, 120])
                    .prop_map(FrameInterval::fps),
                prop::sample::select(vec![24000u32, 30000, 60000]).prop_map(|denominator| {
                    FrameInterval {
                        numerator: 1001,
                        denominator,
                    }
                }),
            ]
        }

        fn size() -> impl Strategy<Value = (u32, u32)> {
            prop::sample::select(vec![
                (640, 360),
                (640, 480),
                (720, 480),
                (720, 576),
                (1280, 720),
                (1280, 1024),
                (1440, 1080),
                (1920, 1080),
                (1920, 1200),
                (2560, 1440),
                (3840, 2160),
                (4096, 2160),
            ])
        }

        fn modes() -> impl Strategy<Value = Vec<Mode>> {
            prop::collection::vec(
                (layout(), size(), interval()).prop_map(|(layout, (width, height), interval)| {
                    Mode {
                        layout,
                        width,
                        height,
                        interval,
                    }
                }),
                0..12,
            )
        }

        fn stream_box() -> impl Strategy<Value = (u32, u32, u32)> {
            prop::sample::select(vec![
                (854, 480, 30),
                (1280, 720, 30),
                (1280, 720, 60),
                (1920, 1080, 30),
                (1920, 1080, 60),
                (2560, 1440, 60),
                (3840, 2160, 60),
            ])
        }

        proptest! {
            /// The runtime starts the capture with `stream.target`; the back ends pick the
            /// mode with `format::choose`. A target equal to the chosen mode must select a
            /// mode of that size that reaches the target's rate.
            #[test]
            fn target_equal_to_chosen_mode_is_chosen_by_choose(
                modes in modes(),
                (width, height, fps) in stream_box(),
            ) {
                let Some(stream) = choose_for_stream(&modes, width, height, fps) else {
                    prop_assert!(modes.iter().all(|m| !m.is_usable()));
                    return Ok(());
                };
                prop_assert!(stream.mode.is_usable());
                prop_assert!(stream.target.fps >= 1);
                prop_assert!(stream.mode.interval.reaches(stream.target.fps));
                if (stream.target.width, stream.target.height)
                    == (stream.mode.width, stream.mode.height)
                {
                    let chosen = choose(
                        &modes,
                        stream.target,
                        flaxative_video::convert::PREFER_UNCOMPRESSED,
                    )
                    .expect("a usable mode exists");
                    prop_assert_eq!(
                        (chosen.width, chosen.height),
                        (stream.mode.width, stream.mode.height)
                    );
                    prop_assert!(chosen.interval.reaches(stream.target.fps));
                } else {
                    prop_assert_eq!(
                        (stream.target.width, stream.target.height),
                        (width, height)
                    );
                }
            }

            #[test]
            fn never_larger_than_box_when_a_fitting_mode_reaches_the_rate(
                modes in modes(),
                (width, height, fps) in stream_box(),
            ) {
                let fitting_at_rate = modes.iter().any(|m| {
                    m.is_usable() && m.width <= width && m.height <= height && m.interval.reaches(fps)
                });
                if let Some(stream) = choose_for_stream(&modes, width, height, fps) {
                    if fitting_at_rate {
                        prop_assert!(stream.mode.width <= width && stream.mode.height <= height);
                        prop_assert!(stream.mode.interval.reaches(fps));
                        prop_assert_eq!(stream.target.fps, fps);
                    }
                    // Rate before size: a mode reaching the rate is never passed over.
                    if modes.iter().any(|m| m.is_usable() && m.interval.reaches(fps)) {
                        prop_assert!(stream.mode.interval.reaches(fps));
                    }
                }
            }
        }
    }
}
