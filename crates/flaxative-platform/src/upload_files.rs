//! Reading a file the user picked, dropped or pasted for an upload: its size and content
//! type up front, then its bytes as a stream of 1 MiB chunks, so a large attachment is never
//! held in memory whole.
//!
//! The content type follows the browser's `File.type`, which is what the web app sends: the
//! file's extension decides; a file without a known extension (a pasted screenshot saved as
//! `image`, a download without one) is recognised by its first bytes; otherwise it is
//! `application/octet-stream`.
//!
//! Errors carry the system's message only, never the path: paths are not logged.

use std::fs::File;
use std::io::{self, Read as _};
use std::path::Path;

use bytes::Bytes;
use flaxative_ui::files::FileError;
use futures_util::Stream;
use tokio::io::AsyncReadExt as _;

/// The size of each chunk of the stream (the last one may be shorter).
pub const CHUNK_SIZE: usize = 1024 * 1024;

/// The content type when neither the extension nor the first bytes tell.
pub const OCTET_STREAM: &str = "application/octet-stream";

/// How many bytes are read up front to recognise a file without a known extension.
const SNIFF_BYTES: usize = 64;

/// Opens the file at `path`: its size, its content type and a stream of its bytes in
/// [`CHUNK_SIZE`] chunks.
///
/// The stream reads on the tokio runtime that polls it, and stops after `size` bytes: a file
/// that grows meanwhile is cut at the size reported, one that shrinks ends with an
/// `UnexpectedEof` error.
///
/// # Errors
///
/// [`FileError::Io`] when the file cannot be opened or is not a regular file.
pub fn open(
    path: impl AsRef<Path>,
) -> Result<
    (
        u64,
        String,
        impl Stream<Item = io::Result<Bytes>> + Send + 'static,
    ),
    FileError,
> {
    let path = path.as_ref();
    let io_error = |error: io::Error| FileError::Io(error.to_string());
    let mut file = File::open(path).map_err(io_error)?;
    let metadata = file.metadata().map_err(io_error)?;
    if !metadata.is_file() {
        return Err(FileError::Io("not a regular file".to_owned()));
    }
    let size = metadata.len();
    let content_type = match content_type_from_extension(path) {
        Some(content_type) => content_type.to_owned(),
        None => {
            let mut head = Vec::with_capacity(SNIFF_BYTES);
            (&mut file)
                .take(SNIFF_BYTES as u64)
                .read_to_end(&mut head)
                .map_err(io_error)?;
            content_type_from_magic(&head)
                .unwrap_or(OCTET_STREAM)
                .to_owned()
        }
    };
    // The stream starts at the beginning, whatever was sniffed.
    let file = File::open(path).map_err(io_error)?;
    Ok((
        size,
        content_type,
        chunks(tokio::fs::File::from_std(file), size),
    ))
}

/// The bytes of `file`, `size` of them, in [`CHUNK_SIZE`] chunks.
fn chunks(file: tokio::fs::File, size: u64) -> impl Stream<Item = io::Result<Bytes>> + Send {
    futures_util::stream::try_unfold((file, size), |(mut file, remaining)| async move {
        if remaining == 0 {
            return Ok(None);
        }
        let want = usize::try_from(remaining).map_or(CHUNK_SIZE, |left| left.min(CHUNK_SIZE));
        let mut chunk = vec![0; want];
        let mut filled = 0;
        while filled < want {
            match file.read(&mut chunk[filled..]).await? {
                0 => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "the file became shorter while it was read",
                    ));
                }
                read => filled += read,
            }
        }
        Ok(Some((Bytes::from(chunk), (file, remaining - want as u64))))
    })
}

/// The content type of a file name's extension, for the types people send in a chat.
#[must_use]
pub fn content_type_from_extension(path: &Path) -> Option<&'static str> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match extension.as_str() {
        "png" | "apng" => "image/png",
        "jpg" | "jpeg" | "jfif" | "pjpeg" | "pjp" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "svg" => "image/svg+xml",
        "tif" | "tiff" => "image/tiff",
        "heic" => "image/heic",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "avi" => "video/x-msvideo",
        "mp3" => "audio/mpeg",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "txt" | "log" => "text/plain",
        "md" => "text/markdown",
        "csv" => "text/csv",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" | "mjs" => "text/javascript",
        "json" => "application/json",
        "xml" => "application/xml",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "gz" => "application/gzip",
        "7z" => "application/x-7z-compressed",
        "tar" => "application/x-tar",
        _ => return None,
    })
}

/// The content type recognised from a file's first bytes.
#[must_use]
pub fn content_type_from_magic(head: &[u8]) -> Option<&'static str> {
    let starts = |magic: &[u8]| head.starts_with(magic);
    let at = |offset: usize, magic: &[u8]| {
        head.get(offset..)
            .is_some_and(|rest| rest.starts_with(magic))
    };
    Some(if starts(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if starts(b"\xff\xd8\xff") {
        "image/jpeg"
    } else if starts(b"GIF87a") || starts(b"GIF89a") {
        "image/gif"
    } else if starts(b"RIFF") && at(8, b"WEBP") {
        "image/webp"
    } else if starts(b"RIFF") && at(8, b"WAVE") {
        "audio/wav"
    } else if at(4, b"ftypavif") {
        "image/avif"
    } else if at(4, b"ftypM4A") {
        "audio/mp4"
    } else if at(4, b"ftypqt") {
        "video/quicktime"
    } else if at(4, b"ftyp") {
        "video/mp4"
    } else if starts(b"\x1a\x45\xdf\xa3") {
        "video/webm"
    } else if starts(b"OggS") {
        "audio/ogg"
    } else if starts(b"fLaC") {
        "audio/flac"
    } else if starts(b"ID3") || starts(b"\xff\xfb") || starts(b"\xff\xf3") || starts(b"\xff\xf2") {
        "audio/mpeg"
    } else if starts(b"%PDF-") {
        "application/pdf"
    } else if starts(b"PK\x03\x04") {
        "application/zip"
    } else if starts(b"\x1f\x8b") {
        "application/gzip"
    } else if starts(b"BM") && head.len() >= 14 {
        "image/bmp"
    } else {
        return None;
    })
}
