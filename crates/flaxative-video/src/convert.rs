//! Colour conversions between the frame formats.
//!
//! All conversions use BT.601 limited range with libyuv's integer arithmetic (`RGBToY`,
//! `RGBToU`, `RGBToV` and `YuvPixel` with `kYuvI601Constants` in `row_common.cc`), so a frame
//! converted here matches one converted by libwebrtc's `yuv_helper`, and the video widget's
//! shader (spec §8.2) draws the same colours. Every function checks the frame first
//! ([`VideoFrame::validate`]) and returns an error instead of panicking.

use crate::frame::{FrameData, FrameError, PixelFormat, VideoFrame, half};

/// Byte offsets of red, green and blue in a packed pixel.
#[derive(Clone, Copy)]
pub(crate) struct Order {
    r: usize,
    g: usize,
    b: usize,
}

impl Order {
    /// The red, green and blue bytes of one packed pixel.
    #[inline]
    pub(crate) fn rgb(self, px: &[u8]) -> [u8; 3] {
        [px[self.r], px[self.g], px[self.b]]
    }
}

pub(crate) const BGRA: Order = Order { r: 2, g: 1, b: 0 };
pub(crate) const RGBA: Order = Order { r: 0, g: 1, b: 2 };

#[inline]
pub(crate) fn rgb_to_y(r: i32, g: i32, b: i32) -> u8 {
    ((66 * r + 129 * g + 25 * b + 0x1080) >> 8) as u8
}

#[inline]
pub(crate) fn rgb_to_u(r: i32, g: i32, b: i32) -> u8 {
    ((112 * b - 74 * g - 38 * r + 0x8000) >> 8) as u8
}

#[inline]
pub(crate) fn rgb_to_v(r: i32, g: i32, b: i32) -> u8 {
    ((112 * r - 94 * g - 18 * b + 0x8000) >> 8) as u8
}

// libyuv `kYuvI601Constants`: Y gain and bias, and the chroma coefficients in 1/64.
const YG: u32 = 18997;
const YB: i32 = -1160;
const UB: i32 = 128;
const UG: i32 = 25;
const VG: i32 = 52;
const VR: i32 = 102;
const BB: i32 = UB * 128 - YB;
const BG: i32 = UG * 128 + VG * 128 + YB;
const BR: i32 = VR * 128 - YB;

#[inline]
fn clamp6(v: i32) -> u8 {
    (v >> 6).clamp(0, 255) as u8
}

/// One pixel from Y, U, V to (R, G, B), exactly as libyuv's C path.
#[inline]
pub(crate) fn yuv_to_rgb(y: u8, u: u8, v: u8) -> [u8; 3] {
    let y1 = ((u32::from(y) * 0x0101 * YG) >> 16) as i32;
    let (u, v) = (i32::from(u), i32::from(v));
    let b = y1 + u * UB - BB;
    let g = y1 + BG - (u * UG + v * VG);
    let r = y1 + v * VR - BR;
    [clamp6(r), clamp6(g), clamp6(b)]
}

fn expect(frame: &VideoFrame, expected: PixelFormat) -> Result<(), FrameError> {
    let found = frame.format();
    if found != expected {
        return Err(FrameError::WrongFormat { expected, found });
    }
    frame.validate()
}

/// A packed BGRA or RGBA frame (already validated) to I420. Each chroma sample is the rounded
/// mean of up to four pixels; the alpha channel is ignored.
pub(crate) fn packed_to_i420(
    frame: &VideoFrame,
    data: &[u8],
    stride: u32,
    order: Order,
) -> VideoFrame {
    let (w, h) = (frame.width as usize, frame.height as usize);
    let (cw, ch) = (half(frame.width) as usize, half(frame.height) as usize);
    let stride = stride as usize;
    let mut y = vec![0u8; w * h];
    let mut u = vec![0u8; cw * ch];
    let mut v = vec![0u8; cw * ch];
    for row in 0..h {
        let src = &data[row * stride..row * stride + w * 4];
        let dst = &mut y[row * w..row * w + w];
        for (px, out) in src.as_chunks::<4>().0.iter().zip(dst) {
            *out = rgb_to_y(
                i32::from(px[order.r]),
                i32::from(px[order.g]),
                i32::from(px[order.b]),
            );
        }
    }
    for crow in 0..ch {
        let rows = [crow * 2, (crow * 2 + 1).min(h - 1)];
        for ccol in 0..cw {
            let cols = [ccol * 2, (ccol * 2 + 1).min(w - 1)];
            let (mut r, mut g, mut b) = (0i32, 0i32, 0i32);
            for row in rows {
                for col in cols {
                    let p = row * stride + col * 4;
                    r += i32::from(data[p + order.r]);
                    g += i32::from(data[p + order.g]);
                    b += i32::from(data[p + order.b]);
                }
            }
            let (r, g, b) = ((r + 2) >> 2, (g + 2) >> 2, (b + 2) >> 2);
            u[crow * cw + ccol] = rgb_to_u(r, g, b);
            v[crow * cw + ccol] = rgb_to_v(r, g, b);
        }
    }
    VideoFrame::i420(frame.width, frame.height, frame.timestamp_us, y, u, v)
}

/// BGRA (libyuv's ARGB, what screen capture delivers) to I420.
pub fn bgra_to_i420(frame: &VideoFrame) -> Result<VideoFrame, FrameError> {
    expect(frame, PixelFormat::Bgra)?;
    let FrameData::Bgra { data, stride } = &frame.data else {
        unreachable!("format checked above");
    };
    Ok(packed_to_i420(frame, data, *stride, BGRA))
}

/// I420 to tightly packed RGBA with opaque alpha (libyuv's `I420ToABGR`), what image
/// widgets and the JPEG encoder take.
pub fn i420_to_rgba(frame: &VideoFrame) -> Result<VideoFrame, FrameError> {
    expect(frame, PixelFormat::I420)?;
    let FrameData::I420 { y, u, v, strides } = &frame.data else {
        unreachable!("format checked above");
    };
    let (w, h) = (frame.width as usize, frame.height as usize);
    let [sy, su, sv] = strides.map(|s| s as usize);
    let mut out = vec![0u8; w * h * 4];
    for row in 0..h {
        let (yrow, urow, vrow) = (row * sy, (row / 2) * su, (row / 2) * sv);
        let dst = &mut out[row * w * 4..(row + 1) * w * 4];
        for (col, px) in dst.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let [r, g, b] = yuv_to_rgb(y[yrow + col], u[urow + col / 2], v[vrow + col / 2]);
            px.copy_from_slice(&[r, g, b, 255]);
        }
    }
    Ok(VideoFrame::rgba(
        frame.width,
        frame.height,
        frame.timestamp_us,
        out,
    ))
}

/// NV12 to I420: the luma plane is copied, the interleaved chroma split in two.
pub fn nv12_to_i420(frame: &VideoFrame) -> Result<VideoFrame, FrameError> {
    expect(frame, PixelFormat::Nv12)?;
    let FrameData::Nv12 { y, uv, strides } = &frame.data else {
        unreachable!("format checked above");
    };
    let (w, h) = (frame.width as usize, frame.height as usize);
    let (cw, ch) = (half(frame.width) as usize, half(frame.height) as usize);
    let [sy, suv] = strides.map(|s| s as usize);
    let mut py = Vec::with_capacity(w * h);
    for row in 0..h {
        py.extend_from_slice(&y[row * sy..row * sy + w]);
    }
    let mut pu = Vec::with_capacity(cw * ch);
    let mut pv = Vec::with_capacity(cw * ch);
    for row in 0..ch {
        for pair in uv[row * suv..row * suv + cw * 2].as_chunks::<2>().0 {
            pu.push(pair[0]);
            pv.push(pair[1]);
        }
    }
    Ok(VideoFrame::i420(
        frame.width,
        frame.height,
        frame.timestamp_us,
        py,
        pu,
        pv,
    ))
}

/// Any frame to I420 (an I420 frame is returned as it is, sharing its planes).
pub fn to_i420(frame: &VideoFrame) -> Result<VideoFrame, FrameError> {
    match &frame.data {
        FrameData::I420 { .. } => frame.validate().map(|()| frame.clone()),
        FrameData::Nv12 { .. } => nv12_to_i420(frame),
        FrameData::Bgra { .. } => bgra_to_i420(frame),
        FrameData::Rgba { data, stride } => {
            frame.validate()?;
            Ok(packed_to_i420(frame, data, *stride, RGBA))
        }
    }
}

/// Any frame to RGBA (an RGBA frame is returned as it is, sharing its pixels).
pub fn to_rgba(frame: &VideoFrame) -> Result<VideoFrame, FrameError> {
    match &frame.data {
        FrameData::Rgba { .. } => frame.validate().map(|()| frame.clone()),
        FrameData::I420 { .. } => i420_to_rgba(frame),
        FrameData::Nv12 { .. } => i420_to_rgba(&nv12_to_i420(frame)?),
        FrameData::Bgra { data, stride } => {
            frame.validate()?;
            let (w, h) = (frame.width as usize, frame.height as usize);
            let stride = *stride as usize;
            let mut out = Vec::with_capacity(w * h * 4);
            for row in 0..h {
                for px in data[row * stride..row * stride + w * 4].as_chunks::<4>().0 {
                    out.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
                }
            }
            Ok(VideoFrame::rgba(
                frame.width,
                frame.height,
                frame.timestamp_us,
                out,
            ))
        }
    }
}

/// Whether camera mode selection prefers uncompressed modes (YUYV, NV12) even at a lower frame
/// rate than an MJPEG mode offers (Camera spec §7.3, §7.4). `false`: MJPEG decoding through
/// [`mjpeg_to_i420`] measured well under the 8 ms budget at 1080p (spikes §4), so the usual
/// rule applies — uncompressed when the device offers the mode, else MJPEG.
pub const PREFER_UNCOMPRESSED: bool = false;

/// Packed YUYV 4:2:2 (`Y0 U Y1 V` per two pixels, what V4L2 calls `YUYV` and libyuv `YUY2`)
/// to I420. Rows are `stride` bytes apart and hold at least `(width + 1) / 2 * 4` bytes; the
/// last row may end without its padding. Each 4:2:0 chroma sample is the rounded mean of two
/// rows, as libyuv's `YUY2ToI420`; an odd last row keeps its own chroma.
pub fn yuyv_to_i420(
    width: u32,
    height: u32,
    stride: u32,
    data: &[u8],
    timestamp_us: i64,
) -> Result<VideoFrame, FrameError> {
    if width == 0 || height == 0 {
        return Err(FrameError::Empty { width, height });
    }
    let too_small = FrameError::PlaneTooSmall {
        plane: 0,
        width,
        height,
    };
    let row_bytes = u64::from(half(width)) * 4;
    let needed = u64::from(stride) * u64::from(height - 1) + row_bytes;
    if u64::from(stride) < row_bytes || (data.len() as u64) < needed {
        return Err(too_small);
    }
    // The sizes fit in memory: `data` holds `needed` bytes.
    let (w, h) = (width as usize, height as usize);
    let (cw, ch) = (half(width) as usize, half(height) as usize);
    let (stride, row_bytes) = (stride as usize, cw * 4);
    let row = |r: usize| &data[r * stride..r * stride + row_bytes];
    let mut y = Vec::with_capacity(w * h);
    for r in 0..h {
        let src = row(r);
        for (col, pair) in src.as_chunks::<4>().0.iter().enumerate() {
            y.push(pair[0]);
            if col * 2 + 1 < w {
                y.push(pair[2]);
            }
        }
    }
    let mut u = Vec::with_capacity(cw * ch);
    let mut v = Vec::with_capacity(cw * ch);
    for cr in 0..ch {
        let top = row(cr * 2).as_chunks::<4>().0;
        let bottom = row((cr * 2 + 1).min(h - 1)).as_chunks::<4>().0;
        for (a, b) in top.iter().zip(bottom) {
            u.push(((u16::from(a[1]) + u16::from(b[1]) + 1) >> 1) as u8);
            v.push(((u16::from(a[3]) + u16::from(b[3]) + 1) >> 1) as u8);
        }
    }
    Ok(VideoFrame::i420(width, height, timestamp_us, y, u, v))
}

/// Full-range luma (0–255) to limited range (16–235), rounded.
const fn full_to_limited_y(value: u8) -> u8 {
    (16 + (value as u32 * 219 + 127) / 255) as u8
}

/// Full-range chroma (0–255 around 128) to limited range (16–240 around 128), rounded.
const fn full_to_limited_c(value: u8) -> u8 {
    (16 + (value as u32 * 224 + 127) / 255) as u8
}

const fn range_table(chroma: bool) -> [u8; 256] {
    let mut table = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        table[i] = if chroma {
            full_to_limited_c(i as u8)
        } else {
            full_to_limited_y(i as u8)
        };
        i += 1;
    }
    table
}

const LIMITED_Y: [u8; 256] = range_table(false);
const LIMITED_C: [u8; 256] = range_table(true);

/// Brings a full-range (JPEG) YUV frame to BT.601 limited range in place: luma 0–255 to
/// 16–235, chroma 0–255 to 16–240. I420 and NV12 frames are changed (a plane shared with
/// another frame is copied first); packed RGB frames have no range to change and are left as
/// they are. Every byte of a plane is mapped, padding included, so a malformed frame is
/// changed harmlessly, never a panic.
pub fn full_to_limited_range(frame: &mut VideoFrame) {
    fn map(plane: &mut std::sync::Arc<[u8]>, table: &[u8; 256]) {
        match std::sync::Arc::get_mut(plane) {
            Some(bytes) => bytes.iter_mut().for_each(|b| *b = table[usize::from(*b)]),
            None => *plane = plane.iter().map(|b| table[usize::from(*b)]).collect(),
        }
    }
    match &mut frame.data {
        FrameData::I420 { y, u, v, .. } => {
            map(y, &LIMITED_Y);
            map(u, &LIMITED_C);
            map(v, &LIMITED_C);
        }
        FrameData::Nv12 { y, uv, .. } => {
            map(y, &LIMITED_Y);
            map(uv, &LIMITED_C);
        }
        FrameData::Bgra { .. } | FrameData::Rgba { .. } => {}
    }
}

/// The largest MJPEG frame [`mjpeg_to_i420`] decodes (8K UHD): a corrupt header cannot make
/// it allocate more.
const MJPEG_MAX_WIDTH: usize = 7680;
const MJPEG_MAX_HEIGHT: usize = 4320;

/// The standard Huffman tables of ITU T.81 Annex K.3 (tables K.3 to K.6) as one DHT segment:
/// what MJPEG cameras leave out of their frames (the OpenDML rule) and decoders supply.
const STANDARD_DHT: [u8; 420] = {
    const DC_LUMA_BITS: [u8; 16] = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0];
    const DC_CHROMA_BITS: [u8; 16] = [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0];
    const DC_VALUES: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
    const AC_LUMA_BITS: [u8; 16] = [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7D];
    const AC_LUMA_VALUES: [u8; 162] = [
        0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61,
        0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xA1, 0x08, 0x23, 0x42, 0xB1, 0xC1, 0x15, 0x52,
        0xD1, 0xF0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0A, 0x16, 0x17, 0x18, 0x19, 0x1A, 0x25,
        0x26, 0x27, 0x28, 0x29, 0x2A, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3A, 0x43, 0x44, 0x45,
        0x46, 0x47, 0x48, 0x49, 0x4A, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5A, 0x63, 0x64,
        0x65, 0x66, 0x67, 0x68, 0x69, 0x6A, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7A, 0x83,
        0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8A, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99,
        0x9A, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6, 0xA7, 0xA8, 0xA9, 0xAA, 0xB2, 0xB3, 0xB4, 0xB5, 0xB6,
        0xB7, 0xB8, 0xB9, 0xBA, 0xC2, 0xC3, 0xC4, 0xC5, 0xC6, 0xC7, 0xC8, 0xC9, 0xCA, 0xD2, 0xD3,
        0xD4, 0xD5, 0xD6, 0xD7, 0xD8, 0xD9, 0xDA, 0xE1, 0xE2, 0xE3, 0xE4, 0xE5, 0xE6, 0xE7, 0xE8,
        0xE9, 0xEA, 0xF1, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7, 0xF8, 0xF9, 0xFA,
    ];
    const AC_CHROMA_BITS: [u8; 16] = [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77];
    const AC_CHROMA_VALUES: [u8; 162] = [
        0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61,
        0x71, 0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xA1, 0xB1, 0xC1, 0x09, 0x23, 0x33,
        0x52, 0xF0, 0x15, 0x62, 0x72, 0xD1, 0x0A, 0x16, 0x24, 0x34, 0xE1, 0x25, 0xF1, 0x17, 0x18,
        0x19, 0x1A, 0x26, 0x27, 0x28, 0x29, 0x2A, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3A, 0x43, 0x44,
        0x45, 0x46, 0x47, 0x48, 0x49, 0x4A, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5A, 0x63,
        0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6A, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7A,
        0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8A, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97,
        0x98, 0x99, 0x9A, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6, 0xA7, 0xA8, 0xA9, 0xAA, 0xB2, 0xB3, 0xB4,
        0xB5, 0xB6, 0xB7, 0xB8, 0xB9, 0xBA, 0xC2, 0xC3, 0xC4, 0xC5, 0xC6, 0xC7, 0xC8, 0xC9, 0xCA,
        0xD2, 0xD3, 0xD4, 0xD5, 0xD6, 0xD7, 0xD8, 0xD9, 0xDA, 0xE2, 0xE3, 0xE4, 0xE5, 0xE6, 0xE7,
        0xE8, 0xE9, 0xEA, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7, 0xF8, 0xF9, 0xFA,
    ];
    let mut out = [0u8; 420];
    // Marker and length (everything after the marker: 418 bytes).
    out[0] = 0xFF;
    out[1] = 0xC4;
    out[2] = 0x01;
    out[3] = 0xA2;
    let mut at = 4;
    // (table class << 4 | id, counts per code length, values)
    let tables: [(u8, &[u8; 16], &[u8]); 4] = [
        (0x00, &DC_LUMA_BITS, &DC_VALUES),
        (0x10, &AC_LUMA_BITS, &AC_LUMA_VALUES),
        (0x01, &DC_CHROMA_BITS, &DC_VALUES),
        (0x11, &AC_CHROMA_BITS, &AC_CHROMA_VALUES),
    ];
    let mut t = 0;
    while t < tables.len() {
        let (class_id, bits, values) = tables[t];
        out[at] = class_id;
        at += 1;
        let mut i = 0;
        while i < 16 {
            out[at] = bits[i];
            at += 1;
            i += 1;
        }
        let mut i = 0;
        while i < values.len() {
            out[at] = values[i];
            at += 1;
            i += 1;
        }
        t += 1;
    }
    assert!(at == 420, "the DHT segment is 420 bytes");
    out
};

/// `jpeg` with the standard Huffman tables inserted before its first scan when it has none
/// (most UVC cameras send them that way). A JPEG this cannot walk is returned as it is, for
/// the decoder to reject.
fn with_huffman_tables(jpeg: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    use std::borrow::Cow;
    if !jpeg.starts_with(&[0xFF, 0xD8]) {
        return Cow::Borrowed(jpeg);
    }
    let mut i = 2;
    while i + 1 < jpeg.len() {
        if jpeg[i] != 0xFF {
            return Cow::Borrowed(jpeg);
        }
        let marker = jpeg[i + 1];
        match marker {
            // Fill byte before a marker.
            0xFF => i += 1,
            0xC4 => return Cow::Borrowed(jpeg),
            0xDA => {
                let mut out = Vec::with_capacity(jpeg.len() + STANDARD_DHT.len());
                out.extend_from_slice(&jpeg[..i]);
                out.extend_from_slice(&STANDARD_DHT);
                out.extend_from_slice(&jpeg[i..]);
                return Cow::Owned(out);
            }
            // Markers without a length.
            0x01 | 0xD0..=0xD7 => i += 2,
            _ => {
                let Some(len) = jpeg.get(i + 2..i + 4) else {
                    return Cow::Borrowed(jpeg);
                };
                i += 2 + usize::from(u16::from_be_bytes([len[0], len[1]]));
            }
        }
    }
    Cow::Borrowed(jpeg)
}

fn undecodable(reason: impl std::fmt::Display) -> FrameError {
    FrameError::Undecodable {
        reason: reason.to_string(),
    }
}

/// Decodes a JPEG to interleaved full-range Y, Cb, Cr (three bytes a pixel, chroma upsampled
/// to every pixel) or, for a greyscale JPEG, to luma alone. Returns the size and the bytes.
fn decode_ycbcr(jpeg: &[u8]) -> Result<(u32, u32, bool, Vec<u8>), FrameError> {
    use zune_jpeg::JpegDecoder;
    use zune_jpeg::zune_core::bytestream::ZCursor;
    use zune_jpeg::zune_core::colorspace::ColorSpace;
    use zune_jpeg::zune_core::options::DecoderOptions;

    let options = DecoderOptions::default()
        .set_max_width(MJPEG_MAX_WIDTH)
        .set_max_height(MJPEG_MAX_HEIGHT);
    let mut decoder = JpegDecoder::new_with_options(
        ZCursor::new(jpeg),
        options.jpeg_set_out_colorspace(ColorSpace::YCbCr),
    );
    decoder.decode_headers().map_err(undecodable)?;
    let grey = match decoder.input_colorspace() {
        Some(ColorSpace::YCbCr) => false,
        Some(ColorSpace::Luma) => true,
        other => return Err(undecodable(format!("unsupported colour space {other:?}"))),
    };
    if grey {
        // A fresh decoder, so nothing is left of the colour set-up of the first header pass.
        decoder = JpegDecoder::new_with_options(
            ZCursor::new(jpeg),
            options.jpeg_set_out_colorspace(ColorSpace::Luma),
        );
        decoder.decode_headers().map_err(undecodable)?;
    }
    let info = decoder
        .info()
        .ok_or_else(|| undecodable("no image information"))?;
    let (width, height) = (u32::from(info.width), u32::from(info.height));
    if width == 0 || height == 0 {
        return Err(FrameError::Empty { width, height });
    }
    let pixels = decoder.decode().map_err(undecodable)?;
    let channels = if grey { 1 } else { 3 };
    if pixels.len() < width as usize * height as usize * channels {
        return Err(undecodable("the decoder returned too few pixels"));
    }
    Ok((width, height, grey, pixels))
}

/// A camera's MJPEG frame to I420 (Camera spec §7.4): decoded by `zune-jpeg` to Y, Cb, Cr,
/// subsampled to 4:2:0 (each chroma sample the rounded mean of up to four pixels) and brought
/// from JPEG's full range to BT.601 limited range. 4:2:2 and 4:2:0 sources (and 4:4:4 or
/// greyscale) decode; frames without Huffman tables get the standard ones. A frame that does
/// not decode is [`FrameError::Undecodable`], never a panic: the caller drops it and counts it.
pub fn mjpeg_to_i420(jpeg: &[u8], timestamp_us: i64) -> Result<VideoFrame, FrameError> {
    let jpeg = with_huffman_tables(jpeg);
    // The decoder is fuzzed upstream, but a camera's bytes must never take the client down.
    let decoded = std::panic::catch_unwind(|| decode_ycbcr(&jpeg))
        .map_err(|_| undecodable("the decoder panicked"))??;
    let (width, height, grey, pixels) = decoded;
    let (w, h) = (width as usize, height as usize);
    let (cw, ch) = (half(width) as usize, half(height) as usize);
    if grey {
        let y = pixels[..w * h]
            .iter()
            .map(|b| LIMITED_Y[usize::from(*b)])
            .collect();
        let neutral = vec![128u8; cw * ch];
        return Ok(VideoFrame::i420(
            width,
            height,
            timestamp_us,
            y,
            neutral.clone(),
            neutral,
        ));
    }
    let pixels = &pixels[..w * h * 3];
    let mut y = vec![0u8; w * h];
    let mut u = vec![0u8; cw * ch];
    let mut v = vec![0u8; cw * ch];
    let limited = |sum: u16| LIMITED_C[usize::from((sum + 2) >> 2)];
    // One pass per pair of rows: both rows' luma, then their chroma, two pixels at a time.
    for cr in 0..ch {
        let (r0, r1) = (cr * 2, (cr * 2 + 1).min(h - 1));
        let top = &pixels[r0 * w * 3..(r0 + 1) * w * 3];
        let bottom = &pixels[r1 * w * 3..(r1 + 1) * w * 3];
        for (row, src) in [(r0, top), (r1, bottom)] {
            let dst = &mut y[row * w..(row + 1) * w];
            for (out, px) in dst.iter_mut().zip(src.as_chunks::<3>().0) {
                *out = LIMITED_Y[usize::from(px[0])];
            }
        }
        let (urow, vrow) = (
            &mut u[cr * cw..(cr + 1) * cw],
            &mut v[cr * cw..(cr + 1) * cw],
        );
        let (top_pairs, top_rest) = top.as_chunks::<6>();
        let (bottom_pairs, bottom_rest) = bottom.as_chunks::<6>();
        let pairs = top_pairs.iter().zip(bottom_pairs);
        for (((a, b), du), dv) in pairs.zip(urow.iter_mut()).zip(vrow.iter_mut()) {
            let sum = |k: usize| {
                u16::from(a[k]) + u16::from(a[k + 3]) + u16::from(b[k]) + u16::from(b[k + 3])
            };
            *du = limited(sum(1));
            *dv = limited(sum(2));
        }
        // An odd last column: its one pixel counts twice, as the edge of `packed_to_i420`.
        if let ([_, tu, tv], [_, bu, bv]) = (top_rest, bottom_rest) {
            let sum = |t: u8, b: u8| 2 * (u16::from(t) + u16::from(b));
            urow[cw - 1] = limited(sum(*tu, *bu));
            vrow[cw - 1] = limited(sum(*tv, *bv));
        }
    }
    Ok(VideoFrame::i420(width, height, timestamp_us, y, u, v))
}
