//! Shared helpers of the player tests: generated clips, a fake `AudioOut`, byte sources that
//! count or stall, and a harness that collects a player's frames and events.

#![allow(dead_code)]

pub mod clips;

use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use flaxative_media_playback::clock::{ManualTime, TimeSource};
use flaxative_media_playback::{
    AudioOut, ByteSource, MediaInfo, MemorySource, OpenOptions, Player, PlayerEvent,
};
use flaxative_video::VideoFrame;
use flaxative_video::pattern::read_counter;

/// Players are limited per process (`MAX_PLAYERS`), so the tests of one binary open them one
/// test at a time.
pub fn serial() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The frames a player published, in order.
#[derive(Clone, Default)]
pub struct Frames {
    inner: Arc<(Mutex<Vec<VideoFrame>>, Condvar)>,
}

impl Frames {
    pub fn push(&self, frame: VideoFrame) {
        let (lock, cv) = &*self.inner;
        lock.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(frame);
        cv.notify_all();
    }

    pub fn all(&self) -> Vec<VideoFrame> {
        self.inner
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn len(&self) -> usize {
        self.inner
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// The test-pattern counters of every frame so far.
    pub fn counters(&self) -> Vec<u32> {
        self.all()
            .iter()
            .map(|f| read_counter(f).expect("a readable counter"))
            .collect()
    }

    /// Waits until at least `n` frames have arrived.
    pub fn wait_len(&self, n: usize, timeout: Duration) -> bool {
        let (lock, cv) = &*self.inner;
        let deadline = Instant::now() + timeout;
        let mut frames = lock.lock().unwrap_or_else(PoisonError::into_inner);
        while frames.len() < n {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            frames = cv
                .wait_timeout(frames, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        true
    }

    /// Waits until a frame with counter `n` has arrived.
    ///
    /// Checked and waited for under one lock: reading the counters and then the length
    /// separately lost the frame that arrived in between, and the wait then lasted until the
    /// timeout whenever no further frame came (a paused clock), 5 s and later 30 s per call.
    pub fn wait_counter(&self, n: u32, timeout: Duration) -> bool {
        let (lock, cv) = &*self.inner;
        let deadline = Instant::now() + timeout;
        let has = |frames: &[VideoFrame]| {
            frames
                .iter()
                .any(|f| read_counter(f).expect("a readable counter") == n)
        };
        let mut frames = lock.lock().unwrap_or_else(PoisonError::into_inner);
        while !has(&frames) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            frames = cv
                .wait_timeout(frames, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        true
    }
}

/// A player with its frames and events.
pub struct Run {
    pub player: Player,
    pub frames: Frames,
    pub events: Receiver<PlayerEvent>,
    pub seen: Vec<PlayerEvent>,
}

impl Run {
    /// Waits for an event matching `want`, keeping every event seen in `seen`.
    pub fn wait(
        &mut self,
        timeout: Duration,
        want: impl Fn(&PlayerEvent) -> bool,
    ) -> Option<PlayerEvent> {
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.events.recv_timeout(left) {
                Ok(event) => {
                    self.seen.push(event.clone());
                    if want(&event) {
                        return Some(event);
                    }
                }
                Err(_) => return None,
            }
        }
    }

    /// Waits for `Opened` and returns its info; panics on an error or a timeout (a hang bound,
    /// generous for a loaded or parallel CI runner).
    pub fn opened(&mut self) -> MediaInfo {
        match self.wait(Duration::from_secs(30), |e| {
            matches!(e, PlayerEvent::Opened(_) | PlayerEvent::Error(_))
        }) {
            Some(PlayerEvent::Opened(info)) => info,
            other => panic!("expected Opened, got {other:?}"),
        }
    }

    /// Collects the events of the next `time`.
    pub fn drain_for(&mut self, time: Duration) {
        let _ = self.wait(time, |_| false);
    }

    pub fn saw(&self, want: impl Fn(&PlayerEvent) -> bool) -> bool {
        self.seen.iter().any(want)
    }
}

/// Opens `source` with a frame collector.
pub fn open_source(
    source: Arc<dyn ByteSource>,
    options: OpenOptions,
    audio: Option<Arc<dyn AudioOut>>,
    time: Option<Arc<dyn TimeSource>>,
) -> Run {
    let frames = Frames::default();
    let (tx, events) = mpsc::channel();
    let sink = frames.clone();
    let video = Box::new(move |frame: VideoFrame| sink.push(frame));
    let player = match time {
        Some(time) => Player::open_with_time(source, options, video, audio, tx, time),
        None => Player::open(source, options, video, audio, tx),
    };
    Run {
        player,
        frames,
        events,
        seen: Vec::new(),
    }
}

/// Opens bytes held in memory.
pub fn open_bytes(
    bytes: Vec<u8>,
    options: OpenOptions,
    audio: Option<Arc<dyn AudioOut>>,
    time: Option<Arc<dyn TimeSource>>,
) -> Run {
    open_source(Arc::new(MemorySource(bytes.into())), options, audio, time)
}

/// Options that start paused, with hardware decoding off.
pub fn paused() -> OpenOptions {
    OpenOptions {
        autoplay: false,
        hardware: flaxative_media_playback::HwPreference::Off,
        ..OpenOptions::default()
    }
}

/// Options that start playing, with hardware decoding off.
pub fn playing() -> OpenOptions {
    OpenOptions {
        autoplay: true,
        hardware: flaxative_media_playback::HwPreference::Off,
        ..OpenOptions::default()
    }
}

/// A manual clock for players without audio.
pub fn manual_time() -> Arc<ManualTime> {
    Arc::new(ManualTime::default())
}

/// One second of 48 kHz stereo `i16`, in interleaved values.
pub const VALUES_PER_SECOND: u64 = 48_000 * 2;

/// A fake `AudioOut`. In `realtime` mode it plays what was pushed at wall-clock speed while
/// not paused, like a sound card; in manual mode `played` is exactly what the test sets (it may
/// run ahead of what was pushed). The queue holds at most `capacity`.
pub struct FakeAudio {
    pub pushed: Mutex<Vec<i16>>,
    /// Values pushed since the last flush.
    since_flush: AtomicU64,
    played_us: AtomicU64,
    realtime: bool,
    /// Realtime mode: what was played, and when that was last brought up to date.
    clock: Mutex<(Duration, Instant)>,
    capacity: Duration,
    pub paused: AtomicBool,
    pub flushes: AtomicUsize,
}

impl FakeAudio {
    pub fn realtime() -> Arc<Self> {
        Arc::new(Self::new(true))
    }

    pub fn manual() -> Arc<Self> {
        Arc::new(Self::new(false))
    }

    fn new(realtime: bool) -> Self {
        FakeAudio {
            pushed: Mutex::new(Vec::new()),
            since_flush: AtomicU64::new(0),
            played_us: AtomicU64::new(0),
            realtime,
            clock: Mutex::new((Duration::ZERO, Instant::now())),
            capacity: Duration::from_millis(500),
            paused: AtomicBool::new(false),
            flushes: AtomicUsize::new(0),
        }
    }

    pub fn set_played(&self, played: Duration) {
        self.played_us
            .store(played.as_micros() as u64, Ordering::SeqCst);
    }

    fn pushed_time(&self) -> Duration {
        Duration::from_micros(
            self.since_flush.load(Ordering::SeqCst) * 1_000_000 / VALUES_PER_SECOND,
        )
    }

    pub fn pushed_values(&self) -> Vec<i16> {
        self.pushed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl AudioOut for FakeAudio {
    fn push(&self, interleaved_stereo_48k: &[i16]) -> bool {
        if self.queued() >= self.capacity {
            return false;
        }
        self.pushed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(interleaved_stereo_48k);
        self.since_flush
            .fetch_add(interleaved_stereo_48k.len() as u64, Ordering::SeqCst);
        true
    }

    fn played(&self) -> Duration {
        if self.realtime {
            // Plays at wall-clock speed while running and something is queued.
            let mut clock = self.clock.lock().unwrap_or_else(PoisonError::into_inner);
            let now = Instant::now();
            if !self.paused.load(Ordering::SeqCst) {
                clock.0 = (clock.0 + (now - clock.1)).min(self.pushed_time());
            }
            clock.1 = now;
            clock.0
        } else {
            Duration::from_micros(self.played_us.load(Ordering::SeqCst))
        }
    }

    fn queued(&self) -> Duration {
        self.pushed_time().saturating_sub(self.played())
    }

    fn pause(&self, paused: bool) {
        let _ = self.played();
        self.paused.store(paused, Ordering::SeqCst);
    }

    fn flush(&self) {
        *self.clock.lock().unwrap_or_else(PoisonError::into_inner) =
            (Duration::ZERO, Instant::now());
        self.since_flush.store(0, Ordering::SeqCst);
        self.played_us.store(0, Ordering::SeqCst);
        self.flushes.fetch_add(1, Ordering::SeqCst);
    }
}

/// Bytes in memory that remembers how far into the file it was read.
pub struct CountingSource {
    pub bytes: Arc<[u8]>,
    pub max_end: AtomicU64,
    pub reads: AtomicUsize,
}

impl CountingSource {
    pub fn new(bytes: Vec<u8>) -> Arc<Self> {
        Arc::new(CountingSource {
            bytes: bytes.into(),
            max_end: AtomicU64::new(0),
            reads: AtomicUsize::new(0),
        })
    }
}

impl ByteSource for CountingSource {
    fn len(&self) -> Option<u64> {
        Some(self.bytes.len() as u64)
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        let n = MemorySource(self.bytes.clone()).read_at(offset, buf)?;
        self.max_end.fetch_max(offset + n as u64, Ordering::SeqCst);
        Ok(n)
    }
}

/// Bytes in memory whose first read at or past `stall_from` blocks for `stall`.
pub struct SlowSource {
    pub bytes: Arc<[u8]>,
    pub stall_from: u64,
    pub stall: Duration,
    stalled: AtomicBool,
}

impl SlowSource {
    pub fn new(bytes: Vec<u8>, stall_from: u64, stall: Duration) -> Arc<Self> {
        Arc::new(SlowSource {
            bytes: bytes.into(),
            stall_from,
            stall,
            stalled: AtomicBool::new(false),
        })
    }
}

impl ByteSource for SlowSource {
    fn len(&self) -> Option<u64> {
        Some(self.bytes.len() as u64)
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        if offset >= self.stall_from && !self.stalled.swap(true, Ordering::SeqCst) {
            std::thread::sleep(self.stall);
        }
        MemorySource(self.bytes.clone()).read_at(offset, buf)
    }
}

/// The bytes of a vendored fixture.
pub fn fixture(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}
