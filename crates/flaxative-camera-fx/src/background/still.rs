//! A still background: a picture decoded once, cover-fitted and converted to I420 once per
//! frame size (plan Decision 5).

use std::io::Cursor;
use std::time::Duration;

use image::{ImageFormat, ImageReader, Limits, RgbaImage};

use super::{BackgroundError, BackgroundSource, MAX_EDGE, MAX_PIXELS, covered, frame_size_ok};
use crate::Planes;

/// A still picture (JPEG, PNG, the first frame of a GIF or WebP) as a background.
pub struct Still {
    rgba: RgbaImage,
    /// The planes of the last size asked for.
    cached: Option<Planes>,
}

impl std::fmt::Debug for Still {
    // The size only: never pixels (spec §12).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Still")
            .field("width", &self.rgba.width())
            .field("height", &self.rgba.height())
            .finish_non_exhaustive()
    }
}

/// The picture's format from its first bytes, if it is one the gallery takes.
fn sniff(bytes: &[u8]) -> Result<ImageFormat, BackgroundError> {
    let format = image::guess_format(bytes).map_err(|_| BackgroundError::Unsupported)?;
    match format {
        ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::Gif | ImageFormat::WebP => Ok(format),
        _ => Err(BackgroundError::Unsupported),
    }
}

impl Still {
    /// Decodes `bytes`. The size is read from the header first: an edge over [`MAX_EDGE`] or
    /// more than [`MAX_PIXELS`] pixels is refused before any pixel is decoded.
    pub fn decode(bytes: &[u8]) -> Result<Self, BackgroundError> {
        let format = sniff(bytes)?;
        // The header only, without the decoder's own allocation limit (which would refuse a
        // huge picture as undecodable before we could call it too large); nothing is decoded.
        let mut header = ImageReader::with_format(Cursor::new(bytes), format);
        header.no_limits();
        let (width, height) = header
            .into_dimensions()
            .map_err(|_| BackgroundError::Undecodable)?;
        if width > MAX_EDGE
            || height > MAX_EDGE
            || u64::from(width) * u64::from(height) > MAX_PIXELS
        {
            return Err(BackgroundError::TooLarge { width, height });
        }
        if width == 0 || height == 0 {
            return Err(BackgroundError::Undecodable);
        }
        let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
        let mut limits = Limits::default();
        limits.max_image_width = Some(MAX_EDGE);
        limits.max_image_height = Some(MAX_EDGE);
        reader.limits(limits);
        let picture = reader.decode().map_err(|_| BackgroundError::Undecodable)?;
        let rgba = picture.into_rgba8();
        if rgba.width() == 0 || rgba.height() == 0 {
            return Err(BackgroundError::Undecodable);
        }
        Ok(Still { rgba, cached: None })
    }

    /// The picture's size in pixels.
    pub fn size(&self) -> (u32, u32) {
        self.rgba.dimensions()
    }
}

impl BackgroundSource for Still {
    fn frame(&mut self, _at: Duration, width: u32, height: u32) -> Option<Planes> {
        if !frame_size_ok(width, height) {
            return None;
        }
        if let Some(planes) = &self.cached
            && (planes.width(), planes.height()) == (width, height)
        {
            return Some(planes.clone());
        }
        let planes = covered(&self.rgba, width, height)?;
        self.cached = Some(planes.clone());
        Some(planes)
    }
}
