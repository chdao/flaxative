//! The `FrameBus`: latest frame wins, readers never wait for writers, removal forgets.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use flaxative_video::{FrameBus, VideoFrame, VideoKey};

/// Measures how long the current thread was *blocked* (asleep, not runnable) during a call.
///
/// On a loaded machine any thread can be preempted for several milliseconds, which says
/// nothing about locks. On Linux, `/proc/thread-self/schedstat` gives the thread's time on a
/// CPU and its time waiting for one; wall time minus both is the time it slept, which is what
/// waiting on a lock looks like. Elsewhere the wall time is all there is, and
/// [`MAX_UNEXPLAINED_STALLS`] slow calls are tolerated as preemption.
struct Stopwatch {
    start: Instant,
    sched: Option<u64>,
}

const MAX_UNEXPLAINED_STALLS: usize = 3;

fn scheduled_ns() -> Option<u64> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let text = std::fs::read_to_string("/proc/thread-self/schedstat").ok()?;
    let mut fields = text.split_whitespace().map(|f| f.parse::<u64>().ok());
    Some(fields.next()?? + fields.next()??)
}

impl Stopwatch {
    fn start() -> Self {
        let sched = scheduled_ns();
        Stopwatch {
            start: Instant::now(),
            sched,
        }
    }

    /// (time blocked, whether that figure is exact).
    fn blocked(&self) -> (Duration, bool) {
        let wall = self.start.elapsed();
        match (self.sched, scheduled_ns()) {
            (Some(before), Some(after)) => (
                wall.saturating_sub(Duration::from_nanos(after.saturating_sub(before))),
                true,
            ),
            _ => (wall, false),
        }
    }
}

/// Collects the stalls of one thread and checks them against the 5 ms limit.
#[derive(Default)]
struct Stalls {
    worst: Duration,
    over_limit: usize,
    exact: bool,
}

impl Stalls {
    const LIMIT: Duration = Duration::from_millis(5);

    fn record(&mut self, watch: &Stopwatch) {
        let (blocked, exact) = watch.blocked();
        self.exact = exact;
        self.worst = self.worst.max(blocked);
        if blocked >= Self::LIMIT {
            self.over_limit += 1;
        }
    }

    fn check(&self, what: &str) {
        let allowed = if self.exact {
            0
        } else {
            MAX_UNEXPLAINED_STALLS
        };
        assert!(
            self.over_limit <= allowed,
            "{} {what}s blocked for 5 ms or more (worst {:?})",
            self.over_limit,
            self.worst
        );
    }
}

fn frame(ts: i64) -> VideoFrame {
    VideoFrame::i420(4, 4, ts, vec![16; 16], vec![128; 4], vec![128; 4])
}

fn remote(sid: &str) -> VideoKey {
    VideoKey::Remote { sid: sid.into() }
}

fn assert_send_sync_clone<T: Send + Sync + Clone + 'static>() {}

#[test]
fn bus_is_shareable() {
    assert_send_sync_clone::<FrameBus>();
    assert_send_sync_clone::<VideoFrame>();
}

#[test]
fn bus_latest_frame_wins() {
    let bus = FrameBus::new();
    let key = remote("TR_a");
    assert!(bus.get(&key).is_none());
    assert!(bus.generation(&key).is_none());
    for ts in 0..10 {
        bus.publish(key.clone(), frame(ts));
    }
    let (generation, latest) = bus.get(&key).unwrap();
    assert_eq!(latest.timestamp_us, 9);
    assert_eq!(bus.generation(&key), Some(generation));

    // Every publish moves the generation forward, so a reader can tell a new frame from one
    // it already drew.
    bus.publish(key.clone(), frame(10));
    let (next, latest) = bus.get(&key).unwrap();
    assert!(next > generation);
    assert_eq!(latest.timestamp_us, 10);

    // Keys are independent, and a clone of the bus is the same bus.
    let other = bus.clone();
    other.publish(VideoKey::LocalCapture, frame(99));
    other.publish(
        VideoKey::Preview {
            stream_key: "guild:1:2:3".into(),
        },
        frame(1),
    );
    other.publish(
        VideoKey::Source {
            id: "screen:0".into(),
        },
        frame(2),
    );
    assert_eq!(bus.get(&VideoKey::LocalCapture).unwrap().1.timestamp_us, 99);
    assert_eq!(bus.get(&key).unwrap().1.timestamp_us, 10);
    let mut keys = bus.keys();
    keys.sort();
    assert_eq!(keys.len(), 4);
    assert!(keys.contains(&key) && keys.contains(&VideoKey::LocalCapture));
}

#[test]
fn bus_remove_forgets_key() {
    let bus = FrameBus::new();
    let key = remote("TR_b");
    bus.publish(key.clone(), frame(1));
    let (old_generation, _) = bus.get(&key).unwrap();
    bus.remove(&key);
    assert!(bus.get(&key).is_none());
    assert!(bus.generation(&key).is_none());
    assert!(bus.keys().is_empty());
    bus.remove(&key); // removing twice is fine

    // A key that comes back never reuses a generation a view may still hold.
    bus.publish(key.clone(), frame(2));
    let (new_generation, f) = bus.get(&key).unwrap();
    assert!(new_generation > old_generation);
    assert_eq!(f.timestamp_us, 2);
}

#[test]
fn bus_does_not_keep_frames_it_replaced() {
    let bus = FrameBus::new();
    let first = frame(1);
    let probe = match &first.data {
        flaxative_video::FrameData::I420 { y, .. } => Arc::downgrade(y),
        _ => unreachable!(),
    };
    bus.publish(VideoKey::LocalCapture, first);
    assert!(probe.upgrade().is_some());
    bus.publish(VideoKey::LocalCapture, frame(2));
    assert!(
        probe.upgrade().is_none(),
        "the replaced frame is still referenced"
    );
}

#[test]
fn bus_reader_never_blocks_writer() {
    let bus = FrameBus::new();
    let key = remote("TR_c");
    let stop = Arc::new(AtomicBool::new(false));
    let writer = {
        let (bus, key, stop) = (bus.clone(), key.clone(), stop.clone());
        thread::spawn(move || {
            let mut ts = 0;
            let mut stalls = Stalls::default();
            let start = Instant::now();
            while !stop.load(Ordering::Relaxed) {
                let watch = Stopwatch::start();
                bus.publish(key.clone(), frame(ts));
                stalls.record(&watch);
                ts += 1;
                // 1 kHz.
                let next = start + Duration::from_millis(ts as u64);
                if let Some(wait) = next.checked_duration_since(Instant::now()) {
                    thread::sleep(wait);
                }
            }
            (ts, stalls)
        })
    };

    let start = Instant::now();
    let mut last_generation = 0u64;
    let mut last_ts = -1i64;
    let mut reads = 0i64;
    let mut read_stalls = Stalls::default();
    while start.elapsed() < Duration::from_secs(2) {
        let watch = Stopwatch::start();
        let got = bus.get(&key);
        let generation = bus.generation(&key);
        read_stalls.record(&watch);
        if let Some((g, f)) = got {
            assert!(
                g >= last_generation,
                "generation went back: {g} after {last_generation}"
            );
            assert!(f.timestamp_us >= last_ts, "older frame after a newer one");
            if g == last_generation {
                assert_eq!(f.timestamp_us, last_ts, "same generation, different frame");
            }
            assert!(generation.unwrap() >= g);
            last_generation = g;
            last_ts = f.timestamp_us;
        }
        reads += 1;
    }
    stop.store(true, Ordering::Relaxed);
    let (written, write_stalls) = writer.join().unwrap();

    read_stalls.check("read");
    write_stalls.check("write");
    assert!(
        written > 1000,
        "writer published only {written} frames in 2 s"
    );
    assert!(reads > written, "reader made only {reads} reads");
    assert!(last_ts > 0);
}
