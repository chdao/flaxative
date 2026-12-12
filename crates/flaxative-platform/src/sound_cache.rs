//! The downloaded files of soundboard and entrance sounds, kept so that a sound is
//! downloaded once, not on its first play of every run (the files are uncompressed WAV of up
//! to a few MB, and every client in the channel used to download one at the moment it was
//! played).
//!
//! [`SoundCache::get`] answers from memory (least recently used first out, within
//! [`DEFAULT_MAX_MEM_BYTES`]), then from `cache_dir/sounds/<sha256 of the key>`. The key is the
//! store's clip key, which names the sound's URL, and a sound's URL names its content (the
//! hash in the path), so an entry never goes stale. Past [`DEFAULT_MAX_DISK_BYTES`] the files
//! used longest ago (by modification time, refreshed on every read) are deleted.
//!
//! A file on its way in is a [`SoundDownload`]: readable while it arrives (a sound plays
//! while its file downloads), written to a temporary file as it arrives, and kept under its
//! key only once it is whole. A download that fails or is cut short leaves nothing behind.
//!
//! Every call does blocking file I/O: call it off the async executor. Nothing here is worth
//! failing over: a file that cannot be read or written is a miss.

use std::collections::VecDeque;
use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use bytes::Bytes;
use sha2::{Digest, Sha256};

/// How many bytes of files the memory tier keeps.
pub const DEFAULT_MAX_MEM_BYTES: usize = 32 * 1024 * 1024;
/// How many bytes of files the disk tier keeps.
pub const DEFAULT_MAX_DISK_BYTES: u64 = 512 * 1024 * 1024;
/// The largest file kept: the largest sound the server accepts.
pub const MAX_FILE_BYTES: usize = 20 * 1024 * 1024;
/// Bumped when what a file holds changes, so that a release reads nothing an older one kept.
const VERSION: &str = "1";

/// Sound files by clip key, in memory and on disk. Cheap to clone; clones share both tiers.
#[derive(Clone, Debug)]
pub struct SoundCache {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    /// `None`: memory only.
    dir: Option<PathBuf>,
    max_mem_bytes: usize,
    max_disk_bytes: u64,
    mem: Mutex<Memory>,
}

#[derive(Debug, Default)]
struct Memory {
    /// Most recently used last.
    entries: VecDeque<(String, Bytes)>,
    bytes: usize,
}

impl SoundCache {
    /// A cache keeping its files under `dir` (created when first written).
    #[must_use]
    pub fn new(dir: PathBuf) -> Self {
        Self::with_limits(Some(dir), DEFAULT_MAX_MEM_BYTES, DEFAULT_MAX_DISK_BYTES)
    }

    /// A cache in memory only.
    #[must_use]
    pub fn in_memory() -> Self {
        Self::with_limits(None, DEFAULT_MAX_MEM_BYTES, 0)
    }

    /// A cache with its own budgets (tests).
    #[must_use]
    pub fn with_limits(dir: Option<PathBuf>, max_mem_bytes: usize, max_disk_bytes: u64) -> Self {
        Self {
            inner: Arc::new(Inner {
                dir,
                max_mem_bytes,
                max_disk_bytes,
                mem: Mutex::default(),
            }),
        }
    }

    /// Whether the file of `key` is kept, without reading it.
    #[must_use]
    pub fn contains(&self, key: &str) -> bool {
        self.lock().entries.iter().any(|(known, _)| known == key)
            || self.path(key).is_some_and(|path| path.is_file())
    }

    /// The file of `key`, if it is kept.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<Bytes> {
        {
            let mut mem = self.lock();
            if let Some(index) = mem.entries.iter().position(|(known, _)| known == key) {
                let entry = mem.entries.remove(index)?;
                let bytes = entry.1.clone();
                mem.entries.push_back(entry);
                return Some(bytes);
            }
        }
        let path = self.path(key)?;
        let size = fs::metadata(&path).ok()?.len();
        if usize::try_from(size).map_or(true, |size| size > MAX_FILE_BYTES || size == 0) {
            let _ = fs::remove_file(&path);
            return None;
        }
        let bytes = Bytes::from(fs::read(&path).ok()?);
        touch(&path);
        self.remember(key, bytes.clone());
        Some(bytes)
    }

    /// Keeps `bytes` as the file of `key`. An empty file, or one over [`MAX_FILE_BYTES`],
    /// is not kept.
    pub fn put(&self, key: &str, bytes: &Bytes) {
        if bytes.is_empty() || bytes.len() > MAX_FILE_BYTES {
            return;
        }
        let mut file = self.begin(key);
        file.write(bytes);
        file.commit(bytes);
    }

    /// The file of `key` in memory, if it is there: no file I/O.
    #[must_use]
    pub fn get_in_memory(&self, key: &str) -> Option<Bytes> {
        self.lock()
            .entries
            .iter()
            .find(|(known, _)| known == key)
            .map(|(_, bytes)| bytes.clone())
    }

    /// Starts writing the file of `key` as it arrives: under a temporary name (made by the
    /// first [`PendingFile::write`]) until [`PendingFile::commit`], deleted if dropped
    /// before. Does no file I/O itself.
    #[must_use]
    pub fn begin(&self, key: &str) -> PendingFile {
        PendingFile {
            cache: self.clone(),
            key: key.to_owned(),
            temporary: None,
            memory_only: self.inner.dir.is_none(),
        }
    }

    /// Starts the download of the file of `key`: what its [`DownloadWriter`] is given is
    /// readable from the [`SoundDownload`] at once and written to a temporary file, kept
    /// under `key` once [`DownloadWriter::finish`]ed. Does no file I/O itself (the writer
    /// does).
    #[must_use]
    pub fn download(&self, key: &str) -> (Arc<SoundDownload>, DownloadWriter) {
        let download = Arc::new(SoundDownload::new(DownloadState {
            data: Vec::new(),
            end: None,
            file: Some(self.begin(key)),
        }));
        let writer = DownloadWriter {
            download: Arc::clone(&download),
            done: false,
        };
        (download, writer)
    }

    fn remember(&self, key: &str, bytes: Bytes) {
        let max = self.inner.max_mem_bytes;
        let mut mem = self.lock();
        if let Some(index) = mem.entries.iter().position(|(known, _)| known == key)
            && let Some((_, old)) = mem.entries.remove(index)
        {
            mem.bytes -= old.len();
        }
        if bytes.len() > max {
            return;
        }
        mem.bytes += bytes.len();
        mem.entries.push_back((key.to_owned(), bytes));
        while mem.bytes > max {
            let Some((_, old)) = mem.entries.pop_front() else {
                break;
            };
            mem.bytes -= old.len();
        }
    }

    fn path(&self, key: &str) -> Option<PathBuf> {
        let dir = self.inner.dir.as_deref()?;
        let digest = Sha256::digest(format!("{VERSION}\n{key}").as_bytes());
        let name: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        Some(dir.join(name))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Memory> {
        self.inner
            .mem
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// A new temporary file name in `dir`: a reader of the cache never takes it for a file.
fn temporary_path(dir: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    dir.join(format!(
        ".{}.{}.part",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ))
}

/// A file of the cache being written: under a temporary name in the cache's directory until
/// [`commit`](Self::commit) renames it to its key's, so that a reader never sees half a file.
/// Dropped before, it is deleted: a download that failed or was cut short is not kept.
#[derive(Debug)]
pub struct PendingFile {
    cache: SoundCache,
    key: String,
    /// The temporary file, from the first write on.
    temporary: Option<(fs::File, PathBuf)>,
    /// Nothing goes to disk: a cache in memory, or the disk failed (the file is then kept
    /// in memory only).
    memory_only: bool,
}

impl PendingFile {
    /// Appends `chunk`. A disk that fails drops the temporary file: the file will be kept in
    /// memory only.
    pub fn write(&mut self, chunk: &[u8]) {
        if self.memory_only {
            return;
        }
        if self.temporary.is_none()
            && let Some(dir) = self.cache.inner.dir.as_deref()
        {
            let path = temporary_path(dir);
            match fs::create_dir_all(dir).and_then(|()| fs::File::create(&path)) {
                Ok(file) => self.temporary = Some((file, path)),
                Err(error) => {
                    tracing::debug!(%error, "a sound file could not be kept on disk");
                    self.memory_only = true;
                    return;
                }
            }
        }
        let Some((file, _)) = &mut self.temporary else {
            return;
        };
        if let Err(error) = file.write_all(chunk) {
            tracing::debug!(%error, "a sound file could not be kept on disk");
            self.discard();
            self.memory_only = true;
        }
    }

    /// Keeps the file: `whole` is everything that was written, kept in memory too. An empty
    /// file, or one over [`MAX_FILE_BYTES`], is not kept.
    pub fn commit(mut self, whole: &Bytes) {
        if whole.is_empty() || whole.len() > MAX_FILE_BYTES {
            return;
        }
        self.cache.remember(&self.key, whole.clone());
        let Some((file, temporary)) = self.temporary.take() else {
            return;
        };
        drop(file);
        let (Some(dir), Some(path)) = (self.cache.inner.dir.as_deref(), self.cache.path(&self.key))
        else {
            let _ = fs::remove_file(&temporary);
            return;
        };
        if let Err(error) = fs::rename(&temporary, &path) {
            tracing::debug!(%error, "a sound file could not be kept on disk");
            let _ = fs::remove_file(&temporary);
            return;
        }
        if directory_bytes(dir) > self.cache.inner.max_disk_bytes {
            prune(dir, self.cache.inner.max_disk_bytes);
        }
    }

    fn discard(&mut self) {
        if let Some((file, path)) = self.temporary.take() {
            drop(file);
            let _ = fs::remove_file(path);
        }
    }
}

impl Drop for PendingFile {
    fn drop(&mut self) {
        self.discard();
    }
}

/// A sound file on its way in ([`SoundCache::download`]), or one already whole
/// ([`SoundDownload::whole`]), read the same way: [`read_at`](Self::read_at) and
/// [`reader`](Self::reader) wait for the bytes they ask for, so that a decoder reads a file
/// while it arrives. Shared by everyone who wants the file: one download per file.
#[derive(Debug)]
pub struct SoundDownload {
    state: Mutex<DownloadState>,
    /// Signalled whenever bytes arrive or the download ends, for the blocking readers.
    grew: Condvar,
    /// The same, for the async waiters.
    changed: tokio::sync::Notify,
}

#[derive(Debug)]
struct DownloadState {
    /// What arrived so far, until the end.
    data: Vec<u8>,
    end: Option<DownloadEnd>,
    /// The temporary file, until the end.
    file: Option<PendingFile>,
}

#[derive(Clone, Debug)]
enum DownloadEnd {
    /// The whole file, `data` moved into it.
    Whole(Bytes),
    /// Why the download failed; `data` holds what arrived before.
    Failed(String),
}

/// The writing end of a [`SoundDownload`]: the download task's. Dropped before
/// [`finish`](Self::finish), the download fails.
#[derive(Debug)]
pub struct DownloadWriter {
    download: Arc<SoundDownload>,
    done: bool,
}

impl DownloadWriter {
    /// Appends `chunk` to the file: readable at once, and written to the temporary file. A
    /// file growing past [`MAX_FILE_BYTES`] fails the download (`Err`).
    pub fn push(&mut self, chunk: &[u8]) -> Result<(), String> {
        let mut state = self.download.lock();
        if state.end.is_some() {
            return Err("the download has ended".to_owned());
        }
        if chunk.len() > MAX_FILE_BYTES - state.data.len() {
            drop(state);
            let reason = format!("the sound file is larger than {MAX_FILE_BYTES} bytes");
            self.end(DownloadEnd::Failed(reason.clone()));
            return Err(reason);
        }
        state.data.extend_from_slice(chunk);
        if let Some(file) = &mut state.file {
            file.write(chunk);
        }
        drop(state);
        self.download.signal();
        Ok(())
    }

    /// The file is whole: it is kept under its key, and the readers read to its end.
    pub fn finish(mut self) -> Bytes {
        let (bytes, file) = {
            let mut state = self.download.lock();
            let bytes = Bytes::from(std::mem::take(&mut state.data));
            state.end = Some(DownloadEnd::Whole(bytes.clone()));
            (bytes, state.file.take())
        };
        self.done = true;
        if let Some(file) = file {
            file.commit(&bytes);
        }
        self.download.signal();
        bytes
    }

    /// The download failed (or was cut short): nothing is kept, and the readers get an error
    /// past what arrived.
    pub fn fail(mut self, reason: impl Into<String>) {
        self.end(DownloadEnd::Failed(reason.into()));
    }

    fn end(&mut self, end: DownloadEnd) {
        self.done = true;
        let file = {
            let mut state = self.download.lock();
            if state.end.is_none() {
                state.end = Some(end);
            }
            state.file.take()
        };
        // Deletes the temporary file.
        drop(file);
        self.download.signal();
    }
}

impl Drop for DownloadWriter {
    fn drop(&mut self) {
        if !self.done {
            self.end(DownloadEnd::Failed("the download stopped".to_owned()));
        }
    }
}

impl SoundDownload {
    fn new(state: DownloadState) -> Self {
        Self {
            state: Mutex::new(state),
            grew: Condvar::new(),
            changed: tokio::sync::Notify::new(),
        }
    }

    /// A file that is already whole (a kept one), read like one that arrives.
    #[must_use]
    pub fn whole(bytes: Bytes) -> Arc<Self> {
        Arc::new(Self::new(DownloadState {
            data: Vec::new(),
            end: Some(DownloadEnd::Whole(bytes)),
            file: None,
        }))
    }

    /// The file's length once it is whole; `None` while it arrives (or after a failure).
    #[must_use]
    pub fn whole_len(&self) -> Option<u64> {
        match &self.lock().end {
            Some(DownloadEnd::Whole(bytes)) => Some(bytes.len() as u64),
            _ => None,
        }
    }

    /// How many bytes have arrived.
    #[must_use]
    pub fn received(&self) -> usize {
        let state = self.lock();
        match &state.end {
            Some(DownloadEnd::Whole(bytes)) => bytes.len(),
            _ => state.data.len(),
        }
    }

    /// How it ended: the whole file, or why it failed; `None` while it arrives.
    #[must_use]
    pub fn outcome(&self) -> Option<Result<Bytes, String>> {
        match self.lock().end.clone()? {
            DownloadEnd::Whole(bytes) => Some(Ok(bytes)),
            DownloadEnd::Failed(reason) => Some(Err(reason)),
        }
    }

    /// Reads up to `buf.len()` bytes at `offset`, waiting until they have arrived; `Ok(0)` at
    /// the end of the whole file. Past what arrived of a download that failed, an error
    /// ([`io::ErrorKind::ConnectionAborted`]). Blocking.
    pub fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let copy = |from: &[u8], buf: &mut [u8]| {
            let start = usize::try_from(offset)
                .unwrap_or(usize::MAX)
                .min(from.len());
            let n = buf.len().min(from.len() - start);
            buf[..n].copy_from_slice(&from[start..start + n]);
            n
        };
        let mut state = self.lock();
        loop {
            let arrived = state.data.len() as u64;
            match &state.end {
                Some(DownloadEnd::Whole(bytes)) => return Ok(copy(bytes, buf)),
                _ if offset < arrived || buf.is_empty() => return Ok(copy(&state.data, buf)),
                Some(DownloadEnd::Failed(reason)) => {
                    return Err(io::Error::new(
                        io::ErrorKind::ConnectionAborted,
                        reason.clone(),
                    ));
                }
                None => {
                    state = self
                        .grew
                        .wait(state)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            }
        }
    }

    /// A reader of the file from its start ([`read_at`](Self::read_at) in order).
    #[must_use]
    pub fn reader(self: &Arc<Self>) -> DownloadReader {
        DownloadReader {
            download: Arc::clone(self),
            position: 0,
        }
    }

    /// Waits until at least `bytes` have arrived, or the download ended; how many arrived.
    /// `Err` with the reason for a download that failed before.
    pub async fn arrived(&self, bytes: usize) -> Result<usize, String> {
        loop {
            let changed = self.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            {
                let state = self.lock();
                match &state.end {
                    Some(DownloadEnd::Whole(whole)) => return Ok(whole.len()),
                    _ if state.data.len() >= bytes => return Ok(state.data.len()),
                    Some(DownloadEnd::Failed(reason)) => return Err(reason.clone()),
                    None => {}
                }
            }
            changed.await;
        }
    }

    /// Waits for the end of the download: the whole file, or why it failed.
    pub async fn finished(&self) -> Result<Bytes, String> {
        loop {
            let changed = self.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            if let Some(outcome) = self.outcome() {
                return outcome;
            }
            changed.await;
        }
    }

    fn signal(&self) {
        self.grew.notify_all();
        self.changed.notify_waiters();
    }

    fn lock(&self) -> MutexGuard<'_, DownloadState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// [`SoundDownload::reader`]: `Read` waits for the bytes, as [`SoundDownload::read_at`] does.
/// Seeking from the end needs the whole file, and waits for it.
#[derive(Debug)]
pub struct DownloadReader {
    download: Arc<SoundDownload>,
    position: u64,
}

impl Read for DownloadReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.download.read_at(self.position, buf)?;
        self.position += n as u64;
        Ok(n)
    }
}

impl Seek for DownloadReader {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let target = match to {
            SeekFrom::Start(offset) => Some(offset),
            SeekFrom::Current(delta) => self.position.checked_add_signed(delta),
            SeekFrom::End(delta) => {
                // Waits for the end of the file.
                self.download.read_at(u64::MAX, &mut [0u8; 1])?;
                self.download
                    .whole_len()
                    .and_then(|len| len.checked_add_signed(delta))
            }
        };
        let target = target.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        self.position = target;
        Ok(target)
    }
}

/// Marks a file as just used.
fn touch(path: &Path) {
    if let Ok(file) = fs::File::options().append(true).open(path) {
        let _ = file.set_modified(std::time::SystemTime::now());
    }
}

fn directory_bytes(dir: &Path) -> u64 {
    fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| entry.metadata().ok())
                .filter(fs::Metadata::is_file)
                .map(|metadata| metadata.len())
                .sum()
        })
        .unwrap_or(0)
}

/// Deletes the files of `dir` used longest ago until at most three quarters of `max_bytes`
/// remain.
fn prune(dir: &Path, max_bytes: u64) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let metadata = entry.metadata().ok()?;
            metadata.is_file().then(|| {
                let used = metadata.modified().unwrap_or(std::time::UNIX_EPOCH);
                (used, metadata.len(), entry.path())
            })
        })
        .collect();
    let mut total: u64 = files.iter().map(|(_, len, _)| len).sum();
    let target = max_bytes / 4 * 3;
    files.sort_by_key(|(used, _, _)| *used);
    for (_, len, path) in files {
        if total <= target {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_outlives_the_cache_that_kept_it() {
        let dir = tempfile::tempdir().expect("temp dir");
        let cache = SoundCache::new(dir.path().join("sounds"));
        assert!(cache.get("soundboard:1:2:url").is_none());
        cache.put("soundboard:1:2:url", &Bytes::from_static(b"RIFF...."));
        assert!(cache.contains("soundboard:1:2:url"));

        let next_run = SoundCache::new(dir.path().join("sounds"));
        assert_eq!(
            next_run.get("soundboard:1:2:url").as_deref(),
            Some(&b"RIFF...."[..])
        );
        assert!(next_run.get("soundboard:1:3:url").is_none());
    }

    #[test]
    fn memory_keeps_the_most_recent_within_its_budget() {
        let cache = SoundCache::with_limits(None, 10, 0);
        cache.put("a", &Bytes::from_static(b"12345"));
        cache.put("b", &Bytes::from_static(b"12345"));
        assert!(cache.get("a").is_some(), "a is now the most recent");
        cache.put("c", &Bytes::from_static(b"12345"));
        assert!(cache.get("a").is_some());
        assert!(cache.get("b").is_none(), "b was used longest ago");
        assert!(cache.get("c").is_some());
    }

    #[test]
    fn the_disk_is_pruned_past_its_budget() {
        let dir = tempfile::tempdir().expect("temp dir");
        let sounds = dir.path().join("sounds");
        let cache = SoundCache::with_limits(Some(sounds.clone()), 0, 100);
        for key in ["a", "b", "c", "d"] {
            cache.put(key, &Bytes::from(vec![7u8; 40]));
        }
        assert!(directory_bytes(&sounds) <= 100);
        assert!(cache.contains("d"), "the newest stays");
    }

    /// The files of `dir`: the kept ones and the temporary ones.
    fn files(dir: &Path) -> (usize, usize) {
        let names: Vec<String> = fs::read_dir(dir)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        let temporary = names.iter().filter(|name| name.ends_with(".part")).count();
        (names.len() - temporary, temporary)
    }

    #[test]
    fn a_download_is_read_while_it_arrives_and_kept_once_whole() {
        let dir = tempfile::tempdir().expect("temp dir");
        let sounds = dir.path().join("sounds");
        let cache = SoundCache::new(sounds.clone());
        let (download, mut writer) = cache.download("k");
        writer.push(b"RIFF").expect("pushed");
        let mut buf = [0u8; 16];
        assert_eq!(download.read_at(0, &mut buf).expect("read"), 4);
        assert_eq!(&buf[..4], b"RIFF");
        assert_eq!(download.whole_len(), None, "not whole yet");
        assert_eq!(files(&sounds), (0, 1), "only a temporary file so far");
        assert!(!cache.contains("k"));

        writer.push(b"data").expect("pushed");
        let whole = writer.finish();
        assert_eq!(&whole[..], b"RIFFdata");
        assert_eq!(download.whole_len(), Some(8));
        assert_eq!(download.read_at(8, &mut buf).expect("read"), 0, "the end");
        assert_eq!(
            files(&sounds),
            (1, 0),
            "kept under its key, nothing temporary"
        );
        let next_run = SoundCache::new(sounds);
        assert_eq!(next_run.get("k").as_deref(), Some(&b"RIFFdata"[..]));
    }

    #[test]
    fn a_download_that_fails_leaves_nothing_behind() {
        let dir = tempfile::tempdir().expect("temp dir");
        let sounds = dir.path().join("sounds");
        let cache = SoundCache::new(sounds.clone());
        let (download, mut writer) = cache.download("k");
        writer.push(b"RIFF").expect("pushed");
        writer.fail("connection reset");
        assert_eq!(files(&sounds), (0, 0));
        assert!(!cache.contains("k"));
        assert_eq!(download.outcome(), Some(Err("connection reset".to_owned())));
        // What arrived reads; past it, an error.
        let mut reader = download.reader();
        let mut got = Vec::new();
        let error = reader.read_to_end(&mut got).expect_err("cut short");
        assert_eq!(got, b"RIFF");
        assert_eq!(error.kind(), io::ErrorKind::ConnectionAborted);
    }

    #[test]
    fn a_download_dropped_before_its_end_fails() {
        let dir = tempfile::tempdir().expect("temp dir");
        let sounds = dir.path().join("sounds");
        let cache = SoundCache::new(sounds.clone());
        let (download, mut writer) = cache.download("k");
        writer.push(b"RIFF").expect("pushed");
        drop(writer);
        assert_eq!(files(&sounds), (0, 0));
        assert!(matches!(download.outcome(), Some(Err(_))));
        assert!(SoundCache::new(sounds).get("k").is_none());
    }

    #[test]
    fn a_download_past_the_largest_file_fails() {
        let cache = SoundCache::in_memory();
        let (download, mut writer) = cache.download("k");
        let chunk = vec![0u8; MAX_FILE_BYTES / 2 + 1];
        writer.push(&chunk).expect("within the limit");
        assert!(writer.push(&chunk).is_err());
        assert!(matches!(download.outcome(), Some(Err(_))));
        drop(writer);
        assert!(!cache.contains("k"));
    }

    #[test]
    fn a_reader_waits_for_the_bytes_it_asks_for() {
        let cache = SoundCache::in_memory();
        let (download, mut writer) = cache.download("k");
        let reader = std::thread::spawn({
            let download = Arc::clone(&download);
            move || {
                let mut got = Vec::new();
                download.reader().read_to_end(&mut got).map(|_| got)
            }
        });
        for chunk in [&b"one "[..], b"two ", b"three"] {
            std::thread::sleep(std::time::Duration::from_millis(10));
            writer.push(chunk).expect("pushed");
        }
        writer.finish();
        let got = reader.join().expect("the reader ends").expect("read");
        assert_eq!(got, b"one two three");
        assert_eq!(
            cache.get_in_memory("k").as_deref(),
            Some(&b"one two three"[..])
        );
    }

    #[tokio::test]
    async fn waiters_hear_of_the_first_bytes_and_of_the_end() {
        let cache = SoundCache::in_memory();
        let (download, mut writer) = cache.download("k");
        let first = tokio::spawn({
            let download = Arc::clone(&download);
            async move { download.arrived(1).await }
        });
        let end = tokio::spawn({
            let download = Arc::clone(&download);
            async move { download.finished().await }
        });
        tokio::task::yield_now().await;
        writer.push(b"ab").expect("pushed");
        assert_eq!(first.await.expect("joined"), Ok(2));
        writer.push(b"cd").expect("pushed");
        writer.finish();
        assert_eq!(end.await.expect("joined").as_deref(), Ok(&b"abcd"[..]));
        let failed = SoundCache::in_memory().download("k");
        failed.1.fail("404");
        assert_eq!(failed.0.arrived(1).await, Err("404".to_owned()));
    }

    #[test]
    fn empty_files_are_not_kept() {
        let cache = SoundCache::in_memory();
        cache.put("a", &Bytes::new());
        assert!(!cache.contains("a"));
    }
}
