//! A dropped player leaves no thread behind in native code, and every thread it leaves behind
//! is counted for `main` (#1389).
//!
//! A player's threads create and close hardware decoders. A test binary (or the client) whose
//! `main` returned while one was still in `vaTerminate` crashed in `exit` (a SIGSEGV in
//! NVIDIA's VA-API driver): `Player::drop` gave its threads 180 ms and then left them behind.
//! It now waits for them unless the demux thread is blocked in its byte source, and
//! `wait_for_players` waits for any left.
//!
//! Its own binary: `wait_for_players` counts the threads of every player in the process.

mod support;

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use flaxative_media_playback::{
    ByteSource, MemorySource, OpenOptions, Player, PlayerEvent, wait_for_players,
};
use flaxative_video::VideoFrame;
use support::clips::{ClipSpec, make_clip};
use support::serial;

/// Bounds a hang only; generous for a loaded CI runner.
const LONG: Duration = Duration::from_secs(30);

/// Stands in for a hardware decoder whose device takes a while to close: owned by the video
/// thread, it sleeps when dropped, then says it is done.
struct SlowTeardown {
    took: Duration,
    done: Arc<AtomicBool>,
}

impl Drop for SlowTeardown {
    fn drop(&mut self) {
        std::thread::sleep(self.took);
        self.done.store(true, Ordering::SeqCst);
    }
}

#[test]
fn drop_waits_for_a_thread_still_closing_its_decoder() {
    let _serial = serial();
    let clip = make_clip(ClipSpec::video(64, 48, 30, 30));
    let done = Arc::new(AtomicBool::new(false));
    let teardown = SlowTeardown {
        // Well past the 180 ms the drop used to give the threads.
        took: Duration::from_millis(600),
        done: Arc::clone(&done),
    };
    let (frames_tx, frames) = mpsc::channel::<()>();
    let video = Box::new(move |_: VideoFrame| {
        let _keep = &teardown;
        let _ = frames_tx.send(());
    });
    let (events_tx, events) = mpsc::channel();
    let player = Player::open(
        Arc::new(MemorySource(clip.into())),
        OpenOptions::default(),
        video,
        None,
        events_tx,
    );
    assert!(
        matches!(events.recv_timeout(LONG), Ok(PlayerEvent::Opened(_))),
        "the player opens"
    );
    // The first frame (shown while paused) means the video thread runs with what it owns.
    frames.recv_timeout(LONG).expect("a first frame");

    drop(player);
    assert!(
        done.load(Ordering::SeqCst),
        "the drop returned while the video thread was still closing its decoder"
    );
    assert!(wait_for_players(Duration::ZERO), "no player thread is left");
}

/// Bytes whose first read blocks until the test lets it go.
struct HeldSource {
    bytes: MemorySource,
    entered: Mutex<bool>,
    released: Mutex<bool>,
    changed: Condvar,
}

impl HeldSource {
    fn wait_entered(&self) {
        let entered = self.entered.lock().unwrap_or_else(PoisonError::into_inner);
        let (entered, _) = self
            .changed
            .wait_timeout_while(entered, LONG, |entered| !*entered)
            .unwrap_or_else(PoisonError::into_inner);
        assert!(*entered, "the demux thread reads");
    }

    fn release(&self) {
        *self.released.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.changed.notify_all();
    }
}

impl ByteSource for HeldSource {
    fn len(&self) -> Option<u64> {
        self.bytes.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        *self.entered.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.changed.notify_all();
        let released = self.released.lock().unwrap_or_else(PoisonError::into_inner);
        drop(
            self.changed
                .wait_timeout_while(released, LONG, |released| !*released)
                .unwrap_or_else(PoisonError::into_inner),
        );
        self.bytes.read_at(offset, buf)
    }
}

#[test]
fn a_thread_blocked_in_its_source_is_left_behind_but_counted() {
    let _serial = serial();
    let source = Arc::new(HeldSource {
        bytes: MemorySource(make_clip(ClipSpec::video(64, 48, 30, 30)).into()),
        entered: Mutex::new(false),
        released: Mutex::new(false),
        changed: Condvar::new(),
    });
    let (events_tx, _events) = mpsc::channel();
    let player = Player::open(
        Arc::clone(&source) as Arc<dyn ByteSource>,
        OpenOptions::default(),
        Box::new(|_| {}),
        None,
        events_tx,
    );
    source.wait_entered();

    // A read that waits for the network does not hold the drop for long…
    let started = Instant::now();
    drop(player);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the drop waited {:?} for a thread blocked in its source",
        started.elapsed()
    );
    // …but the thread is still counted for `main`, until it ends.
    assert!(
        !wait_for_players(Duration::ZERO),
        "the blocked thread is counted"
    );
    source.release();
    assert!(
        wait_for_players(LONG),
        "the thread ends once its read returns"
    );
}
