//! Stream preview thumbnails: a frame to a JPEG within the original's budget.
//!
//! The loop is `buildPreviewBlobFromSource` of the fork
//! (`fluxer_app/src/features/voice/components/voice_participant_tile/previewEncoding.ts:48-79`,
//! constants in `packages/constants/src/StreamConstants.ts`): the longest side at most 640 px,
//! JPEG quality 0.7, then 0.55 and 0.4; once at 0.4, the size limit shrinks by × 0.8 per
//! attempt (not below 160 px); at most 6 attempts; the result at most 1 000 000 bytes, the
//! server's limit (spec §3.6). Frames are never upscaled.

use image::ExtendedColorType;
use image::codecs::jpeg::JpegEncoder;
use thiserror::Error;

use crate::convert::to_rgba;
use crate::frame::{FrameData, FrameError, VideoFrame};
use crate::scale::{area_downscale, area_packed_exact};

/// Why no preview JPEG could be made.
#[derive(Debug, Error)]
pub enum JpegError {
    #[error("unusable frame: {0}")]
    Frame(#[from] FrameError),
    #[error("JPEG encoder failed: {0}")]
    Encode(String),
    #[error("no preview within {max_bytes} bytes after {attempts} attempts (smallest {smallest})")]
    OverBudget {
        attempts: u32,
        max_bytes: usize,
        smallest: usize,
    },
}

/// The limits of the preview loop. [`Default`] is the original's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewBudget {
    /// `STREAM_PREVIEW_MAX_BYTES`.
    pub max_bytes: usize,
    /// `STREAM_PREVIEW_MAX_DIMENSION_PX`: the longest side of the first attempts.
    pub max_dimension: u32,
    /// `STREAM_PREVIEW_MIN_DIMENSION_PX`: the size limit never shrinks below this.
    pub min_dimension: u32,
    /// `STREAM_PREVIEW_ENCODE_ATTEMPTS`.
    pub attempts: u32,
    /// `STREAM_PREVIEW_JPEG_QUALITY_START`, `_MIN` and `_STEP`, in percent.
    pub quality_start: u8,
    pub quality_min: u8,
    pub quality_step: u8,
    /// `STREAM_PREVIEW_DIMENSION_SCALE_STEP`, in percent.
    pub dimension_scale_percent: u32,
}

impl Default for PreviewBudget {
    fn default() -> Self {
        PreviewBudget {
            max_bytes: 1_000_000,
            max_dimension: 640,
            min_dimension: 160,
            attempts: 6,
            quality_start: 70,
            quality_min: 40,
            quality_step: 15,
            dimension_scale_percent: 80,
        }
    }
}

/// `getScaledDimensions`: fit the longest side into `max`, rounding, never upscaling.
fn scaled(width: u32, height: u32, max: u32) -> (u32, u32) {
    if width <= max && height <= max {
        return (width, height);
    }
    let longest = u64::from(width.max(height));
    let round = |n: u32| ((u64::from(n) * u64::from(max) + longest / 2) / longest).max(1) as u32;
    (round(width), round(height))
}

fn encode(rgba: &[u8], width: u32, height: u32, quality: u8) -> Result<Vec<u8>, JpegError> {
    let rgb: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|px| [px[0], px[1], px[2]])
        .collect();
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, quality)
        .encode(&rgb, width, height, ExtendedColorType::Rgb8)
        .map_err(|e| JpegError::Encode(e.to_string()))?;
    Ok(out)
}

/// A preview JPEG of `frame` within the original's budget ([`PreviewBudget::default`]).
pub fn preview_jpeg(frame: &VideoFrame) -> Result<Vec<u8>, JpegError> {
    preview_jpeg_with(frame, &PreviewBudget::default())
}

/// A preview JPEG of `frame` within `budget`.
pub fn preview_jpeg_with(frame: &VideoFrame, budget: &PreviewBudget) -> Result<Vec<u8>, JpegError> {
    frame.validate()?;
    let (width, height) = (frame.width, frame.height);
    // One cheap pass down to twice the largest attempt, so a 4K frame is never converted to
    // RGBA at full size; every attempt then scales from this source.
    let limit = budget.max_dimension.max(1).saturating_mul(2);
    let source = to_rgba(&area_downscale(frame, limit, limit))?;
    let FrameData::Rgba { data, stride } = &source.data else {
        unreachable!("to_rgba returns RGBA");
    };

    let mut quality = budget.quality_start.clamp(1, 100);
    let quality_min = budget.quality_min.clamp(1, 100);
    let mut max_dimension = budget.max_dimension.max(1);
    let mut smallest = usize::MAX;
    for _ in 0..budget.attempts {
        let (w, h) = scaled(width, height, max_dimension);
        let jpeg = if (w, h) == (source.width, source.height) {
            encode(&data[..], w, h, quality)?
        } else {
            let pixels = area_packed_exact(data, *stride, (source.width, source.height), (w, h));
            encode(&pixels, w, h, quality)?
        };
        if jpeg.len() <= budget.max_bytes {
            return Ok(jpeg);
        }
        smallest = smallest.min(jpeg.len());
        if quality > quality_min {
            quality = quality.saturating_sub(budget.quality_step).max(quality_min);
        } else if max_dimension > budget.min_dimension {
            let next =
                (u64::from(max_dimension) * u64::from(budget.dimension_scale_percent) + 50) / 100;
            max_dimension = (next as u32).max(budget.min_dimension);
        }
    }
    Err(JpegError::OverBudget {
        attempts: budget.attempts,
        max_bytes: budget.max_bytes,
        smallest,
    })
}
