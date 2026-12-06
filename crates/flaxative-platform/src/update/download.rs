//! The resumable, verified download of a manifest asset (update §5.1): the Linux in-place
//! update and the manual download on both OSes. Windows in-place updates go through Velopack
//! instead ([`super::velopack`]).
//!
//! `<dir>/<name>.part` grows while downloading; `<dir>/<name>.part.meta` keeps the validator
//! (ETag, else Last-Modified) of the response it came from, so a later call resumes with
//! `Range: bytes=<len>-` and `If-Range: <validator>`. A server that answers `200` instead of
//! `206` (the file changed, or it ignores ranges) restarts the file from zero. Nothing is ever
//! written past the manifest's `size`. Once complete, the whole file is hashed; on a match it
//! is flushed to disk and renamed to `<dir>/<name>`, otherwise it is deleted.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use fluxer_proto::update::Asset;
use reqwest::StatusCode;
use reqwest::header::{CONTENT_RANGE, ETAG, IF_RANGE, LAST_MODIFIED, RANGE};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::http::UpdateHttp;

/// The shortest time between two progress reports (at most 10 per second).
pub const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

/// Why a download failed. No variant carries a URL, a path or file contents.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DownloadError {
    /// No answer, or the connection broke; the `.part` file is kept for the next try.
    #[error("the download server could not be reached")]
    Network,
    /// The server answered with this status.
    #[error("the download server answered {0}")]
    Http(u16),
    /// The server sent more than the manifest's size; the file is deleted.
    #[error("the download is larger than announced")]
    TooLarge,
    /// The server sent less than the manifest's size; the file is deleted.
    #[error("the download is smaller than announced")]
    SizeMismatch,
    /// The file's SHA-256 is not the manifest's; the file is deleted.
    #[error("the download is damaged (checksum mismatch)")]
    Sha256Mismatch,
    /// The disk is full.
    #[error("there is not enough disk space")]
    NoSpace,
    /// The folder cannot be written to.
    #[error("the download folder is read-only")]
    ReadOnly,
    /// Another file system error, in plain words.
    #[error("the download could not be saved: {0}")]
    Io(String),
    /// Velopack's feed offers another version than the manifest (Windows; update §5.3).
    #[error("the update feeds disagree")]
    FeedsDisagree,
    /// The download was cancelled; what was downloaded is kept for the next try.
    #[error("the download was cancelled")]
    Cancelled,
    /// The URL is not on the client's host list ([`super::HostPolicy`], read aloud): refused
    /// before any request.
    #[error("the download host is not allowed")]
    HostRefused,
}

impl DownloadError {
    /// Whether the downloaded file failed verification (size or SHA-256), the failures the
    /// store counts per version (update §4.5).
    #[must_use]
    pub fn is_verification(&self) -> bool {
        matches!(
            self,
            Self::TooLarge | Self::SizeMismatch | Self::Sha256Mismatch
        )
    }
}

impl From<io::Error> for DownloadError {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Self::NoSpace,
            io::ErrorKind::ReadOnlyFilesystem | io::ErrorKind::PermissionDenied => Self::ReadOnly,
            // `io::Error`'s own text names no path.
            _ => Self::Io(error.kind().to_string()),
        }
    }
}

/// Cancels a download from another task. Clones share the flag; once cancelled it stays
/// cancelled, so each download gets a new token.
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    /// A token that is not cancelled.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Asks every holder to stop.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// Whether [`Self::cancel`] was called.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// How a download is checked before it may be used (update §3.6 adds `Signed(PublicKey)`
/// later without changing callers).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum VerifyPolicy {
    /// The manifest's size and SHA-256.
    #[default]
    Sha256Only,
}

/// A downloaded, verified file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagedFile {
    /// `<dir>/<asset name>`.
    pub path: PathBuf,
    /// Its size in bytes (the manifest's).
    pub size: u64,
}

/// Downloads assets into a folder; see the module documentation.
#[derive(Debug, Clone)]
pub struct Downloader {
    http: UpdateHttp,
    /// How the result is checked.
    pub verify: VerifyPolicy,
    /// Cancels the running download; replace it with a new token for the next one.
    pub cancel: CancelToken,
}

/// What `<name>.part.meta` holds: where the `.part` came from.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
struct PartMeta {
    /// The value for `If-Range`: the ETag, else the Last-Modified date.
    validator: Option<String>,
    /// The asset the part belongs to, so a part of another build is never continued.
    sha256: String,
    size: u64,
}

impl Downloader {
    /// A downloader on `http`'s client, verifying with [`VerifyPolicy::Sha256Only`].
    #[must_use]
    pub fn new(http: UpdateHttp) -> Self {
        Self {
            http,
            verify: VerifyPolicy::default(),
            cancel: CancelToken::new(),
        }
    }

    /// Downloads `asset` into `dir` (created if missing), resuming a `.part` left by an
    /// earlier call, and verifies it. `progress(received, total)` is called at most every
    /// [`PROGRESS_INTERVAL`], and once more at the end with `received == total`.
    ///
    /// # Errors
    ///
    /// See [`DownloadError`]. A verification failure deletes the file; a network failure or
    /// a cancellation keeps the `.part` for the next call.
    pub async fn download(
        &self,
        asset: &Asset,
        dir: &Path,
        progress: impl Fn(u64, u64) + Send,
    ) -> Result<StagedFile, DownloadError> {
        let total = asset.size;
        let final_path = dir.join(&asset.name);
        let part_path = dir.join(format!("{}.part", asset.name));
        let meta_path = dir.join(format!("{}.part.meta", asset.name));
        if self.cancel.is_cancelled() {
            return Err(DownloadError::Cancelled);
        }
        if !self.http.allows(&asset.url) {
            tracing::warn!(
                host = asset.url.host_str().unwrap_or("?"),
                "download host not on the list; not requested"
            );
            return Err(DownloadError::HostRefused);
        }
        fs::create_dir_all(dir)?;

        // A complete file from an earlier run (e.g. the app quit before applying it).
        if fs::metadata(&final_path).is_ok_and(|meta| meta.is_file() && meta.len() == total) {
            if self.verified(&final_path, asset).await? {
                progress(total, total);
                return Ok(StagedFile {
                    path: final_path,
                    size: total,
                });
            }
            remove(&final_path);
        }

        let mut reporter = Reporter::new(progress, total);
        // At most two rounds: a resume the server refuses (416) starts over once.
        for _ in 0..2 {
            let have = resumable_len(&part_path, &meta_path, asset);
            match self
                .fetch(asset, &part_path, &meta_path, have, &mut reporter)
                .await
            {
                Ok(()) => break,
                Err(Round::RangeRefused) => discard(&part_path, &meta_path),
                Err(Round::Fail(error)) => {
                    if error.is_verification() {
                        discard(&part_path, &meta_path);
                    }
                    return Err(error);
                }
            }
        }
        let len = fs::metadata(&part_path).map(|meta| meta.len()).unwrap_or(0);
        if len != total {
            discard(&part_path, &meta_path);
            return Err(DownloadError::SizeMismatch);
        }
        if !self.verified(&part_path, asset).await? {
            discard(&part_path, &meta_path);
            return Err(DownloadError::Sha256Mismatch);
        }
        // Cancelled while hashing: the verified `.part` stays for the next call, but nothing
        // is published under the final name (#744).
        if self.cancel.is_cancelled() {
            return Err(DownloadError::Cancelled);
        }
        // Windows flushes only through a handle with write access (FlushFileBuffers).
        OpenOptions::new()
            .write(true)
            .open(&part_path)?
            .sync_all()?;
        fs::rename(&part_path, &final_path)?;
        remove(&meta_path);
        sync_dir(dir);
        reporter.finish();
        Ok(StagedFile {
            path: final_path,
            size: total,
        })
    }

    /// One request: from `have` bytes (a range request) or from zero.
    async fn fetch<F: Fn(u64, u64)>(
        &self,
        asset: &Asset,
        part_path: &Path,
        meta_path: &Path,
        have: Option<(u64, String)>,
        reporter: &mut Reporter<F>,
    ) -> Result<(), Round> {
        let total = asset.size;
        let mut request = self.http.client().get(asset.url.clone());
        if let Some((len, validator)) = &have {
            request = request
                .header(RANGE, format!("bytes={len}-"))
                .header(IF_RANGE, validator.as_str());
        }
        let mut response = request.send().await.map_err(|_| DownloadError::Network)?;
        let status = response.status();
        let mut file = match (status, &have) {
            (StatusCode::PARTIAL_CONTENT, Some((len, _)))
                if content_range_start(&response) == Some(*len) =>
            {
                OpenOptions::new()
                    .append(true)
                    .open(part_path)
                    .map_err(DownloadError::from)?
            }
            // A 206 the request did not ask for, or for another offset: start over.
            (StatusCode::PARTIAL_CONTENT, _) => return Err(Round::RangeRefused),
            (StatusCode::RANGE_NOT_SATISFIABLE, Some(_)) => return Err(Round::RangeRefused),
            (StatusCode::OK, _) => {
                let meta = PartMeta {
                    validator: validator(&response),
                    sha256: hex(&asset.sha256),
                    size: total,
                };
                let file = File::create(part_path).map_err(DownloadError::from)?;
                write_meta(meta_path, &meta)?;
                file
            }
            _ => return Err(DownloadError::Http(status.as_u16()).into()),
        };
        let mut written = file.metadata().map_err(DownloadError::from)?.len();
        if response
            .content_length()
            .is_some_and(|len| written.saturating_add(len) > total)
        {
            drop(file);
            return Err(DownloadError::TooLarge.into());
        }
        loop {
            if self.cancel.is_cancelled() {
                file.flush().map_err(DownloadError::from)?;
                return Err(DownloadError::Cancelled.into());
            }
            let Some(chunk) = response.chunk().await.map_err(|_| DownloadError::Network)? else {
                break;
            };
            let chunk_len = chunk.len() as u64;
            if written.saturating_add(chunk_len) > total {
                return Err(DownloadError::TooLarge.into());
            }
            file.write_all(&chunk).map_err(DownloadError::from)?;
            written += chunk_len;
            reporter.report(written);
        }
        file.flush().map_err(DownloadError::from)?;
        Ok(())
    }

    /// Whether the file at `path` is the asset, per [`Self::verify`]. Hashes on a blocking
    /// thread.
    async fn verified(&self, path: &Path, asset: &Asset) -> Result<bool, DownloadError> {
        match self.verify {
            VerifyPolicy::Sha256Only => {
                let path = path.to_owned();
                let expected = asset.sha256;
                let size = asset.size;
                tokio::task::spawn_blocking(move || -> io::Result<bool> {
                    let mut file = File::open(&path)?;
                    if file.metadata()?.len() != size {
                        return Ok(false);
                    }
                    let mut hasher = Sha256::new();
                    let mut buffer = vec![0_u8; 1 << 16];
                    loop {
                        let read = file.read(&mut buffer)?;
                        if read == 0 {
                            break;
                        }
                        hasher.update(&buffer[..read]);
                    }
                    Ok(<[u8; 32]>::from(hasher.finalize()) == expected)
                })
                .await
                .map_err(|_| DownloadError::Io("the checksum task stopped".into()))?
                .map_err(DownloadError::from)
            }
        }
    }
}

/// How one request ended, when not with the whole body.
enum Round {
    /// The server will not continue the `.part`: drop it and start over.
    RangeRefused,
    Fail(DownloadError),
}

impl From<DownloadError> for Round {
    fn from(error: DownloadError) -> Self {
        Self::Fail(error)
    }
}

/// Calls the progress callback at most every [`PROGRESS_INTERVAL`].
struct Reporter<F> {
    progress: F,
    total: u64,
    last: Option<Instant>,
}

impl<F: Fn(u64, u64)> Reporter<F> {
    fn new(progress: F, total: u64) -> Self {
        Self {
            progress,
            total,
            last: None,
        }
    }

    fn report(&mut self, received: u64) {
        if self
            .last
            .is_some_and(|last| last.elapsed() < PROGRESS_INTERVAL)
        {
            return;
        }
        self.last = Some(Instant::now());
        (self.progress)(received, self.total);
    }

    /// The final report, always sent.
    fn finish(&mut self) {
        (self.progress)(self.total, self.total);
    }
}

/// The length of a `.part` that may be continued, with its validator; `None` (and the files
/// removed) when it belongs to another asset, has no validator, or is not shorter than the
/// asset.
fn resumable_len(part: &Path, meta_path: &Path, asset: &Asset) -> Option<(u64, String)> {
    let len = fs::metadata(part).ok().filter(|meta| meta.is_file())?.len();
    let meta: Option<PartMeta> = fs::read(meta_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let usable = meta.and_then(|meta| {
        let same = meta.sha256 == hex(&asset.sha256) && meta.size == asset.size;
        meta.validator
            .filter(|_| same && len > 0 && len < asset.size)
    });
    if usable.is_none() {
        discard(part, meta_path);
    }
    usable.map(|validator| (len, validator))
}

/// The ETag, else the Last-Modified date: what `If-Range` accepts. A weak ETag cannot be
/// used for a range, so it counts as none.
fn validator(response: &reqwest::Response) -> Option<String> {
    let header = |name| {
        response
            .headers()
            .get(name)
            .and_then(|value: &reqwest::header::HeaderValue| value.to_str().ok())
            .map(str::to_owned)
    };
    header(ETAG)
        .filter(|etag| !etag.starts_with("W/"))
        .or_else(|| header(LAST_MODIFIED))
}

/// The first byte of a `Content-Range: bytes <start>-<end>/<len>`.
fn content_range_start(response: &reqwest::Response) -> Option<u64> {
    let value = response.headers().get(CONTENT_RANGE)?.to_str().ok()?;
    let range = value.strip_prefix("bytes ")?;
    range.split('-').next()?.trim().parse().ok()
}

fn write_meta(path: &Path, meta: &PartMeta) -> Result<(), DownloadError> {
    let bytes = serde_json::to_vec(meta).map_err(|_| DownloadError::Io("encode".into()))?;
    fs::write(path, bytes).map_err(DownloadError::from)
}

fn hex(bytes: &[u8; 32]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::with_capacity(64), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

fn remove(path: &Path) {
    if let Err(error) = fs::remove_file(path)
        && error.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!(kind = %error.kind(), "cannot remove an update download file");
    }
}

fn discard(part: &Path, meta: &Path) {
    remove(part);
    remove(meta);
}

/// Makes a rename in `dir` durable (Unix; Windows has no directory handles for this).
pub(crate) fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Err(error) = File::open(dir).and_then(|dir| dir.sync_all()) {
        tracing::warn!(kind = %error.kind(), "cannot flush the update folder");
    }
    #[cfg(not(unix))]
    let _ = dir;
}
