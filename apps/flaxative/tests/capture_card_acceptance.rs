//! Capture card acceptance (Capture card plan, Task 9): one session of the whole client, end
//! to end, on the in-process `DevServer` playing `fixtures/scenarios/capture-card.toml`, with
//! the fake camera (`flaxative_capture::camera::fake`) standing for the scenario's two video
//! devices ("USB Video", a USB 3 capture card, and "Integrated Camera"), the virtual `NullHost`
//! standing for its two audio inputs (the card's stereo sound, 440 Hz left and 880 Hz right,
//! and a USB microphone), the scripted `FakeRoom` in place of LiveKit, the fake screen capture
//! and a `FakeTray`. No device, no window, no LiveKit server: nothing here can open a real
//! camera, capture card or sound card.
//!
//! login (devices listed and paired, nothing opened) → join → the Devices list → "Select"
//! (the preview, the sound summary) → "Stream" (the mode, motion, the card's sound in stereo
//! on the share's audio track and not in the microphone's, a watcher) → another "Audio
//! device" and back → "Listen to this device" on and off → no picture and back → a screen
//! and back → the camera on another device beside it → the same-device refusals both ways →
//! the card's sound unplugged and back → the card unplugged → quit. Every step is asserted on
//! the published snapshots (the selectors the views draw), the fake camera's counters, the
//! virtual sound card, the fake room and the devserver; at the end `open_now == 0`, the line
//! input closed, and the log and the recording are searched for frame bytes, sample bytes,
//! video device ids and the token.
//!
//! What this cannot cover (a real card, a console, HDCP, a real LiveKit server and other
//! clients, Windows) is Charles's checklist in `docs/acceptance/capture-card.md`.

#![cfg(feature = "devserver")]

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use flaxative::shell_rt::{ShellPlatform, TrayFactory};
use flaxative::{
    AppSnapshot, CameraBackend, CaptureBackend, Config, Handle, Runtime, VoiceBackend,
};
use flaxative_audio::{Direction, NullControl, NullHost};
use flaxative_capture::camera::fake::{FakeCameraControl, capture_card_usb3_modes, webcam_modes};
use flaxative_capture::camera::format::PixelLayout;
use flaxative_capture::camera::{CameraDevice, CameraTarget, forbidden};
use flaxative_capture::fake::FakeCaptureControl;
use flaxative_core::selectors::{StreamRow, streams_in_channel};
use flaxative_core::shell::{TrayAction, TrayAvailability};
use flaxative_core::voice::camera::{CameraAction, CameraNotice, NoticeView, OwnCamera};
use flaxative_core::voice::stream::GoLive;
use flaxative_core::voice::stream::device::{
    self, AUDIO_DISCONNECTED, DEVICE_STREAMED, DeviceAudioSummary, DeviceMode, DeviceNotice,
    LineInput,
};
use flaxative_core::voice::{DeviceId, SourceChoice, VoiceConnection, VoiceSettingChange};
use flaxative_core::{App, Auth, CoreEvent, UserAction};
use flaxative_platform::Paths;
use flaxative_platform::tray::{FakeTray, TrayEvent};
use flaxative_video::{FrameData, VideoFrame, VideoKey};
use flaxative_voice::{FakeRoom, FakeRoomControl, Frame10ms};
use fluxer_devserver::FakeModes;
use fluxer_proto::Snowflake;
use secrecy::ExposeSecret;
use tokio::sync::mpsc;

/// The "Forked" guild of `fixtures/gateway/camera_ready.json` (the scenario extends `camera`).
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Its voice channel "Hangout", where @everyone may stream and hedy is.
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// hedy, the scenario's watcher.
const HEDY: Snowflake = Snowflake(1_554_240_000_000_000_006);

/// The scenario's devices (`[[voice.video_device]]`, `[[voice.audio_input]]`): the card as
/// udev names a USB card's node, its sound as PipeWire names the same USB device's input.
const CARD: &str = "/dev/v4l/by-id/usb-Fake_USB_Video_0001-video-index0";
const CARD_NAME: &str = "USB Video";
const WEBCAM: &str = "fake:integrated";
const WEBCAM_NAME: &str = "Integrated Camera";
const CARD_INPUT: &str = "pipewire:alsa_input.usb-Fake_USB_Video_0001-02.analog-stereo";
const CARD_INPUT_NAME: &str = "Digital Audio Interface (USB Video)";
const MICROPHONE: &str = "pipewire:alsa_input.usb-Fake_Microphone_0002-00.mono-fallback";
const MICROPHONE_NAME: &str = "USB Microphone";
/// The card's sound: a tone per side, at half scale.
const LEFT_HZ: f32 = 440.0;
const RIGHT_HZ: f32 = 880.0;
const PEAK: f32 = 0.5;

const STEP: Duration = Duration::from_secs(30);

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
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    room: FakeRoomControl,
    audio: NullControl,
    cameras: FakeCameraControl,
    tray: Arc<Mutex<Option<FakeTray>>>,
    record_dir: PathBuf,
    _dir: tempfile::TempDir,
}

/// The card's sound, plugged (again) with its tones.
fn plug_card_input(audio: &NullControl) {
    audio.plug(Direction::Input, CARD_INPUT, CARD_INPUT_NAME);
    audio.set_stereo_tone(CARD_INPUT, Some([(LEFT_HZ, PEAK), (RIGHT_HZ, PEAK)]));
}

impl Rig {
    fn start() -> Self {
        logs();
        let dir = tempfile::tempdir().expect("temp dir");
        let record_dir = dir.path().join("record");
        let (room, room_control) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        // The scenario's machine, on this test's own fakes (as `--devserver capture-card`
        // puts them on its default ones): the two inputs beside the virtual microphone, the
        // card and the webcam in place of the fake's own cameras, one control for the camera
        // and the share so that a device open as one is busy to the other.
        plug_card_input(&audio);
        audio.plug(Direction::Input, MICROPHONE, MICROPHONE_NAME);
        let voice = VoiceBackend::paced_null(room, host, audio.clone());
        let cameras = FakeCameraControl::new();
        cameras.set_devices(Vec::new());
        cameras.plug_with_modes(
            CameraDevice {
                id: CARD.to_owned(),
                name: CARD_NAME.to_owned(),
            },
            capture_card_usb3_modes(),
        );
        cameras.plug_with_modes(
            CameraDevice {
                id: WEBCAM.to_owned(),
                name: WEBCAM_NAME.to_owned(),
            },
            webcam_modes(),
        );
        let tray = Arc::new(Mutex::new(None));
        let mut shell = ShellPlatform::inert();
        shell.tray = Some({
            let tray = Arc::clone(&tray);
            let factory: TrayFactory = Box::new(move |sink| {
                let fake = FakeTray::new(sink);
                *tray.lock().unwrap_or_else(PoisonError::into_inner) = Some(fake.clone());
                fake.emit(TrayEvent::Availability(TrayAvailability::Available));
                Box::new(fake)
            });
            factory
        });
        let config = Config {
            devserver: Some("capture-card".to_owned()),
            record: Some(record_dir.clone()),
            ..Config::default()
        };
        let (events, _applied, handle) =
            Runtime::new(config, Paths::under(&dir.path().join("home")))
                .with_voice_backend(voice)
                .with_capture_backend(CaptureBackend::fake_with_devices(
                    FakeCaptureControl::new(),
                    cameras.clone(),
                ))
                .with_camera_backend(CameraBackend::fake(cameras.clone()))
                .with_shell(shell)
                .start();
        Self {
            events,
            handle,
            room: room_control,
            audio,
            cameras,
            tray,
            record_dir,
            _dir: dir,
        }
    }

    async fn act(&self, action: UserAction) {
        self.events
            .send(CoreEvent::User(action))
            .await
            .expect("the runtime is running");
    }

    async fn camera_action(&self, action: CameraAction) {
        self.act(UserAction::Camera(action)).await;
    }

    async fn setting(&self, change: VoiceSettingChange) {
        self.act(UserAction::SetVoiceSetting(change)).await;
    }

    async fn wait_for(&self, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
        let mut snapshots = self.handle.snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        AppSnapshot::clone(&snapshot)
    }

    fn app(&self) -> AppSnapshot {
        self.handle.snapshot()
    }

    fn tray(&self) -> FakeTray {
        self.tray
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .expect("a tray was made")
    }

    fn line_input_open(&self) -> bool {
        self.audio
            .open_devices(Direction::Input)
            .iter()
            .any(|device| device == CARD_INPUT || device == MICROPHONE)
    }

    /// The share's sound of the next `ms` milliseconds, interleaved stereo.
    async fn share_sound(&self, ms: u64) -> Vec<i16> {
        let from = self.room.screen_audio_frames().len();
        tokio::time::sleep(Duration::from_millis(ms)).await;
        let frames = self.room.screen_audio_frames();
        assert!(
            frames[from..].iter().all(|frame| frame.channels == 2),
            "the share's sound is stereo"
        );
        interleaved(&frames[from..])
    }

    /// What the loudspeaker played in the next `ms` milliseconds (stereo), after letting
    /// `settle` pass and forgetting what came before.
    async fn played(&self, settle: u64, ms: u64) -> Vec<i16> {
        tokio::time::sleep(Duration::from_millis(settle)).await;
        self.audio.take_output();
        tokio::time::sleep(Duration::from_millis(ms)).await;
        self.audio.take_output()
    }

    /// Waits until the share carries the card's tones, each on its side, at their level.
    async fn hears_the_card(&self, what: &str) {
        let deadline = tokio::time::Instant::now() + STEP;
        loop {
            let samples = self.share_sound(500).await;
            if card_on_both_sides(&samples) {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "the share carries the card's sound ({what})"
            );
        }
    }
}

fn logged_in(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. }) && app.guilds.by_id.contains_key(&GUILD)
}

fn connected(app: &App) -> bool {
    matches!(&app.voice.connection, VoiceConnection::Connected { target, .. } if target.channel_id == HANGOUT)
}

/// The share is live and published, from `source`.
fn live_from(app: &App, source: &SourceChoice) -> bool {
    matches!(
        &app.voice.streams.outgoing,
        GoLive::Live { source: live, video_sid: Some(_), .. } if live == source
    )
}

fn card_share(app: &App) -> bool {
    live_from(app, &SourceChoice::Device(card()))
}

fn idle(app: &App) -> bool {
    app.voice.streams.outgoing == GoLive::Idle
}

fn camera_live(app: &App) -> bool {
    matches!(app.voice.camera.own, OwnCamera::Live { .. })
}

fn card() -> DeviceId {
    DeviceId(CARD.to_owned())
}

fn webcam() -> DeviceId {
    DeviceId(WEBCAM.to_owned())
}

fn own_stream(app: &App) -> Option<StreamRow> {
    streams_in_channel(app, HANGOUT)
        .into_iter()
        .find(|row| row.own)
}

fn interleaved(frames: &[Frame10ms]) -> Vec<i16> {
    frames
        .iter()
        .flat_map(|frame| frame.samples.iter().copied())
        .collect()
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

/// 440 Hz on the left and not the right, 880 Hz on the right and not the left.
fn card_on_both_sides(stereo: &[i16]) -> bool {
    let left = tone_power(stereo, 2, 0, LEFT_HZ);
    let right = tone_power(stereo, 2, 1, RIGHT_HZ);
    left > 0.01
        && right > 0.01
        && tone_power(stereo, 2, 0, RIGHT_HZ) < left / 100.0
        && tone_power(stereo, 2, 1, LEFT_HZ) < right / 100.0
}

/// The strongest of the card's two tones in any channel of `samples`.
fn card_tones(samples: &[i16], channels: usize) -> f64 {
    (0..channels)
        .map(|channel| {
            tone_power(samples, channels, channel, LEFT_HZ)
                + tone_power(samples, channels, channel, RIGHT_HZ)
        })
        .fold(0.0, f64::max)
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

/// A run of the pattern's luma bytes across an edge, from the middle row of `frame`: what a
/// frame written somewhere would contain.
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

#[tokio::test(flavor = "multi_thread")]
async fn capture_card_session_end_to_end() {
    // As the camera's acceptance: run only where a real camera back end would refuse to
    // start (`cargo xtask ci` sets the switch for every cargo step).
    if forbidden().is_none() {
        eprintln!("skipped: FLUXER_CAMERA_FORBID is not set (cargo xtask ci sets it)");
        return;
    }
    let rig = Rig::start();
    let bus = rig.handle.frame_bus();

    // ---- login: both devices listed, the card paired with its sound, nothing opened --------
    let app = rig
        .wait_for("login, the devices listed and the card paired", |app| {
            logged_in(app)
                && app.machine.voice.camera_devices.len() >= 2
                && app
                    .voice
                    .streams
                    .device
                    .pairs
                    .as_ref()
                    .is_some_and(|pairs| !pairs.is_empty())
                && app
                    .machine
                    .voice
                    .devices
                    .inputs
                    .iter()
                    .any(|input| input.id.0 == MICROPHONE)
        })
        .await;
    assert_eq!(
        app.voice.streams.device.pairs,
        Some(vec![(card(), CARD_INPUT.to_owned())]),
        "the card's sound, not the microphone, and nothing for the webcam"
    );
    let local = rig
        .handle
        .voice_script()
        .expect("a devserver")
        .local_devices();
    let scenario_video: Vec<(&str, &str)> = local
        .video
        .iter()
        .map(|device| (device.id.as_str(), device.name.as_str()))
        .collect();
    assert_eq!(
        scenario_video,
        [(CARD, CARD_NAME), (WEBCAM, WEBCAM_NAME)],
        "the rig plugs the scenario's video devices"
    );
    assert_eq!(
        local
            .video
            .iter()
            .map(|device| device.modes)
            .collect::<Vec<_>>(),
        [FakeModes::CaptureCardUsb3, FakeModes::Webcam],
        "with the scenario's modes"
    );
    let scenario_inputs: Vec<(&str, &str)> = local
        .inputs
        .iter()
        .map(|input| (input.id.as_str(), input.name.as_str()))
        .collect();
    assert_eq!(
        scenario_inputs,
        [(CARD_INPUT, CARD_INPUT_NAME), (MICROPHONE, MICROPHONE_NAME)],
        "and its inputs"
    );
    assert_eq!(rig.cameras.opened(), 0, "listing and pairing open nothing");
    assert!(!rig.line_input_open(), "no sound input opened");
    let token = app
        .session
        .token()
        .expect("a token")
        .expose_secret()
        .to_owned();
    assert!(token.len() >= 8, "a token worth looking for");

    // ---- join Hangout: nothing opened -------------------------------------------------------
    rig.act(UserAction::JoinVoice {
        guild_id: Some(GUILD),
        channel_id: HANGOUT,
    })
    .await;
    rig.wait_for("connected to Hangout", connected).await;
    poll("the microphone reaches the room", || {
        rig.room.mic_frames().len() > 50
    })
    .await;
    let mic_muted = rig.room.mic_muted();
    assert_eq!(rig.cameras.opened(), 0, "joining opens no device");

    // ---- the Devices list: both devices by name, none in use, nothing opened ----------------
    rig.act(UserAction::OpenScreenSharePicker { switch: false })
        .await;
    rig.wait_for("the picker", |app| {
        app.voice.streams.outgoing == GoLive::Picking { switch: false }
    })
    .await;
    // Entering the tab lists the cameras again.
    rig.camera_action(CameraAction::ListDevices).await;
    let app = rig
        .wait_for("the Devices tab lists both", |app| {
            device::devices(app).len() == 2
        })
        .await;
    let listed: Vec<(String, bool)> = device::devices(&app)
        .into_iter()
        .map(|item| (item.name, item.in_use_as_camera))
        .collect();
    assert_eq!(
        listed,
        [
            (CARD_NAME.to_owned(), false),
            (WEBCAM_NAME.to_owned(), false)
        ]
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(rig.cameras.opened(), 0, "the list opens nothing");

    // ---- "Select": the preview on its own key, no sound, the footer's summary ---------------
    rig.act(UserAction::PreviewShareDevice(Some(card()))).await;
    poll("the preview's frames on the bus", || {
        bus.get(&VideoKey::DevicePreview).is_some()
    })
    .await;
    assert_eq!(rig.cameras.open_now(), 1);
    assert_eq!(rig.cameras.running_device().as_deref(), Some(CARD));
    let app = rig.app();
    assert_eq!(app.voice.streams.device.preview, Some(card()));
    let summary = device::audio_summary(&app, &card());
    assert_eq!(
        summary,
        DeviceAudioSummary::DeviceAudio(CARD_INPUT_NAME.to_owned())
    );
    assert_eq!(
        summary.text(),
        "Device audio (Digital Audio Interface (USB Video))"
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(rig.room.screen().is_none(), "nothing published");
    assert!(rig.room.video_frames().is_empty(), "nothing sent");
    assert!(!rig.line_input_open(), "the preview has no sound");
    let opened = rig.cameras.opened();

    // ---- "Stream": the stream quality's mode, a motion share, the card's sound --------------
    rig.act(UserAction::StartScreenShare(SourceChoice::Device(card())))
        .await;
    let app = rig.wait_for("the card is streamed", card_share).await;
    assert_eq!(
        rig.cameras.opened(),
        opened,
        "the preview's capture was kept"
    );
    // No entitlement on the devserver: the stream is held to 720p30, and the card's 720p
    // mode (NV12, uncompressed) is chosen for it, not 4K scaled down.
    let running = rig.cameras.running_mode().expect("the card is open");
    assert_eq!(
        (running.layout, running.width, running.height),
        (PixelLayout::Nv12, 1280, 720)
    );
    assert_eq!(
        rig.cameras.running_target(),
        Some(CameraTarget {
            width: 1280,
            height: 720,
            fps: 30,
        })
    );
    let app = if app.voice.streams.device.mode.is_some() {
        app
    } else {
        rig.wait_for("the device's mode", |app| {
            app.voice.streams.device.mode.is_some()
        })
        .await
    };
    assert_eq!(
        app.voice.streams.device.mode,
        Some(DeviceMode {
            width: 1280,
            height: 720,
            fps: 30,
        }),
        "what the card delivers: its 720p mode, paced to the stream's rate"
    );
    let screen = rig.room.screen().expect("the share's publication");
    assert!(screen.motion, "published as a motion share");
    assert!(screen.audio_sid.is_some(), "with its sound track");
    poll("frames reach the room and the own tile", || {
        !rig.room.video_frames().is_empty() && bus.get(&VideoKey::LocalCapture).is_some()
    })
    .await;
    assert!(
        bus.get(&VideoKey::DevicePreview).is_none(),
        "the preview's key is gone once live"
    );
    let app = rig
        .wait_for("the line input delivers from the card's input", |app| {
            matches!(&app.voice.streams.device.line_input,
                LineInput::Open { device, .. } if device.0 == CARD_INPUT)
        })
        .await;
    assert_eq!(
        device::audio_summary(&app, &card()).text(),
        "Device audio (Digital Audio Interface (USB Video))",
        "the summary while live"
    );
    rig.hears_the_card("streaming").await;
    // Unprocessed: the half-scale tones arrive at about their level (no gain, no gate).
    let sound = rig.share_sound(500).await;
    let peak = sound.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
    assert!(
        (14_000..=18_500).contains(&peak),
        "the card at its own level: peak {peak}"
    );

    // A watcher.
    rig.handle
        .voice_script()
        .expect("a devserver")
        .trigger("hedy-watches-charlie")
        .expect("hedy watches");
    rig.wait_for("hedy is counted as a viewer", |app| {
        own_stream(app).is_some_and(|row| row.viewers == [HEDY])
    })
    .await;

    // ---- another "Audio device", then "Device audio only" again -----------------------------
    rig.setting(VoiceSettingChange::DeviceAudioInput(Some(
        MICROPHONE.to_owned(),
    )))
    .await;
    let app = rig
        .wait_for("the line input on the microphone's device", |app| {
            matches!(&app.voice.streams.device.line_input,
                LineInput::Open { device, .. } if device.0 == MICROPHONE)
        })
        .await;
    assert_eq!(
        device::audio_summary(&app, &card()),
        DeviceAudioSummary::Microphone(MICROPHONE_NAME.to_owned())
    );
    poll("the card's input closed", || {
        !rig.audio
            .open_devices(Direction::Input)
            .iter()
            .any(|device| device == CARD_INPUT)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let sound = rig.share_sound(500).await;
    assert!(
        card_tones(&sound, 2) < 1e-4,
        "the card's tones left the share with its input"
    );
    assert!(card_share(&rig.app()), "the share goes on");
    rig.setting(VoiceSettingChange::DeviceAudioInput(None))
        .await;
    rig.wait_for("the line input on the card's input again", |app| {
        matches!(&app.voice.streams.device.line_input,
            LineInput::Open { device, .. } if device.0 == CARD_INPUT)
    })
    .await;
    rig.hears_the_card("its input again").await;

    // ---- "Listen to this device": on, then off -----------------------------------------------
    let before = rig.played(300, 600).await;
    assert!(
        card_tones(&before, 2) < 1e-4,
        "not heard locally by default"
    );
    rig.setting(VoiceSettingChange::DeviceAudioMonitor(true))
        .await;
    let monitored = rig.played(500, 1000).await;
    assert!(
        card_on_both_sides(&monitored),
        "heard locally, in stereo: 440 Hz {:.5} / 880 Hz {:.5}",
        tone_power(&monitored, 2, 0, LEFT_HZ),
        tone_power(&monitored, 2, 1, RIGHT_HZ)
    );
    rig.setting(VoiceSettingChange::DeviceAudioMonitor(false))
        .await;
    let after = rig.played(500, 600).await;
    assert!(card_tones(&after, 2) < 1e-4, "and no longer");
    rig.hears_the_card("monitoring changes nothing for the watchers")
        .await;

    // ---- no picture (no signal, HDCP): the notice, still live; back by itself --------------
    rig.cameras.stall();
    let app = rig
        .wait_for("the no-picture notice", device::no_picture)
        .await;
    assert!(card_share(&app), "the share stays live");
    assert_eq!(rig.cameras.open_now(), 1, "the card stays open");
    rig.cameras.resume();
    rig.wait_for("the picture is back", |app| !device::no_picture(app))
        .await;
    let sent = rig.room.video_frames().len();
    poll("frames reach the room again", || {
        rig.room.video_frames().len() > sent + 3
    })
    .await;

    // ---- "Change stream" to a screen, then back to the card ---------------------------------
    rig.act(UserAction::OpenScreenSharePicker { switch: true })
        .await;
    rig.wait_for("the switch picker", |app| {
        app.voice.streams.outgoing == GoLive::Picking { switch: true }
            && app.voice.streams.capture_sources.is_some()
    })
    .await;
    let screen_source = SourceChoice::Source("screen:0".to_owned());
    rig.act(UserAction::ChangeScreenShareSource(screen_source.clone()))
        .await;
    rig.wait_for("the screen is streamed", |app| {
        live_from(app, &screen_source)
    })
    .await;
    poll("the card closed", || rig.cameras.open_now() == 0).await;
    poll("its sound closed", || !rig.line_input_open()).await;
    assert_eq!(rig.app().voice.streams.device.line_input, LineInput::Closed);
    assert!(rig.room.screen().is_some(), "still streaming");

    rig.act(UserAction::OpenDevicePicker { switch: true }).await;
    rig.wait_for("the Devices picker, switching", |app| {
        app.voice.streams.outgoing == GoLive::Picking { switch: true }
    })
    .await;
    rig.act(UserAction::PreviewShareDevice(Some(card()))).await;
    poll("the card previewed", || rig.cameras.open_now() == 1).await;
    rig.act(UserAction::ChangeScreenShareSource(SourceChoice::Device(
        card(),
    )))
    .await;
    rig.wait_for("the card is streamed again", card_share).await;
    rig.wait_for("its sound again", |app| {
        matches!(&app.voice.streams.device.line_input,
            LineInput::Open { device, .. } if device.0 == CARD_INPUT)
    })
    .await;
    assert_eq!(rig.cameras.open_now(), 1);
    rig.hears_the_card("back from the screen").await;

    // ---- the card as the camera while it streams: refused, nothing opened -------------------
    // (The camera's "Default" is the first device: the card.)
    let opened = rig.cameras.opened();
    rig.camera_action(CameraAction::SelectDevice(card())).await;
    rig.camera_action(CameraAction::Toggle).await;
    let app = rig
        .wait_for("the camera refuses the streamed device", |app| {
            app.voice.camera.notice == Some(CameraNotice::DeviceStreamed)
        })
        .await;
    assert_eq!(
        app.voice.camera.notice.map(CameraNotice::view),
        Some(NoticeView::Toast(DEVICE_STREAMED.to_owned()))
    );
    assert_eq!(
        DEVICE_STREAMED,
        "This device is being streamed. Stop the stream to use it as your camera."
    );
    assert!(!app.voice.camera.is_on());
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(rig.cameras.opened(), opened, "nothing opened");
    assert_eq!(rig.cameras.open_now(), 1);
    assert!(card_share(&rig.app()), "the share goes on");
    rig.act(UserAction::DismissVoiceError).await;

    // ---- the webcam as the camera beside the card --------------------------------------------
    rig.camera_action(CameraAction::SelectDevice(webcam()))
        .await;
    rig.camera_action(CameraAction::Toggle).await;
    rig.wait_for("the webcam is the live camera", camera_live)
        .await;
    poll("both devices open", || rig.cameras.open_now() == 2).await;
    poll("the camera is published", || rig.room.camera().is_some()).await;
    assert!(card_share(&rig.app()), "the share goes on");

    // Choosing the card for the camera while it is on: the camera goes off with the
    // sentence, the card's share is untouched.
    rig.camera_action(CameraAction::SelectDevice(card())).await;
    let app = rig
        .wait_for("the camera turned off by the refusal", |app| {
            !app.voice.camera.is_on()
                && app.voice.camera.notice == Some(CameraNotice::DeviceStreamed)
        })
        .await;
    assert!(card_share(&app));
    poll("only the card open", || rig.cameras.open_now() == 1).await;
    rig.act(UserAction::DismissVoiceError).await;
    rig.camera_action(CameraAction::SelectDevice(webcam()))
        .await;
    rig.camera_action(CameraAction::Toggle).await;
    rig.wait_for("the webcam is the live camera again", camera_live)
        .await;
    poll("both devices open", || rig.cameras.open_now() == 2).await;

    // ---- the webcam in the Devices list while it is the camera: disabled ---------------------
    rig.act(UserAction::OpenDevicePicker { switch: true }).await;
    let app = rig
        .wait_for("the Devices picker, switching", |app| {
            app.voice.streams.outgoing == GoLive::Picking { switch: true }
        })
        .await;
    let listed: Vec<(String, bool)> = device::devices(&app)
        .into_iter()
        .map(|item| (item.name, item.in_use_as_camera))
        .collect();
    assert_eq!(
        listed,
        [
            (CARD_NAME.to_owned(), false),
            (WEBCAM_NAME.to_owned(), true)
        ],
        "the camera's device is disabled"
    );
    assert_eq!(device::IN_USE_AS_CAMERA, "In use as your camera");
    let opened = rig.cameras.opened();
    rig.act(UserAction::PreviewShareDevice(Some(webcam())))
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        rig.cameras.opened(),
        opened,
        "the camera's device is not previewed"
    );
    assert_eq!(rig.cameras.open_now(), 2);
    assert_eq!(rig.app().voice.streams.device.preview, None);
    rig.act(UserAction::CloseScreenSharePicker).await;
    rig.wait_for("back to the card's share", card_share).await;

    // ---- the card's sound unplugged: the share goes on silent; plugged back: heard again ----
    rig.audio.unplug(Direction::Input, CARD_INPUT);
    let app = rig
        .wait_for("the sound's loss is told", |app| {
            app.voice.streams.device.notice == Some(DeviceNotice::AudioDisconnected)
        })
        .await;
    assert_eq!(DeviceNotice::AudioDisconnected.text(), AUDIO_DISCONNECTED);
    assert!(card_share(&app), "the share goes on");
    assert_eq!(app.voice.streams.device.line_input, LineInput::Closed);
    assert!(!rig.line_input_open());
    let sent = rig.room.video_frames().len();
    poll("the picture goes on", || {
        rig.room.video_frames().len() > sent + 3
    })
    .await;
    rig.act(UserAction::DismissVoiceError).await;
    plug_card_input(&rig.audio);
    rig.wait_for("the line input opens again on the card's input", |app| {
        matches!(&app.voice.streams.device.line_input,
            LineInput::Open { device, .. } if device.0 == CARD_INPUT)
    })
    .await;
    rig.hears_the_card("plugged back").await;

    // The microphone's track carried none of the card's sound all along, and is as it was.
    let mic = rig.room.mic_frames();
    let channels = usize::from(mic.first().map_or(1, |frame| frame.channels));
    assert!(
        card_tones(&interleaved(&mic), channels) < 1e-6,
        "no card sound in the microphone"
    );
    assert_eq!(rig.room.mic_muted(), mic_muted, "the microphone untouched");

    // The telltales of what was captured, for the search at the end.
    let (_, frame) = bus.get(&VideoKey::LocalCapture).expect("a frame");
    let needle = frame_telltale(&frame);
    let audio = rig.room.screen_audio_frames();
    let (sound_bytes, sound_printed) = sample_telltale(&audio[audio.len() - 10].samples);

    // ---- the card unplugged: the share ends, the card and its sound closed ------------------
    rig.cameras.unplug(CARD);
    rig.wait_for("the share ended", idle).await;
    poll("the card closed, the webcam open", || {
        rig.cameras.open_now() == 1
    })
    .await;
    poll("the sound closed", || !rig.line_input_open()).await;
    poll("the share is unpublished", || rig.room.screen().is_none()).await;
    poll("the own tile's frames left the bus", || {
        bus.get(&VideoKey::LocalCapture).is_none()
    })
    .await;
    let app = rig
        .wait_for("the card left the list", |app| {
            device::devices(app).len() == 1
        })
        .await;
    assert_eq!(app.voice.streams.device.line_input, LineInput::Closed);
    assert!(camera_live(&app), "the webcam stays on");

    // ---- quit (the tray's "Quit", then the shutdown the window does) -------------------------
    rig.tray().emit(TrayEvent::Item(TrayAction::Quit));
    let Rig {
        handle,
        cameras,
        audio,
        record_dir,
        ..
    } = rig;
    tokio::time::timeout(STEP, handle.shutdown())
        .await
        .expect("the shutdown ends");
    assert_eq!(cameras.open_now(), 0, "every device closed");
    assert!(
        !audio
            .open_devices(Direction::Input)
            .iter()
            .any(|device| device == CARD_INPUT || device == MICROPHONE),
        "no line input open"
    );

    // ---- the log and the recording: no frame or sample bytes, no video id, no token ---------
    let printed = format!("{needle:?}");
    let printed = printed
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_owned();
    let log = logs()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let text = String::from_utf8_lossy(&log);
    for line in [
        "screen share: capture device mode chosen",
        "stream sound: line input opened",
    ] {
        assert!(
            text.contains(line),
            "the test saw the runtime's log: {line}"
        );
    }
    let recorded = files_under(&record_dir);
    assert!(!recorded.is_empty(), "the session was recorded");
    let everything = std::iter::once((PathBuf::from("the log"), log.clone())).chain(recorded);
    for (path, bytes) in everything {
        let where_ = path.display();
        let text = String::from_utf8_lossy(&bytes);
        assert!(!contains(&bytes, &needle), "no frame bytes in {where_}");
        assert!(
            !text.contains(&printed),
            "no printed frame bytes in {where_}"
        );
        assert!(
            !contains(&bytes, &sound_bytes),
            "no sample bytes in {where_}"
        );
        assert!(
            !text.contains(&sound_printed),
            "no printed samples in {where_}"
        );
        // The virtual sound card names an input by its id, so the log names the line input
        // by its id here; the video devices are logged by their hash only.
        for id in [CARD, WEBCAM] {
            assert!(!text.contains(id), "no video device id in {where_}");
        }
        assert!(!text.contains(&token), "no token in {where_}");
    }
}
