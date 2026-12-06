//! Noise suppression: `rnnoise` (the original's default backend) through the pure-Rust
//! `nnnoiseless`, `deep_filter` (DeepFilterNet3, [`crate::deep_filter`]), or nothing.
//!
//! DeepFilterNet takes a moment to load, so it loads on a thread of its own while RNNoise
//! stands in, as the original uses another backend "until DeepFilterNet is ready". It then
//! runs on that thread (tract's model state cannot move between threads): the chain hands
//! it each frame and waits for it back, at most for the frame's real-time budget. A frame
//! that is not back in time goes out unprocessed, delayed as DeepFilterNet delays it, and
//! DeepFilterNet carries on (#910). When it cannot start, or stops (sustained slowness, a
//! thread that stops answering, a failure), RNNoise carries on and
//! [`DenoiseStatus::Failed`] says why.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use nnnoiseless::DenoiseState;

use crate::deep_filter::{DeepFilter, DeepFilterError};

/// Which noise suppression the capture chain runs.
///
/// The original's other backends (`speex`, `gtcrn`, `gate`, `standard`) are not
/// implemented; the caller maps them to [`Denoiser::Rnnoise`] (Voice spec §6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Denoiser {
    /// RNNoise, a small recurrent network trained to separate speech from noise.
    #[default]
    Rnnoise,
    /// DeepFilterNet3, a larger network that also filters each frequency over time.
    DeepFilter,
    /// No noise suppression (studio mode, or the user's choice).
    None,
}

impl Denoiser {
    /// The name the settings page gives it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Rnnoise => "RNNoise",
            Self::DeepFilter => "DeepFilterNet",
            Self::None => "None",
        }
    }
}

/// What the noise suppression of the chain does: what was asked for and what runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DenoiseStatus {
    /// The requested backend runs.
    Running(Denoiser),
    /// The requested backend is loading; `standing_in` runs meanwhile.
    Starting {
        requested: Denoiser,
        standing_in: Denoiser,
    },
    /// The requested backend could not start, or stopped; `standing_in` runs instead.
    Failed {
        requested: Denoiser,
        standing_in: Denoiser,
        /// Why, in plain words ([`DeepFilterError`]'s text).
        reason: String,
    },
}

/// RNNoise works on 480-sample blocks, which is exactly one 10 ms frame at 48 kHz.
const BLOCK: usize = DenoiseState::FRAME_SIZE;

/// RNNoise expects samples on the `i16` scale, the rest of the chain works in `-1.0..1.0`.
const SCALE: f32 = 32_768.0;

/// What DeepFilterNet's thread runs: [`DeepFilter`], or a scripted stand-in in tests.
trait Filter {
    fn channels(&self) -> u8;
    /// How many frames the output lags behind the input.
    fn delay_frames(&self) -> usize;
    fn process(&mut self, samples: &mut [f32]) -> Result<(), DeepFilterError>;
}

impl Filter for DeepFilter {
    fn channels(&self) -> u8 {
        DeepFilter::channels(self)
    }

    fn delay_frames(&self) -> usize {
        DeepFilter::delay_frames(self)
    }

    fn process(&mut self, samples: &mut [f32]) -> Result<(), DeepFilterError> {
        DeepFilter::process(self, samples)
    }
}

/// How long the chain waits for DeepFilterNet, and when it gives up on it (#910).
#[derive(Debug, Clone, Copy)]
struct Limits {
    /// The real-time budget of one 10 ms frame: the longest the chain waits for a frame,
    /// and the longest a frame may take on average. Less than 10 ms, with room for the
    /// rest of the engine's work (the playback side runs on the same thread).
    budget: Duration,
    /// Frames in a row not back within `budget` before DeepFilterNet is given up.
    late_in_a_row: u32,
    /// Frames over which the average is taken.
    window: u32,
}

/// 50 late frames in a row are half a second of real time. A stall shorter than that (a
/// page-in, the scheduler, a virus scanner; twice what used to end DeepFilterNet in a
/// single frame) is ridden out with the stand-in, and DeepFilterNet carries on. A thread
/// that has not caught up after half a second is stuck or on a machine that cannot keep
/// up, and RNNoise is better from then on than more unprocessed sound.
const LIMITS: Limits = Limits {
    budget: Duration::from_millis(8),
    late_in_a_row: 50,
    window: 200,
};

/// What a wait for DeepFilterNet's thread brought.
enum Waited {
    /// A frame came back (this one or an earlier, late one).
    Back(Done),
    /// None by the deadline.
    Late,
    /// The thread is gone.
    Ended,
}

/// How the chain waits for a frame back from DeepFilterNet's thread: [`Poll`], or a
/// scripted wait in tests (which decide which frames are late without any clock).
trait Wait: Send {
    /// The next frame back by `deadline`, for the frame numbered `number`.
    fn next(&mut self, done: &mpsc::Receiver<Done>, number: u64, deadline: Instant) -> Waited;
}

/// Polls for the frame against the clock, without sleeping (#910). A timed blocking wait
/// (`recv_timeout`) ends on the operating system's timer tick: on Windows that is 15.6 ms
/// unless a program raised the timer resolution, so an 8 ms wait could hold the engine
/// thread for twice as long and take frames as in time that were not. Polling ends at the
/// deadline as `Instant` measures it, on every system, and lateness is judged by that
/// same clock. DeepFilterNet is normally back within a fraction of a millisecond; a late
/// frame costs the engine thread the budget, busy, and DeepFilterNet is given up after 50
/// of them in a row.
struct Poll;

/// Spins of the processor between polls before handing the core to other threads.
const SPINS: u32 = 64;

impl Wait for Poll {
    fn next(&mut self, done: &mpsc::Receiver<Done>, _number: u64, deadline: Instant) -> Waited {
        let mut spins = 0;
        loop {
            match done.try_recv() {
                Ok(back) => return Waited::Back(back),
                Err(mpsc::TryRecvError::Disconnected) => return Waited::Ended,
                Err(mpsc::TryRecvError::Empty) => {}
            }
            if Instant::now() >= deadline {
                return Waited::Late;
            }
            if spins < SPINS {
                spins += 1;
                std::hint::spin_loop();
            } else {
                std::thread::yield_now();
            }
        }
    }
}

/// A frame on its way to DeepFilterNet's thread: its number and samples.
type Job = (u64, Vec<f32>);
/// A frame back from it: its number, samples, how long it took there, and the outcome.
type Done = (u64, Vec<f32>, Duration, Result<(), DeepFilterError>);

/// DeepFilterNet's thread: frames go there and come back processed, in order.
///
/// The chain waits at most [`Limits::budget`] for a frame (#910). A frame that is not back
/// by then goes out through the stand-in, the unprocessed input delayed as DeepFilterNet
/// delays it, so the sound stays continuous and in order with no added latency;
/// DeepFilterNet still processes it (its own state stays continuous) and the late result
/// is dropped when it comes. The chain gives up on DeepFilterNet only after
/// [`Limits::late_in_a_row`] late frames in a row, or when the frames took more than the
/// budget on average over [`Limits::window`] frames.
struct Remote {
    frames: mpsc::Sender<Job>,
    done: mpsc::Receiver<Done>,
    wait: Box<dyn Wait>,
    limits: Limits,
    /// Samples per frame (480 per channel).
    frame_len: usize,
    /// Buffers that travel to the thread and back (kept, so a frame does not allocate;
    /// a late frame adds one, once).
    pool: Vec<Vec<f32>>,
    /// The number of the next frame.
    next: u64,
    /// The last input frames, for the stand-in.
    history: History,
    /// Late frames in a row, when the first of them was sent, and how many frames came
    /// back meanwhile and the time they took.
    late: u32,
    late_since: Option<Instant>,
    late_back: (u32, Duration),
    /// Late frames since DeepFilterNet started.
    late_total: u64,
    /// Frames and time spent on the thread in the current window.
    frames_timed: u32,
    time: Duration,
}

/// The last `delay + 1` input frames, the oldest overwritten first.
struct History {
    samples: Vec<f32>,
    frame_len: usize,
    slots: usize,
    next: usize,
}

impl History {
    fn new(frame_len: usize, delay: usize) -> Self {
        let slots = delay + 1;
        Self {
            samples: vec![0.0; frame_len * slots],
            frame_len,
            slots,
            next: 0,
        }
    }

    fn push(&mut self, frame: &[f32]) {
        let at = self.next * self.frame_len;
        self.samples[at..at + self.frame_len].copy_from_slice(frame);
        self.next = (self.next + 1) % self.slots;
    }

    /// The frame pushed `delay` frames before the last one (silence at first).
    fn delayed(&self) -> &[f32] {
        let at = self.next * self.frame_len;
        &self.samples[at..at + self.frame_len]
    }
}

/// The running state of a [`Denoiser`]: one RNNoise instance per channel, or DeepFilterNet
/// (with RNNoise standing in while it loads and after it failed).
pub struct DenoiseProcessor {
    kind: Denoiser,
    channels: u8,
    states: Vec<Box<DenoiseState<'static>>>,
    deep: Option<Remote>,
    /// The loader's answer (DeepFilterNet's delay in frames) and the thread it runs on.
    loading: Option<(mpsc::Receiver<Result<usize, DeepFilterError>>, Remote)>,
    status: DenoiseStatus,
    /// `status` has not been taken since it changed.
    changed: bool,
    /// [`Self::late_frames`] of a DeepFilterNet that stopped.
    late_before_failing: u64,
    input: [f32; BLOCK],
    output: [f32; BLOCK],
}

impl DenoiseProcessor {
    /// A processor for `channels` interleaved channels. [`Denoiser::None`] allocates nothing;
    /// [`Denoiser::DeepFilter`] starts loading DeepFilterNet's model on a thread of its own.
    pub fn new(kind: Denoiser, channels: u8) -> Self {
        match kind {
            Denoiser::DeepFilter => {
                Self::deep_filter_from(channels, move || DeepFilter::new(channels))
            }
            Denoiser::Rnnoise | Denoiser::None => {
                Self::with(kind, channels, DenoiseStatus::Running(kind))
            }
        }
    }

    /// [`Denoiser::DeepFilter`] with the instance `load` makes, called on the thread
    /// DeepFilterNet then runs on: [`DeepFilter::new`] in [`Self::new`], something else in
    /// tests.
    pub fn deep_filter_from(
        channels: u8,
        load: impl FnOnce() -> Result<DeepFilter, DeepFilterError> + Send + 'static,
    ) -> Self {
        Self::filter_from(channels, LIMITS, Box::new(Poll), load)
    }

    fn filter_from<F: Filter>(
        channels: u8,
        limits: Limits,
        wait: Box<dyn Wait>,
        load: impl FnOnce() -> Result<F, DeepFilterError> + Send + 'static,
    ) -> Self {
        let (ready_tx, ready) = mpsc::channel();
        let (frames, frames_rx) = mpsc::channel::<Job>();
        let (done_tx, done) = mpsc::channel::<Done>();
        let spawned = std::thread::Builder::new()
            .name("deepfilternet".to_owned())
            .spawn(move || {
                let mut filter = match load() {
                    Ok(filter) if filter.channels() == channels => filter,
                    Ok(filter) => {
                        let _ = ready_tx.send(Err(DeepFilterError::Runtime(format!(
                            "it was set up for {} channels, not {channels}",
                            filter.channels()
                        ))));
                        return;
                    }
                    Err(error) => {
                        let _ = ready_tx.send(Err(error));
                        return;
                    }
                };
                if ready_tx.send(Ok(filter.delay_frames())).is_err() {
                    return;
                }
                while let Ok((number, mut frame)) = frames_rx.recv() {
                    let started = Instant::now();
                    let result = filter.process(&mut frame);
                    let took = started.elapsed();
                    if done_tx.send((number, frame, took, result)).is_err() {
                        break;
                    }
                }
            });
        match spawned {
            Ok(_) => {
                let mut processor = Self::with(
                    Denoiser::DeepFilter,
                    channels,
                    DenoiseStatus::Starting {
                        requested: Denoiser::DeepFilter,
                        standing_in: Denoiser::Rnnoise,
                    },
                );
                let frame_len = BLOCK * usize::from(channels);
                let mut pool = Vec::with_capacity(limits.late_in_a_row as usize + 2);
                pool.push(Vec::with_capacity(frame_len));
                let remote = Remote {
                    frames,
                    done,
                    wait,
                    limits,
                    frame_len,
                    pool,
                    next: 0,
                    history: History::new(frame_len, 0),
                    late: 0,
                    late_since: None,
                    late_back: (0, Duration::ZERO),
                    late_total: 0,
                    frames_timed: 0,
                    time: Duration::ZERO,
                };
                processor.loading = Some((ready, remote));
                processor
            }
            Err(error) => {
                let mut processor = Self::with(
                    Denoiser::DeepFilter,
                    channels,
                    DenoiseStatus::Running(Denoiser::Rnnoise),
                );
                processor.fail(DeepFilterError::Thread(error.to_string()));
                processor
            }
        }
    }

    fn with(kind: Denoiser, channels: u8, status: DenoiseStatus) -> Self {
        let states = match kind {
            Denoiser::Rnnoise | Denoiser::DeepFilter => {
                (0..channels).map(|_| DenoiseState::new()).collect()
            }
            Denoiser::None => Vec::new(),
        };
        Self {
            kind,
            channels,
            states,
            deep: None,
            loading: None,
            status,
            changed: true,
            late_before_failing: 0,
            input: [0.0; BLOCK],
            output: [0.0; BLOCK],
        }
    }

    /// Frames DeepFilterNet did not process in time, which went out through the stand-in
    /// (the unprocessed input, delayed as DeepFilterNet delays it), since it started.
    pub fn late_frames(&self) -> u64 {
        self.deep
            .as_ref()
            .map_or(self.late_before_failing, |deep| deep.late_total)
    }

    /// Which suppression was asked for.
    pub fn kind(&self) -> Denoiser {
        self.kind
    }

    /// What runs and why.
    pub fn status(&self) -> &DenoiseStatus {
        &self.status
    }

    /// The status, once after each change (the first time right after [`Self::new`]); `None`
    /// while it stays the same.
    pub fn take_status(&mut self) -> Option<DenoiseStatus> {
        self.poll();
        std::mem::take(&mut self.changed).then(|| self.status.clone())
    }

    /// Denoise one 10 ms frame of interleaved float samples (`-1.0..1.0`) in place.
    ///
    /// Only whole 10 ms blocks are processed: a buffer that is not exactly 480 samples per
    /// channel (or has another channel count than the processor) is left untouched.
    /// Waits for DeepFilterNet at most for the frame's real-time budget (8 ms by `Instant`, polling, on every system; #910). Does
    /// not allocate, except when DeepFilterNet starts, when it fails (its error is kept) and
    /// for the first frames that are late.
    pub fn process(&mut self, samples: &mut [f32]) {
        self.poll();
        if let Some(remote) = &mut self.deep {
            match remote.process(samples) {
                Ok(()) => return,
                Err(error) => self.fail(error),
            }
        }
        self.rnnoise(samples);
    }

    /// Takes DeepFilterNet in once it has loaded, or its error.
    fn poll(&mut self) {
        let Some((ready, _)) = &self.loading else {
            return;
        };
        let loaded = match ready.try_recv() {
            Ok(loaded) => loaded,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err(DeepFilterError::Crashed(
                "its thread ended without an answer".to_owned(),
            )),
        };
        let Some((_, mut remote)) = self.loading.take() else {
            return;
        };
        match loaded {
            Ok(delay) => {
                remote.history = History::new(remote.frame_len, delay);
                self.deep = Some(remote);
                self.set_status(DenoiseStatus::Running(Denoiser::DeepFilter));
            }
            Err(error) => self.fail(error),
        }
    }

    /// DeepFilterNet is out; RNNoise carries on.
    fn fail(&mut self, error: DeepFilterError) {
        if let Some(deep) = self.deep.take() {
            self.late_before_failing = deep.late_total;
        }
        self.loading = None;
        self.set_status(DenoiseStatus::Failed {
            requested: Denoiser::DeepFilter,
            standing_in: Denoiser::Rnnoise,
            reason: error.to_string(),
        });
    }

    fn set_status(&mut self, status: DenoiseStatus) {
        if status != self.status {
            self.status = status;
            self.changed = true;
        }
    }

    fn rnnoise(&mut self, samples: &mut [f32]) {
        let channels = self.states.len();
        if channels == 0 || samples.len() != BLOCK * channels {
            return;
        }
        for (channel, state) in self.states.iter_mut().enumerate() {
            let lane = samples.iter().skip(channel).step_by(channels);
            for (slot, &sample) in self.input.iter_mut().zip(lane) {
                *slot = if sample.is_finite() {
                    sample * SCALE
                } else {
                    0.0
                };
            }
            state.process_frame(&mut self.output, &self.input);
            let lane = samples.iter_mut().skip(channel).step_by(channels);
            for (sample, &denoised) in lane.zip(self.output.iter()) {
                *sample = denoised / SCALE;
            }
        }
    }
}

impl Remote {
    /// One frame through DeepFilterNet's thread, or through the stand-in when it is not
    /// back within the budget. `Err` when DeepFilterNet is to be given up; the frame is
    /// then left as it came.
    fn process(&mut self, samples: &mut [f32]) -> Result<(), DeepFilterError> {
        if samples.len() != self.frame_len {
            // Not a frame DeepFilterNet takes; it would leave it as it is.
            return Ok(());
        }
        let sent = Instant::now();
        let deadline = sent + self.limits.budget;
        let number = self.next;
        self.next += 1;
        self.history.push(samples);
        let mut buffer = self
            .pool
            .pop()
            .unwrap_or_else(|| Vec::with_capacity(self.frame_len));
        buffer.clear();
        buffer.extend_from_slice(samples);
        self.frames.send((number, buffer)).map_err(|_| ended())?;
        loop {
            let (back, buffer, took, result) = match self.wait.next(&self.done, number, deadline) {
                Waited::Back(done) => done,
                Waited::Late => break,
                Waited::Ended => return Err(ended()),
            };
            result?;
            if self.late > 0 {
                self.late_back.0 += 1;
                self.late_back.1 += took;
            }
            self.time_frame(took)?;
            if back == number && buffer.len() == samples.len() {
                samples.copy_from_slice(&buffer);
                self.pool.push(buffer);
                self.late = 0;
                self.late_since = None;
                self.late_back = (0, Duration::ZERO);
                return Ok(());
            }
            // An earlier frame, back late: it already went out through the stand-in.
            self.pool.push(buffer);
        }
        self.late += 1;
        self.late_total += 1;
        let since = *self.late_since.get_or_insert(sent);
        if self.late >= self.limits.late_in_a_row {
            let (back, time) = self.late_back;
            return Err(if back == 0 {
                DeepFilterError::Stalled {
                    ms: millis(since.elapsed()),
                }
            } else {
                DeepFilterError::TooSlow {
                    ms: millis(time / back).max(1),
                }
            });
        }
        samples.copy_from_slice(self.history.delayed());
        Ok(())
    }

    /// Counts a frame's time on DeepFilterNet's thread; `Err` when the frames of a window
    /// took more than the budget on average.
    fn time_frame(&mut self, took: Duration) -> Result<(), DeepFilterError> {
        self.time += took;
        self.frames_timed += 1;
        if self.frames_timed < self.limits.window {
            return Ok(());
        }
        let average = self.time / self.frames_timed;
        self.frames_timed = 0;
        self.time = Duration::ZERO;
        if average > self.limits.budget {
            return Err(DeepFilterError::TooSlow {
                ms: millis(average),
            });
        }
        Ok(())
    }
}

fn millis(duration: Duration) -> u32 {
    u32::try_from(duration.as_millis()).unwrap_or(u32::MAX)
}

fn ended() -> DeepFilterError {
    DeepFilterError::Crashed("its thread ended".to_owned())
}

impl std::fmt::Debug for DenoiseProcessor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DenoiseProcessor")
            .field("kind", &self.kind)
            .field("channels", &self.channels)
            .field("status", &self.status)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    //! DeepFilterNet's thread with a scripted worker (#910). Which frames are late is
    //! scripted, not timed: a scripted wait stands in for [`Poll`] and declares a frame late
    //! when the script says so, and only then lets the worker hand that frame back. No
    //! assertion depends on a clock, a timer's resolution or how loaded the machine is.
    //! [`Poll`] itself is tested on its own below.

    use std::collections::VecDeque;

    use super::*;

    /// The scripted worker's delay, in frames (DeepFilterNet3's is 3).
    const DELAY: usize = 3;

    /// Frame `t` of the input: every sample is `t + 1`.
    fn value(t: usize) -> f32 {
        (t + 1) as f32
    }

    /// What happens to a frame on the scripted worker.
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Fate {
        /// Back in time: the chain waits for it.
        OnTime,
        /// Late: the chain moves on, then the worker hands it back.
        Late,
        /// Never back: the worker is stuck on it.
        Never,
    }

    /// A frame's fate and how long the worker works on it (a sleep, which never ends early:
    /// only ever a lower bound).
    type Script = fn(u64) -> (Fate, Duration);

    /// Delays its input by [`DELAY`] frames like DeepFilterNet and marks it as processed
    /// (+0.5). Holds a late or stuck frame until the scripted wait releases it.
    struct Scripted {
        script: Script,
        release: mpsc::Receiver<()>,
        frame: u64,
        past: VecDeque<Vec<f32>>,
    }

    impl Filter for Scripted {
        fn channels(&self) -> u8 {
            1
        }

        fn delay_frames(&self) -> usize {
            DELAY
        }

        fn process(&mut self, samples: &mut [f32]) -> Result<(), DeepFilterError> {
            let (fate, work) = (self.script)(self.frame);
            self.frame += 1;
            std::thread::sleep(work);
            if fate != Fate::OnTime {
                // Released once the chain has moved on; a stuck frame never is (its
                // channel closes when the chain drops DeepFilterNet).
                let _ = self.release.recv();
            }
            self.past.push_back(samples.to_vec());
            let out = if self.past.len() > DELAY {
                self.past.pop_front().unwrap_or_default()
            } else {
                vec![0.0; samples.len()]
            };
            for (sample, &old) in samples.iter_mut().zip(&out) {
                *sample = old + 0.5;
            }
            Ok(())
        }
    }

    /// Follows the script instead of a clock: waits as long as it takes for a frame that is
    /// on time, declares a late or stuck one late at once, and releases a late one only
    /// then. Late frames released earlier are taken back first, so when they come back is
    /// fixed too.
    struct ScriptedWait {
        script: Script,
        release: mpsc::Sender<()>,
        /// Late frames released and not back yet.
        out: u32,
    }

    impl ScriptedWait {
        fn take(&mut self, done: &mpsc::Receiver<Done>) -> Waited {
            match done.recv() {
                Ok(back) => {
                    if (self.script)(back.0).0 == Fate::Late {
                        self.out -= 1;
                    }
                    Waited::Back(back)
                }
                Err(_) => Waited::Ended,
            }
        }
    }

    impl Wait for ScriptedWait {
        fn next(&mut self, done: &mpsc::Receiver<Done>, number: u64, _: Instant) -> Waited {
            if self.out > 0 {
                return self.take(done);
            }
            match (self.script)(number).0 {
                Fate::OnTime => self.take(done),
                Fate::Late => {
                    let _ = self.release.send(());
                    self.out += 1;
                    Waited::Late
                }
                Fate::Never => Waited::Late,
            }
        }
    }

    #[derive(Debug, PartialEq)]
    enum Path {
        DeepFilter,
        StandIn,
    }

    struct Run {
        /// Which path each frame took, up to the frame DeepFilterNet was given up on.
        paths: Vec<Path>,
        /// The status at the end.
        status: DenoiseStatus,
        late: u64,
    }

    /// `frames` frames through a processor whose worker follows `script`, checking that
    /// the sound stays in order.
    fn run(script: Script, limits: Limits, frames: usize) -> Run {
        let (release, released) = mpsc::channel();
        let wait = ScriptedWait {
            script,
            release,
            out: 0,
        };
        let mut processor = DenoiseProcessor::filter_from(1, limits, Box::new(wait), move || {
            Ok(Scripted {
                script,
                release: released,
                frame: 0,
                past: VecDeque::new(),
            })
        });
        // Only a bound on a hung loader, not a timing assertion.
        let deadline = Instant::now() + Duration::from_secs(60);
        while processor.status() != &DenoiseStatus::Running(Denoiser::DeepFilter) {
            processor.take_status();
            assert!(
                Instant::now() < deadline,
                "the scripted worker did not start"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        let mut paths = Vec::new();
        for t in 0..frames {
            let mut frame = vec![value(t); BLOCK];
            processor.process(&mut frame);
            if matches!(processor.status(), DenoiseStatus::Failed { .. }) {
                break;
            }
            // Continuous and in order: frame `t` carries the input of `DELAY` frames
            // before, whichever path it took. No frame twice, none skipped, no backlog.
            let expected = if t >= DELAY { value(t - DELAY) } else { 0.0 };
            assert!(frame.iter().all(|&s| s == frame[0]), "frame {t} is mixed");
            assert_eq!(frame[0].floor(), expected, "frame {t} out of order");
            paths.push(if frame[0].fract() == 0.5 {
                Path::DeepFilter
            } else {
                Path::StandIn
            });
        }
        Run {
            paths,
            status: processor.status().clone(),
            late: processor.late_frames(),
        }
    }

    fn failed_with(run: &Run) -> String {
        match &run.status {
            DenoiseStatus::Failed { reason, .. } => reason.clone(),
            other => panic!("still {other:?}"),
        }
    }

    fn stand_ins(paths: &[Path]) -> Vec<usize> {
        (0..paths.len())
            .filter(|&t| paths[t] == Path::StandIn)
            .collect()
    }

    #[test]
    fn a_late_first_frame_goes_out_through_the_stand_in_and_deep_filter_carries_on() {
        let run = run(
            |frame| {
                let fate = if frame == 0 { Fate::Late } else { Fate::OnTime };
                (fate, Duration::ZERO)
            },
            LIMITS,
            100,
        );
        assert_eq!(run.status, DenoiseStatus::Running(Denoiser::DeepFilter));
        assert_eq!(run.paths.len(), 100);
        assert_eq!(stand_ins(&run.paths), [0]);
        assert_eq!(run.late, 1);
    }

    #[test]
    fn one_late_frame_mid_stream_is_stood_in_for_and_deep_filter_carries_on() {
        let run = run(
            |frame| {
                let fate = if frame == 40 {
                    Fate::Late
                } else {
                    Fate::OnTime
                };
                (fate, Duration::ZERO)
            },
            LIMITS,
            100,
        );
        assert_eq!(run.status, DenoiseStatus::Running(Denoiser::DeepFilter));
        assert_eq!(run.paths.len(), 100);
        assert_eq!(stand_ins(&run.paths), [40]);
        assert_eq!(run.late, 1);
    }

    #[test]
    fn late_frames_short_of_50_in_a_row_are_ridden_out() {
        let run = run(
            |frame| {
                let fate = if (10..59).contains(&frame) {
                    Fate::Late
                } else {
                    Fate::OnTime
                };
                (fate, Duration::ZERO)
            },
            LIMITS,
            100,
        );
        assert_eq!(run.status, DenoiseStatus::Running(Denoiser::DeepFilter));
        assert_eq!(stand_ins(&run.paths), (10..59).collect::<Vec<_>>());
        assert_eq!(run.late, 49);
    }

    #[test]
    fn sustained_slowness_gives_deep_filter_up_after_50_late_frames() {
        // Every frame late, each handed back after the chain moved on.
        let run = run(|_| (Fate::Late, Duration::ZERO), LIMITS, 200);
        let reason = failed_with(&run);
        assert!(
            reason.starts_with("this computer takes ") && reason.ends_with("too slow to keep up"),
            "{reason}"
        );
        assert_eq!(
            run.paths.len(),
            49,
            "given up on the 50th late frame in a row"
        );
        assert_eq!(stand_ins(&run.paths).len(), 49);
        assert_eq!(run.late, 50);
    }

    #[test]
    fn a_slow_average_gives_deep_filter_up_after_a_window() {
        // Every frame on time, but each takes at least 3 ms against a budget of 1: the
        // average over the window of 10 decides, on the tenth frame.
        let limits = Limits {
            budget: Duration::from_millis(1),
            late_in_a_row: 1_000,
            window: 10,
        };
        let run = run(|_| (Fate::OnTime, Duration::from_millis(3)), limits, 100);
        let reason = failed_with(&run);
        assert!(reason.starts_with("this computer takes "), "{reason}");
        assert_eq!(run.paths.len(), 9);
        assert_eq!(run.late, 0);
    }

    #[test]
    fn a_worker_that_never_answers_is_given_up_after_50_frames() {
        let run = run(|_| (Fate::Never, Duration::ZERO), LIMITS, 200);
        let reason = failed_with(&run);
        assert!(
            reason.starts_with("it did not answer for") && reason.ends_with(" ms"),
            "{reason}"
        );
        assert_eq!(run.paths.len(), 49);
        assert_eq!(stand_ins(&run.paths).len(), 49);
        assert_eq!(run.late, 50);
    }

    #[test]
    fn a_worker_on_time_processes_every_frame() {
        let run = run(|_| (Fate::OnTime, Duration::ZERO), LIMITS, 100);
        assert_eq!(run.status, DenoiseStatus::Running(Denoiser::DeepFilter));
        assert_eq!(run.late, 0);
        assert!(stand_ins(&run.paths).is_empty());
    }

    fn done(number: u64) -> Done {
        (number, vec![0.0; BLOCK], Duration::ZERO, Ok(()))
    }

    /// [`Poll`] takes a frame that is back, even when its deadline has passed: lateness is
    /// whether the frame is there, judged once, not when a timer happened to fire.
    #[test]
    fn the_poll_takes_a_frame_that_is_back() {
        let (send, done_rx) = mpsc::channel();
        send.send(done(7)).expect("open");
        let passed = Instant::now();
        match Poll.next(&done_rx, 7, passed) {
            Waited::Back(back) => assert_eq!(back.0, 7),
            _ => panic!("the frame was there"),
        }
    }

    /// [`Poll`] says late only once the deadline has passed by the clock it is judged on
    /// (it does not sleep on a timer that could end early or late), and at once when it
    /// has already passed.
    #[test]
    fn the_poll_is_late_only_from_its_deadline() {
        let (_send, done_rx) = mpsc::channel::<Done>();
        assert!(matches!(
            Poll.next(&done_rx, 0, Instant::now()),
            Waited::Late
        ));
        let deadline = Instant::now() + Duration::from_millis(3);
        assert!(matches!(Poll.next(&done_rx, 0, deadline), Waited::Late));
        assert!(Instant::now() >= deadline);
    }

    #[test]
    fn the_poll_sees_the_thread_end() {
        let (send, done_rx) = mpsc::channel::<Done>();
        drop(send);
        let far = Instant::now() + Duration::from_secs(3600);
        assert!(matches!(Poll.next(&done_rx, 0, far), Waited::Ended));
    }
}
