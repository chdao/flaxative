//! The processor: cadence, governor and the fail-closed rule (plan Task 5, spec §5.5, §8.1,
//! §10). A fake segmenter answers a fixed disc; failures and delays are scripted, and time
//! is a fake clock the test and the fakes advance.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use flaxative_camera_fx::background::BackgroundSource;
use flaxative_camera_fx::blur::{Blur, blur_pixels};
use flaxative_camera_fx::processor::{
    FxConfig, Health, MASK_KEPT_AFTER_FAILURE_FRAMES, MAX_SEGMENT_INTERVAL_MS,
    MIN_SEGMENT_INTERVAL_MS, Mode, Output, Processor, SegmentError, Segmenter, UNAVAILABLE_BLUR_PX,
};
use flaxative_camera_fx::{EDGE, Planes};
use flaxative_video::{FrameData, VideoFrame};
use proptest::prelude::*;

// ---------------------------------------------------------------------------------------
// Fakes
// ---------------------------------------------------------------------------------------

/// Microseconds of fake time, shared by the test, the processor's clock and the fakes.
#[derive(Clone, Default)]
struct Clock(Arc<AtomicU64>);

impl Clock {
    fn now(&self) -> Duration {
        Duration::from_micros(self.0.load(Ordering::SeqCst))
    }
    fn advance(&self, by: Duration) {
        self.0.fetch_add(by.as_micros() as u64, Ordering::SeqCst);
    }
    fn set(&self, at: Duration) {
        self.0.store(at.as_micros() as u64, Ordering::SeqCst);
    }
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Ok,
    Fail,
}

/// A segmenter that answers a disc of radius 64 texels in the middle, after `delay` of fake
/// time; its results follow `script`, then `Ok` (or `Fail` when `fail_after_script`).
#[derive(Clone)]
struct FakeSegmenter {
    clock: Clock,
    delay: Arc<Mutex<Duration>>,
    script: Arc<Mutex<VecDeque<Step>>>,
    fail_after_script: Arc<Mutex<bool>>,
    calls: Arc<AtomicUsize>,
}

impl FakeSegmenter {
    fn new(clock: &Clock) -> Self {
        FakeSegmenter {
            clock: clock.clone(),
            delay: Arc::new(Mutex::new(Duration::ZERO)),
            script: Arc::new(Mutex::new(VecDeque::new())),
            fail_after_script: Arc::new(Mutex::new(false)),
            calls: Arc::new(AtomicUsize::new(0)),
        }
    }
    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
    fn script(&self, steps: &[Step]) {
        self.script.lock().unwrap().extend(steps.iter().copied());
    }
    fn fail_from_now_on(&self, fail: bool) {
        *self.fail_after_script.lock().unwrap() = fail;
    }
    fn set_delay(&self, delay: Duration) {
        *self.delay.lock().unwrap() = delay;
    }
}

impl Segmenter for FakeSegmenter {
    fn segment(&mut self, input: &[f32], alphas: &mut [f32]) -> Result<(), SegmentError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.clock.advance(*self.delay.lock().unwrap());
        let step = self.script.lock().unwrap().pop_front().unwrap_or(
            if *self.fail_after_script.lock().unwrap() {
                Step::Fail
            } else {
                Step::Ok
            },
        );
        if matches!(step, Step::Fail) {
            return Err(SegmentError::Run("scripted".into()));
        }
        assert_eq!(input.len(), 3 * EDGE * EDGE);
        let c = EDGE as f32 / 2.0;
        for (i, a) in alphas.iter_mut().enumerate() {
            let (x, y) = ((i % EDGE) as f32 + 0.5, (i / EDGE) as f32 + 0.5);
            *a = if (x - c).powi(2) + (y - c).powi(2) <= 64.0 * 64.0 {
                1.0
            } else {
                0.0
            };
        }
        Ok(())
    }
}

/// A custom background of one colour; `None` while `gone`; each call costs `cost` of fake time.
#[derive(Clone)]
struct FakeSource {
    clock: Clock,
    yuv: (u8, u8, u8),
    gone: Arc<Mutex<bool>>,
    cost: Arc<Mutex<Duration>>,
    asked: Arc<Mutex<Vec<Duration>>>,
}

impl FakeSource {
    fn new(clock: &Clock, yuv: (u8, u8, u8)) -> Self {
        FakeSource {
            clock: clock.clone(),
            yuv,
            gone: Arc::new(Mutex::new(false)),
            cost: Arc::new(Mutex::new(Duration::ZERO)),
            asked: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl BackgroundSource for FakeSource {
    fn frame(&mut self, at: Duration, width: u32, height: u32) -> Option<Planes> {
        self.asked.lock().unwrap().push(at);
        self.clock.advance(*self.cost.lock().unwrap());
        if *self.gone.lock().unwrap() {
            return None;
        }
        Planes::filled(width, height, self.yuv)
    }
}

fn processor(clock: &Clock, segmenter: &FakeSegmenter) -> Processor {
    let c = clock.clone();
    Processor::new(Box::new(segmenter.clone())).with_clock(Box::new(move || c.now()))
}

const BLUR: FxConfig = FxConfig {
    mode: Mode::Blur,
    strength: 50,
};
const CUSTOM: FxConfig = FxConfig {
    mode: Mode::Custom,
    strength: 50,
};
const NONE: FxConfig = FxConfig {
    mode: Mode::None,
    strength: 50,
};

// ---------------------------------------------------------------------------------------
// Frames
// ---------------------------------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u8 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 56) as u8
    }
}

fn noise_frame(w: u32, h: u32, seed: u64) -> VideoFrame {
    let mut rng = Rng(seed);
    let (cw, ch) = (w.div_ceil(2) as usize, h.div_ceil(2) as usize);
    let y = (0..w as usize * h as usize).map(|_| rng.next()).collect();
    let u = (0..cw * ch).map(|_| rng.next()).collect();
    let v = (0..cw * ch).map(|_| rng.next()).collect();
    VideoFrame::i420(w, h, seed as i64, y, u, v)
}

fn planes(frame: &VideoFrame) -> Planes {
    Planes::from_frame(frame).expect("I420")
}

fn y_at(frame: &VideoFrame, x: u32, y: u32) -> u8 {
    let p = planes(frame);
    p.y()[(y * p.width() + x) as usize]
}

fn blurred(frame: &VideoFrame, px: u32) -> Planes {
    Blur::new().apply(frame, px).expect("blur")
}

fn assert_full_blur(out: &Output, frame: &VideoFrame) {
    assert_eq!(out.health, Health::Unavailable);
    assert_eq!(planes(&out.frame), blurred(frame, UNAVAILABLE_BLUR_PX));
}

fn same_arcs(a: &VideoFrame, b: &VideoFrame) -> bool {
    match (&a.data, &b.data) {
        (
            FrameData::I420 {
                y: ay,
                u: au,
                v: av,
                ..
            },
            FrameData::I420 {
                y: by,
                u: bu,
                v: bv,
                ..
            },
        ) => Arc::ptr_eq(ay, by) && Arc::ptr_eq(au, bu) && Arc::ptr_eq(av, bv),
        _ => false,
    }
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

// ---------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------

#[test]
fn none_returns_the_same_arcs() {
    let clock = Clock::default();
    let seg = FakeSegmenter::new(&clock);
    let mut p = processor(&clock, &seg);
    let frame = noise_frame(64, 36, 1);
    // Unconfigured is `none`.
    let out = p.process(&frame, ms(0));
    assert!(same_arcs(&out.frame, &frame));
    assert_eq!(out.health, Health::Ok);
    p.configure(NONE);
    let out = p.process(&frame, ms(33));
    assert!(same_arcs(&out.frame, &frame));
    assert!(!out.timing.segmented);
    assert_eq!(seg.calls(), 0);
}

#[test]
fn before_the_first_mask_the_output_is_the_background_only() {
    let clock = Clock::default();
    let seg = FakeSegmenter::new(&clock);
    let frame = noise_frame(160, 90, 2);

    let mut p = processor(&clock, &seg);
    p.configure(BLUR);
    let out = p.process(&frame, ms(0));
    assert_eq!(out.health, Health::Ok);
    assert!(
        out.timing.segmented,
        "the first inference runs on the first frame"
    );
    assert_eq!(planes(&out.frame), blurred(&frame, blur_pixels(50)));
    assert_eq!(out.frame.timestamp_us, frame.timestamp_us);

    // A first inference that fails: still the background only, not yet unavailable.
    let failing = FakeSegmenter::new(&clock);
    failing.script(&[Step::Fail, Step::Fail]);
    let mut p = processor(&clock, &failing);
    p.configure(BLUR);
    for t in [0, 50] {
        let out = p.process(&frame, ms(t));
        assert_eq!(out.health, Health::Ok);
        assert_eq!(planes(&out.frame), blurred(&frame, blur_pixels(50)));
    }

    let mut p = processor(&clock, &seg);
    p.configure(CUSTOM);
    p.set_background(Some(Box::new(FakeSource::new(&clock, (200, 90, 60)))));
    let out = p.process(&frame, ms(0));
    assert_eq!(out.health, Health::Ok);
    assert_eq!(
        planes(&out.frame),
        Planes::filled(160, 90, (200, 90, 60)).unwrap()
    );
}

#[test]
fn blur_keeps_the_person_and_blurs_the_rest() {
    let clock = Clock::default();
    let seg = FakeSegmenter::new(&clock);
    let mut p = processor(&clock, &seg);
    p.configure(BLUR);
    let first = noise_frame(160, 90, 3);
    p.process(&first, ms(0));
    let frame = noise_frame(160, 90, 4);
    let out = p.process(&frame, ms(33));
    assert_eq!(out.health, Health::Ok);
    let bg = blurred(&frame, blur_pixels(50));
    // The disc's centre is the person: the frame's own pixels.
    for (x, y) in [(80, 45), (78, 44), (83, 47)] {
        assert_eq!(y_at(&out.frame, x, y), y_at(&frame, x, y));
    }
    // The corners are the blurred background.
    for (x, y) in [(0, 0), (159, 0), (0, 89), (159, 89), (5, 40)] {
        assert_eq!(y_at(&out.frame, x, y), bg.y()[(y * 160 + x) as usize]);
    }
}

#[test]
fn custom_shows_the_source_behind_the_person() {
    let clock = Clock::default();
    let seg = FakeSegmenter::new(&clock);
    let mut p = processor(&clock, &seg);
    p.configure(CUSTOM);
    let source = FakeSource::new(&clock, (30, 100, 160));
    p.set_background(Some(Box::new(source.clone())));
    p.process(&noise_frame(160, 90, 5), ms(10));
    let frame = noise_frame(160, 90, 6);
    let out = p.process(&frame, ms(43));
    assert_eq!(out.health, Health::Ok);
    assert_eq!(y_at(&out.frame, 80, 45), y_at(&frame, 80, 45));
    for (x, y) in [(0, 0), (159, 89), (2, 50)] {
        assert_eq!(y_at(&out.frame, x, y), 30);
    }
    let o = planes(&out.frame);
    assert_eq!(o.u()[0], 100);
    assert_eq!(o.v()[0], 160);
    // The source is asked for the time since it was set.
    assert_eq!(*source.asked.lock().unwrap(), vec![ms(0), ms(33)]);
}

#[test]
fn segmentation_runs_at_most_every_50_ms() {
    assert_eq!(MIN_SEGMENT_INTERVAL_MS, 50);
    let clock = Clock::default();
    let seg = FakeSegmenter::new(&clock);
    let mut p = processor(&clock, &seg);
    p.configure(BLUR);
    let frame = noise_frame(64, 36, 7);
    let mut ran = Vec::new();
    for i in 0..10u64 {
        let out = p.process(&frame, ms(i * 33));
        ran.push(out.timing.segmented);
        assert_eq!(out.timing.mask_interval_ms, 50);
    }
    assert_eq!(
        ran,
        [
            true, false, true, false, true, false, true, false, true, false
        ]
    );
    assert_eq!(seg.calls(), 5);
}

#[test]
fn a_failed_inference_keeps_the_mask_for_15_frames_then_full_blur() {
    assert_eq!(MASK_KEPT_AFTER_FAILURE_FRAMES, 15);
    assert_eq!(UNAVAILABLE_BLUR_PX, 20);
    for config in [BLUR, CUSTOM] {
        let clock = Clock::default();
        let seg = FakeSegmenter::new(&clock);
        let mut p = processor(&clock, &seg);
        p.configure(config);
        p.set_background(Some(Box::new(FakeSource::new(&clock, (40, 128, 128)))));
        // Every frame is 50 ms apart, so every frame runs an inference.
        let mut t = 0;
        let mut next = |p: &mut Processor, seed| {
            let frame = noise_frame(160, 90, seed);
            let out = p.process(&frame, ms(t));
            t += 50;
            (frame, out)
        };
        next(&mut p, 10); // the first mask
        let (frame, out) = next(&mut p, 11);
        assert_eq!(out.health, Health::Ok);
        let person = y_at(&frame, 80, 45);
        assert_eq!(y_at(&out.frame, 80, 45), person);

        seg.fail_from_now_on(true);
        for i in 0..15 {
            let (frame, out) = next(&mut p, 20 + i);
            assert_eq!(out.health, Health::Ok, "kept mask, frame {i}");
            assert!(out.timing.segmented);
            assert_eq!(y_at(&out.frame, 80, 45), y_at(&frame, 80, 45));
        }
        for i in 0..5 {
            let (frame, out) = next(&mut p, 40 + i);
            assert_full_blur(&out, &frame);
        }
        // It stays fully blurred even if the segmenter recovers: only a new choice retries.
        seg.fail_from_now_on(false);
        let (frame, out) = next(&mut p, 50);
        assert_full_blur(&out, &frame);
    }
}

#[test]
fn unavailable_processor_blurs_everything_from_the_first_frame() {
    let clock = Clock::default();
    for config in [BLUR, CUSTOM] {
        let mut p = Processor::unavailable();
        p.configure(config);
        p.set_background(Some(Box::new(FakeSource::new(&clock, (40, 128, 128)))));
        for i in 0..4u64 {
            let frame = noise_frame(64, 36, 60 + i);
            let out = p.process(&frame, ms(i * 33));
            assert_full_blur(&out, &frame);
        }
        // Choosing again changes nothing: there is no segmenter to retry.
        p.configure(config);
        let frame = noise_frame(64, 36, 70);
        assert_full_blur(&p.process(&frame, ms(500)), &frame);
    }
}

#[test]
fn a_custom_source_that_returns_none_is_unavailable() {
    let clock = Clock::default();
    let seg = FakeSegmenter::new(&clock);
    let mut p = processor(&clock, &seg);
    p.configure(CUSTOM);
    // No source at all.
    let frame = noise_frame(64, 36, 80);
    assert_full_blur(&p.process(&frame, ms(0)), &frame);
    // A source that has nothing to give, with and without a mask.
    let source = FakeSource::new(&clock, (40, 128, 128));
    p.set_background(Some(Box::new(source.clone())));
    p.process(&noise_frame(64, 36, 81), ms(50));
    *source.gone.lock().unwrap() = true;
    let frame = noise_frame(64, 36, 82);
    assert_full_blur(&p.process(&frame, ms(100)), &frame);
    // A source that is back gives the background again (the file came back, a video's
    // first frame arrived): this one is not latched.
    *source.gone.lock().unwrap() = false;
    let out = p.process(&noise_frame(64, 36, 83), ms(150));
    assert_eq!(out.health, Health::Ok);
    assert_eq!(y_at(&out.frame, 0, 0), 40);
}

#[test]
fn a_size_change_resets_the_mask_and_shows_background_only_once() {
    let clock = Clock::default();
    let seg = FakeSegmenter::new(&clock);
    let mut p = processor(&clock, &seg);
    p.configure(BLUR);
    p.process(&noise_frame(160, 90, 90), ms(0));
    let frame = noise_frame(160, 90, 91);
    let out = p.process(&frame, ms(33));
    assert_eq!(y_at(&out.frame, 80, 45), y_at(&frame, 80, 45));

    // A new size, 10 ms later: the mask is gone and an inference runs at once.
    let frame = noise_frame(128, 96, 92);
    let out = p.process(&frame, ms(43));
    assert!(out.timing.segmented);
    assert_eq!(planes(&out.frame), blurred(&frame, blur_pixels(50)));
    let frame = noise_frame(128, 96, 93);
    let out = p.process(&frame, ms(76));
    assert_eq!(out.health, Health::Ok);
    assert_eq!(y_at(&out.frame, 64, 48), y_at(&frame, 64, 48));
    assert_ne!(planes(&out.frame), blurred(&frame, blur_pixels(50)));
}

#[test]
fn switching_from_none_resets_the_mask() {
    let clock = Clock::default();
    let seg = FakeSegmenter::new(&clock);
    let mut p = processor(&clock, &seg);
    p.configure(BLUR);
    p.process(&noise_frame(160, 90, 100), ms(0));
    p.process(&noise_frame(160, 90, 101), ms(33));
    p.configure(NONE);
    p.process(&noise_frame(160, 90, 102), ms(66));
    p.configure(BLUR);
    let frame = noise_frame(160, 90, 103);
    let out = p.process(&frame, ms(70));
    assert!(out.timing.segmented, "a fresh choice segments at once");
    assert_eq!(planes(&out.frame), blurred(&frame, blur_pixels(50)));
}

#[test]
fn changing_strength_keeps_the_mask() {
    let clock = Clock::default();
    let seg = FakeSegmenter::new(&clock);
    let mut p = processor(&clock, &seg);
    p.configure(BLUR);
    p.process(&noise_frame(160, 90, 110), ms(0));
    p.configure(FxConfig {
        mode: Mode::Blur,
        strength: 100,
    });
    let frame = noise_frame(160, 90, 111);
    let out = p.process(&frame, ms(33));
    assert!(!out.timing.segmented);
    assert_eq!(y_at(&out.frame, 80, 45), y_at(&frame, 80, 45));
    let bg = blurred(&frame, blur_pixels(100));
    assert_eq!(y_at(&out.frame, 0, 0), bg.y()[0]);
    // Blur to custom keeps it too.
    p.configure(CUSTOM);
    p.set_background(Some(Box::new(FakeSource::new(&clock, (40, 128, 128)))));
    let frame = noise_frame(160, 90, 112);
    let out = p.process(&frame, ms(40));
    assert!(!out.timing.segmented);
    assert_eq!(y_at(&out.frame, 80, 45), y_at(&frame, 80, 45));
    assert_eq!(y_at(&out.frame, 0, 0), 40);
}

#[test]
fn the_governor_doubles_and_halves() {
    assert_eq!(MAX_SEGMENT_INTERVAL_MS, 200);
    let clock = Clock::default();
    let seg = FakeSegmenter::new(&clock);
    let mut p = processor(&clock, &seg);
    p.configure(CUSTOM);
    let source = FakeSource::new(&clock, (40, 128, 128));
    p.set_background(Some(Box::new(source.clone())));
    let frame = noise_frame(64, 36, 120);
    let mut t = Duration::ZERO;
    let mut run = |p: &mut Processor, n: usize| -> Vec<u32> {
        (0..n)
            .map(|_| {
                clock.set(t);
                let out = p.process(&frame, t);
                t += ms(33);
                out.timing.mask_interval_ms
            })
            .collect()
    };
    // Cheap frames: nothing changes.
    let intervals = run(&mut p, 40);
    assert!(intervals.iter().all(|&i| i == 50));

    // Every frame takes 25 ms of a 33 ms interval (75 %, above 60 %). The median of the last
    // 30 is slow from the 16th slow frame on; each frame reports the interval it ran under.
    *source.cost.lock().unwrap() = ms(25);
    let intervals = run(&mut p, 60);
    assert!(intervals[..=15].iter().all(|&i| i == 50), "{intervals:?}");
    assert_eq!(intervals[16], 100, "{intervals:?}");
    // After a change the governor judges 30 new frames before the next one.
    assert!(
        intervals[16..=45].iter().all(|&i| i == 100),
        "{intervals:?}"
    );
    assert_eq!(intervals[46], 200, "{intervals:?}");
    let intervals = run(&mut p, 120);
    assert!(intervals.iter().all(|&i| i == 200), "never above 200 ms");

    // Cheap again (1 ms, under 30 %): the median is cheap from the 16th frame on, then 300
    // calm frames halve the interval, and 300 more halve it again.
    *source.cost.lock().unwrap() = ms(1);
    let intervals = run(&mut p, 700);
    assert!(intervals[..=314].iter().all(|&i| i == 200), "{intervals:?}");
    assert_eq!(intervals[315], 100);
    assert!(intervals[315..=614].iter().all(|&i| i == 100));
    assert_eq!(intervals[615], 50);
    let intervals = run(&mut p, 400);
    assert!(intervals.iter().all(|&i| i == 50), "never below 50 ms");
}

#[test]
fn the_governor_counts_the_segmenter_time() {
    let clock = Clock::default();
    let seg = FakeSegmenter::new(&clock);
    // An inference on every second frame, each taking 45 ms: the median of 30 frames is
    // 22.5 ms, above 60 % of 33 ms.
    seg.set_delay(ms(45));
    let mut p = processor(&clock, &seg);
    p.configure(BLUR);
    let frame = noise_frame(64, 36, 121);
    let mut last = 0;
    for i in 0..60u64 {
        clock.set(ms(i * 33));
        let out = p.process(&frame, ms(i * 33));
        if out.timing.segmented {
            assert!(out.timing.total_ms >= 45.0);
        }
        last = out.timing.mask_interval_ms;
    }
    assert!(last > 50, "slow inferences slow the cadence down");
}

#[test]
fn configure_none_after_unavailable_returns_raw_frames() {
    let clock = Clock::default();
    let mut p = Processor::unavailable();
    p.configure(BLUR);
    let frame = noise_frame(64, 36, 130);
    assert_full_blur(&p.process(&frame, ms(0)), &frame);
    p.configure(NONE);
    let frame = noise_frame(64, 36, 131);
    let out = p.process(&frame, ms(33));
    assert_eq!(out.health, Health::Ok);
    assert!(same_arcs(&out.frame, &frame));

    // The same after a latched failure.
    let seg = FakeSegmenter::new(&clock);
    seg.fail_from_now_on(true);
    let mut p = processor(&clock, &seg);
    p.configure(BLUR);
    for i in 0..20u64 {
        p.process(&noise_frame(64, 36, 140 + i), ms(i * 50));
    }
    p.configure(NONE);
    let frame = noise_frame(64, 36, 160);
    let out = p.process(&frame, ms(2000));
    assert_eq!(out.health, Health::Ok);
    assert!(same_arcs(&out.frame, &frame));
}

#[test]
fn reconfiguring_an_effect_retries_once() {
    let clock = Clock::default();
    let seg = FakeSegmenter::new(&clock);
    seg.fail_from_now_on(true);
    let mut p = processor(&clock, &seg);
    p.configure(BLUR);
    let mut t = 0;
    for i in 0..20u64 {
        p.process(&noise_frame(160, 90, 170 + i), ms(t));
        t += 50;
    }
    let calls = seg.calls();
    let frame = noise_frame(160, 90, 190);
    assert_full_blur(&p.process(&frame, ms(t)), &frame);
    t += 50;
    assert_eq!(seg.calls(), calls, "no retry on a timer");

    // The user chooses Blur again; the segmenter works now.
    seg.fail_from_now_on(false);
    p.configure(BLUR);
    let frame = noise_frame(160, 90, 191);
    let out = p.process(&frame, ms(t));
    t += 50;
    assert_eq!(seg.calls(), calls + 1);
    assert_eq!(out.health, Health::Ok);
    assert_eq!(planes(&out.frame), blurred(&frame, blur_pixels(50)));
    let frame = noise_frame(160, 90, 192);
    let out = p.process(&frame, ms(t));
    assert_eq!(out.health, Health::Ok);
    assert_eq!(y_at(&out.frame, 80, 45), y_at(&frame, 80, 45));
}

#[test]
fn a_frame_that_cannot_be_read_is_never_sent_raw() {
    let clock = Clock::default();
    let seg = FakeSegmenter::new(&clock);
    let mut p = processor(&clock, &seg);
    p.configure(BLUR);
    // Planes too short for the size.
    let bad = VideoFrame {
        width: 64,
        height: 36,
        timestamp_us: 5,
        data: FrameData::I420 {
            y: vec![200; 10].into(),
            u: vec![200; 10].into(),
            v: vec![200; 10].into(),
            strides: [64, 32, 32],
        },
    };
    let out = p.process(&bad, ms(0));
    assert_eq!(out.health, Health::Unavailable);
    assert!(!same_arcs(&out.frame, &bad));
    assert_eq!(out.frame.timestamp_us, 5);
    assert!(out.frame.validate().is_ok());
    assert_eq!((out.frame.width, out.frame.height), (64, 36));
    // A frame of no size, and an absurd one.
    for (w, h) in [(0, 0), (100_000, 2)] {
        let bad = VideoFrame {
            width: w,
            height: h,
            timestamp_us: 0,
            data: FrameData::I420 {
                y: vec![1; 4].into(),
                u: vec![1; 1].into(),
                v: vec![1; 1].into(),
                strides: [w, w / 2, w / 2],
            },
        };
        let out = p.process(&bad, ms(50));
        assert_eq!(out.health, Health::Unavailable);
        assert!(out.frame.validate().is_ok());
    }
    // A good frame after them is processed as usual.
    let out = p.process(&noise_frame(64, 36, 200), ms(100));
    assert_eq!(out.health, Health::Ok);
}

#[test]
fn a_frame_of_another_format_is_converted() {
    let clock = Clock::default();
    let seg = FakeSegmenter::new(&clock);
    let mut p = processor(&clock, &seg);
    p.configure(BLUR);
    let rgba = VideoFrame::rgba(64, 36, 9, vec![128; 64 * 36 * 4]);
    let out = p.process(&rgba, ms(0));
    assert_eq!(out.health, Health::Ok);
    assert_eq!(out.frame.format(), flaxative_video::PixelFormat::I420);
    assert_eq!((out.frame.width, out.frame.height), (64, 36));
}

#[test]
fn debug_shows_no_pixels() {
    let clock = Clock::default();
    let seg = FakeSegmenter::new(&clock);
    let mut p = processor(&clock, &seg);
    p.configure(BLUR);
    p.process(
        &VideoFrame::i420(4, 2, 0, vec![123; 8], vec![77; 2], vec![77; 2]),
        ms(0),
    );
    let text = format!("{p:?}");
    assert!(text.starts_with("Processor"), "{text}");
    assert!(text.contains("Blur"), "{text}");
    assert!(!text.contains("123"), "{text}");
    assert!(!text.contains("77"), "{text}");
    assert!(text.len() < 400, "{text}");
}

// ---------------------------------------------------------------------------------------
// The rule, under random sequences
// ---------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
enum Event {
    Frame { size: usize, seed: u64, gap_ms: u64 },
    Configure { custom: bool, strength: u8 },
    Segmenter(bool),
    SourceGone(bool),
}

fn event() -> impl Strategy<Value = Event> {
    prop_oneof![
        6 => (0..3usize, any::<u64>(), 1..120u64)
            .prop_map(|(size, seed, gap_ms)| Event::Frame { size, seed, gap_ms }),
        1 => (any::<bool>(), 0..=100u8)
            .prop_map(|(custom, strength)| Event::Configure { custom, strength }),
        1 => any::<bool>().prop_map(Event::Segmenter),
        1 => any::<bool>().prop_map(Event::SourceGone),
    ]
}

const SIZES: [(u32, u32); 3] = [(64, 36), (97, 55), (160, 90)];

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn no_output_equals_its_input_while_an_effect_is_on(
        first_custom in any::<bool>(),
        events in prop::collection::vec(event(), 1..60),
    ) {
        let clock = Clock::default();
        let seg = FakeSegmenter::new(&clock);
        let mut p = processor(&clock, &seg);
        p.configure(FxConfig {
            mode: if first_custom { Mode::Custom } else { Mode::Blur },
            strength: 50,
        });
        let source = FakeSource::new(&clock, (40, 128, 128));
        p.set_background(Some(Box::new(source.clone())));
        let mut t = Duration::ZERO;
        for e in events {
            match e {
                Event::Frame { size, seed, gap_ms } => {
                    let (w, h) = SIZES[size];
                    let frame = noise_frame(w, h, seed);
                    clock.set(t);
                    let out = p.process(&frame, t);
                    t += ms(gap_ms);
                    prop_assert!(!same_arcs(&out.frame, &frame));
                    let (o, i) = (planes(&out.frame), planes(&frame));
                    prop_assert_ne!(o.y(), i.y());
                }
                Event::Configure { custom, strength } => p.configure(FxConfig {
                    mode: if custom { Mode::Custom } else { Mode::Blur },
                    strength,
                }),
                Event::Segmenter(fail) => seg.fail_from_now_on(fail),
                Event::SourceGone(gone) => *source.gone.lock().unwrap() = gone,
            }
        }
    }
}

#[test]
fn the_processor_moves_to_the_effects_thread() {
    fn send<T: Send>() {}
    send::<Processor>();
    send::<Output>();
}
