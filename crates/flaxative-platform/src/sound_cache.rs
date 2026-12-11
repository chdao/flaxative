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
//! Every call does blocking file I/O: call it off the async executor. Nothing here is worth
//! failing over: a file that cannot be read or written is a miss.

use std::collections::VecDeque;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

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
        self.remember(key, bytes.clone());
        let (Some(dir), Some(path)) = (self.inner.dir.as_deref(), self.path(key)) else {
            return;
        };
        if let Err(error) = write_atomically(dir, &path, bytes) {
            tracing::debug!(%error, "a sound file could not be kept on disk");
            return;
        }
        if directory_bytes(dir) > self.inner.max_disk_bytes {
            prune(dir, self.inner.max_disk_bytes);
        }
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

/// Writes `bytes` to `path` through a temporary file in `dir`, so that a reader never sees
/// half a file.
fn write_atomically(dir: &Path, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    fs::create_dir_all(dir)?;
    let temporary = dir.join(format!(
        ".{}.{}.part",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let written = fs::File::create(&temporary)
        .and_then(|mut file| file.write_all(bytes))
        .and_then(|()| fs::rename(&temporary, path));
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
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

    #[test]
    fn empty_files_are_not_kept() {
        let cache = SoundCache::in_memory();
        cache.put("a", &Bytes::new());
        assert!(!cache.contains("a"));
    }
}
