//! A delivered camera buffer of a known [`PixelLayout`] to an I420 [`VideoFrame`] (Camera
//! spec §7.4): the conversion happens on the back end's capture thread, so that one I420
//! frame serves the frame bus, the encoder and the preview. Pure, tested on every OS. A
//! buffer that is too small, a stride shorter than a row or an MJPEG frame that does not
//! decode is a [`FrameError`], never a panic: the back end drops the frame and counts it.

use fluxer_video::convert::{mjpeg_to_i420, nv12_to_i420, to_i420 as any_to_i420, yuyv_to_i420};
use fluxer_video::{FrameData, FrameError, VideoFrame};

use super::format::PixelLayout;

/// `data`, a `width` × `height` buffer in `layout` whose rows are `stride` bytes apart (the
/// luma rows for the planar layouts; ignored for MJPEG, whose size is the JPEG's), as an
/// I420 frame stamped `timestamp_us`. Chroma rows of NV12 are `stride` apart too; those of
/// I420 half of it (rounded up), as V4L2's `YU12` lays them out.
pub fn to_i420(
    layout: PixelLayout,
    width: u32,
    height: u32,
    stride: u32,
    data: &[u8],
    timestamp_us: i64,
) -> Result<VideoFrame, FrameError> {
    if layout == PixelLayout::Mjpeg {
        return mjpeg_to_i420(data, timestamp_us);
    }
    if width == 0 || height == 0 {
        return Err(FrameError::Empty { width, height });
    }
    let too_small = || FrameError::PlaneTooSmall {
        plane: 0,
        width,
        height,
    };
    match layout {
        PixelLayout::Yuyv => yuyv_to_i420(width, height, stride, data, timestamp_us),
        PixelLayout::Uyvy => {
            // `U Y0 V Y1` → `Y0 U Y1 V`: swap each byte pair.
            let swapped: Vec<u8> = data
                .as_chunks::<2>()
                .0
                .iter()
                .flat_map(|&[u, y]| [y, u])
                .collect();
            yuyv_to_i420(width, height, stride, &swapped, timestamp_us)
        }
        PixelLayout::Nv12 => {
            let luma = u64::from(stride) * u64::from(height);
            if stride < width || (data.len() as u64) < luma {
                return Err(too_small());
            }
            let luma = luma as usize;
            let frame = VideoFrame {
                width,
                height,
                timestamp_us,
                data: FrameData::Nv12 {
                    y: data[..luma].into(),
                    uv: data[luma..].into(),
                    strides: [stride, stride],
                },
            };
            nv12_to_i420(&frame)
        }
        PixelLayout::I420 => {
            let chroma_stride = stride.div_ceil(2);
            let luma = u64::from(stride) * u64::from(height);
            let chroma = u64::from(chroma_stride) * u64::from(height.div_ceil(2));
            if stride < width || (data.len() as u64) < luma + 2 * chroma {
                return Err(too_small());
            }
            let (luma, chroma) = (luma as usize, chroma as usize);
            let frame = VideoFrame {
                width,
                height,
                timestamp_us,
                data: FrameData::I420 {
                    y: data[..luma].into(),
                    u: data[luma..luma + chroma].into(),
                    v: data[luma + chroma..luma + 2 * chroma].into(),
                    strides: [stride, chroma_stride, chroma_stride],
                },
            };
            any_to_i420(&frame)
        }
        PixelLayout::Other(fourcc) => Err(FrameError::Undecodable {
            reason: format!("unsupported pixel layout {}", fourcc_text(fourcc)),
        }),
        PixelLayout::Mjpeg => mjpeg_to_i420(data, timestamp_us),
    }
}

/// A FourCC as text (`H264`), its printable characters only.
fn fourcc_text(fourcc: u32) -> String {
    fourcc
        .to_le_bytes()
        .iter()
        .map(|&b| {
            if b.is_ascii_graphic() {
                char::from(b)
            } else {
                '?'
            }
        })
        .collect()
}
