//! Why playback failed.

use std::ffi::CStr;

use rsmpeg::ffi;
use thiserror::Error;

/// Why a player stopped. The text never holds a URL or a path: the player only ever sees
/// bytes, and I/O errors are reduced to their kind.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum PlaybackError {
    /// The bytes are not a media file FFmpeg can open (corrupt, truncated, not media).
    #[error("cannot open the media: {0}")]
    Open(String),
    /// A container, codec or limit this player does not handle.
    #[error("unsupported media: {0}")]
    Unsupported(String),
    /// The byte source failed.
    #[error("cannot read the media: {0}")]
    Io(String),
    /// The stream could not be decoded.
    #[error("cannot decode the media: {0}")]
    Decode(String),
}

/// FFmpeg's text for an error code.
pub(crate) fn av_error(code: i32) -> String {
    let mut buf = [0 as std::ffi::c_char; ffi::AV_ERROR_MAX_STRING_SIZE as usize];
    // SAFETY: the buffer is as large as FFmpeg's documented maximum and NUL-terminated by it.
    let ret = unsafe { ffi::av_strerror(code, buf.as_mut_ptr(), buf.len()) };
    if ret < 0 {
        return format!("error {code}");
    }
    // SAFETY: `av_strerror` wrote a NUL-terminated string into `buf`.
    unsafe { CStr::from_ptr(buf.as_ptr()) }
        .to_string_lossy()
        .into_owned()
}
