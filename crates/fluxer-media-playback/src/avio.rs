//! A custom `AVIOContext` over a [`ByteSource`]: no FFmpeg protocol is compiled in, so every
//! byte the demuxer reads comes through here (read and seek, size from `ByteSource::len`, a
//! 64 KiB buffer).
//!
//! It also watches for a stalled source: [`IoState::check_stall`] (called by the player's
//! video thread) reports `Buffering(true)` once a read has blocked for 250 ms, and the read
//! reports `Buffering(false)` when it returns.

use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rsmpeg::avformat::AVIOContextCustom;
use rsmpeg::avutil::AVMem;
use rsmpeg::ffi;

use crate::player::PlayerEvent;
use crate::source::ByteSource;

/// The read buffer of the I/O context.
pub(crate) const BUFFER_SIZE: usize = 64 * 1024;
/// How long a read may block before the player says it is buffering.
pub(crate) const STALL: Duration = Duration::from_millis(250);

/// What the demux thread's reads and the video thread's watchdog share.
pub(crate) struct IoState {
    /// Set when the player stops: reads return `AVERROR_EXIT` from then on.
    pub(crate) stop: AtomicBool,
    reading_since: Mutex<Option<Instant>>,
    buffering: AtomicBool,
    /// The kind of the last I/O error, for `PlaybackError::Io` (never a URL).
    pub(crate) error: Mutex<Option<String>>,
    events: Sender<PlayerEvent>,
}

impl IoState {
    pub(crate) fn new(events: Sender<PlayerEvent>) -> Self {
        IoState {
            stop: AtomicBool::new(false),
            reading_since: Mutex::new(None),
            buffering: AtomicBool::new(false),
            error: Mutex::new(None),
            events,
        }
    }

    /// Reports `Buffering(true)` once the current read has blocked for [`STALL`].
    pub(crate) fn check_stall(&self) {
        let since = *self
            .reading_since
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(since) = since
            && since.elapsed() >= STALL
            && !self.buffering.swap(true, Ordering::SeqCst)
        {
            let _ = self.events.send(PlayerEvent::Buffering(true));
        }
    }

    /// Whether a read of the byte source is under way.
    pub(crate) fn reading(&self) -> bool {
        self.reading_since
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    pub(crate) fn take_error(&self) -> Option<String> {
        self.error
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    fn read(&self, source: &dyn ByteSource, pos: &AtomicU64, buf: &mut [u8]) -> i32 {
        if self.stop.load(Ordering::SeqCst) {
            return ffi::AVERROR_EXIT;
        }
        let offset = pos.load(Ordering::SeqCst);
        if source.len().is_some_and(|len| offset >= len) {
            return ffi::AVERROR_EOF;
        }
        *self
            .reading_since
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
        let result = loop {
            match source.read_at(offset, buf) {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                other => break other,
            }
        };
        *self
            .reading_since
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        if self.buffering.swap(false, Ordering::SeqCst) {
            let _ = self.events.send(PlayerEvent::Buffering(false));
        }
        match result {
            Ok(0) => ffi::AVERROR_EOF,
            Ok(n) => {
                let n = n.min(buf.len());
                pos.store(offset + n as u64, Ordering::SeqCst);
                n as i32
            }
            Err(e) => {
                *self.error.lock().unwrap_or_else(PoisonError::into_inner) =
                    Some(e.kind().to_string());
                ffi::AVERROR(ffi::EIO)
            }
        }
    }
}

fn seek(source: &dyn ByteSource, pos: &AtomicU64, offset: i64, whence: i32) -> i64 {
    let whence = whence & !(ffi::AVSEEK_FORCE as i32);
    let len = source.len().and_then(|len| i64::try_from(len).ok());
    let target = match whence as u32 {
        ffi::AVSEEK_SIZE => return len.unwrap_or(-1),
        0 => Some(offset),
        1 => i64::try_from(pos.load(Ordering::SeqCst))
            .ok()
            .and_then(|p| p.checked_add(offset)),
        2 => len.and_then(|len| len.checked_add(offset)),
        _ => None,
    };
    match target {
        Some(target) if target >= 0 => {
            pos.store(target as u64, Ordering::SeqCst);
            target
        }
        _ => ffi::AVERROR(ffi::EINVAL).into(),
    }
}

/// The I/O context the demuxer reads `source` through.
pub(crate) fn io_context(source: Arc<dyn ByteSource>, state: Arc<IoState>) -> AVIOContextCustom {
    let pos = Arc::new(AtomicU64::new(0));
    let (read_source, read_pos) = (source.clone(), pos.clone());
    AVIOContextCustom::alloc_context(
        AVMem::new(BUFFER_SIZE),
        false,
        Vec::new(),
        Some(Box::new(move |_, buf: &mut [u8]| {
            // A panic must not unwind into FFmpeg.
            catch_unwind(AssertUnwindSafe(|| {
                state.read(&*read_source, &read_pos, buf)
            }))
            .unwrap_or(ffi::AVERROR(ffi::EIO))
        })),
        None,
        Some(Box::new(move |_, offset: i64, whence: i32| {
            catch_unwind(AssertUnwindSafe(|| seek(&*source, &pos, offset, whence)))
                .unwrap_or_else(|_| ffi::AVERROR(ffi::EIO).into())
        })),
    )
}
