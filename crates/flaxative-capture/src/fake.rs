//! Fake capture backends (feature `fake`): a moving test pattern instead of a screen and a
//! 440 Hz tone instead of the computer's audio, scripted through [`FakeCaptureControl`]. For
//! this crate's tests, the application's `--capture-fake` flag, the devserver's screen-share
//! scenario and the runtime's tests. Never part of a release build.
//!
//! ```text
//! let control = FakeCaptureControl::new();
//! let screen = FakeScreenCapturer::new(control.clone());
//! let audio = FakeAudioCapturer::new(control.clone());
//! // … hand them to the runtime, then script the source:
//! control.stall();                       // Stalled after STALL_AFTER without frames
//! control.resume();                      // Resumed, then frames again
//! control.end(EndReason::SourceClosed);  // Ended, once
//! ```

use std::collections::BTreeMap;
use std::f64::consts::TAU;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use flaxative_video::pattern::TestPattern;

use crate::audio::{
    AudioLost, AudioRule, AudioSink, AudioTarget, CHANNELS, FRAME_SAMPLES, SAMPLE_RATE,
    StreamAudioCapturer, StreamAudioFrame,
};
use crate::error::CaptureError;
use crate::screen::{
    CaptureCapabilities, CaptureOutput, CaptureSink, EndReason, Pacer, STALL_AFTER, ScreenCapturer,
    StallDetector,
};
use crate::source::{
    CaptureSource, CaptureTarget, SourceChoice, SourceKind, THUMBNAIL_HEIGHT, THUMBNAIL_WIDTH,
};

/// Frequency of the fake stream audio.
pub const TONE_HZ: f64 = 440.0;
/// Peak amplitude of the fake stream audio, a quarter of full scale.
pub const TONE_AMPLITUDE: f64 = 8192.0;

/// The running screen session, as the control sees it.
#[derive(Debug)]
struct ScreenSession {
    /// Tells a session's thread from a later one's.
    id: u64,
    source: SourceChoice,
    target: CaptureTarget,
    /// Set by [`FakeCaptureControl::end`]; the thread reports it and ends.
    end: Option<EndReason>,
    /// A failed switch, for the thread to report.
    error: Option<String>,
}

#[derive(Debug)]
struct AudioSession {
    id: u64,
    rule: AudioRule,
    excluded_pid: u32,
}

#[derive(Debug)]
struct Shared {
    sources: Vec<CaptureSource>,
    capabilities: CaptureCapabilities,
    picker_cancels: bool,
    /// Whether the fake source delivers frames.
    stalled: bool,
    screen: Option<ScreenSession>,
    audio: Option<AudioSession>,
    /// What `list_targets` returns.
    audio_targets: Vec<AudioTarget>,
    /// What the audio backend was given through `on_lost`.
    audio_lost: Option<LostHandler>,
    next_id: u64,
}

/// An [`AudioLost`], printed by name.
#[derive(Clone)]
struct LostHandler(AudioLost);

impl std::fmt::Debug for LostHandler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LostHandler")
    }
}

impl Shared {
    fn next_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }
}

/// Scripts the fake backends and reports what was done to them. `Clone`: every clone
/// controls the same backends.
#[derive(Clone, Debug)]
pub struct FakeCaptureControl {
    inner: Arc<(Mutex<Shared>, Condvar)>,
}

impl Default for FakeCaptureControl {
    fn default() -> Self {
        Self::new()
    }
}

fn audio_target(entries: &[(&str, &str)]) -> AudioTarget {
    AudioTarget {
        props: entries
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect::<BTreeMap<_, _>>(),
    }
}

/// The fake's default "Audio sources" inventory: two playback streams ("Firefox", pid 4242,
/// and "mpv", pid 4343) and one output device ("Speakers"), shaped as PipeWire lists them.
fn default_audio_targets() -> Vec<AudioTarget> {
    vec![
        audio_target(&[
            ("media.class", "Stream/Output/Audio"),
            ("media.name", "Video"),
            ("node.name", "Firefox"),
            ("application.name", "Firefox"),
            ("application.process.binary", "firefox"),
            ("application.process.id", "4242"),
            ("pipewire.sec.pid", "4242"),
            ("client.id", "70"),
            ("object.serial", "120"),
        ]),
        audio_target(&[
            ("media.class", "Stream/Output/Audio"),
            ("media.name", "song.flac"),
            ("node.name", "mpv"),
            ("application.name", "mpv"),
            ("application.process.binary", "mpv"),
            ("application.process.id", "4343"),
            ("pipewire.sec.pid", "4343"),
            ("client.id", "71"),
            ("object.serial", "121"),
        ]),
        audio_target(&[
            ("media.class", "Audio/Sink"),
            ("node.name", "alsa_output.pci-0000_00_1f.3.analog-stereo"),
            ("node.nick", "ALC897 Analog"),
            ("node.description", "Speakers"),
            ("device.id", "40"),
            ("client.id", "35"),
            ("object.serial", "42"),
        ]),
    ]
}

fn source(id: &str, kind: SourceKind, title: &str, app: Option<(&str, u32)>) -> CaptureSource {
    CaptureSource {
        id: id.to_owned(),
        kind,
        title: title.to_owned(),
        app_name: app.map(|(name, _)| name.to_owned()),
        pid: app.map(|(_, pid)| pid),
        thumbnail: None,
        hints: Default::default(),
    }
}

impl FakeCaptureControl {
    /// Two screens and two windows (with owning processes), an in-app picker and window
    /// audio.
    pub fn new() -> Self {
        let sources = vec![
            source("screen:0", SourceKind::Screen, "Screen 1", None),
            source("screen:1", SourceKind::Screen, "Screen 2", None),
            source(
                "window:100",
                SourceKind::Window,
                "Notes - todo.txt",
                Some(("Notes", 4100)),
            ),
            source(
                "window:101",
                SourceKind::Window,
                "Music Player",
                Some(("Music", 4200)),
            ),
        ];
        FakeCaptureControl {
            inner: Arc::new((
                Mutex::new(Shared {
                    sources,
                    capabilities: CaptureCapabilities {
                        in_app_picker: true,
                        window_audio: true,
                    },
                    picker_cancels: false,
                    stalled: false,
                    screen: None,
                    audio: None,
                    audio_targets: default_audio_targets(),
                    audio_lost: None,
                    next_id: 0,
                }),
                Condvar::new(),
            )),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Shared> {
        // A panicking sink poisons nothing we cannot go on with.
        self.inner.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn notify(&self) {
        self.inner.1.notify_all();
    }

    /// The sources `list_sources` returns (without thumbnails).
    pub fn sources(&self) -> Vec<CaptureSource> {
        self.lock().sources.clone()
    }

    /// Replaces the source list (thumbnails are generated by `list_sources`).
    pub fn set_sources(&self, sources: Vec<CaptureSource>) {
        self.lock().sources = sources;
    }

    /// Replaces what `capabilities` reports (a Wayland-like backend: no in-app picker).
    pub fn set_capabilities(&self, capabilities: CaptureCapabilities) {
        self.lock().capabilities = capabilities;
    }

    /// When set, `start(SystemPicker)` fails with [`CaptureError::Cancelled`], as when the
    /// person closes the portal's picker.
    pub fn set_picker_cancels(&self, cancels: bool) {
        self.lock().picker_cancels = cancels;
    }

    /// The source stops delivering frames; the session reports `Stalled` after
    /// [`STALL_AFTER`].
    pub fn stall(&self) {
        self.lock().stalled = true;
        self.notify();
    }

    /// The source delivers frames again (`Resumed` first if `Stalled` was reported).
    pub fn resume(&self) {
        self.lock().stalled = false;
        self.notify();
    }

    /// Ends the running screen session by itself with `reason`: `Ended(reason)` is reported
    /// once. Ignored without a session or when an end is already pending.
    pub fn end(&self, reason: EndReason) {
        if let Some(session) = self.lock().screen.as_mut() {
            session.end.get_or_insert(reason);
        }
        self.notify();
    }

    /// Whether a screen session runs.
    pub fn is_running(&self) -> bool {
        self.lock().screen.is_some()
    }

    /// The running screen session's source.
    pub fn current_source(&self) -> Option<SourceChoice> {
        self.lock().screen.as_ref().map(|s| s.source.clone())
    }

    /// The running screen session's target.
    pub fn target(&self) -> Option<CaptureTarget> {
        self.lock().screen.as_ref().map(|s| s.target)
    }

    /// Replaces what the audio backend's `list_targets` returns (default: two playback
    /// streams, "Firefox" pid 4242 and "mpv" pid 4343, and an `Audio/Sink` "Speakers").
    pub fn set_audio_targets(&self, targets: Vec<AudioTarget>) {
        self.lock().audio_targets = targets;
    }

    /// Whether a stream audio session runs.
    pub fn audio_running(&self) -> bool {
        self.lock().audio.is_some()
    }

    /// The running stream audio session's rule.
    pub fn audio_rule(&self) -> Option<AudioRule> {
        self.lock().audio.as_ref().map(|a| a.rule.clone())
    }

    /// The process tree the running stream audio session excludes.
    pub fn excluded_pid(&self) -> Option<u32> {
        self.lock().audio.as_ref().map(|a| a.excluded_pid)
    }

    /// The running stream audio session ends by itself, as a PipeWire session whose sink was
    /// removed does (#225.4): no frame comes any more and the backend's `on_lost` is called
    /// with `reason`. Returns whether a session was running.
    pub fn lose_audio(&self, reason: &str) -> bool {
        let lost = {
            let mut shared = self.lock();
            if shared.audio.take().is_none() {
                return false;
            }
            shared.audio_lost.clone()
        };
        self.notify();
        if let Some(LostHandler(lost)) = lost {
            lost(CaptureError::Backend(reason.to_owned()));
        }
        true
    }
}

/// A [`ScreenCapturer`] that captures a [`TestPattern`] at the target size and rate.
#[derive(Debug)]
pub struct FakeScreenCapturer {
    control: FakeCaptureControl,
    thread: Option<JoinHandle<()>>,
}

impl FakeScreenCapturer {
    pub fn new(control: FakeCaptureControl) -> Self {
        FakeScreenCapturer {
            control,
            thread: None,
        }
    }

    fn join(&mut self) {
        if let Some(thread) = self.thread.take() {
            // A panic in the sink ends that session only.
            let _ = thread.join();
        }
    }
}

impl ScreenCapturer for FakeScreenCapturer {
    fn capabilities(&self) -> CaptureCapabilities {
        self.control.lock().capabilities
    }

    fn list_sources(&mut self, thumbnails: bool) -> Result<Vec<CaptureSource>, CaptureError> {
        let mut sources = self.control.sources();
        if thumbnails {
            let pattern = TestPattern::new(THUMBNAIL_WIDTH, THUMBNAIL_HEIGHT);
            for (n, source) in sources.iter_mut().enumerate() {
                source.thumbnail = Some(pattern.frame(n as u32));
            }
        }
        Ok(sources)
    }

    fn start(
        &mut self,
        source: &SourceChoice,
        target: CaptureTarget,
        sink: CaptureSink,
    ) -> Result<(), CaptureError> {
        let id = {
            let mut shared = self.control.lock();
            if shared.screen.is_some() {
                return Err(CaptureError::AlreadyStarted);
            }
            match source {
                SourceChoice::Source(id) if !shared.sources.iter().any(|s| &s.id == id) => {
                    return Err(CaptureError::SourceNotFound(id.clone()));
                }
                SourceChoice::SystemPicker if shared.picker_cancels => {
                    return Err(CaptureError::Cancelled);
                }
                _ => {}
            }
            let id = shared.next_id();
            shared.screen = Some(ScreenSession {
                id,
                source: source.clone(),
                target,
                end: None,
                error: None,
            });
            id
        };
        // An earlier session that ended by itself left its thread behind.
        self.join();
        let control = self.control.clone();
        let thread = std::thread::Builder::new()
            .name("fake-screen-capture".into())
            .spawn(move || screen_loop(control, id, sink))
            .map_err(|e| {
                self.control.lock().screen = None;
                CaptureError::Backend(e.to_string())
            })?;
        self.thread = Some(thread);
        Ok(())
    }

    fn switch(&mut self, source: &SourceChoice) {
        let mut shared = self.control.lock();
        let known = match source {
            SourceChoice::Source(id) => shared.sources.iter().any(|s| &s.id == id),
            SourceChoice::SystemPicker => true,
        };
        if let Some(session) = shared.screen.as_mut() {
            if known {
                session.source = source.clone();
            } else {
                session.error = Some(
                    CaptureError::SourceNotFound(match source {
                        SourceChoice::Source(id) => id.clone(),
                        SourceChoice::SystemPicker => String::new(),
                    })
                    .to_string(),
                );
            }
        }
        drop(shared);
        self.control.notify();
    }

    fn update(&mut self, target: CaptureTarget) {
        if let Some(session) = self.control.lock().screen.as_mut() {
            session.target = target;
        }
        self.control.notify();
    }

    fn stop(&mut self) {
        self.control.lock().screen = None;
        self.control.notify();
        self.join();
    }
}

impl Drop for FakeScreenCapturer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// What the screen thread does next, decided under the lock.
enum Step {
    Exit,
    End(EndReason),
    Error(String),
    Tick {
        target: CaptureTarget,
        stalled: bool,
    },
}

fn screen_loop(control: FakeCaptureControl, id: u64, mut sink: CaptureSink) {
    let started = Instant::now();
    let Some(mut target) = control
        .lock()
        .screen
        .as_ref()
        .filter(|s| s.id == id)
        .map(|s| s.target)
    else {
        return;
    };
    sink(CaptureOutput::Started {
        width: target.max_width,
        height: target.max_height,
    });
    let mut pattern = TestPattern::new(target.max_width, target.max_height);
    let mut pacer = Pacer::new(target.fps, started);
    let mut stall = StallDetector::new(STALL_AFTER, started);
    let mut n: u32 = 0;
    loop {
        let step = {
            let (lock, condvar) = &*control.inner;
            let mut shared = lock.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                let stalled = shared.stalled;
                let Some(session) = shared.screen.as_mut().filter(|s| s.id == id) else {
                    break Step::Exit;
                };
                if let Some(reason) = session.end {
                    shared.screen = None;
                    break Step::End(reason);
                }
                if let Some(error) = session.error.take() {
                    break Step::Error(error);
                }
                if session.target != target {
                    break Step::Tick {
                        target: session.target,
                        stalled,
                    };
                }
                let now = Instant::now();
                if pacer.tick(now) {
                    break Step::Tick { target, stalled };
                }
                let wait = pacer.deadline().saturating_duration_since(now);
                shared = condvar
                    .wait_timeout(shared, wait)
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            }
        };
        match step {
            Step::Exit => return,
            Step::End(reason) => {
                sink(CaptureOutput::Ended(reason));
                return;
            }
            Step::Error(error) => sink(CaptureOutput::Error(error)),
            Step::Tick {
                target: new,
                stalled,
            } => {
                if new != target {
                    if new.fps != target.fps {
                        pacer.set_fps(new.fps);
                    }
                    if (new.max_width, new.max_height) != (target.max_width, target.max_height) {
                        pattern = TestPattern::new(new.max_width, new.max_height);
                    }
                    target = new;
                    continue;
                }
                let now = Instant::now();
                if stalled {
                    if let Some(out) = stall.poll(now) {
                        sink(out);
                    }
                    continue;
                }
                if let Some(out) = stall.frame(now) {
                    sink(out);
                }
                let mut frame = pattern.frame(n);
                frame.timestamp_us = now.duration_since(started).as_micros() as i64;
                n = n.wrapping_add(1);
                sink(CaptureOutput::Frame(frame));
            }
        }
    }
}

/// A [`StreamAudioCapturer`] that plays a 440 Hz tone, the same on both channels, in 10 ms
/// frames at real-time pace.
#[derive(Debug)]
pub struct FakeAudioCapturer {
    control: FakeCaptureControl,
    thread: Option<JoinHandle<()>>,
}

impl FakeAudioCapturer {
    pub fn new(control: FakeCaptureControl) -> Self {
        FakeAudioCapturer {
            control,
            thread: None,
        }
    }
}

impl StreamAudioCapturer for FakeAudioCapturer {
    fn start(
        &mut self,
        rule: &AudioRule,
        exclude_pid_tree: u32,
        sink: AudioSink,
    ) -> Result<(), CaptureError> {
        let id = {
            let mut shared = self.control.lock();
            if shared.audio.is_some() {
                return Err(CaptureError::AlreadyStarted);
            }
            let id = shared.next_id();
            shared.audio = Some(AudioSession {
                id,
                rule: rule.clone(),
                excluded_pid: exclude_pid_tree,
            });
            id
        };
        let control = self.control.clone();
        let thread = std::thread::Builder::new()
            .name("fake-stream-audio".into())
            .spawn(move || audio_loop(control, id, sink))
            .map_err(|e| {
                self.control.lock().audio = None;
                CaptureError::Backend(e.to_string())
            })?;
        self.thread = Some(thread);
        Ok(())
    }

    fn set_rule(&mut self, rule: &AudioRule) -> Result<(), CaptureError> {
        if let Some(audio) = self.control.lock().audio.as_mut() {
            audio.rule = rule.clone();
        }
        Ok(())
    }

    fn list_targets(&mut self) -> Result<Vec<AudioTarget>, CaptureError> {
        Ok(self.control.lock().audio_targets.clone())
    }

    fn on_lost(&mut self, lost: AudioLost) {
        self.control.lock().audio_lost = Some(LostHandler(lost));
    }

    fn stop(&mut self) {
        self.control.lock().audio = None;
        self.control.notify();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for FakeAudioCapturer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn audio_loop(control: FakeCaptureControl, id: u64, mut sink: AudioSink) {
    // Frames are due by the clock, not by wake-ups: a late wake-up (coarse timers on Windows)
    // delivers the frames it missed, as a real audio device would, up to 100 ms of them.
    const FRAME: Duration = Duration::from_millis(10);
    const MAX_CATCH_UP: u64 = 10;
    let started = Instant::now();
    let mut sent: u64 = 0;
    let step = TAU * TONE_HZ / f64::from(SAMPLE_RATE);
    let mut phase = 0.0_f64;
    loop {
        let due = {
            let (lock, condvar) = &*control.inner;
            let mut shared = lock.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if shared.audio.as_ref().is_none_or(|a| a.id != id) {
                    return;
                }
                let elapsed = started.elapsed();
                let due = (elapsed.as_micros() / FRAME.as_micros()) as u64 + 1;
                if due > sent {
                    break due;
                }
                let next = FRAME * u32::try_from(sent).unwrap_or(u32::MAX);
                shared = condvar
                    .wait_timeout(shared, next.saturating_sub(elapsed))
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            }
        };
        sent = sent.max(due.saturating_sub(MAX_CATCH_UP));
        while sent < due {
            let mut samples = Vec::with_capacity(FRAME_SAMPLES * usize::from(CHANNELS));
            for _ in 0..FRAME_SAMPLES {
                let s = (phase.sin() * TONE_AMPLITUDE) as i16;
                samples.extend_from_slice(&[s; CHANNELS as usize]);
                phase = (phase + step) % TAU;
            }
            sink(StreamAudioFrame {
                samples,
                channels: CHANNELS,
            });
            sent += 1;
        }
    }
}
