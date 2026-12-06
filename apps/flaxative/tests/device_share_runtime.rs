//! The device share's runtime (Capture card plan, Task 5; spec §3, §4.2, §5, §6, §8) against
//! an in-process `DevServer` playing `fixtures/scenarios/camera.toml`, with the fake camera
//! (`flaxative_capture::camera::fake`, capture-card modes) as both the camera and the share's
//! capture devices on one control, the scripted `FakeRoom` and the virtual `NullHost` (a
//! stereo input standing for the card's sound). No camera, no capture card, no sound card,
//! no display: nothing here can open a real device.
//!
//! What is checked: the mode chosen for the stream quality (`running_mode`); frames reach
//! the bus and the room only while live, the preview's only its own key; the device is
//! closed (`open_now() == 0`) and the line input closed after every ending; the card's sound
//! reaches the share's audio track in stereo and never the microphone's; the sound's loss
//! keeps the picture; the device's loss ends the share; the same device is never opened
//! twice; pairing opens nothing; no frame or sample bytes in the log or the recording; the
//! shutdown releases both.
//!
//! The "higher quality" entitlement (1440p60 by default for a device share) comes from a
//! copy of the fixtures whose discovery document grants `feature_higher_video_quality`
//! ([`entitled_fixtures`]); without it a share is held to 720p30.

#![cfg(feature = "devserver")]

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use flaxative::VoiceBackend;
use flaxative::debug_info::MediaInfo;
use flaxative::{AppSnapshot, CameraBackend, CaptureBackend, CaptureInfo, Config, Handle, Runtime};
use flaxative_audio::{Direction, NullControl, NullHost};
use flaxative_capture::camera::fake::{
    FakeCamera, FakeCameraControl, capture_card_1080p30_modes, capture_card_modes,
};
use flaxative_capture::camera::format::{FrameInterval, Mode, PixelLayout};
use flaxative_capture::camera::{CameraCapturer, CameraChoice, CameraDevice, CameraTarget};
use flaxative_capture::fake::FakeCaptureControl;
use flaxative_core::voice::camera::{CameraAction, OwnCamera};
use flaxative_core::voice::stream::{DeviceMode, GoLive, LineInput};
use flaxative_core::voice::{DeviceId, SourceChoice, VoiceConnection};
use flaxative_core::{App, Auth, CoreEvent, UserAction};
use flaxative_platform::Paths;
use flaxative_ui::screens::main::screenshare::offers_device_row;
use flaxative_video::{FrameData, VideoFrame, VideoKey};
use flaxative_voice::{FakeRoom, FakeRoomControl};
use fluxer_proto::Snowflake;
use tokio::sync::mpsc;

/// The "Forked" guild of `fixtures/gateway/camera_ready.json`.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Its voice channel "Hangout", where @everyone may stream.
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
const STEP: Duration = Duration::from_secs(30);

/// The capture card's video device, as udev names a USB card's node (`…/by-id/…`).
const CARD: &str = "/dev/v4l/by-id/usb-Fake_Capture_Card_0001-video-index0";
const CARD_NAME: &str = "Capture Card";
/// Its sound, as PipeWire names the same USB device's input: the udev rule pairs them on
/// Linux, the name rule on Windows.
const CARD_INPUT: &str = "pipewire:alsa_input.usb-Fake_Capture_Card_0001-02.analog-stereo";
const CARD_INPUT_NAME: &str = "Digital Audio Interface (Capture Card)";
/// The webcam of the fake control.
const WEBCAM: &str = "fake:integrated";
/// The tones the card plays: left and right.
const LEFT_HZ: f32 = 440.0;
const RIGHT_HZ: f32 = 880.0;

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
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A copy of the repository's fixtures whose discovery document grants the higher stream
/// quality (`feature_higher_video_quality` in the default rule). Made once per run, under
/// the target's temporary directory: links to everything else (copies where the system has
/// no symbolic links).
fn entitled_fixtures() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("device_share_fixtures");
        if dir.exists() {
            std::fs::remove_dir_all(&dir).expect("remove the previous copy");
        }
        std::fs::create_dir_all(dir.join("rest")).expect("make the copy");
        for entry in std::fs::read_dir(&repo).expect("the fixtures") {
            let entry = entry.expect("an entry");
            if entry.file_name() == "rest" {
                continue;
            }
            link(&entry.path(), &dir.join(entry.file_name()));
        }
        for entry in std::fs::read_dir(repo.join("rest")).expect("the REST fixtures") {
            let entry = entry.expect("an entry");
            let target = dir.join("rest").join(entry.file_name());
            if entry.file_name() == "well_known.json" {
                let text = std::fs::read_to_string(entry.path()).expect("the discovery document");
                let mut well_known: serde_json::Value = serde_json::from_str(&text).expect("JSON");
                let rules = well_known["limits"]["rules"]
                    .as_array_mut()
                    .expect("limit rules");
                let default = rules
                    .iter_mut()
                    .find(|rule| rule["id"] == "default")
                    .expect("the default rule");
                default["overrides"]["feature_higher_video_quality"] = serde_json::json!(1);
                std::fs::write(&target, well_known.to_string()).expect("write the copy");
            } else {
                link(&entry.path(), &target);
            }
        }
        dir
    })
}

#[cfg(unix)]
fn link(from: &Path, to: &Path) {
    std::os::unix::fs::symlink(from, to).expect("link a fixture");
}

#[cfg(not(unix))]
fn link(from: &Path, to: &Path) {
    if from.is_dir() {
        std::fs::create_dir_all(to).expect("copy a fixture directory");
        for entry in std::fs::read_dir(from).expect("a fixture directory") {
            let entry = entry.expect("an entry");
            link(&entry.path(), &to.join(entry.file_name()));
        }
    } else {
        std::fs::copy(from, to).expect("copy a fixture");
    }
}

fn mode(layout: PixelLayout, width: u32, height: u32, fps: u32) -> Mode {
    Mode {
        layout,
        width,
        height,
        interval: FrameInterval::fps(fps),
    }
}

/// A small card, cheap to draw in tests: 360p at 30 in MJPEG and YUYV.
fn small_card_modes() -> Vec<Mode> {
    vec![
        mode(PixelLayout::Mjpeg, 640, 360, 30),
        mode(PixelLayout::Yuyv, 640, 360, 30),
    ]
}

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    room: FakeRoomControl,
    audio: NullControl,
    cameras: FakeCameraControl,
    capture: FakeCaptureControl,
    _dir: tempfile::TempDir,
}

struct Setup {
    entitled: bool,
    modes: Vec<Mode>,
    record: Option<PathBuf>,
    /// The screen capture backend lists sources for the in-app picker (X11, Windows); without
    /// it the system's picker chooses (Wayland's portal).
    in_app_picker: bool,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            entitled: false,
            modes: small_card_modes(),
            record: None,
            in_app_picker: true,
        }
    }
}

fn start(setup: Setup) -> Rig {
    logs();
    let dir = tempfile::tempdir().expect("temp dir");
    let (room, room_control) = FakeRoom::new();
    let (host, audio) = NullHost::new();
    // The card's sound: a stereo input with a tone on each side, beside the microphones.
    audio.plug(Direction::Input, CARD_INPUT, CARD_INPUT_NAME);
    audio.set_stereo_tone(CARD_INPUT, Some([(LEFT_HZ, 0.5), (RIGHT_HZ, 0.5)]));
    let voice = VoiceBackend::paced_null(room, host, audio.clone());
    let cameras = FakeCameraControl::new();
    cameras.plug_with_modes(
        CameraDevice {
            id: CARD.to_owned(),
            name: CARD_NAME.to_owned(),
        },
        setup.modes,
    );
    let config = Config {
        devserver: Some("camera".to_owned()),
        record: setup.record,
        ..Config::default()
    };
    let capture = FakeCaptureControl::new();
    capture.set_capabilities(flaxative_capture::CaptureCapabilities {
        in_app_picker: setup.in_app_picker,
        window_audio: false,
    });
    let mut runtime = Runtime::new(config, Paths::under(&dir.path().join("home")))
        .with_voice_backend(voice)
        .with_capture_backend(CaptureBackend::fake_with_devices(
            capture.clone(),
            cameras.clone(),
        ))
        .with_camera_backend(CameraBackend::fake(cameras.clone()));
    if setup.entitled {
        runtime = runtime.with_devserver_fixtures(entitled_fixtures().to_path_buf());
    }
    let (events, _applied, handle) = runtime.start();
    Rig {
        events,
        handle,
        room: room_control,
        audio,
        cameras,
        capture,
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
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn send(rig: &Rig, action: UserAction) {
    rig.events
        .send(CoreEvent::User(action))
        .await
        .expect("the runtime is running");
}

fn card() -> DeviceId {
    DeviceId(CARD.to_owned())
}

fn logged_in(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. }) && app.guilds.by_id.contains_key(&GUILD)
}

fn connected(app: &App) -> bool {
    matches!(app.voice.connection, VoiceConnection::Connected { .. })
}

fn live(app: &App) -> bool {
    matches!(
        app.voice.streams.outgoing,
        GoLive::Live {
            video_sid: Some(_),
            ..
        }
    )
}

fn idle(app: &App) -> bool {
    app.voice.streams.outgoing == GoLive::Idle
}

/// Logs in with the card listed and paired with its sound, and joins Hangout.
async fn join_hangout(rig: &Rig) {
    wait_for(&rig.handle, "login, the card and its sound paired", |app| {
        logged_in(app)
            && app
                .machine
                .voice
                .camera_devices
                .iter()
                .any(|d| d.id == card())
            && app
                .voice
                .streams
                .device
                .pairs
                .as_ref()
                .is_some_and(|pairs| pairs.iter().any(|(video, _)| *video == card()))
    })
    .await;
    send(
        rig,
        UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: HANGOUT,
        },
    )
    .await;
    wait_for(&rig.handle, "connected to Hangout", connected).await;
}

/// Opens the Devices picker and selects the card: its preview's frames on their own key.
async fn select_card(rig: &Rig) {
    send(rig, UserAction::OpenDevicePicker { switch: false }).await;
    wait_for(&rig.handle, "the Devices picker", |app| {
        matches!(app.voice.streams.outgoing, GoLive::Picking { .. })
    })
    .await;
    send(rig, UserAction::PreviewShareDevice(Some(card()))).await;
    let bus = rig.handle.frame_bus();
    poll("the preview's frames on the bus", || {
        bus.get(&VideoKey::DevicePreview).is_some()
    })
    .await;
}

/// Streams the card (from its preview) and waits until the room published it.
async fn stream_card(rig: &Rig) {
    select_card(rig).await;
    send(
        rig,
        UserAction::StartScreenShare(SourceChoice::Device(card())),
    )
    .await;
    wait_for(&rig.handle, "the card is streamed", live).await;
}

/// Waits until no fake camera is open.
async fn closed(rig: &Rig, after: &str) {
    poll(&format!("the device closed after {after}"), || {
        rig.cameras.open_now() == 0
    })
    .await;
}

fn line_input_open(rig: &Rig) -> bool {
    rig.audio
        .open_devices(Direction::Input)
        .iter()
        .any(|device| device == CARD_INPUT)
}

/// The power of `hz` in one channel of interleaved 48 kHz `samples` (Goertzel), normalised
/// to the channel's length: about `peak² / 4` for a pure tone of that frequency.
fn tone_power(samples: &[i16], channels: usize, channel: usize, hz: f32) -> f64 {
    let coefficient = 2.0 * (2.0 * std::f64::consts::PI * f64::from(hz) / 48_000.0).cos();
    let (mut previous, mut before) = (0.0_f64, 0.0_f64);
    let mut count = 0_usize;
    for frame in samples.chunks_exact(channels) {
        let sample = f64::from(frame[channel]) / f64::from(i16::MAX);
        let next = sample + coefficient * previous - before;
        before = previous;
        previous = next;
        count += 1;
    }
    if count == 0 {
        return 0.0;
    }
    let power = previous * previous + before * before - coefficient * previous * before;
    power / (count as f64 * count as f64)
}

/// The power of `hz` in one channel of each 10 ms frame (Goertzel over the frame's 480
/// samples with a Hann window, normalised to the window's sum: about `peak² / 4` for a pure
/// tone, as [`tone_power`]), the median over the frames.
///
/// Per frame, because the frames need not follow each other without a gap: the session drops
/// a stream audio frame that finds its queue full (`VoiceHandle::push_screen_audio`), which a
/// loaded machine does, and a tone measured across such a gap partly cancels itself (#1524:
/// 0.0029 for a 0.0625 tone). Within a frame the samples are the card's, in order. The Hann
/// window keeps a tone's leakage into the other's frequency (440 Hz apart, 4.4 bins of a
/// 10 ms frame) far below the 1 / 100 the test asks for.
fn frame_tone_power(frames: &[flaxative_voice::Frame10ms], channel: usize, hz: f32) -> f64 {
    let coefficient = 2.0 * (2.0 * std::f64::consts::PI * f64::from(hz) / 48_000.0).cos();
    let mut powers: Vec<f64> = frames
        .iter()
        .map(|frame| {
            let channels = usize::from(frame.channels);
            let length = frame.samples.len() / channels;
            let (mut previous, mut before, mut sum) = (0.0_f64, 0.0_f64, 0.0_f64);
            for (index, samples) in frame.samples.chunks_exact(channels).enumerate() {
                #[expect(clippy::cast_precision_loss, reason = "480 samples")]
                let window = 0.5
                    - 0.5 * (2.0 * std::f64::consts::PI * index as f64 / (length - 1) as f64).cos();
                sum += window;
                let sample = window * f64::from(samples[channel]) / f64::from(i16::MAX);
                let next = sample + coefficient * previous - before;
                before = previous;
                previous = next;
            }
            let power = previous * previous + before * before - coefficient * previous * before;
            power / (sum * sum)
        })
        .collect();
    powers.sort_by(f64::total_cmp);
    powers.get(powers.len() / 2).copied().unwrap_or(0.0)
}

#[tokio::test(flavor = "multi_thread")]
async fn default_quality_picks_1080p60_from_a_1080p60_and_4k30_card() {
    let rig = start(Setup {
        entitled: true,
        modes: capture_card_modes(),
        ..Setup::default()
    });
    join_hangout(&rig).await;
    stream_card(&rig).await;
    let running = rig.cameras.running_mode().expect("the card is open");
    assert_eq!(
        (
            running.width,
            running.height,
            running.interval.rounded_fps()
        ),
        (1920, 1080, 60),
        "1080p60, not 4K at 30 scaled down"
    );
    assert_eq!(
        rig.cameras.running_target(),
        Some(CameraTarget {
            width: 1920,
            height: 1080,
            fps: 60,
        }),
        "a target equal to the mode"
    );
    let app = wait_for(&rig.handle, "the device's mode", |app| {
        app.voice.streams.device.mode.is_some()
    })
    .await;
    assert_eq!(
        app.voice.streams.device.mode,
        Some(DeviceMode {
            width: 1920,
            height: 1080,
            fps: 60,
        })
    );
    send(&rig, UserAction::StopScreenShare).await;
    closed(&rig, "the stop").await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn quality_720p30_picks_a_720p_mode() {
    // Without the entitlement a share is held to 720p30.
    let rig = start(Setup {
        modes: capture_card_modes(),
        ..Setup::default()
    });
    join_hangout(&rig).await;
    stream_card(&rig).await;
    let running = rig.cameras.running_mode().expect("the card is open");
    assert_eq!((running.width, running.height), (1280, 720));
    assert_eq!(
        rig.cameras.running_target(),
        Some(CameraTarget {
            width: 1280,
            height: 720,
            fps: 30,
        })
    );
    let app = wait_for(&rig.handle, "the device's mode", |app| {
        app.voice.streams.device.mode.is_some()
    })
    .await;
    assert_eq!(
        app.voice.streams.device.mode,
        Some(DeviceMode {
            width: 1280,
            height: 720,
            fps: 30,
        })
    );
    send(&rig, UserAction::StopScreenShare).await;
    closed(&rig, "the stop").await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn thirty_only_card_reports_its_rate() {
    let rig = start(Setup {
        entitled: true,
        modes: capture_card_1080p30_modes(),
        ..Setup::default()
    });
    join_hangout(&rig).await;
    stream_card(&rig).await;
    let running = rig.cameras.running_mode().expect("the card is open");
    assert_eq!(
        (
            running.width,
            running.height,
            running.interval.rounded_fps()
        ),
        (1920, 1080, 30),
        "its fastest mode, the largest of those"
    );
    let app = wait_for(&rig.handle, "the share follows the device's rate", |app| {
        app.voice.streams.device.mode.is_some_and(|mode| mode.fps == 30)
            && matches!(&app.voice.streams.outgoing, GoLive::Live { params, .. } if params.fps == 30)
    })
    .await;
    assert_eq!(
        app.voice.streams.device.mode,
        Some(DeviceMode {
            width: 1920,
            height: 1080,
            fps: 30,
        })
    );
    send(&rig, UserAction::StopScreenShare).await;
    closed(&rig, "the stop").await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn frames_reach_bus_and_room_only_while_live() {
    let rig = start(Setup::default());
    join_hangout(&rig).await;
    let bus = rig.handle.frame_bus();

    // The preview: its own key only.
    select_card(&rig).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(rig.room.video_frames().is_empty(), "nothing to the room");
    assert!(
        bus.get(&VideoKey::LocalCapture).is_none(),
        "no own tile yet"
    );
    let opened = rig.cameras.opened();

    // Live: the room and the own tile; the preview's capture is kept.
    send(
        &rig,
        UserAction::StartScreenShare(SourceChoice::Device(card())),
    )
    .await;
    wait_for(&rig.handle, "the card is streamed", live).await;
    poll("frames reach the room", || {
        !rig.room.video_frames().is_empty()
    })
    .await;
    poll("frames on the own tile", || {
        bus.get(&VideoKey::LocalCapture).is_some()
    })
    .await;
    assert_eq!(
        rig.cameras.opened(),
        opened,
        "going live kept the preview's capture"
    );
    assert!(
        bus.get(&VideoKey::DevicePreview).is_none(),
        "the preview's key is gone once live"
    );

    // Stopped: no more frames anywhere.
    send(&rig, UserAction::StopScreenShare).await;
    wait_for(&rig.handle, "the share ended", idle).await;
    closed(&rig, "the stop").await;
    let sent = rig.room.video_frames().len();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        rig.room.video_frames().len(),
        sent,
        "nothing after the stop"
    );
    assert!(bus.get(&VideoKey::LocalCapture).is_none());
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn preview_goes_to_its_own_key_and_never_to_the_room() {
    let rig = start(Setup::default());
    join_hangout(&rig).await;
    let bus = rig.handle.frame_bus();
    select_card(&rig).await;
    let (_, frame) = bus.get(&VideoKey::DevicePreview).expect("a preview frame");
    assert!(
        flaxative_video::pattern::read_counter(&frame).is_some(),
        "the camera test pattern"
    );
    assert_eq!(rig.cameras.open_now(), 1);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(rig.room.video_frames().is_empty(), "never to the room");
    assert!(rig.room.screen().is_none(), "nothing published");
    assert!(bus.get(&VideoKey::LocalCapture).is_none());
    assert!(
        rig.room.screen_audio_frames().is_empty(),
        "the preview has no sound"
    );
    assert!(!line_input_open(&rig), "no line input for a preview");
    send(&rig, UserAction::CloseScreenSharePicker).await;
    closed(&rig, "closing the picker").await;
    poll("the preview's key is gone", || {
        bus.get(&VideoKey::DevicePreview).is_none()
    })
    .await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn picker_close_and_stop_leave_open_now_zero() {
    let rig = start(Setup::default());
    join_hangout(&rig).await;

    // Select, then select nothing (leaving the tab), then close the picker.
    select_card(&rig).await;
    send(&rig, UserAction::PreviewShareDevice(None)).await;
    closed(&rig, "leaving the selection").await;
    send(&rig, UserAction::PreviewShareDevice(Some(card()))).await;
    poll("open again", || rig.cameras.open_now() == 1).await;
    send(&rig, UserAction::CloseScreenSharePicker).await;
    closed(&rig, "closing the picker").await;

    // Stream, then stop: the device and the line input are closed.
    stream_card(&rig).await;
    poll("the sound opens", || line_input_open(&rig)).await;
    send(&rig, UserAction::StopScreenShare).await;
    wait_for(&rig.handle, "the share ended", idle).await;
    closed(&rig, "the stop").await;
    poll("the line input closed", || !line_input_open(&rig)).await;
    let app = rig.handle.snapshot();
    assert_eq!(app.voice.streams.device.line_input, LineInput::Closed);
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sound_reaches_push_screen_audio_in_stereo() {
    let rig = start(Setup::default());
    join_hangout(&rig).await;
    stream_card(&rig).await;
    let app = wait_for(&rig.handle, "the line input delivers", |app| {
        matches!(app.voice.streams.device.line_input, LineInput::Open { .. })
    })
    .await;
    // The paired input (the virtual host names a stream by its device's id).
    assert!(
        matches!(
            &app.voice.streams.device.line_input,
            LineInput::Open { device, name } if *device == DeviceId(CARD_INPUT.to_owned()) && !name.is_empty()
        ),
        "{:?}",
        app.voice.streams.device.line_input
    );
    assert!(
        rig.room
            .screen()
            .is_some_and(|screen| screen.audio_sid.is_some()),
        "the share has its audio track"
    );
    poll("a second of the card's sound reached the room", || {
        rig.room.screen_audio_frames().len() > 100
    })
    .await;
    let frames = rig.room.screen_audio_frames();
    assert!(frames.iter().all(|frame| frame.channels == 2), "stereo");
    // Skip the first frames (the converter starting); then 440 Hz left, 880 Hz right, in
    // the frames as they came (`frame_tone_power`: a frame dropped under load is no failure).
    let frames = &frames[20..];
    let samples: Vec<i16> = frames
        .iter()
        .flat_map(|frame| frame.samples.iter().copied())
        .collect();
    let left_440 = frame_tone_power(frames, 0, LEFT_HZ);
    let left_880 = frame_tone_power(frames, 0, RIGHT_HZ);
    let right_880 = frame_tone_power(frames, 1, RIGHT_HZ);
    let right_440 = frame_tone_power(frames, 1, LEFT_HZ);
    eprintln!("tones: left 440 {left_440} 880 {left_880}; right 880 {right_880} 440 {right_440}");
    assert!(left_440 > 0.01, "440 Hz on the left: {left_440}");
    assert!(right_880 > 0.01, "880 Hz on the right: {right_880}");
    assert!(left_880 < left_440 / 100.0, "the left is not the right");
    assert!(right_440 < right_880 / 100.0, "the right is not the left");
    // Unprocessed: a 0.5 peak tone arrives at about its level (no gain, no gate).
    let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
    assert!(
        (14_000..=18_500).contains(&peak),
        "the tone at its own level: peak {peak}"
    );
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn no_line_frame_reaches_the_microphone_path() {
    let rig = start(Setup::default());
    join_hangout(&rig).await;
    poll("the microphone reaches the room", || {
        rig.room.mic_frames().len() > 50
    })
    .await;
    let before = rig.room.mic_frames();
    stream_card(&rig).await;
    poll("the card's sound reaches the share", || {
        rig.room.screen_audio_frames().len() > 100
    })
    .await;
    let during: Vec<_> = rig.room.mic_frames()[before.len()..].to_vec();
    assert!(during.len() > 50, "the microphone kept going");
    // The microphone hears silence; the card's tones are nowhere in its track.
    let tones = |frames: &[flaxative_voice::Frame10ms]| {
        let channels = usize::from(frames.first().map_or(1, |frame| frame.channels));
        let samples: Vec<i16> = frames
            .iter()
            .flat_map(|frame| frame.samples.iter().copied())
            .collect();
        (0..channels)
            .map(|channel| {
                tone_power(&samples, channels, channel, LEFT_HZ)
                    + tone_power(&samples, channels, channel, RIGHT_HZ)
            })
            .fold(0.0, f64::max)
    };
    assert!(tones(&during) < 1e-6, "no card sound in the microphone");
    let identical = |frames: &[flaxative_voice::Frame10ms]| {
        frames
            .iter()
            .map(|frame| {
                (
                    frame.channels,
                    frame.samples.iter().map(|s| s.unsigned_abs()).max(),
                )
            })
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert_eq!(
        identical(&during),
        identical(&before),
        "the microphone's frames are as they were without the share"
    );
    assert_eq!(rig.room.mic_muted(), Some(false), "its state unchanged");
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn audio_input_loss_keeps_video_running() {
    let rig = start(Setup::default());
    join_hangout(&rig).await;
    stream_card(&rig).await;
    wait_for(&rig.handle, "the line input delivers", |app| {
        matches!(app.voice.streams.device.line_input, LineInput::Open { .. })
    })
    .await;
    rig.audio.unplug(Direction::Input, CARD_INPUT);
    let app = wait_for(&rig.handle, "the sound's loss is told", |app| {
        app.voice.streams.device.notice.is_some()
    })
    .await;
    assert!(live(&app), "the share goes on");
    assert_eq!(app.voice.streams.device.line_input, LineInput::Closed);
    assert!(!line_input_open(&rig));
    let sent = rig.room.video_frames().len();
    poll("the picture goes on", || {
        rig.room.video_frames().len() > sent + 5
    })
    .await;
    assert_eq!(rig.cameras.open_now(), 1);
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn device_loss_ends_share_and_closes_line_input() {
    let rig = start(Setup::default());
    join_hangout(&rig).await;
    stream_card(&rig).await;
    poll("the sound opens", || line_input_open(&rig)).await;
    rig.cameras.unplug(CARD);
    wait_for(&rig.handle, "the share ended", idle).await;
    closed(&rig, "the card's loss").await;
    poll("the line input closed", || !line_input_open(&rig)).await;
    poll("the share is unpublished", || rig.room.screen().is_none()).await;
    assert!(
        rig.handle
            .frame_bus()
            .get(&VideoKey::LocalCapture)
            .is_none()
    );
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn same_device_as_camera_is_busy_not_opened_twice() {
    let rig = start(Setup::default());
    join_hangout(&rig).await;

    // The card as the camera: the share refuses it before anything opens it again.
    send(
        &rig,
        UserAction::SetVoiceSetting(flaxative_core::voice::VoiceSettingChange::VideoDevice(
            card(),
        )),
    )
    .await;
    send(&rig, UserAction::Camera(CameraAction::OpenPreview)).await;
    poll("the camera has the card", || {
        rig.cameras.running_device().as_deref() == Some(CARD)
    })
    .await;
    let opened = rig.cameras.opened();
    send(&rig, UserAction::OpenDevicePicker { switch: false }).await;
    send(&rig, UserAction::PreviewShareDevice(Some(card()))).await;
    send(
        &rig,
        UserAction::StartScreenShare(SourceChoice::Device(card())),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(rig.cameras.open_now(), 1, "opened once, by the camera");
    assert_eq!(
        rig.cameras.opened(),
        opened,
        "the share asked nothing of it"
    );
    send(&rig, UserAction::CloseScreenSharePicker).await;
    send(&rig, UserAction::Camera(CameraAction::ClosePreview)).await;
    closed(&rig, "the camera's preview").await;

    // Held by "another program" (a capturer on the same devices): the share does not
    // start, nothing stays open, and the store hears the device's failure.
    let mut other = FakeCamera::new(rig.cameras.clone());
    other
        .start(
            &CameraChoice::Device(CARD.to_owned()),
            CameraTarget {
                width: 640,
                height: 360,
                fps: 30,
            },
            Box::new(|_| {}),
        )
        .expect("the other program opens the card");
    send(&rig, UserAction::OpenDevicePicker { switch: false }).await;
    wait_for(&rig.handle, "the Devices picker", |app| {
        matches!(app.voice.streams.outgoing, GoLive::Picking { .. })
    })
    .await;
    send(
        &rig,
        UserAction::StartScreenShare(SourceChoice::Device(card())),
    )
    .await;
    wait_for(&rig.handle, "the share did not start", idle).await;
    assert_eq!(rig.cameras.open_now(), 1, "only the other program's");
    other.stop();
    closed(&rig, "the other program").await;
    let log = String::from_utf8_lossy(
        &logs()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    )
    .into_owned();
    assert!(
        log.contains("Your device is being used by another app."),
        "the camera's sentence with \"device\""
    );
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pairs_are_reported_on_list_changes_and_open_nothing() {
    let rig = start(Setup::default());
    let app = wait_for(&rig.handle, "the card paired with its sound", |app| {
        logged_in(app)
            && app
                .voice
                .streams
                .device
                .pairs
                .as_ref()
                .is_some_and(|pairs| !pairs.is_empty())
    })
    .await;
    assert_eq!(
        app.voice.streams.device.pairs,
        Some(vec![(card(), CARD_INPUT.to_owned())]),
        "the card, not the webcam"
    );
    // A second card and its sound come.
    let second = "/dev/v4l/by-id/usb-Other_Grabber-video-index0";
    let second_input = "pipewire:alsa_input.usb-Other_Grabber-01.analog-stereo";
    rig.audio
        .plug(Direction::Input, second_input, "Other Grabber Audio");
    rig.cameras.plug_with_modes(
        CameraDevice {
            id: second.to_owned(),
            name: "Other Grabber".to_owned(),
        },
        small_card_modes(),
    );
    wait_for(&rig.handle, "both pairs", |app| {
        app.voice
            .streams
            .device
            .pairs
            .as_ref()
            .is_some_and(|pairs| {
                pairs.contains(&(DeviceId(second.to_owned()), second_input.to_owned()))
                    && pairs.contains(&(card(), CARD_INPUT.to_owned()))
            })
    })
    .await;
    // The card's sound goes: its pair goes.
    rig.audio.unplug(Direction::Input, CARD_INPUT);
    wait_for(&rig.handle, "the card's pair is gone", |app| {
        app.voice
            .streams
            .device
            .pairs
            .as_ref()
            .is_some_and(|pairs| pairs.iter().all(|(video, _)| *video != card()))
    })
    .await;
    assert_eq!(
        rig.cameras.opened(),
        0,
        "listing and pairing opened no device"
    );
    assert!(
        !rig.audio
            .open_devices(Direction::Input)
            .iter()
            .any(|device| device == second_input),
        "and no sound input"
    );
    let _ = WEBCAM;
    rig.handle.shutdown().await;
}

fn files_under(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(next) = todo.pop() {
        for entry in std::fs::read_dir(&next).expect("read the record directory") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                todo.push(path);
            } else {
                let bytes = std::fs::read(&path).expect("read a recorded file");
                files.push((path, bytes));
            }
        }
    }
    files
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// A run of the pattern's luma bytes across an edge, from the middle row of `frame`.
fn frame_telltale(frame: &VideoFrame) -> Vec<u8> {
    let FrameData::I420 { y, strides, .. } = &frame.data else {
        panic!("device frames are I420");
    };
    let row = (frame.height / 2) as usize * strides[0] as usize;
    let line = &y[row..row + frame.width as usize];
    line.windows(32)
        .find(|window| {
            let mut values: Vec<u8> = window.to_vec();
            values.sort_unstable();
            values.dedup();
            values.len() >= 2
        })
        .expect("the pattern varies along its middle row")
        .to_vec()
}

/// 16 consecutive samples of the card's sound, as little-endian bytes and as `Debug` prints
/// them.
fn sample_telltale(samples: &[i16]) -> (Vec<u8>, String) {
    let run = &samples[100..116];
    let bytes = run.iter().flat_map(|s| s.to_le_bytes()).collect();
    let printed = format!("{run:?}");
    (
        bytes,
        printed
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_owned(),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn no_frame_or_sample_bytes_in_log_or_recording() {
    let dir = tempfile::tempdir().expect("temp dir");
    let record_dir = dir.path().join("record");
    let rig = start(Setup {
        record: Some(record_dir.clone()),
        ..Setup::default()
    });
    join_hangout(&rig).await;
    stream_card(&rig).await;
    poll("frames and sound reach the room", || {
        rig.room.video_frames().len() > 5 && rig.room.screen_audio_frames().len() > 50
    })
    .await;
    let (_, frame) = rig
        .handle
        .frame_bus()
        .get(&VideoKey::LocalCapture)
        .expect("a frame");
    let needle = frame_telltale(&frame);
    let printed = format!("{needle:?}");
    let printed = printed
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_owned();
    let audio = rig.room.screen_audio_frames();
    let (sound, sound_printed) = sample_telltale(&audio[40].samples);
    send(&rig, UserAction::StopScreenShare).await;
    closed(&rig, "the stop").await;
    rig.handle.shutdown().await;

    let log = logs()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let text = String::from_utf8_lossy(&log);
    assert!(
        text.contains("screen share: capture device mode chosen"),
        "the test saw the device runtime's log"
    );
    assert!(
        text.contains("stream sound: line input opened"),
        "and the line input's"
    );
    assert!(!text.contains(CARD), "no device id in the log");
    assert!(!contains(&log, &needle), "no frame bytes in the log");
    assert!(
        !text.contains(&printed),
        "no printed frame bytes in the log"
    );
    assert!(!contains(&log, &sound), "no sample bytes in the log");
    assert!(
        !text.contains(&sound_printed),
        "no printed samples in the log"
    );
    let recorded = files_under(&record_dir);
    assert!(!recorded.is_empty(), "the session was recorded");
    for (path, bytes) in recorded {
        let text = String::from_utf8_lossy(&bytes);
        assert!(
            !contains(&bytes, &needle),
            "no frame bytes in {}",
            path.display()
        );
        assert!(
            !text.contains(&printed),
            "no printed frame in {}",
            path.display()
        );
        assert!(
            !contains(&bytes, &sound),
            "no samples in {}",
            path.display()
        );
        assert!(
            !text.contains(&sound_printed),
            "no printed samples in {}",
            path.display()
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn shutdown_releases_both() {
    let rig = start(Setup::default());
    join_hangout(&rig).await;
    stream_card(&rig).await;
    poll("the sound opens", || line_input_open(&rig)).await;
    let cameras = rig.cameras.clone();
    let audio = rig.audio.clone();
    tokio::time::timeout(STEP, rig.handle.shutdown())
        .await
        .expect("the shutdown ends");
    assert_eq!(cameras.open_now(), 0, "the card closed by the shutdown");
    assert!(
        !audio
            .open_devices(Direction::Input)
            .iter()
            .any(|device| device == CARD_INPUT),
        "its sound closed by the shutdown"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn camera_and_device_share_side_by_side() {
    let rig = start(Setup::default());
    join_hangout(&rig).await;
    // The webcam as the camera, the card as the stream: two devices, both open.
    send(&rig, UserAction::Camera(CameraAction::OpenPreview)).await;
    poll("the webcam is open", || rig.cameras.open_now() == 1).await;
    stream_card(&rig).await;
    assert_eq!(rig.cameras.open_now(), 2);
    let app = rig.handle.snapshot();
    assert!(matches!(app.voice.camera.own, OwnCamera::Previewing { .. }));
    send(&rig, UserAction::StopScreenShare).await;
    poll("the card closed", || rig.cameras.open_now() == 1).await;
    send(&rig, UserAction::Camera(CameraAction::ClosePreview)).await;
    closed(&rig, "both").await;
    rig.handle.shutdown().await;
}

#[test]
fn debug_info_names_the_share_device_and_line_input() {
    let backend =
        CaptureBackend::fake_with_devices(FakeCaptureControl::new(), FakeCameraControl::new());
    let info = backend.info();
    assert_eq!(info.device, "fake (camera test pattern)");
    let render = |media: MediaInfo| media.render();
    let closed = render(MediaInfo::new(info.clone(), Vec::new(), Vec::new()));
    for line in [
        "share device: fake (camera test pattern)",
        "line input: closed",
    ] {
        assert!(closed.lines().any(|l| l == line), "{line} in:\n{closed}");
    }
    let open =
        render(MediaInfo::new(info, Vec::new(), Vec::new()).with_line_input(CARD_INPUT_NAME));
    assert!(
        open.lines()
            .any(|l| l == "line input: open (Digital Audio Interface (Capture Card))"),
        "{open}"
    );
    let unsupported = CaptureBackend::unsupported("no devices here").info();
    assert_eq!(
        unsupported,
        CaptureInfo {
            screen: "unavailable: no devices here".to_owned(),
            audio: "unavailable: no devices here".to_owned(),
            in_app_picker: false,
            window_audio: false,
            device: "unavailable: no devices here".to_owned(),
        }
    );
}

/// On a desktop without an in-app picker (Wayland, the portal's picker), the share menus
/// offer "Share a capture device…" from the start of a session: the capture backend's
/// capabilities are reported as the account logs in, before any share attempt, and nothing
/// is listed, captured or opened for it (no portal dialog, no device).
#[tokio::test(flavor = "multi_thread")]
async fn without_in_app_picker_the_device_row_is_offered_before_any_share() {
    let rig = start(Setup {
        in_app_picker: false,
        ..Setup::default()
    });
    let app = wait_for(&rig.handle, "login, the row offered", |app| {
        logged_in(app) && offers_device_row(app)
    })
    .await;
    let reported = app
        .voice
        .streams
        .capture_sources
        .as_ref()
        .expect("the capabilities");
    assert!(reported.sources.is_empty(), "nothing listed");
    assert!(!reported.capabilities.in_app_picker);
    assert_eq!(app.voice.streams.outgoing, GoLive::Idle, "no share attempt");
    assert!(!rig.capture.is_running(), "no capture, no portal");
    assert_eq!(rig.capture.current_source(), None);
    assert_eq!(rig.cameras.opened(), 0, "no device opened");

    // In voice, the screen-share menu has the row, and the row opens the Devices picker
    // (not the system's).
    join_hangout(&rig).await;
    assert!(offers_device_row(&rig.handle.snapshot()));
    send(&rig, UserAction::OpenDevicePicker { switch: false }).await;
    wait_for(&rig.handle, "the Devices picker", |app| {
        matches!(app.voice.streams.outgoing, GoLive::Picking { .. })
            && app.voice.streams.device.only_devices
    })
    .await;
    assert!(
        !rig.capture.is_running(),
        "the system's picker was not asked"
    );
    send(&rig, UserAction::CloseScreenSharePicker).await;
    wait_for(&rig.handle, "the picker closed", idle).await;
    rig.handle.shutdown().await;
}

/// A backend with an in-app picker (X11, Windows) is as before: nothing is reported at
/// startup, the sources are listed when the picker opens, and no row is offered.
#[tokio::test(flavor = "multi_thread")]
async fn with_in_app_picker_nothing_is_reported_at_startup() {
    let rig = start(Setup::default());
    wait_for(&rig.handle, "login", logged_in).await;
    // Longer than the worker takes to start and report.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let app = rig.handle.snapshot();
    assert_eq!(
        app.voice.streams.capture_sources, None,
        "listed only on demand"
    );
    assert!(!offers_device_row(&app));
    rig.handle.shutdown().await;
}
