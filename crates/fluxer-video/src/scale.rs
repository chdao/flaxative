//! Downscaling by area averaging (a box filter), for previews, thumbnails, the encoder's
//! target size and the tiny-skia fallback of the video widget.

use crate::convert::nv12_to_i420;
use crate::frame::{FrameData, VideoFrame, half};

/// The largest even size with the frame's aspect ratio that fits in `max_w` × `max_h`
/// (at least 2 × 2).
fn fit(width: u32, height: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let (w, h) = (u64::from(width), u64::from(height));
    let (mw, mh) = (u64::from(max_w), u64::from(max_h));
    let (dw, dh) = if w * mh >= h * mw {
        (mw, h * mw / w)
    } else {
        (w * mh / h, mh)
    };
    let even = |n: u64| ((n & !1).max(2)) as u32;
    (even(dw), even(dh))
}

/// Averages `src` (rows of `sw` pixels of `channels` bytes at `stride`) into `dw` × `dh`.
/// Every source pixel lands in exactly one destination pixel.
fn area_plane(
    src: &[u8],
    stride: usize,
    (sw, sh): (usize, usize),
    (dw, dh): (usize, usize),
    channels: usize,
) -> Vec<u8> {
    let mut out = vec![0u8; dw * dh * channels];
    let span = |d: usize, s: usize, n: usize| {
        let start = d * s / n;
        let end = ((d + 1) * s / n).max(start + 1).min(s);
        start..end
    };
    let mut sums = vec![0u64; channels];
    for dy in 0..dh {
        let rows = span(dy, sh, dh);
        for dx in 0..dw {
            let cols = span(dx, sw, dw);
            sums.iter_mut().for_each(|s| *s = 0);
            for row in rows.clone() {
                let line =
                    &src[row * stride + cols.start * channels..row * stride + cols.end * channels];
                for px in line.chunks_exact(channels) {
                    for (s, &b) in sums.iter_mut().zip(px) {
                        *s += u64::from(b);
                    }
                }
            }
            let n = (rows.len() * cols.len()) as u64;
            let dst = &mut out[(dy * dw + dx) * channels..(dy * dw + dx + 1) * channels];
            for (d, s) in dst.iter_mut().zip(&sums) {
                *d = ((s + n / 2) / n) as u8;
            }
        }
    }
    out
}

/// Shrinks a frame to fit in `max_w` × `max_h`, keeping its aspect ratio, with even
/// dimensions (what 4:2:0 encoders need).
///
/// I420 and NV12 frames come out as I420; BGRA and RGBA frames stay packed in their own byte
/// order. A frame that already fits, or one that fails [`VideoFrame::validate`], is returned
/// unchanged (sharing its planes), so this never panics on a malformed frame.
pub fn area_downscale(frame: &VideoFrame, max_w: u32, max_h: u32) -> VideoFrame {
    if frame.validate().is_err() || (frame.width <= max_w && frame.height <= max_h) {
        return frame.clone();
    }
    let (dw, dh) = fit(frame.width, frame.height, max_w, max_h);
    if dw >= frame.width && dh >= frame.height {
        return frame.clone();
    }
    let (sw, sh) = (frame.width as usize, frame.height as usize);
    let (dwu, dhu) = (dw as usize, dh as usize);
    let (scw, sch) = (half(frame.width) as usize, half(frame.height) as usize);
    let (dcw, dch) = (dwu / 2, dhu / 2);
    let ts = frame.timestamp_us;
    match &frame.data {
        FrameData::I420 { y, u, v, strides } => {
            let [sy, su, sv] = strides.map(|s| s as usize);
            VideoFrame::i420(
                dw,
                dh,
                ts,
                area_plane(y, sy, (sw, sh), (dwu, dhu), 1),
                area_plane(u, su, (scw, sch), (dcw, dch), 1),
                area_plane(v, sv, (scw, sch), (dcw, dch), 1),
            )
        }
        FrameData::Nv12 { .. } => match nv12_to_i420(frame) {
            Ok(i420) => area_downscale(&i420, max_w, max_h),
            Err(_) => frame.clone(),
        },
        FrameData::Bgra { data, stride } => VideoFrame::bgra(
            dw,
            dh,
            ts,
            area_plane(data, *stride as usize, (sw, sh), (dwu, dhu), 4),
        ),
        FrameData::Rgba { data, stride } => VideoFrame::rgba(
            dw,
            dh,
            ts,
            area_plane(data, *stride as usize, (sw, sh), (dwu, dhu), 4),
        ),
    }
}

/// Scales a packed four-byte-per-pixel frame (already validated) to exactly `dw` × `dh`
/// by area averaging, for the JPEG encoder, which does not need even sizes.
pub(crate) fn area_packed_exact(
    data: &[u8],
    stride: u32,
    (sw, sh): (u32, u32),
    (dw, dh): (u32, u32),
) -> Vec<u8> {
    area_plane(
        data,
        stride as usize,
        (sw as usize, sh as usize),
        (dw as usize, dh as usize),
        4,
    )
}
