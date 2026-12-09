//! The camera runtime (Camera spec §5.5, §13): `Effect::Camera` carried out on a camera
//! back end (`flaxative_capture::camera`), its reports turned into `CoreEvent::Camera`, its
//! frames handed to the own tile and, while the camera is published, to the voice session.
//!
//! ```text
//! Effect::Camera ─▶ worker thread ─▶ CameraCapturer (V4L2 | Media Foundation | fake)
//! Effect::CameraFx(Configure) ─▶ FxStage::configure (at once, on the runtime's task)
//! CameraOutput::Frame ─▶ FxStage::push ─┬─ "No background": on the capture thread ─┐
//!                                       └─ an effect: one-slot mailbox (latest wins)  │
//!                                          ─▶ thread `flaxative-camera-fx`:           │
//!                                             Processor (segment, blur, composite) ──┤
//!                                                                                     ├▶ FrameBus[LocalCamera]  (always)
//!                                                                                     └▶ VoiceHandle::push_camera (only while published)
//! Started / Stalled / Resumed / Ended, start failures, the camera list ─▶ CoreEvent::Camera
//! The effect's health (Ready / Unavailable / Off) ─▶ CoreEvent::CameraFx(State)
//! ```
//!
//! - The back end is driven from one worker thread of its own, as the screen capture's:
//!   opening a camera can take a moment, and must not hold up the runtime's task. The
//!   session's sink runs on the back end's capture thread and never blocks: a frame is a
//!   reference-counted buffer handed on, an event goes into the runtime's unbounded queue.
//! - **Opened only on request** (spec §13.1): the device is opened by
//!   [`CameraCommand::Start`] and nothing else. At startup the worker lists the cameras and
//!   watches for hot-plugs, and the runtime has them listed again when an account logs in
//!   (the store takes the list only then); none of this opens a device. Joining or
//!   reconnecting a call sends no command here.
//! - **Released at once** (spec §13.2): [`CameraCommand::Stop`] closes the device before the
//!   worker takes the next command; [`CameraRuntime::shutdown`] is called by the runtime's
//!   shutdown before anything that can wait (the gateway, local storage, the install on
//!   quit), and [`CameraRuntime`]'s `Drop` does the same, so a runtime task that is aborted or
//!   panics releases the camera too.
//! - **The room gets frames only while published**: between the room's confirmation of the
//!   camera's publication and its unpublish, as the store says
//!   ([`CameraRuntime::set_published`], from `voice.camera.is_published()` after every
//!   event). The bus gets every frame while the capture is open (preview and live); its key is
//!   removed when the capture stops or ends.
//! - **No frame leaves memory except to the encoder** (spec §13.4): frames go to the bus and
//!   the voice session, nowhere else; logs carry device names, sizes and rates, and device
//!   ids only as a short hash ([`flaxative_capture::camera::id_hash`]). The stream-preview
//!   uploader reads `FrameBus[LocalCapture]`, which the camera never writes.
//! - **Background effects** (camera backgrounds spec §5.4, §5.5, §8.2) sit between the
//!   capturer and its two sinks, in [`FxStage`], so that what is shown is what is sent: the bus
//!   and the room get the same frame object. With "No background" a frame takes the path above
//!   on the capture thread, untouched and not copied. With an effect the capture thread drops
//!   the frame into a one-slot mailbox and returns at once (a frame that finds one waiting
//!   replaces it); the stage's own thread, `flaxative-camera-fx`, started with the first
//!   effect, runs `flaxative_camera_fx::Processor` on the newest frame and hands the result to
//!   both sinks. The processor alone decides what a frame becomes and never returns the raw
//!   frame while an effect is on (spec §5.5); the stage only routes. `Configure` is applied on
//!   the runtime's task before the next command (the store sends it before every
//!   [`CameraCommand::Start`]), so no frame after it takes the raw path. The segmenter (the
//!   bundled model on ONNX Runtime, or a test's, [`SegmenterFactory`]) is made on the stage's
//!   thread the first time an effect is chosen; when it cannot be made, or the processor
//!   panics (caught), every frame is fully blurred and the store hears
//!   [`FxState::Unavailable`] once; choosing an effect again after "No background" tries once
//!   more. A stopped capture drops the waiting frame, and no processed frame of it reaches a
//!   sink after the stop. When the capture stops or "No background" is chosen, the stage's
//!   thread tells the custom background it is idle before it takes another frame
//!   ([`CustomBackground::idle`]): a video background closes its player then, and opens it
//!   again at the next frame that needs it. Every 10 s while an effect runs the log gets one
//!   timing line (frames, dropped, median and maximum milliseconds, the mask interval), never
//!   a pixel.

use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use flaxative_camera_fx::background::BackgroundSource;
use flaxative_camera_fx::processor::{FxConfig, Health, Mode, Processor};
use flaxative_camera_fx::segment::{OrtSegmenter, SegmentError, Segmenter};

use flaxative_capture as capture;
use flaxative_capture::camera::{
    CameraCapturer, CameraChoice, CameraError, CameraOutput, CameraSink, id_hash,
};
use flaxative_core::CoreEvent;
use flaxative_core::voice::DeviceId;
use flaxative_core::voice::camera::backgrounds::{self, CameraFxEvent, FxMode, FxState};
use flaxative_core::voice::camera::{
    CameraCommand, CameraDeviceInfo, CameraEnd, CameraEvent, CameraFailure, CameraTarget,
};
use flaxative_video::{FrameBus, VideoFrame, VideoKey};
use flaxative_voice::VoiceHandle;

use crate::audio_rt::Sink;

/// The camera back end the runtime uses.
///
/// By default ([`Runtime`](crate::Runtime) without
/// [`with_camera_backend`](crate::Runtime::with_camera_backend)): with `--devserver` or
/// `--camera-fake`, the fake camera (the camera test pattern); otherwise this OS's
/// ([`CameraBackend::system`]).
pub struct CameraBackend {
    camera: Box<dyn CameraCapturer>,
    name: String,
}

impl std::fmt::Debug for CameraBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CameraBackend")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// What a [`CameraBackend`] is, for `--debug-info`: its name (or why there is none) and the
/// names of the cameras it lists. Never a device id: those can carry a serial number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CameraInfo {
    /// The back end, or why there is none (`unavailable: …`).
    pub backend: String,
    /// The cameras' names, as the camera menu shows them.
    pub devices: Vec<String>,
}

/// The name of this OS's camera back end.
const SYSTEM_NAME: &str = if cfg!(target_os = "linux") {
    "V4L2"
} else if cfg!(windows) {
    "Media Foundation"
} else {
    "none"
};

impl CameraBackend {
    /// Captures with `camera`, named `name` in the debug information.
    pub fn new(camera: Box<dyn CameraCapturer>, name: impl Into<String>) -> Self {
        Self {
            camera,
            name: name.into(),
        }
    }

    /// This OS's back end (`flaxative_capture::camera::system_camera`): V4L2 on Linux, Media
    /// Foundation on Windows, or one that says why it cannot capture. Making it opens
    /// nothing. Under `FLUXER_CAMERA_FORBID` it lists no camera (#1580).
    #[must_use]
    pub fn system() -> Self {
        Self::new(capture::camera::system_camera(), SYSTEM_NAME)
    }

    /// The fake camera (feature `capture-fake`): the camera test pattern from the devices
    /// `control` scripts.
    #[cfg(feature = "capture-fake")]
    #[must_use]
    pub fn fake(control: capture::camera::fake::FakeCameraControl) -> Self {
        Self::new(
            Box::new(capture::camera::fake::FakeCamera::new(control)),
            "fake (camera test pattern)",
        )
    }

    /// A back end that cannot capture, saying why.
    #[must_use]
    pub fn unsupported(reason: &str) -> Self {
        Self::new(
            Box::new(capture::Unsupported::new(reason)),
            format!("unavailable: {reason}"),
        )
    }

    /// What this back end is, with the names of the cameras it lists now. Listing opens no
    /// device.
    pub fn info(&mut self) -> CameraInfo {
        match self.camera.list() {
            Ok(devices) => CameraInfo {
                backend: self.name.clone(),
                devices: devices.into_iter().map(|device| device.name).collect(),
            },
            Err(CameraError::Unsupported(reason)) => CameraInfo {
                backend: format!("unavailable: {reason}"),
                devices: Vec::new(),
            },
            Err(error) => CameraInfo {
                backend: format!("{} (cannot list the cameras: {error})", self.name),
                devices: Vec::new(),
            },
        }
    }
}

/// Makes the segmenter of the background effect, on the stage's thread, the first time an
/// effect is chosen (and once more on each choice after it failed). The runtime's is
/// [`ort_segmenter_factory`]; tests pass a fake (`Runtime::with_segmenter_factory`).
pub type SegmenterFactory = Arc<dyn Fn() -> Result<Box<dyn Segmenter>, SegmentError> + Send + Sync>;

/// The bundled selfie model on the ONNX Runtime library of [`flaxative_onnx::library_path`]
/// (the packaged one, or `FLUXER_ORT_DYLIB`). Loads nothing until it is called.
#[must_use]
pub fn ort_segmenter_factory() -> SegmenterFactory {
    Arc::new(|| {
        OrtSegmenter::load(Some(&flaxative_onnx::library_path()))
            .map(|segmenter| Box::new(segmenter) as Box<dyn Segmenter>)
    })
}

/// A custom background as the stage holds it (camera backgrounds plan Task 13): the picture
/// the processor draws, and what to do when no frame will need it for a while.
pub(crate) struct CustomBackground {
    pub(crate) source: Box<dyn BackgroundSource>,
    /// Called on the stage's thread, between two frames, when the capture stops or "No
    /// background" is chosen: a video background closes its player there, and opens it again
    /// at the next frame that needs it (spec §7, Decision 6).
    pub(crate) idle: Idle,
}

/// See [`CustomBackground::idle`].
pub(crate) type Idle = Box<dyn FnMut() + Send>;

/// The camera-fx configuration for the store's (the background's id stays the runtime's: a
/// custom background's picture is a [`BackgroundSource`]).
pub(crate) fn fx_config(config: &backgrounds::FxConfig) -> FxConfig {
    FxConfig {
        mode: match config.mode {
            FxMode::None => Mode::None,
            FxMode::Blur => Mode::Blur,
            FxMode::Custom => Mode::Custom,
        },
        strength: config.strength.min(100),
    }
}

/// The two places a camera frame goes: the own tile (always) and the room (while published).
#[derive(Clone)]
pub(crate) struct Sinks {
    voice: Arc<VoiceHandle>,
    bus: FrameBus,
    published: Arc<AtomicBool>,
}

impl Sinks {
    pub(crate) fn new(voice: Arc<VoiceHandle>, bus: FrameBus, published: Arc<AtomicBool>) -> Self {
        Self {
            voice,
            bus,
            published,
        }
    }

    /// The same frame object to both: they are reference counts of the same planes.
    fn deliver(&self, frame: VideoFrame) {
        self.bus.publish(VideoKey::LocalCamera, frame.clone());
        if self.published.load(Ordering::SeqCst) {
            self.voice.push_camera(frame);
        }
    }
}

/// The capture thread's switch: "No background", or an effect (the mailbox).
const MODE_NONE: u8 = 0;
const MODE_BLUR: u8 = 1;
const MODE_CUSTOM: u8 = 2;

fn mode_code(mode: Mode) -> u8 {
    match mode {
        Mode::None => MODE_NONE,
        Mode::Blur => MODE_BLUR,
        Mode::Custom => MODE_CUSTOM,
    }
}

/// How often the stage's timing reaches the log while an effect runs (spec §8.2).
const TIMING_EVERY: Duration = Duration::from_secs(10);

/// The configuration the stage's thread takes between two frames.
struct Pending {
    config: FxConfig,
    background: Option<CustomBackground>,
    /// Counts the calls of [`FxStage::configure`]; the thread applies a newer one.
    generation: u64,
    /// "No background" was chosen since the thread last looked: the mask starts again, and a
    /// segmenter that could not be made is tried once more (spec §5.5).
    through_none: bool,
}

/// The one-slot mailbox between the capture thread and the stage's.
#[derive(Default)]
struct Mailbox {
    /// The newest frame not yet taken, with the capture session it belongs to.
    frame: Option<(VideoFrame, u64)>,
    /// The capture stopped: the next frame starts a new mask.
    reset: bool,
    /// The capture stopped or "No background" was chosen: the background is told it is idle
    /// before the next frame is taken ([`CustomBackground::idle`]).
    idle: bool,
    quit: bool,
}

/// What the capture thread, the runtime's task and the stage's thread share.
struct StageShared {
    mode: AtomicU8,
    pending: Mutex<Pending>,
    mailbox: Mutex<Mailbox>,
    wake: Condvar,
    /// The capture session: [`FxStage::capture_stopped`] moves it on, and a processed frame
    /// of an earlier one is dropped instead of delivered.
    session: AtomicU64,
    /// Held to deliver a processed frame and to end a session, so that no frame of a stopped
    /// capture is delivered after [`FxStage::capture_stopped`] returns.
    delivering: Mutex<Reported>,
    /// Frames replaced in the mailbox before the stage took them.
    dropped: AtomicU64,
    sinks: Sinks,
    events: Sink,
}

/// The last state the store was told in this capture session (`None`: nothing yet).
#[derive(Default)]
struct Reported(Option<FxState>);

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panic on the stage's thread is caught; nothing it poisons is left half-written.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl StageShared {
    fn mode(&self) -> u8 {
        self.mode.load(Ordering::SeqCst)
    }

    /// Tells the store `state` when it is news for this capture session. Called with
    /// `delivering` held.
    fn report(&self, reported: &mut Reported, state: FxState) {
        if reported.0 == Some(state) {
            return;
        }
        reported.0 = Some(state);
        match state {
            FxState::Unavailable => {
                tracing::warn!("camera effects: unavailable, the whole frame is blurred");
            }
            FxState::Ready => tracing::info!("camera effects: ready"),
            FxState::Off => tracing::info!("camera effects: off"),
        }
        (self.events)(CoreEvent::CameraFx(CameraFxEvent::State(state)));
    }
}

/// The background effect between the camera and its sinks (camera backgrounds spec §5.4,
/// §8.2; see the module's documentation).
pub(crate) struct FxStage {
    shared: Arc<StageShared>,
    factory: SegmenterFactory,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl std::fmt::Debug for FxStage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FxStage")
            .field("mode", &self.shared.mode())
            .finish_non_exhaustive()
    }
}

impl FxStage {
    /// A stage with "No background": frames go to `sinks` as they come and no thread runs.
    pub(crate) fn new(factory: SegmenterFactory, sinks: Sinks, events: Sink) -> Self {
        Self {
            shared: Arc::new(StageShared {
                mode: AtomicU8::new(MODE_NONE),
                pending: Mutex::new(Pending {
                    config: FxConfig {
                        mode: Mode::None,
                        strength: flaxative_core::voice::settings::BLUR_STRENGTH_DEFAULT,
                    },
                    background: None,
                    generation: 0,
                    through_none: false,
                }),
                mailbox: Mutex::new(Mailbox::default()),
                wake: Condvar::new(),
                session: AtomicU64::new(0),
                delivering: Mutex::new(Reported::default()),
                dropped: AtomicU64::new(0),
                sinks,
                events,
            }),
            factory,
            thread: Mutex::new(None),
        }
    }

    /// Applies `config` at once, on the caller's thread: every frame pushed after this
    /// returns takes the new path. `background` replaces the custom background (`None`: none;
    /// a custom configuration without one is fully blurred, spec §5.5). Starts the stage's
    /// thread with the first effect.
    pub(crate) fn configure(&self, config: FxConfig, background: Option<CustomBackground>) {
        {
            let mut pending = locked(&self.shared.pending);
            if config.mode == Mode::None {
                pending.through_none = true;
            }
            pending.config = config;
            pending.background = background;
            pending.generation += 1;
        }
        // After the configuration: a frame that sees the new mode finds its configuration.
        self.shared
            .mode
            .store(mode_code(config.mode), Ordering::SeqCst);
        if config.mode == Mode::None {
            // A frame waiting for the effect would come after the raw ones: it is dropped. The
            // background is idle until an effect is chosen again (a video closes its player).
            {
                let mut mailbox = locked(&self.shared.mailbox);
                mailbox.frame = None;
                mailbox.idle = true;
            }
            self.shared.wake.notify_one();
            let mut reported = locked(&self.shared.delivering);
            if matches!(reported.0, Some(FxState::Ready | FxState::Unavailable)) {
                self.shared.report(&mut reported, FxState::Off);
            }
            reported.0 = None;
            return;
        }
        self.start_thread();
    }

    /// A frame from the capture thread. Never waits for the effect: with "No background" it
    /// goes to the sinks here, else into the mailbox, replacing a frame still waiting there.
    pub(crate) fn push(&self, frame: VideoFrame) {
        if self.shared.mode() == MODE_NONE {
            self.shared.sinks.deliver(frame);
            return;
        }
        let session = self.shared.session.load(Ordering::SeqCst);
        let replaced = locked(&self.shared.mailbox)
            .frame
            .replace((frame, session))
            .is_some();
        if replaced {
            self.shared.dropped.fetch_add(1, Ordering::Relaxed);
        }
        self.shared.wake.notify_one();
    }

    /// The capture stopped or ended: the waiting frame is dropped, the next frame starts a new
    /// mask, and once this returns no frame of the stopped capture reaches a sink.
    pub(crate) fn capture_stopped(&self) {
        {
            let mut mailbox = locked(&self.shared.mailbox);
            mailbox.frame = None;
            mailbox.reset = true;
            // No frame needs the background until the capture opens again: a video background
            // closes its player.
            mailbox.idle = true;
        }
        self.shared.wake.notify_one();
        let mut reported = locked(&self.shared.delivering);
        self.shared.session.fetch_add(1, Ordering::SeqCst);
        // The store forgets the effect's state when the capture closes; the next session's is
        // reported again.
        reported.0 = None;
    }

    fn start_thread(&self) {
        let mut thread = locked(&self.thread);
        if thread.is_some() {
            return;
        }
        let shared = Arc::clone(&self.shared);
        let factory = Arc::clone(&self.factory);
        *thread = std::thread::Builder::new()
            .name("flaxative-camera-fx".to_owned())
            .spawn(move || StageThread::new(shared, factory).run())
            .map_err(|error| {
                // Without its thread the effect cannot run: every frame would wait in the
                // mailbox, so nothing of the camera is shown or sent (fails closed).
                tracing::error!(%error, "camera effects: the stage's thread did not start");
            })
            .ok();
    }
}

impl Drop for FxStage {
    fn drop(&mut self) {
        locked(&self.shared.mailbox).quit = true;
        self.shared.wake.notify_all();
        let thread = locked(&self.thread).take();
        if let Some(thread) = thread
            && !join_within(thread, STAGE_STOP_WAIT)
        {
            tracing::error!(
                wait_s = STAGE_STOP_WAIT.as_secs(),
                "camera effects: the stage's thread did not end in time; left behind"
            );
        }
    }
}

/// How long dropping the stage waits for its thread. Between two frames it ends at once; it
/// may be inside ONNX Runtime (making the segmenter, or a frame's inference), and one that
/// does not come back is left behind rather than holding up the camera's shutdown, and with
/// it the app's (or a test's, which then hangs its whole test run: CI run 661), forever.
const STAGE_STOP_WAIT: Duration = Duration::from_secs(10);

/// Joins `thread` if it ends within `limit`; `false` (and the thread left running) if not.
fn join_within(thread: JoinHandle<()>, limit: Duration) -> bool {
    let until = Instant::now() + limit;
    while !thread.is_finished() {
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let _ = thread.join();
    true
}

/// What the stage's thread is woken for.
enum Next {
    /// A frame, the capture session it belongs to, and whether it starts a new one.
    Frame(VideoFrame, u64, bool),
    /// The background is idle ([`CustomBackground::idle`]).
    Idle,
}

/// The stage's thread: the processor, its segmenter, and the timing of the last 10 s.
struct StageThread {
    shared: Arc<StageShared>,
    factory: SegmenterFactory,
    processor: Option<Processor>,
    /// What the processor's custom background does when it is idle.
    idle: Option<Idle>,
    /// The processor has no segmenter (it could not be made, or the processor panicked).
    without_segmenter: bool,
    config: FxConfig,
    generation: u64,
    started: Instant,
    timing: TimingLog,
}

impl StageThread {
    fn new(shared: Arc<StageShared>, factory: SegmenterFactory) -> Self {
        Self {
            shared,
            factory,
            processor: None,
            idle: None,
            without_segmenter: false,
            config: FxConfig {
                mode: Mode::None,
                strength: flaxative_core::voice::settings::BLUR_STRENGTH_DEFAULT,
            },
            generation: 0,
            started: Instant::now(),
            timing: TimingLog::new(),
        }
    }

    fn run(mut self) {
        tracing::debug!("camera effects: the stage's thread runs");
        while let Some(next) = self.next_frame() {
            let (frame, session, reset) = match next {
                Next::Idle => {
                    self.background_idle();
                    continue;
                }
                Next::Frame(frame, session, reset) => (frame, session, reset),
            };
            if self.shared.mode() == MODE_NONE {
                // Pushed before "No background" was chosen: it would come after raw frames.
                continue;
            }
            self.take_configuration();
            let Some(processor) = self.processor.as_mut() else {
                continue;
            };
            if reset {
                // A new capture session: a new mask.
                processor.configure(FxConfig {
                    mode: Mode::None,
                    ..self.config
                });
                processor.configure(self.config);
            }
            let now = self.started.elapsed();
            let Some((out, health, total_ms, interval)) = self.process(&frame, now) else {
                continue;
            };
            self.timing.record(total_ms, interval);
            self.deliver(out, session, health);
            self.timing
                .log_if_due(self.shared.dropped.swap(0, Ordering::Relaxed));
        }
        tracing::debug!("camera effects: the stage's thread ends");
    }

    /// Waits for a frame, or for the background to become idle (before any later frame);
    /// `None` when the stage is dropped.
    fn next_frame(&self) -> Option<Next> {
        let mut mailbox = locked(&self.shared.mailbox);
        loop {
            if mailbox.quit {
                return None;
            }
            if std::mem::take(&mut mailbox.idle) {
                return Some(Next::Idle);
            }
            if let Some((frame, session)) = mailbox.frame.take() {
                let reset = std::mem::take(&mut mailbox.reset);
                return Some(Next::Frame(frame, session, reset));
            }
            mailbox = self
                .shared
                .wake
                .wait(mailbox)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Tells the custom background that no frame needs it for now (the capture stopped, or
    /// "No background"). A panic there is caught: the background is then dropped, and a
    /// custom configuration without one is fully blurred (spec §5.5).
    fn background_idle(&mut self) {
        let Some(idle) = self.idle.as_mut() else {
            return;
        };
        if panic::catch_unwind(AssertUnwindSafe(idle)).is_err() {
            tracing::error!("camera effects: the background panicked going idle");
            self.idle = None;
            if let Some(processor) = self.processor.as_mut() {
                processor.set_background(None);
            }
        }
    }

    /// Applies the newest configuration, making the processor first when there is none yet
    /// (or once more after "No background" when its segmenter could not be made).
    fn take_configuration(&mut self) {
        let (config, background, through_none) = {
            let mut pending = locked(&self.shared.pending);
            if pending.generation == self.generation && self.processor.is_some() {
                return;
            }
            self.generation = pending.generation;
            (
                pending.config,
                pending.background.take(),
                std::mem::take(&mut pending.through_none),
            )
        };
        if self.processor.is_none() || (self.without_segmenter && through_none) {
            self.make_processor();
        }
        let Some(processor) = self.processor.as_mut() else {
            return;
        };
        if through_none {
            processor.configure(FxConfig {
                mode: Mode::None,
                ..config
            });
        }
        processor.configure(config);
        let (background, idle) = match background {
            Some(CustomBackground { source, idle }) => (Some(source), Some(idle)),
            None => (None, None),
        };
        processor.set_background(background);
        self.idle = idle;
        self.config = config;
        tracing::debug!(
            mode = ?config.mode,
            strength = config.strength,
            "camera effects: configured"
        );
    }

    /// The processor over a new segmenter, or without one when it cannot be made: then
    /// every frame is fully blurred (spec §5.5).
    fn make_processor(&mut self) {
        let started = Instant::now();
        let made = panic::catch_unwind(AssertUnwindSafe(|| (self.factory)()));
        let elapsed_ms = started.elapsed().as_millis();
        self.processor = Some(match made {
            Ok(Ok(segmenter)) => {
                tracing::info!(elapsed_ms, "camera effects: the segmenter is loaded");
                self.without_segmenter = false;
                Processor::new(segmenter)
            }
            Ok(Err(error)) => {
                // ONNX Runtime's message: no path, no user data.
                tracing::warn!(%error, elapsed_ms, "camera effects: no segmenter");
                self.without_segmenter = true;
                Processor::unavailable()
            }
            Err(_) => {
                tracing::error!("camera effects: making the segmenter panicked");
                self.without_segmenter = true;
                Processor::unavailable()
            }
        });
    }

    /// The processor's output for `frame`. A panic is caught: the processor is replaced by
    /// one without a segmenter, which blurs the whole frame; if even that panics the frame
    /// is dropped (nothing is shown or sent, never the raw frame).
    fn process(
        &mut self,
        frame: &VideoFrame,
        now: Duration,
    ) -> Option<(VideoFrame, Health, f32, u32)> {
        let processor = self.processor.as_mut()?;
        let run = panic::catch_unwind(AssertUnwindSafe(|| processor.process(frame, now)));
        let output = match run {
            Ok(output) => output,
            Err(_) => {
                tracing::error!(
                    "camera effects: the processor panicked; the whole frame is blurred"
                );
                self.without_segmenter = true;
                let mut fallback = Processor::unavailable();
                fallback.configure(self.config);
                let output = panic::catch_unwind(AssertUnwindSafe(|| fallback.process(frame, now)));
                self.processor = Some(fallback);
                // The custom background went with the processor that panicked.
                self.idle = None;
                output.ok()?
            }
        };
        Some((
            output.frame,
            output.health,
            output.timing.total_ms,
            output.timing.mask_interval_ms,
        ))
    }

    /// Hands a processed frame to both sinks, unless its capture stopped or "No background"
    /// was chosen meanwhile, and tells the store the effect's state when it changed.
    fn deliver(&self, frame: VideoFrame, session: u64, health: Health) {
        let mut reported = locked(&self.shared.delivering);
        if self.shared.session.load(Ordering::SeqCst) != session || self.shared.mode() == MODE_NONE
        {
            return;
        }
        self.shared.sinks.deliver(frame);
        let state = match health {
            Health::Ok => FxState::Ready,
            Health::Unavailable => FxState::Unavailable,
        };
        self.shared.report(&mut reported, state);
    }
}

/// The stage's timing for the log (spec §8.2): counts and milliseconds, never pixels.
struct TimingLog {
    since: Instant,
    frames: u64,
    dropped: u64,
    millis: Vec<f32>,
    interval: u32,
}

impl TimingLog {
    fn new() -> Self {
        Self {
            since: Instant::now(),
            frames: 0,
            dropped: 0,
            millis: Vec::new(),
            interval: 0,
        }
    }

    fn record(&mut self, total_ms: f32, interval: u32) {
        self.frames += 1;
        self.millis.push(total_ms);
        self.interval = interval;
    }

    fn log_if_due(&mut self, dropped: u64) {
        self.dropped += dropped;
        if self.since.elapsed() < TIMING_EVERY {
            return;
        }
        self.millis.sort_by(f32::total_cmp);
        let median = self
            .millis
            .get(self.millis.len() / 2)
            .copied()
            .unwrap_or(0.0);
        let max = self.millis.last().copied().unwrap_or(0.0);
        tracing::info!(
            frames = self.frames,
            dropped = self.dropped,
            median_ms = format_args!("{median:.1}"),
            max_ms = format_args!("{max:.1}"),
            mask_interval_ms = self.interval,
            "camera effects: timing"
        );
        *self = Self::new();
    }
}

/// What the worker is asked.
enum Message {
    /// The store's command.
    Command(CameraCommand),
    /// A camera came or went: list them again.
    Relist,
    /// Close the device and end. The worker answers on the sender once the device is closed.
    Shutdown(mpsc::Sender<()>),
}

/// The running camera worker.
pub(crate) struct CameraRuntime {
    messages: Option<mpsc::Sender<Message>>,
    thread: Option<JoinHandle<()>>,
    /// The room confirmed the camera's publication and it is not being taken down.
    published: Arc<AtomicBool>,
    /// The background effect between the capturer and the sinks.
    stage: Arc<FxStage>,
}

impl CameraRuntime {
    /// Starts the worker over `backend`, or over [`CameraBackend::system`], made on the
    /// worker's thread. It lists the cameras and watches for hot-plugs at once (neither
    /// opens a device); frames go through the background effect (its segmenter made by
    /// `segmenter` when an effect is first chosen) to `bus` and, while published, to
    /// `voice`; reports to `sink`.
    pub(crate) fn start(
        backend: Option<CameraBackend>,
        segmenter: SegmenterFactory,
        voice: Arc<VoiceHandle>,
        bus: FrameBus,
        sink: Sink,
    ) -> Self {
        let (messages, receiver) = mpsc::channel();
        let published = Arc::new(AtomicBool::new(false));
        let stage = Arc::new(FxStage::new(
            segmenter,
            Sinks::new(voice, bus.clone(), Arc::clone(&published)),
            Arc::clone(&sink),
        ));
        let watcher = messages.clone();
        let thread = {
            let stage = Arc::clone(&stage);
            std::thread::Builder::new()
                .name("fluxer-camera-worker".to_owned())
                .spawn(move || {
                    let backend = backend.unwrap_or_else(CameraBackend::system);
                    tracing::info!(backend = %backend.name, "camera: back end");
                    let mut worker = Worker {
                        camera: backend.camera,
                        bus,
                        sink,
                        stage,
                        capturing: false,
                    };
                    worker.list();
                    worker.watch(watcher);
                    worker.run(&receiver);
                })
                .map_err(|error| tracing::error!(%error, "cannot start the camera worker"))
                .ok()
        };
        Self {
            messages: Some(messages),
            thread,
            published,
            stage,
        }
    }

    /// What the background effect does from the next frame on (`Effect::CameraFx(Configure)`),
    /// applied at once on the caller's thread, before any later command reaches the worker
    /// (camera backgrounds spec §8.2). `background` is the custom background's picture (the
    /// store's, `camera_backgrounds_rt`); a custom configuration without one, or whose
    /// picture cannot be had, is fully blurred and reported unavailable, never the raw camera.
    pub(crate) fn configure(
        &self,
        config: &backgrounds::FxConfig,
        background: Option<CustomBackground>,
    ) {
        // Kinds and numbers only: a background's id is never logged in clear (spec §12).
        tracing::debug!(
            mode = ?config.mode,
            strength = config.strength,
            custom = config.image.is_some(),
            "camera effects: configure"
        );
        self.stage.configure(fx_config(config), background);
    }

    /// Hands a command of the store to the worker; commands are carried out in order.
    pub(crate) fn execute(&self, command: CameraCommand) {
        // `CameraCommand`'s `Debug` prints a device id as a short hash.
        tracing::debug!(?command, "camera: command");
        if let Some(messages) = &self.messages
            && messages.send(Message::Command(command)).is_err()
        {
            tracing::warn!("the camera worker has stopped; a camera command was lost");
        }
    }

    /// Whether the room has the camera published: frames go to the voice session only
    /// while this is `true`. The runtime sets it from the store after every event, before
    /// the event's effects run (so an `UnpublishCamera` finds it already `false`).
    pub(crate) fn set_published(&self, published: bool) {
        if self.published.swap(published, Ordering::SeqCst) != published {
            tracing::debug!(published, "camera: frames to the room");
        }
    }

    /// Closes the device and ends the worker; returns once the device is closed. Called by
    /// the runtime's shutdown before anything that can wait, and by `Drop`. Idempotent.
    pub(crate) fn shutdown(&mut self) {
        self.published.store(false, Ordering::SeqCst);
        if let Some(messages) = self.messages.take() {
            let (done, closed) = mpsc::channel();
            if messages.send(Message::Shutdown(done)).is_ok() {
                // The worker answers once the device is closed; it is gone if it cannot.
                let _ = closed.recv();
            }
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for CameraRuntime {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Owns the back end on the worker thread.
struct Worker {
    camera: Box<dyn CameraCapturer>,
    bus: FrameBus,
    sink: Sink,
    /// Frames go through it to the bus and the room.
    stage: Arc<FxStage>,
    /// A session was started and not stopped since.
    capturing: bool,
}

impl Worker {
    fn run(&mut self, messages: &mpsc::Receiver<Message>) {
        while let Ok(message) = messages.recv() {
            match message {
                Message::Command(command) => self.execute(command),
                Message::Relist => self.list(),
                Message::Shutdown(done) => {
                    self.stop();
                    let _ = done.send(());
                    return;
                }
            }
        }
        // Every sender is gone (cannot happen while the runtime holds one): close all the
        // same.
        self.stop();
    }

    fn report(&self, event: CameraEvent) {
        (self.sink)(CoreEvent::Camera(event));
    }

    fn execute(&mut self, command: CameraCommand) {
        match command {
            CameraCommand::List => self.list(),
            // The worker watches from its start; asked again, it lists again.
            CameraCommand::Watch => self.list(),
            CameraCommand::Start { device, target } => self.start(&device, target),
            CameraCommand::Stop => self.stop(),
        }
    }

    /// Lists the cameras for the store. Opens nothing.
    fn list(&mut self) {
        match self.camera.list() {
            Ok(devices) => {
                let names: Vec<&str> = devices.iter().map(|device| device.name.as_str()).collect();
                tracing::info!(count = devices.len(), ?names, "camera: cameras listed");
                self.report(CameraEvent::Devices(
                    devices
                        .into_iter()
                        .map(|device| CameraDeviceInfo {
                            id: DeviceId(device.id),
                            name: device.name,
                        })
                        .collect(),
                ));
            }
            Err(CameraError::Unsupported(reason)) => {
                tracing::info!(%reason, "camera: no camera back end");
                self.report(CameraEvent::Devices(Vec::new()));
                // The store disables the camera button with it; nothing was open.
                self.report(CameraEvent::Failed(CameraFailure::Unsupported));
            }
            Err(error) => {
                tracing::warn!(%error, "camera: the cameras could not be listed");
                self.report(CameraEvent::Devices(Vec::new()));
            }
        }
    }

    /// Lists again whenever a camera comes or goes, for as long as the back end lives.
    fn watch(&mut self, messages: mpsc::Sender<Message>) {
        let on_change = Box::new(move || {
            let _ = messages.send(Message::Relist);
        });
        if let Err(error) = self.camera.watch(on_change) {
            tracing::debug!(%error, "camera: hot-plugs are not watched");
        }
    }

    fn start(&mut self, device: &DeviceId, target: CameraTarget) {
        // The store stops before it starts again; a session left over (or one that ended by
        // itself) must not block this one. Harmless without a session.
        self.stop();
        let choice = if device.is_system_default() {
            CameraChoice::Default
        } else {
            CameraChoice::Device(device.0.clone())
        };
        let device_hash = if device.is_system_default() {
            "default".to_owned()
        } else {
            id_hash(&device.0)
        };
        let sink = frame_sink(
            Arc::clone(&self.stage),
            self.bus.clone(),
            Arc::clone(&self.sink),
        );
        let wanted = capture::camera::CameraTarget {
            width: target.width,
            height: target.height,
            fps: target.fps,
        };
        match self.camera.start(&choice, wanted, sink) {
            Ok(()) => {
                tracing::info!(
                    device = %device_hash,
                    width = target.width,
                    height = target.height,
                    fps = target.fps,
                    "camera: device opened"
                );
                self.capturing = true;
            }
            Err(error) => {
                tracing::warn!(device = %device_hash, %error, "camera: the capture did not start");
                self.report(CameraEvent::Failed(failure(&error)));
            }
        }
    }

    fn stop(&mut self) {
        // Closes the device and drops the sink before it returns: no frame of this session
        // comes after.
        self.camera.stop();
        if self.capturing {
            tracing::info!("camera: device closed");
            self.capturing = false;
        }
        // No processed frame of this session reaches the bus after its key is removed.
        self.stage.capture_stopped();
        self.bus.remove(&VideoKey::LocalCamera);
    }
}

/// The sink of a camera session: frames through the background effect to the own tile and,
/// while published, the room; reports to the store. Runs on the back end's thread and never
/// waits for the effect.
fn frame_sink(stage: Arc<FxStage>, bus: FrameBus, sink: Sink) -> CameraSink {
    Box::new(move |output| match output {
        CameraOutput::Frame(frame) => stage.push(frame),
        CameraOutput::Started { width, height, fps } => {
            tracing::info!(width, height, fps, "camera: capture started");
            sink(CoreEvent::Camera(CameraEvent::Started {
                width,
                height,
                fps,
            }));
        }
        CameraOutput::Stalled => {
            tracing::info!("camera: no frame for a while");
            sink(CoreEvent::Camera(CameraEvent::Stalled));
        }
        CameraOutput::Resumed => {
            tracing::info!("camera: frames again");
            sink(CoreEvent::Camera(CameraEvent::Resumed));
        }
        CameraOutput::Ended(end) => {
            tracing::info!(?end, "camera: the capture ended");
            stage.capture_stopped();
            bus.remove(&VideoKey::LocalCamera);
            let reason = match end {
                capture::camera::CameraEnd::DeviceLost => CameraEnd::DeviceLost,
            };
            sink(CoreEvent::Camera(CameraEvent::Ended { reason }));
        }
        // A frame that did not decode, a read that failed before the end, …: the session goes
        // on or ends with `Ended`. At `warn`, so that a normal log shows why a camera sends
        // nothing (#1262); the text holds no frame data, no device name and no path.
        CameraOutput::Error(error) => tracing::warn!(%error, "camera: capture error"),
    })
}

/// The store's word for a back end's refusal (spec §11).
pub(crate) fn failure(error: &CameraError) -> CameraFailure {
    match error {
        CameraError::Unsupported(_) => CameraFailure::Unsupported,
        CameraError::NotFound => CameraFailure::NotFound,
        CameraError::Busy => CameraFailure::Busy,
        CameraError::NotAllowed => CameraFailure::NotAllowed,
        CameraError::Backend(text) => CameraFailure::Other(text.clone()),
        CameraError::AlreadyStarted => CameraFailure::Other(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_that_does_not_end_is_left_behind_in_time() {
        let started = Instant::now();
        let stuck = std::thread::spawn(|| std::thread::sleep(Duration::from_secs(600)));
        assert!(!join_within(stuck, Duration::from_millis(200)));
        assert!(started.elapsed() < Duration::from_secs(5));
        let quick = std::thread::spawn(|| std::thread::sleep(Duration::from_millis(20)));
        assert!(join_within(quick, Duration::from_secs(5)));
    }

    #[test]
    fn errors_map_to_the_stores_failures() {
        assert_eq!(
            failure(&CameraError::Unsupported("no".into())),
            CameraFailure::Unsupported
        );
        assert_eq!(failure(&CameraError::NotFound), CameraFailure::NotFound);
        assert_eq!(failure(&CameraError::Busy), CameraFailure::Busy);
        assert_eq!(failure(&CameraError::NotAllowed), CameraFailure::NotAllowed);
        assert_eq!(
            failure(&CameraError::Backend("ioctl failed".into())),
            CameraFailure::Other("ioctl failed".into())
        );
        assert!(matches!(
            failure(&CameraError::AlreadyStarted),
            CameraFailure::Other(_)
        ));
    }

    #[test]
    fn the_stores_configuration_maps_to_the_processors() {
        use flaxative_core::voice::camera::backgrounds::BackgroundId;
        let config = |mode, strength, image: Option<&str>| backgrounds::FxConfig {
            mode,
            strength,
            image: image.map(|id| BackgroundId(id.to_owned())),
        };
        assert_eq!(
            fx_config(&config(FxMode::None, 50, None)),
            FxConfig {
                mode: Mode::None,
                strength: 50
            }
        );
        assert_eq!(
            fx_config(&config(FxMode::Blur, 0, None)),
            FxConfig {
                mode: Mode::Blur,
                strength: 0
            }
        );
        assert_eq!(
            fx_config(&config(FxMode::Custom, 200, Some("0123456789abcdef"))),
            FxConfig {
                mode: Mode::Custom,
                strength: 100
            }
        );
    }

    #[test]
    fn an_unsupported_back_end_says_why() {
        let backend = CameraBackend::unsupported("not here");
        assert_eq!(backend.name, "unavailable: not here");
    }
}
