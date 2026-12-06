//! ThumbHash placeholders of attachments and embeds (the `placeholder` field: the standard
//! base64 of a ThumbHash, as `fork:fluxer_media_proxy/src/media_process/placeholder.rs`
//! writes it).
//!
//! The decoder is pure computation, so it lives in the UI
//! (`flaxative_ui::images::placeholder_from_thumbhash`), which draws placeholders without going
//! through a loader; this is the same function for the runtime and for tests.

use image::RgbaImage;

/// The picture (at most 32 x 32 pixels, the media's aspect ratio) of a base64 ThumbHash;
/// `None` for anything that is not one. Never panics.
#[must_use]
pub fn decode(base64: &str) -> Option<RgbaImage> {
    flaxative_ui::images::placeholder_from_thumbhash(base64)
}
