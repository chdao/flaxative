//! One process updates at a time (#744): an exclusive lock on a file in the staging folder,
//! taken before any download or install. The operating system releases it when the process
//! ends, also when it crashes, so a stale holder never blocks the next run.
//!
//! The lock file is opened close-on-exec (`std` opens every file with `O_CLOEXEC` on Unix and
//! with a handle that is not inherited on Windows), so the relaunched process never keeps it;
//! the updater still [releases](UpdateLock::release) it before starting that process (#754).

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

use crate::APP_NAME;

/// The held lock; dropping it (or the process ending) releases it.
#[derive(Debug)]
pub struct UpdateLock {
    file: File,
    path: PathBuf,
}

impl UpdateLock {
    /// The lock file in `dir`: `.<APP_NAME>-update.lock`.
    #[must_use]
    pub fn file_in(dir: &Path) -> PathBuf {
        dir.join(format!(".{APP_NAME}-update.lock"))
    }

    /// Takes the lock in `dir` (created if missing) without waiting. `Ok(None)`: another
    /// process holds it.
    ///
    /// # Errors
    ///
    /// The folder or the lock file cannot be created or opened.
    pub fn try_acquire(dir: &Path) -> io::Result<Option<UpdateLock>> {
        fs::create_dir_all(dir)?;
        let path = Self::file_in(dir);
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(UpdateLock { file, path })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error),
        }
    }

    /// The lock file.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Releases the lock now, before a relaunch (#754): the new process can take it at once.
    pub fn release(self) {
        let _ = self.file.unlock();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// Takes the lock, retrying for a bounded time. Other tests in this binary spawn child
    /// processes; a child forked while a lock file was open shares that open file until it
    /// execs (close-on-exec only applies at exec), so a dropped lock can stay held for that
    /// moment.
    fn acquire_soon(dir: &Path) -> Option<UpdateLock> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(lock) = UpdateLock::try_acquire(dir).expect("io") {
                return Some(lock);
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn one_holder_at_a_time_and_released_on_drop() {
        let dir = tempfile::tempdir().expect("temp dir");
        let first = UpdateLock::try_acquire(dir.path())
            .expect("io")
            .expect("free");
        assert!(first.path().starts_with(dir.path()));
        // Another handle (as another process would have) cannot take it.
        assert!(UpdateLock::try_acquire(dir.path()).expect("io").is_none());
        drop(first);
        let second = acquire_soon(dir.path()).expect("free after drop");
        second.release();
        assert!(acquire_soon(dir.path()).is_some(), "free after release");
    }
}
