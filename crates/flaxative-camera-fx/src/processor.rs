//! The processor (spec §5.5, §8.1, §10): what each camera frame becomes while a background
//! effect is chosen. It owns the cadence of segmentation, the governor that slows it down on
//! a slow machine, and **the fail-closed rule**: while an effect is configured, no output is
//! the input frame. It is the only code that decides so.
//!
//! | Situation | Output |
//! |---|---|
//! | `Mode::None` | the frame itself (the same planes) |
//! | Effect on, no mask yet | the background only: the frame blurred, or the custom picture |
//! | An inference fails | the last mask, for at most [`MASK_KEPT_AFTER_FAILURE_FRAMES`] frames |
//! | No segmenter; more failures; no custom picture; a frame that cannot be read | the whole frame blurred at [`UNAVAILABLE_BLUR_PX`], [`Health::Unavailable`] |
//!
//! A run of failed inferences is latched: the output stays fully blurred until the next
//! [`Processor::configure`] with an effect, which retries once (spec §5.5: no timer). A custom
//! source with nothing to give is not latched (a video's first frame may be on its way).

use std::collections::VecDeque;
use std::fmt;
use std::time::{Duration, Instant};

use flaxative_video::VideoFrame;
use flaxative_video::convert::to_i420;

use crate::background::{BackgroundSource, MAX_FRAME_EDGE};
use crate::blur::{Blur, blur_pixels};
use crate::composite::Compositor;
use crate::input::{MODEL_INPUT_LEN, model_input};
use crate::mask::MaskState;
use crate::{MASK_LEN, Planes};

pub use crate::segment::{SegmentError, Segmenter};

/// The shortest time between two inferences (`SEGMENT_INTERVAL_MS`, effects
/// `WebCameraEffectProtocol.ts:38`); the spike kept it (camera backgrounds spike, verdict).
pub const MIN_SEGMENT_INTERVAL_MS: u32 = 50;
/// The governor never spaces inferences further than this (spec §10: 50 → 100 → 200 ms).
pub const MAX_SEGMENT_INTERVAL_MS: u32 = 200;
/// Frames a failed inference may reuse the last mask before the frame is fully blurred.
pub const MASK_KEPT_AFTER_FAILURE_FRAMES: u32 = 15;
/// The blur of a frame the effect cannot process: strength 100's (spec §5.5).
pub const UNAVAILABLE_BLUR_PX: u32 = 20;

/// The governor's window: the median of this many processed frames (spec §10).
const GOVERNOR_WINDOW: usize = 30;
/// Above this share of the frame interval, the mask interval doubles.
const GOVERNOR_SLOW: f32 = 0.6;
/// Under this share for [`GOVERNOR_CALM_FRAMES`] frames in a row, it halves.
const GOVERNOR_FAST: f32 = 0.3;
const GOVERNOR_CALM_FRAMES: u32 = 300;

/// What the user chose (the core's `VideoSettings::background` and its strength).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// "No background": the camera's frames as they are.
    None,
    /// "Blur", at the configuration's strength.
    Blur,
    /// A custom background ([`Processor::set_background`]).
    Custom,
}

/// The effect's configuration: the mode and the blur strength (0–100, [`blur_pixels`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FxConfig {
    pub mode: Mode,
    pub strength: u8,
}

/// Whether the effect could do what was chosen for this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    Ok,
    /// The frame is fully blurred instead (spec §5.5).
    Unavailable,
}

/// How one frame went: for the log every 10 s (spec §8.2), never pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timing {
    /// The processor's own time on this frame, inference included.
    pub total_ms: f32,
    /// Whether an inference ran on this frame (it may have failed).
    pub segmented: bool,
    /// The interval between inferences this frame ran under.
    pub mask_interval_ms: u32,
}

/// A processed frame.
pub struct Output {
    pub frame: VideoFrame,
    pub health: Health,
    pub timing: Timing,
}

impl fmt::Debug for Output {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Output")
            .field("width", &self.frame.width)
            .field("height", &self.frame.height)
            .field("health", &self.health)
            .field("timing", &self.timing)
            .finish_non_exhaustive()
    }
}

/// A source of monotonic time for measuring the processor's own work.
pub type Clock = Box<dyn FnMut() -> Duration + Send>;

/// Spaces inferences out when frames take too long (spec §10).
struct Governor {
    interval_ms: u32,
    durations: VecDeque<f32>,
    gaps: VecDeque<f32>,
    last_now: Option<Duration>,
    calm: u32,
}

impl Governor {
    fn new() -> Self {
        Governor {
            interval_ms: MIN_SEGMENT_INTERVAL_MS,
            durations: VecDeque::with_capacity(GOVERNOR_WINDOW),
            gaps: VecDeque::with_capacity(GOVERNOR_WINDOW),
            last_now: None,
            calm: 0,
        }
    }

    /// Forgets the frames seen (a new run of the effect); the interval stays.
    fn restart(&mut self) {
        self.durations.clear();
        self.gaps.clear();
        self.last_now = None;
        self.calm = 0;
    }

    fn record(&mut self, now: Duration, total_ms: f32) {
        if let Some(gap) = self.last_now.and_then(|last| now.checked_sub(last)) {
            push(&mut self.gaps, gap.as_secs_f32() * 1000.0);
        }
        self.last_now = Some(now);
        push(&mut self.durations, total_ms);
        if self.durations.len() < GOVERNOR_WINDOW {
            return;
        }
        let (Some(spent), Some(frame)) = (median(&self.durations), median(&self.gaps)) else {
            return;
        };
        if frame <= 0.0 {
            return;
        }
        if spent > GOVERNOR_SLOW * frame {
            self.calm = 0;
            if self.interval_ms < MAX_SEGMENT_INTERVAL_MS {
                self.interval_ms = (self.interval_ms * 2).min(MAX_SEGMENT_INTERVAL_MS);
                // Judge the new interval on frames that ran under it.
                self.durations.clear();
            }
        } else if spent < GOVERNOR_FAST * frame {
            self.calm += 1;
            if self.calm >= GOVERNOR_CALM_FRAMES {
                self.calm = 0;
                self.interval_ms = (self.interval_ms / 2).max(MIN_SEGMENT_INTERVAL_MS);
            }
        } else {
            self.calm = 0;
        }
    }
}

fn push(window: &mut VecDeque<f32>, value: f32) {
    if window.len() == GOVERNOR_WINDOW {
        window.pop_front();
    }
    window.push_back(value);
}

fn median(window: &VecDeque<f32>) -> Option<f32> {
    let mut sorted: Vec<f32> = window.iter().copied().collect();
    sorted.sort_by(f32::total_cmp);
    let n = sorted.len();
    match n {
        0 => None,
        _ if n % 2 == 1 => sorted.get(n / 2).copied(),
        _ => Some((sorted.get(n / 2 - 1)? + sorted.get(n / 2)?) / 2.0),
    }
}

/// Decides what every camera frame becomes (spec §5.5). See the module's table.
pub struct Processor {
    segmenter: Option<Box<dyn Segmenter>>,
    config: FxConfig,
    background: Option<Box<dyn BackgroundSource>>,
    /// When the current background was first used (its `at` is measured from there).
    background_since: Option<Duration>,
    clock: Clock,
    /// The size the mask belongs to.
    size: Option<(u32, u32)>,
    mask_state: MaskState,
    mask: Vec<u8>,
    has_mask: bool,
    input: Vec<f32>,
    alphas: Vec<f32>,
    last_segment: Option<Duration>,
    /// Frames since the first failed inference of the current run of failures (0: none).
    failing_frames: u32,
    /// Too many failures: fully blurred until the next choice of an effect.
    failed: bool,
    blur: Blur,
    compositor: Compositor,
    governor: Governor,
}

impl fmt::Debug for Processor {
    // The configuration and the state, never a pixel, a mask or a background (spec §12).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Processor")
            .field("config", &self.config)
            .field("segmenter", &self.segmenter.is_some())
            .field("background", &self.background.is_some())
            .field("size", &self.size)
            .field("has_mask", &self.has_mask)
            .field("failing_frames", &self.failing_frames)
            .field("failed", &self.failed)
            .field("mask_interval_ms", &self.governor.interval_ms)
            .finish_non_exhaustive()
    }
}

impl Processor {
    /// A processor that segments with `segmenter`. It starts in [`Mode::None`].
    pub fn new(segmenter: Box<dyn Segmenter>) -> Self {
        Self::with_segmenter(Some(segmenter))
    }

    /// A processor with no segmenter (the runtime or the model did not load): every frame
    /// with an effect on is fully blurred, from the first (spec §5.5).
    pub fn unavailable() -> Self {
        Self::with_segmenter(None)
    }

    fn with_segmenter(segmenter: Option<Box<dyn Segmenter>>) -> Self {
        let start = Instant::now();
        Processor {
            segmenter,
            config: FxConfig {
                mode: Mode::None,
                strength: 50,
            },
            background: None,
            background_since: None,
            clock: Box::new(move || start.elapsed()),
            size: None,
            mask_state: MaskState::new(),
            mask: vec![0; MASK_LEN],
            has_mask: false,
            input: vec![0.0; MODEL_INPUT_LEN],
            alphas: vec![0.0; MASK_LEN],
            last_segment: None,
            failing_frames: 0,
            failed: false,
            blur: Blur::new(),
            compositor: Compositor::new(),
            governor: Governor::new(),
        }
    }

    /// Measures the processor's own work with `clock` instead of the system's monotonic
    /// clock (tests use a fake one).
    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }

    /// The current configuration.
    pub fn config(&self) -> FxConfig {
        self.config
    }

    /// Applies the user's choice from the next frame on. Turning an effect on from `none`
    /// starts a new mask; changing the strength or switching between blur and a custom
    /// background keeps it. Choosing an effect after a run of failures retries once.
    pub fn configure(&mut self, config: FxConfig) {
        let was = self.config.mode;
        self.config = config;
        if config.mode == Mode::None {
            return;
        }
        if was == Mode::None || self.failed {
            self.forget_mask();
            self.governor.restart();
        }
        self.failed = false;
        self.failing_frames = 0;
    }

    /// The custom background (spec D2: the runtime's, not the core's). `None` with
    /// [`Mode::Custom`] fails closed.
    pub fn set_background(&mut self, source: Option<Box<dyn BackgroundSource>>) {
        self.background = source;
        self.background_since = None;
    }

    /// What `frame` becomes. `now` is the caller's monotonic time (it paces segmentation and
    /// the background's animation).
    pub fn process(&mut self, frame: &VideoFrame, now: Duration) -> Output {
        if self.config.mode == Mode::None {
            return Output {
                frame: frame.clone(),
                health: Health::Ok,
                timing: Timing {
                    total_ms: 0.0,
                    segmented: false,
                    mask_interval_ms: self.governor.interval_ms,
                },
            };
        }
        let started = (self.clock)();
        let interval_ms = self.governor.interval_ms;
        let (out, health, segmented) = self.effect(frame, now);
        let total_ms = (self.clock)().saturating_sub(started).as_secs_f32() * 1000.0;
        self.governor.record(now, total_ms);
        Output {
            frame: out,
            health,
            timing: Timing {
                total_ms,
                segmented,
                mask_interval_ms: interval_ms,
            },
        }
    }

    /// The frame with an effect on: `(output, health, whether an inference ran)`.
    fn effect(&mut self, frame: &VideoFrame, now: Duration) -> (VideoFrame, Health, bool) {
        let Ok(frame) = to_i420(frame) else {
            return (unreadable(frame), Health::Unavailable, false);
        };
        let frame = &frame;
        let size = (frame.width, frame.height);
        if self.size != Some(size) {
            self.size = Some(size);
            self.forget_mask();
        }
        if self.failed || self.segmenter.is_none() {
            return (self.full_blur(frame), Health::Unavailable, false);
        }

        // A frame that arrives without a mask shows the background only, even when its own
        // inference succeeds (spec §5.5: "the first inference runs"); the mask serves from
        // the next frame on.
        let had_mask = self.has_mask;
        let segmented = self.segment_if_due(frame, now);
        if self.failing_frames > MASK_KEPT_AFTER_FAILURE_FRAMES {
            self.failed = true;
            return (self.full_blur(frame), Health::Unavailable, segmented);
        }

        let background = match self.config.mode {
            Mode::Custom => self.custom_background(frame, now),
            _ => self
                .blur
                .apply(frame, blur_pixels(self.config.strength))
                .ok(),
        };
        let Some(background) = background else {
            return (self.full_blur(frame), Health::Unavailable, segmented);
        };
        if !(had_mask && self.has_mask) {
            return (
                background.to_frame(frame.timestamp_us),
                Health::Ok,
                segmented,
            );
        }
        match self.compositor.composite(frame, &background, &self.mask) {
            Ok(out) => (out, Health::Ok, segmented),
            Err(_) => (self.full_blur(frame), Health::Unavailable, segmented),
        }
    }

    /// Runs an inference when the interval has passed; keeps count of failures.
    fn segment_if_due(&mut self, frame: &VideoFrame, now: Duration) -> bool {
        if self.failing_frames > 0 {
            self.failing_frames += 1;
        }
        let interval = Duration::from_millis(u64::from(self.governor.interval_ms));
        let due = self
            .last_segment
            .and_then(|last| now.checked_sub(last))
            .is_none_or(|since| since >= interval);
        let Some(segmenter) = self.segmenter.as_mut() else {
            return false;
        };
        if !due {
            return false;
        }
        self.last_segment = Some(now);
        let ok = model_input(frame, &mut self.input).is_ok()
            && segmenter.segment(&self.input, &mut self.alphas).is_ok()
            && self.mask_state.shape(&self.alphas, &mut self.mask).is_ok();
        if ok {
            self.has_mask = true;
            self.failing_frames = 0;
        } else if self.failing_frames == 0 {
            self.failing_frames = 1;
        }
        true
    }

    fn custom_background(&mut self, frame: &VideoFrame, now: Duration) -> Option<Planes> {
        let source = self.background.as_mut()?;
        let since = *self.background_since.get_or_insert(now);
        let at = now.checked_sub(since).unwrap_or_default();
        let planes = source.frame(at, frame.width, frame.height)?;
        (planes.width() == frame.width && planes.height() == frame.height).then_some(planes)
    }

    fn full_blur(&mut self, frame: &VideoFrame) -> VideoFrame {
        match self.blur.apply(frame, UNAVAILABLE_BLUR_PX) {
            Ok(planes) => planes.to_frame(frame.timestamp_us),
            Err(_) => unreadable(frame),
        }
    }

    fn forget_mask(&mut self) {
        self.mask_state.reset();
        self.has_mask = false;
        self.last_segment = None;
    }
}

/// What a frame that cannot be read becomes: black at its size (2 × 2 when the size is
/// none or absurd). Never the frame's own planes.
fn unreadable(frame: &VideoFrame) -> VideoFrame {
    let sane = |n: u32| (1..=MAX_FRAME_EDGE).contains(&n);
    let (w, h) = if sane(frame.width) && sane(frame.height) {
        (frame.width, frame.height)
    } else {
        (2, 2)
    };
    let black =
        Planes::filled(w, h, (16, 128, 128)).or_else(|| Planes::filled(2, 2, (16, 128, 128)));
    match black {
        Some(planes) => planes.to_frame(frame.timestamp_us),
        None => VideoFrame::i420(2, 2, frame.timestamp_us, vec![16; 4], vec![128], vec![128]),
    }
}
