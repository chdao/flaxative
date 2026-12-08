//! Camera backgrounds in the runtime (camera backgrounds plan Task 8; spec §5.4, §5.5, §8.2,
//! Review Focus 1–3): the effect's stage (`camera_rt::FxStage`) between the camera and its two
//! sinks, against an in-process `DevServer` playing `fixtures/scenarios/camera.toml`.
//!
//! The camera is a test capturer of this file ([`MarkerCamera`]): flat grey frames that carry
//! two markers, a 16 × 16 checker of pure black and white in the top-left corner (outside the
//! person) and another in the centre (inside the person), which no blur leaves intact, and a
//! dark-to-bright step along the bottom rows whose width tells the blur's strength. The
//! segmenter is a fake ([`FakeSegmenter`]: a fixed disc in the middle of the picture),
//! injected through `Runtime::with_segmenter_factory`; the real model runs once, where
//! `FLUXER_ORT_DYLIB` is set. No camera, no display, no sound card, no picture of anyone.
//!
//! Since plan Task 9 the store of custom backgrounds runs too: thumbnails on the bus, a custom
//! picture behind the person in the room, a chosen background whose file is gone fully
//! blurred, and logs without a path, a file name or an id; since plan Task 12 a looping GIF
//! whose colours alternate behind the person; since plan Task 13 a looping MP4 likewise, and
//! its player open only while the capture is open and the video chosen. The pictures are flat
//! colours made here (the MP4s with the playback tests' encoder); the store's own rules are
//! tested in `camera_background_store.rs`.
//!
//! The tests run one at a time ([`serial`]): each one runs the effect, which is costly in a
//! debug build, and some of them count lines of the shared log.

#![cfg(feature = "devserver")]

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use flaxative::camera_backgrounds_rt::video_players_open;
use flaxative::camera_rt::SegmenterFactory;
use flaxative::{
    AppSnapshot, CameraBackend, CaptureBackend, Config, Desktop, Handle, Runtime, VoiceBackend,
};
use flaxative_audio::NullHost;
use flaxative_camera_fx::segment::{SegmentError, Segmenter};
use flaxative_capture::camera::{
    CameraCapturer, CameraChoice, CameraDevice, CameraError, CameraOutput, CameraSink, CameraTarget,
};
use flaxative_capture::fake::FakeCaptureControl;
use flaxative_core::chat::port::{FileRef, FileSource};
use flaxative_core::voice::VoiceConnection;
use flaxative_core::voice::camera::backgrounds::{
    BackgroundAction, BackgroundId, FxState, GalleryNotice, ImportFailure, MediaKind,
};
use flaxative_core::voice::camera::{CameraAction, OwnCamera};
use flaxative_core::voice::settings::{CameraBackground, VoiceSettingChange};
use flaxative_core::{App, Auth, CoreEvent, UserAction};
use flaxative_platform::Paths;
use flaxative_ui::files::LocalFiles;
use flaxative_video::{FrameData, VideoFrame, VideoKey};
use flaxative_voice::{FakeRoom, FakeRoomControl};
use fluxer_proto::Snowflake;
use tokio::sync::mpsc;

/// The "Forked" guild of `fixtures/gateway/camera_ready.json`.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Its voice channel "Hangout".
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
const STEP: Duration = Duration::from_secs(30);

/// The test camera's frames.
const WIDTH: u32 = 320;
const HEIGHT: u32 = 180;
const FRAME_INTERVAL: Duration = Duration::from_millis(33);
/// The markers: 16 × 16 checkers of 0 and 255.
const MARKER: usize = 16;
/// Outside the person (the fake segmenter's disc).
const CORNER: (usize, usize) = (0, 0);
/// Inside the person.
const CENTRE: (usize, usize) = (152, 82);
/// The step along the bottom rows: dark left of the middle, bright right of it.
const STEP_ROWS: std::ops::Range<usize> = 150..180;
const STEP_ROW: usize = 170;
const DARK: u8 = 40;
const BRIGHT: u8 = 220;

// --- The log -------------------------------------------------------------------------------

/// Everything the process logs, at every level but `trace`, from every thread.
fn logs() -> &'static Arc<Mutex<Vec<u8>>> {
    static LOGS: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    LOGS.get_or_init(|| {
        let logs: Arc<Mutex<Vec<u8>>> = Arc::default();
        let writer = {
            let logs = Arc::clone(&logs);
            move || LogCapture(Arc::clone(&logs))
        };
        let subscriber = tracing_subscriber::fmt()
            .with_env_filter("debug,hyper=info,h2=info,rustls=info,reqwest=info")
            .with_writer(writer)
            .with_ansi(false)
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("one subscriber");
        logs
    })
}

struct LogCapture(Arc<Mutex<Vec<u8>>>);

impl Write for LogCapture {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        lock(&self.0).extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The log from `from` (a length of the log) on.
fn log_since(from: usize) -> String {
    let log = lock(logs());
    String::from_utf8_lossy(log.get(from..).unwrap_or_default()).into_owned()
}

fn log_len() -> usize {
    lock(logs()).len()
}

/// One test at a time (a test that fails does not hold up the others).
async fn serial() -> tokio::sync::MutexGuard<'static, ()> {
    static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    SERIAL.lock().await
}

// --- The test camera -----------------------------------------------------------------------

/// What the test camera did, shared with the test.
#[derive(Default)]
struct CameraState {
    /// Every frame handed to the sink: its timestamp and its luma plane.
    emitted: Vec<(i64, Arc<[u8]>)>,
    /// How long each frame's hand-over to the sink took (the capture thread's wait).
    sink_times: Vec<Duration>,
    /// No frames while set (the session stays open).
    paused: bool,
    open: usize,
}

#[derive(Clone, Default)]
struct MarkerControl(Arc<Mutex<CameraState>>);

impl MarkerControl {
    fn emitted_count(&self) -> usize {
        lock(&self.0).emitted.len()
    }

    fn last_emitted(&self) -> Option<i64> {
        lock(&self.0).emitted.last().map(|(ts, _)| *ts)
    }

    fn sink_times(&self) -> Vec<Duration> {
        lock(&self.0).sink_times.clone()
    }

    fn pause(&self, paused: bool) {
        lock(&self.0).paused = paused;
    }

    fn open_now(&self) -> usize {
        lock(&self.0).open
    }

    /// Whether `frame` is one of the camera's own (the same luma plane, not a copy).
    fn is_raw(&self, frame: &VideoFrame) -> bool {
        let Some(y) = luma(frame) else {
            return false;
        };
        lock(&self.0)
            .emitted
            .iter()
            .any(|(_, plane)| Arc::ptr_eq(plane, y))
    }
}

/// A camera that sends [`marker_frame`]s at 30 frames a second from a thread of its own.
struct MarkerCamera {
    control: MarkerControl,
    running: Option<(Arc<AtomicBool>, JoinHandle<()>)>,
}

impl MarkerCamera {
    fn new(control: MarkerControl) -> Self {
        Self {
            control,
            running: None,
        }
    }
}

impl CameraCapturer for MarkerCamera {
    fn list(&mut self) -> Result<Vec<CameraDevice>, CameraError> {
        Ok(vec![CameraDevice {
            id: "test:marker".into(),
            name: "Marker Camera".into(),
        }])
    }

    fn watch(&mut self, _on_change: Box<dyn Fn() + Send>) -> Result<(), CameraError> {
        Ok(())
    }

    fn start(
        &mut self,
        _device: &CameraChoice,
        _target: CameraTarget,
        mut sink: CameraSink,
    ) -> Result<(), CameraError> {
        if self.running.is_some() {
            return Err(CameraError::AlreadyStarted);
        }
        let stop = Arc::new(AtomicBool::new(false));
        let control = self.control.clone();
        lock(&control.0).open += 1;
        let thread = {
            let stop = Arc::clone(&stop);
            std::thread::Builder::new()
                .name("marker-camera".into())
                .spawn(move || {
                    sink(CameraOutput::Started {
                        width: WIDTH,
                        height: HEIGHT,
                        fps: 30,
                    });
                    let base = marker_plane();
                    let mut index: i64 = 0;
                    while !stop.load(Ordering::SeqCst) {
                        std::thread::sleep(FRAME_INTERVAL);
                        if lock(&control.0).paused || stop.load(Ordering::SeqCst) {
                            continue;
                        }
                        index += 1;
                        let timestamp_us = index * 33_333;
                        let frame = marker_frame(&base, timestamp_us);
                        let y = luma(&frame).cloned().expect("an I420 frame");
                        lock(&control.0).emitted.push((timestamp_us, y));
                        let started = Instant::now();
                        sink(CameraOutput::Frame(frame));
                        let took = started.elapsed();
                        lock(&control.0).sink_times.push(took);
                    }
                    drop(sink);
                })
                .map_err(|error| CameraError::Backend(error.to_string()))?
        };
        self.running = Some((stop, thread));
        Ok(())
    }

    fn stop(&mut self) {
        if let Some((stop, thread)) = self.running.take() {
            stop.store(true, Ordering::SeqCst);
            let _ = thread.join();
            lock(&self.control.0).open -= 1;
        }
    }
}

impl Drop for MarkerCamera {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The test camera's luma plane: grey, the two markers, the step.
fn marker_plane() -> Vec<u8> {
    let (w, h) = (WIDTH as usize, HEIGHT as usize);
    let mut y = vec![128u8; w * h];
    for (x0, y0) in [CORNER, CENTRE] {
        for row in 0..MARKER {
            for col in 0..MARKER {
                y[(y0 + row) * w + x0 + col] = checker(col, row);
            }
        }
    }
    for row in STEP_ROWS {
        for col in 0..w {
            y[row * w + col] = if col < w / 2 { DARK } else { BRIGHT };
        }
    }
    y
}

fn checker(col: usize, row: usize) -> u8 {
    if (col + row).is_multiple_of(2) {
        0
    } else {
        255
    }
}

/// A new frame (new planes: its identity tells it from every other) of the marker plane.
fn marker_frame(base: &[u8], timestamp_us: i64) -> VideoFrame {
    let (cw, ch) = (WIDTH.div_ceil(2), HEIGHT.div_ceil(2));
    let chroma: Arc<[u8]> = vec![128u8; (cw * ch) as usize].into();
    VideoFrame {
        width: WIDTH,
        height: HEIGHT,
        timestamp_us,
        data: FrameData::I420 {
            y: Arc::from(base),
            u: Arc::clone(&chroma),
            v: chroma,
            strides: [WIDTH, cw, cw],
        },
    }
}

fn luma(frame: &VideoFrame) -> Option<&Arc<[u8]>> {
    match &frame.data {
        FrameData::I420 { y, .. } => Some(y),
        _ => None,
    }
}

/// The luma at `(x, y)`.
fn pixel(frame: &VideoFrame, x: usize, y: usize) -> u8 {
    let FrameData::I420 {
        y: plane, strides, ..
    } = &frame.data
    else {
        panic!("an I420 frame");
    };
    plane[y * strides[0] as usize + x]
}

/// Whether the marker at `at` is exactly as the camera drew it.
fn intact(frame: &VideoFrame, at: (usize, usize)) -> bool {
    (0..MARKER)
        .all(|row| (0..MARKER).all(|col| pixel(frame, at.0 + col, at.1 + row) == checker(col, row)))
}

/// Columns of [`STEP_ROW`] between dark and bright: the step's width after the blur.
fn step_width(frame: &VideoFrame) -> usize {
    (0..WIDTH as usize)
        .filter(|&x| {
            let value = pixel(frame, x, STEP_ROW);
            value > DARK + 20 && value < BRIGHT - 20
        })
        .count()
}

// --- The fake segmenter --------------------------------------------------------------------

/// What the fake segmenter does.
#[derive(Clone, Copy, Default)]
struct Script {
    /// Each inference takes this long.
    delay: Duration,
    /// Each inference panics.
    panics: bool,
    /// The factory takes this long to make the segmenter.
    load: Duration,
    /// The factory fails.
    load_fails: bool,
}

#[derive(Default)]
struct Counts {
    made: AtomicUsize,
    segmented: AtomicUsize,
}

/// A disc of radius 80 in the middle of the model's 256 × 256 picture: a person in the middle
/// of every frame.
struct FakeSegmenter {
    script: Script,
    counts: Arc<Counts>,
}

impl Segmenter for FakeSegmenter {
    fn segment(&mut self, _input: &[f32], alphas: &mut [f32]) -> Result<(), SegmentError> {
        self.counts.segmented.fetch_add(1, Ordering::SeqCst);
        assert!(!self.script.panics, "the fake segmenter panics");
        std::thread::sleep(self.script.delay);
        for (i, alpha) in alphas.iter_mut().enumerate() {
            let (x, y) = ((i % 256) as f32 - 128.0, (i / 256) as f32 - 128.0);
            *alpha = if x * x + y * y < 80.0 * 80.0 {
                1.0
            } else {
                0.0
            };
        }
        Ok(())
    }
}

fn factory(script: Script) -> (SegmenterFactory, Arc<Counts>) {
    let counts = Arc::new(Counts::default());
    let made = Arc::clone(&counts);
    let factory: SegmenterFactory = Arc::new(move || {
        made.made.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(script.load);
        if script.load_fails {
            return Err(SegmentError::Runtime("the fake runtime is missing".into()));
        }
        Ok(Box::new(FakeSegmenter {
            script,
            counts: Arc::clone(&made),
        }) as Box<dyn Segmenter>)
    });
    (factory, counts)
}

// --- The rig -------------------------------------------------------------------------------

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    room: FakeRoomControl,
    camera: MarkerControl,
    /// The runtime's desktop services: `keep_downloaded` keeps a GIF the picker downloaded.
    desktop: Desktop,
    _dir: tempfile::TempDir,
}

/// The runtime with the test camera and `segmenter` (`None`: the runtime's own, the real
/// model).
fn start(segmenter: Option<SegmenterFactory>) -> Rig {
    start_in(tempfile::tempdir().expect("temp dir"), segmenter)
}

/// The paths of a rig's runtime under `dir`.
fn paths_in(dir: &Path) -> Paths {
    Paths::under(&dir.join("home"))
}

/// [`start`] over `dir`, which a test may have filled (the store of backgrounds).
fn start_in(dir: tempfile::TempDir, segmenter: Option<SegmenterFactory>) -> Rig {
    logs();
    let (room, room_control) = FakeRoom::new();
    let (host, audio) = NullHost::new();
    let voice = VoiceBackend::paced_null(room, host, audio);
    let camera = MarkerControl::default();
    let config = Config {
        devserver: Some("camera".to_owned()),
        record: None::<PathBuf>,
        ..Config::default()
    };
    let desktop = Desktop::new();
    let mut runtime = Runtime::new(config, paths_in(dir.path()))
        .with_desktop(desktop.clone())
        .with_voice_backend(voice)
        .with_capture_backend(CaptureBackend::fake(FakeCaptureControl::new()))
        .with_camera_backend(CameraBackend::new(
            Box::new(MarkerCamera::new(camera.clone())),
            "marker",
        ));
    if let Some(segmenter) = segmenter {
        runtime = runtime.with_segmenter_factory(segmenter);
    }
    let (events, _applied, handle) = runtime.start();
    Rig {
        events,
        handle,
        room: room_control,
        camera,
        desktop,
        _dir: dir,
    }
}

async fn wait_for(handle: &Handle, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
    let mut snapshots = handle.snapshots();
    let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
        .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
    AppSnapshot::clone(&snapshot)
}

/// Polls `condition` (something outside the store) until it holds.
async fn poll(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + STEP;
    while !condition() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for: {what}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn send(rig: &Rig, action: UserAction) {
    rig.events
        .send(CoreEvent::User(action))
        .await
        .expect("the runtime is running");
}

async fn camera(rig: &Rig, action: CameraAction) {
    send(rig, UserAction::Camera(action)).await;
}

/// Chooses `background` and waits until the store has it.
async fn choose(rig: &Rig, background: CameraBackground) {
    send(
        rig,
        UserAction::CameraBackground(BackgroundAction::Select(background.clone())),
    )
    .await;
    wait_for(&rig.handle, "the background is chosen", |app| {
        app.machine.voice.settings.video.background == background
    })
    .await;
}

async fn strength(rig: &Rig, strength: u8) {
    send(
        rig,
        UserAction::SetVoiceSetting(VoiceSettingChange::BackgroundBlurStrength(strength)),
    )
    .await;
    wait_for(&rig.handle, "the strength is set", |app| {
        app.machine.voice.settings.video.background_blur_strength == strength
    })
    .await;
}

fn logged_in(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. }) && app.guilds.by_id.contains_key(&GUILD)
}

async fn logged_in_with_cameras(rig: &Rig) {
    wait_for(&rig.handle, "login, READY and the camera list", |app| {
        logged_in(app) && !app.machine.voice.camera_devices.is_empty()
    })
    .await;
}

async fn join_hangout(rig: &Rig) {
    logged_in_with_cameras(rig).await;
    send(
        rig,
        UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: HANGOUT,
        },
    )
    .await;
    wait_for(&rig.handle, "connected to Hangout", |app| {
        matches!(app.voice.connection, VoiceConnection::Connected { .. })
    })
    .await;
}

/// Opens the preview and waits for its first frame on the bus.
async fn open_preview(rig: &Rig) {
    camera(rig, CameraAction::OpenPreview).await;
    let bus = rig.handle.frame_bus();
    poll("the preview's frames on the bus", || {
        bus.get(&VideoKey::LocalCamera).is_some()
    })
    .await;
}

/// Turns the camera on from the preview and waits until the room gets frames.
async fn turn_on(rig: &Rig) {
    open_preview(rig).await;
    camera(rig, CameraAction::TurnOn).await;
    wait_for(&rig.handle, "the camera is live", |app| {
        matches!(app.voice.camera.own, OwnCamera::Live { .. })
    })
    .await;
    poll("frames reach the room", || {
        !rig.room.camera_frames().is_empty()
    })
    .await;
}

/// The bus's frame of the own camera, when it changes, for `during`.
async fn watch_bus(rig: &Rig, during: Duration) -> Vec<VideoFrame> {
    let bus = rig.handle.frame_bus();
    let mut seen = Vec::new();
    let mut generation = None;
    let deadline = Instant::now() + during;
    while Instant::now() < deadline {
        if let Some((now, frame)) = bus.get(&VideoKey::LocalCamera)
            && generation != Some(now)
        {
            generation = Some(now);
            seen.push(frame);
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    seen
}

/// Waits for a bus frame that `test` accepts and returns it.
async fn bus_frame(rig: &Rig, what: &str, test: impl Fn(&VideoFrame) -> bool) -> VideoFrame {
    let bus = rig.handle.frame_bus();
    let mut found = None;
    poll(what, || {
        found = bus
            .get(&VideoKey::LocalCamera)
            .map(|(_, frame)| frame)
            .filter(|frame| test(frame));
        found.is_some()
    })
    .await;
    found.expect("polled until found")
}

async fn close_camera(rig: &Rig) {
    camera(rig, CameraAction::TurnOff).await;
    camera(rig, CameraAction::ClosePreview).await;
    poll("the camera closed", || rig.camera.open_now() == 0).await;
}

// --- Custom backgrounds ----------------------------------------------------------------------

/// A picture of one colour the user picked, `name` in a folder of the test's (outside the
/// store's).
fn picked_png(rig: &Rig, name: &str, rgb: [u8; 3]) -> FileRef {
    let folder = rig._dir.path().join("picked");
    std::fs::create_dir_all(&folder).expect("picked folder");
    let path = folder.join(name);
    let picture = image::RgbImage::from_pixel(64, 36, image::Rgb(rgb));
    picture
        .save_with_format(&path, image::ImageFormat::Png)
        .expect("write the picture");
    let size = std::fs::metadata(&path).expect("metadata").len();
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    FileRef {
        id: NEXT.fetch_add(1, Ordering::SeqCst) as u64,
        source: FileSource::Path(path),
        name: name.to_owned(),
        size,
        content_type: "image/png".to_owned(),
    }
}

/// A GIF the user picked, `name` in the test's folder: a 1 × 1 canvas whose frames are each of
/// one colour, shown for their delay in centiseconds, looping.
fn picked_gif(rig: &Rig, name: &str, frames: &[(u16, [u8; 3])]) -> FileRef {
    let bytes = gif_bytes(frames);
    let folder = rig._dir.path().join("picked");
    std::fs::create_dir_all(&folder).expect("picked folder");
    let path = folder.join(name);
    std::fs::write(&path, &bytes).expect("write the animation");
    static NEXT: AtomicUsize = AtomicUsize::new(1_000);
    FileRef {
        id: NEXT.fetch_add(1, Ordering::SeqCst) as u64,
        source: FileSource::Path(path),
        name: name.to_owned(),
        size: bytes.len() as u64,
        content_type: "image/gif".to_owned(),
    }
}

/// A looping GIF of a 1 × 1 canvas whose frames are each of one colour, shown for their delay
/// in centiseconds.
fn gif_bytes(frames: &[(u16, [u8; 3])]) -> Vec<u8> {
    let mut bytes = b"GIF89a\x01\x00\x01\x00\x00\x00\x00".to_vec();
    for &(delay, [r, g, b]) in frames {
        bytes.extend_from_slice(&[0x21, 0xF9, 4, 0x00]);
        bytes.extend_from_slice(&delay.to_le_bytes());
        bytes.extend_from_slice(&[0, 0]);
        bytes.extend_from_slice(&[0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0x80, r, g, b, 0, 0, 0]);
        bytes.extend_from_slice(&[0x02, 0x02, 0x44, 0x01, 0x00]);
    }
    bytes.push(0x3B);
    bytes
}

#[allow(dead_code)]
#[path = "../../../crates/flaxative-media-playback/tests/support/clips.rs"]
mod clips;

/// Red and blue in BT.601 limited range (Y, Cb, Cr).
const RED_YUV: [u8; 3] = [81, 90, 240];
const BLUE_YUV: [u8; 3] = [41, 240, 110];

/// An MP4 the user picked, `name` in the test's folder: 64 × 36 at 30 frames a second, each
/// `(frames, colour)` of `segments` after the other, without sound.
fn picked_mp4(rig: &Rig, name: &str, segments: &[(u32, [u8; 3])]) -> FileRef {
    let bytes = clips::make_flat_segments(64, 36, 30, segments);
    let folder = rig._dir.path().join("picked");
    std::fs::create_dir_all(&folder).expect("picked folder");
    let path = folder.join(name);
    std::fs::write(&path, &bytes).expect("write the video");
    static NEXT: AtomicUsize = AtomicUsize::new(2_000);
    FileRef {
        id: NEXT.fetch_add(1, Ordering::SeqCst) as u64,
        source: FileSource::Path(path),
        name: name.to_owned(),
        size: bytes.len() as u64,
        content_type: "video/mp4".to_owned(),
    }
}

/// Adds `file` through the gallery ("Upload") and waits until it is stored and chosen.
async fn add_background(rig: &Rig, file: FileRef) -> BackgroundId {
    let before = rig
        .handle
        .snapshots()
        .borrow()
        .machine
        .voice
        .backgrounds
        .entries
        .len();
    send(
        rig,
        UserAction::CameraBackground(BackgroundAction::Add(file)),
    )
    .await;
    let snapshot = wait_for(&rig.handle, "the background is stored and chosen", |app| {
        app.machine.voice.backgrounds.entries.len() > before
            && matches!(
                app.machine.voice.settings.video.background,
                CameraBackground::Image(_)
            )
    })
    .await;
    match &snapshot.machine.voice.settings.video.background {
        CameraBackground::Image(id) => id.clone(),
        other => panic!("not a custom background: {other:?}"),
    }
}

/// The stored file of a PNG background.
fn stored_png(rig: &Rig, id: &BackgroundId) -> PathBuf {
    paths_in(rig._dir.path())
        .camera_backgrounds_dir()
        .join(format!("{}.png", id.0))
}

fn thumbnail_key(id: &BackgroundId) -> VideoKey {
    VideoKey::CameraBackground { id: id.0.clone() }
}

/// The luma of pure red in BT.601 limited range.
const RED_LUMA: std::ops::RangeInclusive<u8> = 76..=88;

/// The luma of pure blue in BT.601 limited range.
const BLUE_LUMA: std::ops::RangeInclusive<u8> = 35..=47;

// --- The tests -----------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn none_takes_todays_path() {
    let _serial = serial().await;
    let (segmenter, counts) = factory(Script::default());
    let rig = start(Some(segmenter));
    join_hangout(&rig).await;
    turn_on(&rig).await;
    let seen = watch_bus(&rig, Duration::from_millis(500)).await;
    assert!(seen.len() > 3, "frames reached the bus");
    for frame in &seen {
        assert!(
            rig.camera.is_raw(frame),
            "the bus has the camera's own planes"
        );
        assert!(intact(frame, CORNER));
    }
    for frame in rig.room.camera_frames() {
        assert!(
            rig.camera.is_raw(&frame),
            "the room has the camera's own planes"
        );
    }
    assert_eq!(
        counts.made.load(Ordering::SeqCst),
        0,
        "no segmenter is made (no stage thread runs) while the effect is off"
    );
    close_camera(&rig).await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn bus_and_room_get_the_same_frame() {
    let _serial = serial().await;
    let (segmenter, _) = factory(Script::default());
    let rig = start(Some(segmenter));
    join_hangout(&rig).await;
    choose(&rig, CameraBackground::Blur).await;
    turn_on(&rig).await;
    let seen = watch_bus(&rig, Duration::from_millis(1500)).await;
    let room = rig.room.camera_frames();
    assert!(!room.is_empty() && !seen.is_empty());
    let shared = room
        .iter()
        .filter(|sent| {
            seen.iter().any(|shown| {
                luma(shown)
                    .zip(luma(sent))
                    .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
            })
        })
        .count();
    assert!(
        shared > 0,
        "the room is sent the very frames the bus shows ({} sent, {} shown)",
        room.len(),
        seen.len()
    );
    for frame in room.iter().chain(&seen) {
        assert!(!rig.camera.is_raw(frame), "no camera frame passes as it is");
    }
    close_camera(&rig).await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn blur_reaches_the_bus_and_the_room() {
    let _serial = serial().await;
    let (segmenter, counts) = factory(Script::default());
    let rig = start(Some(segmenter));
    join_hangout(&rig).await;
    choose(&rig, CameraBackground::Blur).await;
    turn_on(&rig).await;
    let composited = bus_frame(&rig, "the person over a blurred background", |frame| {
        intact(frame, CENTRE) && !intact(frame, CORNER)
    })
    .await;
    assert!(!rig.camera.is_raw(&composited));
    poll("a composited frame in the room", || {
        rig.room
            .camera_frames()
            .iter()
            .any(|frame| intact(frame, CENTRE) && !intact(frame, CORNER))
    })
    .await;
    for frame in rig.room.camera_frames() {
        assert!(
            !intact(&frame, CORNER),
            "the room never sees the background"
        );
    }
    assert_eq!(counts.made.load(Ordering::SeqCst), 1, "one segmenter");
    assert!(counts.segmented.load(Ordering::SeqCst) > 0);
    wait_for(&rig.handle, "the effect is ready", |app| {
        app.machine.voice.backgrounds.fx == FxState::Ready
    })
    .await;
    close_camera(&rig).await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn configure_then_start_never_lets_a_raw_frame_out() {
    let _serial = serial().await;
    let (segmenter, _) = factory(Script {
        load: Duration::from_millis(300),
        ..Script::default()
    });
    let rig = start(Some(segmenter));
    join_hangout(&rig).await;
    // Chosen while the camera is closed: the store configures the effect before it starts
    // the camera, and the session takes 300 ms to load.
    choose(&rig, CameraBackground::Blur).await;
    camera(&rig, CameraAction::OpenPreview).await;
    let mut seen = watch_bus(&rig, Duration::from_millis(800)).await;
    camera(&rig, CameraAction::TurnOn).await;
    seen.extend(watch_bus(&rig, Duration::from_millis(1200)).await);
    poll("frames reach the room", || {
        !rig.room.camera_frames().is_empty()
    })
    .await;
    // The camera turns off and on again with the effect kept.
    camera(&rig, CameraAction::TurnOff).await;
    camera(&rig, CameraAction::ClosePreview).await;
    poll("the camera closed", || rig.camera.open_now() == 0).await;
    camera(&rig, CameraAction::Toggle).await;
    seen.extend(watch_bus(&rig, Duration::from_millis(800)).await);
    assert!(seen.len() > 5, "frames reached the bus ({})", seen.len());
    let room = rig.room.camera_frames();
    assert!(!room.is_empty());
    for frame in seen.iter().chain(&room) {
        assert!(
            !intact(frame, CORNER),
            "a frame with the background as the camera saw it left the effect"
        );
        assert!(!rig.camera.is_raw(frame));
    }
    close_camera(&rig).await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_while_live_takes_effect_by_the_next_frame() {
    let _serial = serial().await;
    let (segmenter, _) = factory(Script::default());
    let rig = start(Some(segmenter));
    join_hangout(&rig).await;
    strength(&rig, 0).await;
    choose(&rig, CameraBackground::Blur).await;
    turn_on(&rig).await;

    // The frame after the one in flight when the change was applied.
    let next = |rig: &Rig| rig.camera.last_emitted().unwrap_or_default() + 2 * 33_333;

    let weak = bus_frame(&rig, "a frame at strength 0", |frame| {
        intact(frame, CENTRE) && !intact(frame, CORNER)
    })
    .await;
    let weak_width = step_width(&weak);

    strength(&rig, 100).await;
    let after = next(&rig);
    let strong = bus_frame(&rig, "a frame at strength 100", |frame| {
        frame.timestamp_us >= after
    })
    .await;
    assert!(
        step_width(&strong) > weak_width + 10,
        "a stronger blur widens the step ({weak_width} → {})",
        step_width(&strong)
    );

    choose(&rig, CameraBackground::None).await;
    let after = next(&rig);
    let raw = bus_frame(&rig, "a frame without the effect", |frame| {
        frame.timestamp_us >= after
    })
    .await;
    assert!(
        rig.camera.is_raw(&raw),
        "\"No background\" is the camera's own frame"
    );

    choose(&rig, CameraBackground::Blur).await;
    let after = next(&rig);
    let seen = watch_bus(&rig, Duration::from_millis(600)).await;
    let later: Vec<_> = seen
        .iter()
        .filter(|frame| frame.timestamp_us >= after)
        .collect();
    assert!(!later.is_empty());
    for frame in later {
        assert!(!rig.camera.is_raw(frame) && !intact(frame, CORNER));
    }
    close_camera(&rig).await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_capture_thread_never_blocks() {
    let _serial = serial().await;
    let (segmenter, counts) = factory(Script {
        delay: Duration::from_millis(200),
        ..Script::default()
    });
    let rig = start(Some(segmenter));
    logged_in_with_cameras(&rig).await;
    choose(&rig, CameraBackground::Blur).await;
    open_preview(&rig).await;
    let from = rig.camera.sink_times().len();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let times = rig.camera.sink_times()[from..].to_vec();
    assert!(times.len() > 20, "frames came ({})", times.len());
    assert!(
        counts.segmented.load(Ordering::SeqCst) > 2,
        "the slow segmenter ran"
    );
    // The capture thread hands a frame over and returns: it never waits for an inference
    // of 200 ms. On a loaded machine a thread may be descheduled for a moment, so the bound
    // is 2 ms for nearly every frame and far below one inference for all.
    let fast = times
        .iter()
        .filter(|took| **took < Duration::from_millis(2))
        .count();
    assert!(
        fast * 10 >= times.len() * 9,
        "{fast} of {} hand-overs under 2 ms: {times:?}",
        times.len()
    );
    let slowest = times.iter().max().copied().unwrap_or_default();
    assert!(
        slowest < Duration::from_millis(50),
        "the slowest took {slowest:?}"
    );
    close_camera(&rig).await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_segmenter_drops_frames_latest_wins() {
    let _serial = serial().await;
    let (segmenter, _) = factory(Script {
        delay: Duration::from_millis(200),
        ..Script::default()
    });
    let rig = start(Some(segmenter));
    join_hangout(&rig).await;
    choose(&rig, CameraBackground::Blur).await;
    turn_on(&rig).await;
    let from = rig.room.camera_frames().len();
    let seen = watch_bus(&rig, Duration::from_millis(1500)).await;
    let inputs = rig.camera.emitted_count();
    // The camera pauses: the last frame it sent is the last one shown.
    rig.camera.pause(true);
    let last = rig.camera.last_emitted().expect("frames were sent");
    let shown = bus_frame(&rig, "the last frame", |frame| frame.timestamp_us == last).await;
    assert!(!rig.camera.is_raw(&shown));
    assert!(
        seen.len() * 2 < inputs,
        "frames were dropped ({} shown of {inputs})",
        seen.len()
    );
    for pair in seen.windows(2) {
        assert!(pair[0].timestamp_us < pair[1].timestamp_us, "in order");
    }
    let sent = rig.room.camera_frames();
    for pair in sent[from..].windows(2) {
        assert!(pair[0].timestamp_us < pair[1].timestamp_us, "in order");
    }
    rig.camera.pause(false);
    close_camera(&rig).await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_factory_ends_in_the_full_blur_and_one_unavailable_event() {
    let _serial = serial().await;
    let from = log_len();
    let (segmenter, counts) = factory(Script {
        load_fails: true,
        ..Script::default()
    });
    let rig = start(Some(segmenter));
    join_hangout(&rig).await;
    choose(&rig, CameraBackground::Blur).await;
    turn_on(&rig).await;
    let snapshot = wait_for(&rig.handle, "the effect is unavailable", |app| {
        app.machine.voice.backgrounds.fx == FxState::Unavailable
    })
    .await;
    assert_eq!(snapshot.machine.voice.backgrounds.fx, FxState::Unavailable);
    let seen = watch_bus(&rig, Duration::from_millis(800)).await;
    assert!(!seen.is_empty());
    for frame in seen.iter().chain(&rig.room.camera_frames()) {
        assert!(!rig.camera.is_raw(frame));
        assert!(
            !intact(frame, CORNER) && !intact(frame, CENTRE),
            "the whole frame is blurred"
        );
    }
    assert_eq!(
        counts.made.load(Ordering::SeqCst),
        1,
        "loaded once, no retry by timer"
    );
    let log = log_since(from);
    assert_eq!(
        log.matches("camera effects: unavailable").count(),
        1,
        "one Unavailable report:\n{log}"
    );

    // Choosing "No background" is the way back to the camera as it is.
    choose(&rig, CameraBackground::None).await;
    let raw = bus_frame(&rig, "the camera's own frames", |frame| {
        rig.camera.is_raw(frame)
    })
    .await;
    assert!(intact(&raw, CORNER));
    wait_for(&rig.handle, "the effect is off", |app| {
        app.machine.voice.backgrounds.fx == FxState::Off
    })
    .await;
    close_camera(&rig).await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_panicking_segmenter_ends_in_the_full_blur() {
    let _serial = serial().await;
    let (segmenter, counts) = factory(Script {
        panics: true,
        ..Script::default()
    });
    let rig = start(Some(segmenter));
    join_hangout(&rig).await;
    choose(&rig, CameraBackground::Blur).await;
    turn_on(&rig).await;
    wait_for(&rig.handle, "the effect is unavailable", |app| {
        app.machine.voice.backgrounds.fx == FxState::Unavailable
    })
    .await;
    assert!(
        counts.segmented.load(Ordering::SeqCst) >= 1,
        "the segmenter ran and panicked"
    );
    // The stage's thread lives on: frames keep coming, fully blurred.
    let seen = watch_bus(&rig, Duration::from_millis(800)).await;
    assert!(
        seen.len() > 3,
        "frames keep coming after the panic ({})",
        seen.len()
    );
    for frame in seen.iter().chain(&rig.room.camera_frames()) {
        assert!(!rig.camera.is_raw(frame));
        assert!(!intact(frame, CORNER) && !intact(frame, CENTRE));
    }
    close_camera(&rig).await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_removes_the_bus_key_and_no_frame_follows() {
    let _serial = serial().await;
    let (segmenter, _) = factory(Script {
        delay: Duration::from_millis(200),
        ..Script::default()
    });
    let rig = start(Some(segmenter));
    logged_in_with_cameras(&rig).await;
    choose(&rig, CameraBackground::Blur).await;
    open_preview(&rig).await;
    // An inference of 200 ms runs and a frame waits in the mailbox.
    tokio::time::sleep(Duration::from_millis(300)).await;
    camera(&rig, CameraAction::ClosePreview).await;
    poll("the camera closed", || rig.camera.open_now() == 0).await;
    let bus = rig.handle.frame_bus();
    poll("the key left the bus", || {
        bus.get(&VideoKey::LocalCamera).is_none()
    })
    .await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(
        bus.get(&VideoKey::LocalCamera).is_none(),
        "no frame of the closed camera follows"
    );
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn logs_hold_no_pixels_paths_or_ids() {
    let _serial = serial().await;
    let from = log_len();
    let (segmenter, _) = factory(Script::default());
    let rig = start(Some(segmenter));
    join_hangout(&rig).await;
    choose(&rig, CameraBackground::Blur).await;
    strength(&rig, 80).await;
    turn_on(&rig).await;
    let frame = bus_frame(&rig, "a composited frame", |frame| {
        intact(frame, CENTRE) && !intact(frame, CORNER)
    })
    .await;
    // A custom background whose file is then gone: its id must not be logged in clear, and
    // the effect fails closed.
    let added = add_background(&rig, picked_png(&rig, "gone.png", [255, 0, 0])).await;
    choose(&rig, CameraBackground::Blur).await;
    std::fs::remove_file(stored_png(&rig, &added)).expect("remove the stored file");
    choose(&rig, CameraBackground::Image(added.clone())).await;
    wait_for(&rig.handle, "the effect is unavailable", |app| {
        app.machine.voice.backgrounds.fx == FxState::Unavailable
    })
    .await;
    let id = added.0.as_str();
    let home = rig._dir.path().display().to_string();
    close_camera(&rig).await;
    rig.handle.shutdown().await;

    let log = log_since(from);
    assert!(
        log.contains("camera effects:"),
        "the test saw the stage's log"
    );
    assert!(!log.contains(id), "no background id in clear");
    assert!(!log.contains("test:marker"), "no device id in clear");
    assert!(!log.contains(&home), "no path");
    // No run of pixels: the composited frame's luma, as bytes and as `Debug` prints them.
    let FrameData::I420 { y, .. } = &frame.data else {
        panic!("an I420 frame");
    };
    let row = &y[(STEP_ROW * WIDTH as usize)..(STEP_ROW * WIDTH as usize + 24)];
    let printed = format!("{row:?}");
    let printed = printed.trim_start_matches('[').trim_end_matches(']');
    assert!(!log.contains(printed), "no printed pixels");
    assert!(
        !log.as_bytes()
            .windows(row.len())
            .any(|window| window == row),
        "no pixel bytes"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_real_segmenter_runs_end_to_end() {
    if std::env::var_os(flaxative_onnx::DYLIB_ENV).is_none() {
        println!(
            "skipped: {} is not set (cargo xtask ci sets it)",
            flaxative_onnx::DYLIB_ENV
        );
        return;
    }
    let _serial = serial().await;
    let rig = start(None);
    logged_in_with_cameras(&rig).await;
    choose(&rig, CameraBackground::Blur).await;
    open_preview(&rig).await;
    wait_for(&rig.handle, "the effect is ready", |app| {
        app.machine.voice.backgrounds.fx == FxState::Ready
    })
    .await;
    let frame = bus_frame(&rig, "a processed frame", |frame| !rig.camera.is_raw(frame)).await;
    assert_eq!((frame.width, frame.height), (WIDTH, HEIGHT));
    assert!(
        !intact(&frame, CORNER),
        "the corner is never the camera's own"
    );
    close_camera(&rig).await;
    rig.handle.shutdown().await;
}

#[test]
fn debug_info_says_whether_onnx_runtime_is_found() {
    use flaxative::CaptureInfo;
    use flaxative::debug_info::MediaInfo;
    let media = |found| {
        MediaInfo::new(
            CaptureInfo {
                screen: "fake (test pattern)".to_owned(),
                audio: "fake (440 Hz tone)".to_owned(),
                in_app_picker: true,
                window_audio: true,
                device: "V4L2".to_owned(),
            },
            Vec::new(),
            Vec::new(),
        )
        .with_onnx_runtime(found)
        .render()
    };
    assert!(
        media(true)
            .lines()
            .any(|l| l == "camera effects: ONNX Runtime found")
    );
    assert!(
        media(false)
            .lines()
            .any(|l| l == "camera effects: ONNX Runtime missing")
    );
}

// --- Custom backgrounds (camera backgrounds plan Task 9) ------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn thumbnails_appear_on_and_leave_the_bus() {
    let _serial = serial().await;
    // A background stored by an earlier run: listed at login, its thumbnail published.
    let dir = tempfile::tempdir().expect("temp dir");
    let earlier = {
        let picked = dir.path().join("earlier.png");
        image::RgbImage::from_pixel(80, 80, image::Rgb([0, 0, 255]))
            .save_with_format(&picked, image::ImageFormat::Png)
            .expect("write");
        let mut store = flaxative::camera_backgrounds_rt::BackgroundStore::open(
            paths_in(dir.path()).camera_backgrounds_dir(),
        );
        store
            .import(&FileSource::Path(picked), 1_765_000_000_000)
            .expect("stored")
    };
    let (segmenter, _) = factory(Script::default());
    let rig = start_in(dir, Some(segmenter));
    let bus = rig.handle.frame_bus();
    wait_for(&rig.handle, "the stored background is listed", |app| {
        app.machine.voice.backgrounds.entries.len() == 1
    })
    .await;
    poll("the stored background's thumbnail", || {
        bus.get(&thumbnail_key(&earlier.id)).is_some()
    })
    .await;
    let (_, thumbnail) = bus.get(&thumbnail_key(&earlier.id)).expect("published");
    assert_eq!((thumbnail.width, thumbnail.height), (320, 180));

    // Removed from the gallery: its thumbnail leaves the bus.
    send(
        &rig,
        UserAction::CameraBackground(BackgroundAction::Remove(earlier.id.clone())),
    )
    .await;
    wait_for(&rig.handle, "the background is removed", |app| {
        app.machine.voice.backgrounds.entries.is_empty()
    })
    .await;
    poll("the thumbnail left the bus", || {
        bus.get(&thumbnail_key(&earlier.id)).is_none()
    })
    .await;

    // Added: its thumbnail appears.
    let added = add_background(&rig, picked_png(&rig, "new.png", [255, 0, 0])).await;
    poll("the new thumbnail", || {
        bus.get(&thumbnail_key(&added)).is_some()
    })
    .await;
    // Opening the gallery lists again; the thumbnail stays.
    send(
        &rig,
        UserAction::CameraBackground(BackgroundAction::OpenGallery),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(bus.get(&thumbnail_key(&added)).is_some());
    rig.handle.shutdown().await;
}

/// The GIF picker's pick (plan Task 14): the shell downloads the GIF and keeps it in memory
/// with `LocalFiles::keep_downloaded` (a `FileSource::Clipboard` handle), and the gallery adds
/// it as an upload. The store reads it from the same kept files and stores it as an animation,
/// its thumbnail on the bus. A handle that is no longer kept is the upload's error.
#[tokio::test(flavor = "multi_thread")]
async fn a_gif_from_the_picker_is_stored_as_an_animation() {
    let _serial = serial().await;
    let (segmenter, _) = factory(Script::default());
    let rig = start(Some(segmenter));
    logged_in_with_cameras(&rig).await;
    // A handle nothing keeps, while the gallery is empty (so no replace is asked): "Failed
    // to upload background image. Try again.".
    let missing = FileRef {
        id: 9_999,
        source: FileSource::Clipboard(u64::MAX),
        name: "gone.gif".to_owned(),
        size: 10,
        content_type: "image/gif".to_owned(),
    };
    send(
        &rig,
        UserAction::CameraBackground(BackgroundAction::Add(missing)),
    )
    .await;
    wait_for(&rig.handle, "the upload's error", |app| {
        app.machine.voice.backgrounds.notice
            == Some(GalleryNotice::Error(
                ImportFailure::Failed.message().to_owned(),
            ))
    })
    .await;
    assert!(
        rig.handle
            .snapshots()
            .borrow()
            .machine
            .voice
            .backgrounds
            .entries
            .is_empty()
    );

    let kept = LocalFiles::keep_downloaded(
        &rig.desktop,
        gif_bytes(&[(30, [255, 0, 0]), (30, [0, 0, 255])]),
        "picked.gif".to_owned(),
        "image/gif".to_owned(),
    )
    .expect("the desktop keeps a download");
    assert!(matches!(kept.source, FileSource::Clipboard(_)));
    let id = add_background(&rig, kept).await;
    let snapshot = rig.handle.snapshots().borrow().clone();
    let entry = snapshot
        .machine
        .voice
        .backgrounds
        .entries
        .iter()
        .find(|entry| entry.id == id)
        .expect("listed")
        .clone();
    assert_eq!(entry.kind, MediaKind::Animated);
    let bus = rig.handle.frame_bus();
    poll("the GIF's thumbnail", || {
        bus.get(&thumbnail_key(&id)).is_some()
    })
    .await;
    let (_, thumbnail) = bus.get(&thumbnail_key(&id)).expect("published");
    assert_eq!((thumbnail.width, thumbnail.height), (320, 180));
    assert!(
        paths_in(rig._dir.path())
            .camera_backgrounds_dir()
            .join(format!("{}.gif", id.0))
            .is_file()
    );

    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_custom_background_reaches_the_room() {
    let _serial = serial().await;
    let (segmenter, _) = factory(Script::default());
    let rig = start(Some(segmenter));
    join_hangout(&rig).await;
    add_background(&rig, picked_png(&rig, "red.png", [255, 0, 0])).await;
    turn_on(&rig).await;
    let red_behind = |frame: &VideoFrame| {
        intact(frame, CENTRE)
            && RED_LUMA.contains(&pixel(frame, 4, 4))
            && RED_LUMA.contains(&pixel(frame, WIDTH as usize - 5, 4))
    };
    let shown = bus_frame(&rig, "the person in front of the red picture", red_behind).await;
    assert!(!rig.camera.is_raw(&shown));
    poll(
        "the room gets the person in front of the red picture",
        || rig.room.camera_frames().iter().any(red_behind),
    )
    .await;
    for frame in rig.room.camera_frames() {
        assert!(
            !intact(&frame, CORNER),
            "the room never sees the background"
        );
    }
    wait_for(&rig.handle, "the effect is ready", |app| {
        app.machine.voice.backgrounds.fx == FxState::Ready
    })
    .await;
    close_camera(&rig).await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_animated_background_changes_between_frames() {
    let _serial = serial().await;
    let (segmenter, _) = factory(Script::default());
    let rig = start(Some(segmenter));
    join_hangout(&rig).await;
    // Red for 300 ms, blue for 300 ms, looping.
    let gif = picked_gif(
        &rig,
        "red-blue.gif",
        &[(30, [255, 0, 0]), (30, [0, 0, 255])],
    );
    let id = add_background(&rig, gif).await;
    let kind = rig
        .handle
        .snapshots()
        .borrow()
        .machine
        .voice
        .backgrounds
        .entries
        .iter()
        .find(|entry| entry.id == id)
        .map(|entry| entry.kind);
    assert_eq!(kind, Some(MediaKind::Animated));
    turn_on(&rig).await;
    let behind = |luma: &std::ops::RangeInclusive<u8>, frame: &VideoFrame| {
        intact(frame, CENTRE)
            && luma.contains(&pixel(frame, 4, 4))
            && luma.contains(&pixel(frame, WIDTH as usize - 5, 4))
    };
    // Each colour comes back: red, then blue, then red again (the loop).
    for (luma, what) in [
        (&RED_LUMA, "the person in front of red"),
        (&BLUE_LUMA, "the person in front of blue"),
        (&RED_LUMA, "the person in front of red again"),
    ] {
        let shown = bus_frame(&rig, what, |frame| behind(luma, frame)).await;
        assert!(!rig.camera.is_raw(&shown));
    }
    poll("the room gets both colours", || {
        let frames = rig.room.camera_frames();
        frames.iter().any(|frame| behind(&RED_LUMA, frame))
            && frames.iter().any(|frame| behind(&BLUE_LUMA, frame))
    })
    .await;
    for frame in rig.room.camera_frames() {
        assert!(
            !intact(&frame, CORNER),
            "the room never sees the background"
        );
    }
    wait_for(&rig.handle, "the effect is ready", |app| {
        app.machine.voice.backgrounds.fx == FxState::Ready
    })
    .await;
    close_camera(&rig).await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_selected_background_whose_file_is_gone_is_unavailable_not_raw() {
    let _serial = serial().await;
    let (segmenter, _) = factory(Script::default());
    let rig = start(Some(segmenter));
    logged_in_with_cameras(&rig).await;
    let id = add_background(&rig, picked_png(&rig, "soon-gone.png", [255, 0, 0])).await;
    // Gone behind the store's back (the gallery still lists it).
    std::fs::remove_file(stored_png(&rig, &id)).expect("remove the stored file");
    camera(&rig, CameraAction::OpenPreview).await;
    wait_for(&rig.handle, "the effect is unavailable", |app| {
        app.machine.voice.backgrounds.fx == FxState::Unavailable
    })
    .await;
    let seen = watch_bus(&rig, Duration::from_millis(600)).await;
    assert!(!seen.is_empty(), "frames are shown");
    for frame in &seen {
        assert!(!rig.camera.is_raw(frame));
        assert!(
            !intact(frame, CORNER) && !intact(frame, CENTRE),
            "the whole frame is blurred"
        );
        assert!(
            !RED_LUMA.contains(&pixel(frame, 4, 4)),
            "no picture behind the person"
        );
    }
    close_camera(&rig).await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn logs_and_debug_hold_no_path_name_or_id() {
    let _serial = serial().await;
    let from = log_len();
    let (segmenter, _) = factory(Script::default());
    let rig = start(Some(segmenter));
    logged_in_with_cameras(&rig).await;
    let name = "holiday-with-my-family.png";
    let file = picked_png(&rig, name, [255, 0, 0]);
    let printed_file = format!("{file:?}");
    let id = add_background(&rig, file).await;
    open_preview(&rig).await;
    wait_for(&rig.handle, "the effect is ready", |app| {
        app.machine.voice.backgrounds.fx == FxState::Ready
    })
    .await;
    // A replace (the limit of one), and a removal.
    send(
        &rig,
        UserAction::CameraBackground(BackgroundAction::Add(picked_png(
            &rig,
            "another-private-name.png",
            [0, 255, 0],
        ))),
    )
    .await;
    send(
        &rig,
        UserAction::CameraBackground(BackgroundAction::ConfirmReplace),
    )
    .await;
    wait_for(&rig.handle, "the old one is replaced", |app| {
        !app.machine
            .voice
            .backgrounds
            .entries
            .iter()
            .any(|entry| entry.id == id)
    })
    .await;
    let snapshot = wait_for(&rig.handle, "one background", |app| {
        app.machine.voice.backgrounds.entries.len() == 1
    })
    .await;
    let new_id = snapshot.machine.voice.backgrounds.entries[0].id.clone();
    send(
        &rig,
        UserAction::CameraBackground(BackgroundAction::Remove(new_id.clone())),
    )
    .await;
    let snapshot = wait_for(&rig.handle, "the gallery is empty", |app| {
        app.machine.voice.backgrounds.entries.is_empty()
    })
    .await;
    let printed_state = format!("{:?}", snapshot.machine.voice.backgrounds);
    let home = rig._dir.path().display().to_string();
    close_camera(&rig).await;
    rig.handle.shutdown().await;

    let log = log_since(from);
    assert!(
        log.contains("camera backgrounds: added") && log.contains("camera backgrounds: removed"),
        "the test saw the store's log"
    );
    for printed in [&log, &printed_file, &printed_state] {
        for secret in [
            id.0.as_str(),
            new_id.0.as_str(),
            "holiday",
            "another-private",
            &home,
        ] {
            assert!(!printed.contains(secret), "{secret:?} is printed");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_video_plays_and_loops_behind_the_person() {
    let _serial = serial().await;
    let from = log_len();
    let (segmenter, _) = factory(Script::default());
    let rig = start(Some(segmenter));
    join_hangout(&rig).await;
    // Red for 300 ms, blue for 300 ms, looping.
    let mp4 = picked_mp4(&rig, "red-blue.mp4", &[(9, RED_YUV), (9, BLUE_YUV)]);
    let id = add_background(&rig, mp4).await;
    let kind = rig
        .handle
        .snapshots()
        .borrow()
        .machine
        .voice
        .backgrounds
        .entries
        .iter()
        .find(|entry| entry.id == id)
        .map(|entry| entry.kind);
    assert_eq!(kind, Some(MediaKind::Video));
    assert!(
        rig.handle.frame_bus().get(&thumbnail_key(&id)).is_some(),
        "its first frame is the thumbnail"
    );
    turn_on(&rig).await;
    let behind = |luma: &std::ops::RangeInclusive<u8>, frame: &VideoFrame| {
        intact(frame, CENTRE)
            && luma.contains(&pixel(frame, 4, 4))
            && luma.contains(&pixel(frame, WIDTH as usize - 5, 4))
    };
    // Each colour comes back: red, then blue, then red again (the loop).
    for (luma, what) in [
        (&RED_LUMA, "the person in front of red"),
        (&BLUE_LUMA, "the person in front of blue"),
        (&RED_LUMA, "the person in front of red again"),
    ] {
        let shown = bus_frame(&rig, what, |frame| behind(luma, frame)).await;
        assert!(!rig.camera.is_raw(&shown));
    }
    poll("the room gets both colours", || {
        let frames = rig.room.camera_frames();
        frames.iter().any(|frame| behind(&RED_LUMA, frame))
            && frames.iter().any(|frame| behind(&BLUE_LUMA, frame))
    })
    .await;
    for frame in rig.room.camera_frames() {
        assert!(
            !intact(&frame, CORNER),
            "the room never sees the background"
        );
    }
    // The first picture was waited for: the effect never said it was unavailable.
    wait_for(&rig.handle, "the effect is ready", |app| {
        app.machine.voice.backgrounds.fx == FxState::Ready
    })
    .await;
    let log = log_since(from);
    assert!(
        log.contains("camera effects: ready"),
        "the test saw the log"
    );
    assert!(
        !log.contains("camera effects: unavailable"),
        "never unavailable while the video opened"
    );
    close_camera(&rig).await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_player_closes_with_the_camera_and_with_the_choice() {
    let _serial = serial().await;
    let (segmenter, _) = factory(Script::default());
    let rig = start(Some(segmenter));
    logged_in_with_cameras(&rig).await;
    poll("no video background plays", || video_players_open() == 0).await;
    let id = add_background(&rig, picked_mp4(&rig, "red.mp4", &[(15, RED_YUV)])).await;
    assert_eq!(
        video_players_open(),
        0,
        "chosen with the camera closed, nothing plays"
    );
    let playing = || video_players_open() == 1;
    let closed = || video_players_open() == 0;

    // With the capture.
    open_preview(&rig).await;
    poll("the player opens with the capture", playing).await;
    close_camera(&rig).await;
    poll("the player closes with the camera", closed).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(closed(), "and stays closed");

    // With the choice: another effect, then "No background".
    open_preview(&rig).await;
    poll("the player opens again", playing).await;
    choose(&rig, CameraBackground::Blur).await;
    poll("the player closes when Blur is chosen", closed).await;
    choose(&rig, CameraBackground::Image(id.clone())).await;
    poll("the player opens when the video is chosen again", playing).await;
    choose(&rig, CameraBackground::None).await;
    poll("the player closes with No background", closed).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(closed(), "and stays closed while the camera runs raw");
    choose(&rig, CameraBackground::Image(id)).await;
    poll("and opens once more", playing).await;
    close_camera(&rig).await;
    poll("the player closes with the camera", closed).await;
    rig.handle.shutdown().await;
}
