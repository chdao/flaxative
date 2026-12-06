//! `upload_files::open`: the size up front, the file in 1 MiB chunks, the content type from
//! the extension then the first bytes, and errors (never panics) for what cannot be read.

use std::path::Path;

use flaxative_platform::upload_files::{self, CHUNK_SIZE};
use flaxative_ui::files::FileError;
use futures_util::StreamExt;

const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
const GIF_MAGIC: &[u8] = b"GIF89a\x01\0\x01\0";
const PDF_MAGIC: &[u8] = b"%PDF-1.7\n";
const WEBP_MAGIC: &[u8] = b"RIFF\x24\0\0\0WEBPVP8 ";

fn write(dir: &Path, name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, bytes).expect("write fixture file");
    path
}

#[tokio::test]
async fn upload_stream_reads_in_1mib_chunks_and_reports_size() {
    assert_eq!(CHUNK_SIZE, 1024 * 1024);
    let dir = tempfile::tempdir().expect("temp dir");
    // Two and a half chunks of a pattern that shows misordered or dropped bytes.
    let len = CHUNK_SIZE * 5 / 2;
    #[allow(clippy::cast_possible_truncation)]
    let contents: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
    let path = write(dir.path(), "big.bin", &contents);

    let (size, _content_type, stream) = upload_files::open(&path).expect("opens");
    assert_eq!(size, len as u64);

    let chunks: Vec<_> = stream
        .map(|chunk| chunk.expect("chunk reads"))
        .collect()
        .await;
    let sizes: Vec<usize> = chunks.iter().map(bytes::Bytes::len).collect();
    assert_eq!(sizes, [CHUNK_SIZE, CHUNK_SIZE, CHUNK_SIZE / 2]);
    assert_eq!(chunks.concat(), contents);
}

#[tokio::test]
async fn an_empty_file_is_size_zero_and_no_chunks() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = write(dir.path(), "empty.txt", b"");
    let (size, content_type, stream) = upload_files::open(&path).expect("opens");
    assert_eq!(size, 0);
    assert_eq!(content_type, "text/plain");
    assert_eq!(stream.count().await, 0);
}

#[tokio::test]
async fn content_type_by_extension_then_magic() {
    let dir = tempfile::tempdir().expect("temp dir");
    let cases: [(&str, &[u8], &str); 12] = [
        // The extension decides, whatever the bytes say (as the browser's `File.type`).
        ("photo.png", PNG_MAGIC, "image/png"),
        ("photo.JPG", PNG_MAGIC, "image/jpeg"),
        ("clip.webm", b"\x1a\x45\xdf\xa3", "video/webm"),
        ("notes.txt", PNG_MAGIC, "text/plain"),
        ("icon.svg", b"<svg/>", "image/svg+xml"),
        ("song.mp3", b"ID3", "audio/mpeg"),
        // Unknown or missing extension: the first bytes.
        ("screenshot", PNG_MAGIC, "image/png"),
        ("anim.dat", GIF_MAGIC, "image/gif"),
        ("doc", PDF_MAGIC, "application/pdf"),
        ("sticker.bin", WEBP_MAGIC, "image/webp"),
        // Neither tells.
        ("blob", b"\0\x01\x02\x03", "application/octet-stream"),
        ("tiny", b"", "application/octet-stream"),
    ];
    for (name, bytes, expected) in cases {
        let path = write(dir.path(), name, bytes);
        let (_, content_type, _) = upload_files::open(&path).expect("opens");
        assert_eq!(content_type, expected, "{name}");
    }
}

#[tokio::test]
async fn missing_file_is_error_not_panic() {
    let dir = tempfile::tempdir().expect("temp dir");
    let missing = dir.path().join("gone.png");
    assert!(matches!(
        upload_files::open(&missing),
        Err(FileError::Io(_))
    ));
    // A directory is not a file to upload either.
    assert!(matches!(
        upload_files::open(dir.path()),
        Err(FileError::Io(_))
    ));
}

#[tokio::test]
async fn the_error_message_names_no_path() {
    let dir = tempfile::tempdir().expect("temp dir");
    let missing = dir.path().join("secret-name.png");
    let Err(FileError::Io(message)) = upload_files::open(&missing) else {
        panic!("expected an I/O error");
    };
    assert!(!message.contains("secret-name"), "{message}");
}

#[tokio::test]
async fn a_file_that_shrinks_while_streaming_is_an_error() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = write(dir.path(), "shrinks.bin", &vec![7; CHUNK_SIZE + 10]);
    let (size, _, stream) = upload_files::open(&path).expect("opens");
    std::fs::write(&path, b"short").expect("truncate");
    let results: Vec<_> = stream.collect().await;
    assert_eq!(size, (CHUNK_SIZE + 10) as u64);
    assert!(
        results.iter().any(Result::is_err),
        "a short read is reported"
    );
}
