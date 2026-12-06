//! A delivered camera buffer of a known [`PixelLayout`] to an I420 [`VideoFrame`] (Camera
//! spec §7.4): the conversion happens on the back end's capture thread, so that one I420
//! frame serves the frame bus, the encoder and the preview. Pure, tested on every OS. A
//! buffer that is too small, a stride shorter than a row or an MJPEG frame that does not
//! decode is a [`FrameError`], never a panic: the back end drops the frame and counts it.

use flaxative_video::convert::{mjpeg_to_i420, nv12_to_i420, to_i420 as any_to_i420, yuyv_to_i420};
use flaxative_video::{FrameData, FrameError, VideoFrame};

use super::format::{BayerOrder, PixelLayout};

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
        // `Y0 V Y1 U` and `V Y0 U Y1` → `Y0 U Y1 V`.
        PixelLayout::Yvyu => packed_422(width, height, stride, data, timestamp_us, [0, 3, 2, 1]),
        PixelLayout::Vyuy => packed_422(width, height, stride, data, timestamp_us, [1, 2, 3, 0]),
        PixelLayout::Nv21 => {
            let luma = u64::from(stride) * u64::from(height);
            if stride < width || (data.len() as u64) < luma {
                return Err(too_small());
            }
            let luma = luma as usize;
            // `V U` pairs → `U V`.
            let uv: Vec<u8> = data[luma..]
                .as_chunks::<2>()
                .0
                .iter()
                .flat_map(|&[v, u]| [u, v])
                .collect();
            let frame = VideoFrame {
                width,
                height,
                timestamp_us,
                data: FrameData::Nv12 {
                    y: data[..luma].into(),
                    uv: uv.into(),
                    strides: [stride, stride],
                },
            };
            nv12_to_i420(&frame)
        }
        PixelLayout::P010 => p010_to_i420(width, height, stride, data, timestamp_us),
        PixelLayout::Grey => {
            let needed = u64::from(stride) * u64::from(height - 1) + u64::from(width);
            if stride < width || (data.len() as u64) < needed {
                return Err(too_small());
            }
            let (w, stride) = (width as usize, stride as usize);
            let y: Vec<u8> = (0..height as usize)
                .flat_map(|row| &data[row * stride..row * stride + w])
                .copied()
                .collect();
            let chroma = (width.div_ceil(2) * height.div_ceil(2)) as usize;
            Ok(VideoFrame::i420(
                width,
                height,
                timestamp_us,
                y,
                vec![128; chroma],
                vec![128; chroma],
            ))
        }
        PixelLayout::Rgb24 => packed_rgb(width, height, stride, data, timestamp_us, 3, [2, 1, 0]),
        PixelLayout::Bgr24 => packed_rgb(width, height, stride, data, timestamp_us, 3, [0, 1, 2]),
        PixelLayout::Bgrx => packed_rgb(width, height, stride, data, timestamp_us, 4, [0, 1, 2]),
        PixelLayout::Bayer(order) => {
            bayer_to_i420(width, height, stride, data, timestamp_us, order)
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
        PixelLayout::I420 | PixelLayout::Yv12 => {
            let chroma_stride = stride.div_ceil(2);
            let luma = u64::from(stride) * u64::from(height);
            let chroma = u64::from(chroma_stride) * u64::from(height.div_ceil(2));
            if stride < width || (data.len() as u64) < luma + 2 * chroma {
                return Err(too_small());
            }
            let (luma, chroma) = (luma as usize, chroma as usize);
            let first = &data[luma..luma + chroma];
            let second = &data[luma + chroma..luma + 2 * chroma];
            // YV12 stores V before U.
            let (u, v) = if layout == PixelLayout::Yv12 {
                (second, first)
            } else {
                (first, second)
            };
            let frame = VideoFrame {
                width,
                height,
                timestamp_us,
                data: FrameData::I420 {
                    y: data[..luma].into(),
                    u: u.into(),
                    v: v.into(),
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

/// Packed 4:2:2 whose four bytes per two pixels are `Y0 U Y1 V` at the indices `order`
/// gives, rows `stride` apart, to I420 (through [`yuyv_to_i420`]).
fn packed_422(
    width: u32,
    height: u32,
    stride: u32,
    data: &[u8],
    timestamp_us: i64,
    order: [usize; 4],
) -> Result<VideoFrame, FrameError> {
    let row_bytes = u64::from(width.div_ceil(2)) * 4;
    let needed = u64::from(stride) * u64::from(height - 1) + row_bytes;
    if u64::from(stride) < row_bytes || (data.len() as u64) < needed {
        return Err(FrameError::PlaneTooSmall {
            plane: 0,
            width,
            height,
        });
    }
    let (stride, row_bytes) = (stride as usize, row_bytes as usize);
    let mut packed = Vec::with_capacity(row_bytes * height as usize);
    for row in 0..height as usize {
        for group in data[row * stride..row * stride + row_bytes]
            .as_chunks::<4>()
            .0
        {
            packed.extend(order.map(|index| group[index]));
        }
    }
    yuyv_to_i420(width, height, row_bytes as u32, &packed, timestamp_us)
}

/// Packed RGB of `bytes` bytes a pixel, with blue, green and red at the indices `bgr`, rows
/// `stride` apart, to I420 (through BGRA).
fn packed_rgb(
    width: u32,
    height: u32,
    stride: u32,
    data: &[u8],
    timestamp_us: i64,
    bytes: usize,
    bgr: [usize; 3],
) -> Result<VideoFrame, FrameError> {
    let row_bytes = u64::from(width) * bytes as u64;
    let needed = u64::from(stride) * u64::from(height - 1) + row_bytes;
    if u64::from(stride) < row_bytes || (data.len() as u64) < needed {
        return Err(FrameError::PlaneTooSmall {
            plane: 0,
            width,
            height,
        });
    }
    let (stride, row_bytes) = (stride as usize, row_bytes as usize);
    let mut bgra = Vec::with_capacity(width as usize * 4 * height as usize);
    for row in 0..height as usize {
        for pixel in data[row * stride..row * stride + row_bytes].chunks_exact(bytes) {
            bgra.extend_from_slice(&[pixel[bgr[0]], pixel[bgr[1]], pixel[bgr[2]], 255]);
        }
    }
    any_to_i420(&VideoFrame {
        width,
        height,
        timestamp_us,
        data: FrameData::Bgra {
            data: bgra.into(),
            stride: width * 4,
        },
    })
}

/// 8-bit Bayer data in `order`, rows `stride` apart, to I420: each 2 × 2 block gives its
/// red, the mean of its greens and its blue to its four pixels (a frame with an odd width or
/// height repeats the last block's colour in its last column or row). At least 2 × 2.
fn bayer_to_i420(
    width: u32,
    height: u32,
    stride: u32,
    data: &[u8],
    timestamp_us: i64,
    order: BayerOrder,
) -> Result<VideoFrame, FrameError> {
    let needed = u64::from(stride) * u64::from(height - 1) + u64::from(width);
    if width < 2 || height < 2 || stride < width || (data.len() as u64) < needed {
        return Err(FrameError::PlaneTooSmall {
            plane: 0,
            width,
            height,
        });
    }
    let (w, h, stride) = (width as usize, height as usize, stride as usize);
    let (red, blue) = order.red_blue();
    // The block whose colour a pixel takes: the one it is in, or the last whole one (an
    // even offset, so that the colour order holds).
    let block_of = |at: usize, len: usize| (at / 2 * 2).min((len - 2) / 2 * 2);
    let mut bgra = vec![0u8; w * h * 4];
    for row in 0..h {
        let top = block_of(row, h);
        for col in 0..w {
            let left = block_of(col, w);
            let cell = |index: usize| data[(top + index / 2) * stride + left + index % 2];
            let greens = (0..4).filter(|&index| index != red && index != blue);
            let green = greens
                .map(|index| u16::from(cell(index)))
                .sum::<u16>()
                .div_ceil(2);
            let at = (row * w + col) * 4;
            bgra[at..at + 4].copy_from_slice(&[cell(blue), green as u8, cell(red), 255]);
        }
    }
    any_to_i420(&VideoFrame {
        width,
        height,
        timestamp_us,
        data: FrameData::Bgra {
            data: bgra.into(),
            stride: width * 4,
        },
    })
}

/// P010 (semi-planar 4:2:0, 16-bit little-endian samples with the 10 bits at the top; both
/// planes' rows `stride` bytes apart) to I420, keeping each sample's top 8 bits.
fn p010_to_i420(
    width: u32,
    height: u32,
    stride: u32,
    data: &[u8],
    timestamp_us: i64,
) -> Result<VideoFrame, FrameError> {
    let (cw, ch) = (width.div_ceil(2), height.div_ceil(2));
    let luma = u64::from(stride) * u64::from(height);
    let chroma_row = u64::from(cw) * 4;
    let needed = luma + u64::from(stride) * u64::from(ch - 1) + chroma_row;
    if u64::from(stride) < u64::from(width) * 2
        || u64::from(stride) < chroma_row
        || (data.len() as u64) < needed
    {
        return Err(FrameError::PlaneTooSmall {
            plane: 0,
            width,
            height,
        });
    }
    let (w, stride, luma) = (width as usize, stride as usize, luma as usize);
    // The high byte of each little-endian sample.
    let mut y = Vec::with_capacity(w * height as usize);
    for row in 0..height as usize {
        let samples = &data[row * stride..row * stride + w * 2];
        y.extend(samples.as_chunks::<2>().0.iter().map(|&[_, high]| high));
    }
    let mut u = Vec::with_capacity((cw * ch) as usize);
    let mut v = Vec::with_capacity((cw * ch) as usize);
    for row in 0..ch as usize {
        let start = luma + row * stride;
        for pair in data[start..start + cw as usize * 4].as_chunks::<4>().0 {
            u.push(pair[1]);
            v.push(pair[3]);
        }
    }
    Ok(VideoFrame::i420(width, height, timestamp_us, y, u, v))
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
