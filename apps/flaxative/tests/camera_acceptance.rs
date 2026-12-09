//! Camera acceptance (Camera plan, Task 21): one session of the whole client, end to end, on
//! the in-process `DevServer` playing `fixtures/scenarios/camera.toml`, with the fake camera
//! (`flaxative_capture::camera::fake`: two scripted cameras drawing the camera test pattern) in
//! place of a camera, the scripted `FakeRoom` in place of LiveKit, the virtual `NullHost` in
//! place of the sound card, the fake screen capture and a `FakeTray`. No device, no window, no
//! LiveKit server: nothing here can open a real camera.
//!
//! login → refused outside a call → join (nothing opened) → ada's camera shown, disabled
//! locally and back, hidden with the call view → the preview → "Turn on camera" → mirror off
//! and on → 480p → another device → a screen share beside it → the shortcut off and on →
//! the device lost → Gaming (no STREAM) → the camera cap (the gateway's refusal, then the
//! tooltips) → `Busy` and `NotAllowed` → the window hidden with the camera on (tray) → leave
//! with the camera on → STREAM taken away while live → a DM call → shut down with a room that
//! does not answer. Every step is asserted on the published snapshots (the selectors the
//! views draw), on the fake camera's counters, on the fake room, on the tray and on the op 4s
//! the client sent (`--record`); at the end the log and the recording are searched for frame
//! bytes, device ids and the token.
//!
//! What this cannot cover (a real camera, a real LiveKit server, an Electron peer, Windows)
//! is Charles's checklist in `docs/acceptance/camera.md`.
//!
//! `camera_backgrounds_end_to_end` (camera backgrounds plan Task 15) walks the backgrounds
//! the same way, with a fake segmenter (a disc in the middle of the picture) in place of the
//! model: the preview → "Blur" → "Turn on camera" (the room never gets the pattern's sharp
//! edge outside the person, and gets the person intact and unmirrored) → a still picture
//! uploaded while live → a restart on the same profile → the shortcut turns the camera on
//! with the picture from the room's first frame. Its checklist is
//! `docs/acceptance/camera-backgrounds.md`. The two scenarios run one after the other
//! ([`serial`]): both are timed and both read the shared log.

#![cfg(feature = "devserver")]

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use flaxative::camera_rt::SegmenterFactory;
use flaxative::shell_rt::{ShellPlatform, TrayFactory};
use flaxative::{
    AppSnapshot, CameraBackend, CaptureBackend, Config, Handle, Runtime, VoiceBackend,
};
use flaxative_audio::{NullControl, NullHost};
use flaxative_camera_fx::segment::{SegmentError, Segmenter};
use flaxative_capture::camera::fake::FakeCameraControl;
use flaxative_capture::camera::{
    CameraChoice, CameraError, CameraTarget as CaptureTarget, default_camera, forbidden,
};
use flaxative_capture::fake::FakeCaptureControl;
use flaxative_core::chat::port::{FileRef, FileSource};
use flaxative_core::selectors::{voice_channel_participants, voice_status};
use flaxative_core::shell::tray::CAMERA_ON_SUFFIX;
use flaxative_core::shell::{
    ShellEvent, ShortcutAction, ShortcutEvent, TrayAction, TrayAvailability, TrayItem, TrayModel,
    WindowRequest,
};
use flaxative_core::voice::camera::backgrounds::BackgroundAction;
use flaxative_core::voice::camera::limits::{
    CameraSurface, NO_CAMERA_PERMISSION, TURN_OFF_CAMERA, TURN_ON_CAMERA, WAITING_FOR_CONNECTION,
    camera_button_on, camera_limit_reached, cameras_off_above,
};
use flaxative_core::voice::camera::own::{
    CAMERA_DISCONNECTED, CAMERA_IN_USE, PERMISSION_REQUIRED, permission_required_body,
};
use flaxative_core::voice::camera::params;
use flaxative_core::voice::camera::{
    CameraAction, CameraButtonState, CameraDisabled, CameraLayers, CameraNotice, CameraVideoKey,
    Indication, NoticeView, OwnCamera, OwnCapture, TileCamera, camera_button, device_hash,
    indication, tile_camera,
};
use flaxative_core::voice::settings::CameraBackground;
use flaxative_core::voice::stream::GoLive;
use flaxative_core::voice::stream::entitlement::QualityEntitlement;
use flaxative_core::voice::{
    CameraResolution, DeviceId, SourceChoice, TrackSource, VoiceConnection, VoiceSettingChange,
};
use flaxative_core::{App, Auth, CoreEvent, ShellAction, UserAction};
use flaxative_platform::Paths;
use flaxative_platform::tray::{FakeTray, TrayEvent};
use flaxative_video::pattern::is_mirrored;
use flaxative_video::{FrameData, VideoFrame, VideoKey};
use flaxative_voice::{FakeCall, FakeRoom, FakeRoomControl};
use fluxer_proto::Snowflake;
use secrecy::ExposeSecret;
use serde_json::Value;
use tokio::sync::mpsc;

/// The "Forked" guild of `fixtures/gateway/camera_ready.json`.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Its voice channel "Hangout", where ada and grace have their camera on.
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// Its voice channel "Gaming", whose @everyone overwrite denies STREAM.
const GAMING: Snowflake = Snowflake(1_554_245_927_860_961_282);
/// The DM with ada.
const ADA_DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// The signed-in user.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const ADA_CONNECTION: &str = "amber-kestrel";
const ADA_IDENTITY: &str = "user_1554240000000000002_amber-kestrel";
const ADA_CAMERA: &str = "TR_ada_camera";
/// The fake camera's two devices.
const INTEGRATED: &str = "fake:integrated";
const USB: &str = "fake:usb";
const STEP: Duration = Duration::from_secs(30);

/// One scenario at a time: both are timed (sounds, frames) and both read the shared log.
async fn serial() -> tokio::sync::MutexGuard<'static, ()> {
    static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    SERIAL.lock().await
}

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
    camera: FakeCameraControl,
    tray: Arc<Mutex<Option<FakeTray>>>,
    record_dir: PathBuf,
    _dir: Option<tempfile::TempDir>,
}

impl Rig {
    fn start() -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut rig = Self::launch(
            &dir.path().join("home"),
            dir.path().join("record"),
            None,
            false,
        );
        rig._dir = Some(dir);
        rig
    }

    /// The whole client over the profile under `home`, whose settings file it reads at start
    /// and writes on every change (`Runtime::with_devserver_settings`), so that a test can
    /// start it again; recording into `record_dir`, with `segmenter` making the background
    /// effect's segmenter.
    fn start_in(home: &Path, record_dir: PathBuf, segmenter: SegmenterFactory) -> Self {
        Self::launch(home, record_dir, Some(segmenter), true)
    }

    fn launch(
        home: &Path,
        record_dir: PathBuf,
        segmenter: Option<SegmenterFactory>,
        keep_settings: bool,
    ) -> Self {
        logs();
        let (room, room_control) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        let voice = VoiceBackend::paced_null(room, host, audio.clone());
        let camera = FakeCameraControl::new();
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
            devserver: Some("camera".to_owned()),
            record: Some(record_dir.clone()),
            ..Config::default()
        };
        let mut runtime = Runtime::new(config, Paths::under(home))
            .with_voice_backend(voice)
            .with_capture_backend(CaptureBackend::fake(FakeCaptureControl::new()))
            .with_camera_backend(CameraBackend::fake(camera.clone()))
            .with_shell(shell);
        if let Some(segmenter) = segmenter {
            runtime = runtime.with_segmenter_factory(segmenter);
        }
        if keep_settings {
            runtime = runtime.with_devserver_settings();
        }
        let (events, _applied, handle) = runtime.start();
        Self {
            events,
            handle,
            room: room_control,
            audio,
            camera,
            tray,
            record_dir,
            _dir: None,
        }
    }

    async fn act(&self, action: UserAction) {
        self.send(CoreEvent::User(action)).await;
    }

    async fn send(&self, event: CoreEvent) {
        self.events
            .send(event)
            .await
            .expect("the runtime is running");
    }

    async fn camera_action(&self, action: CameraAction) {
        self.act(UserAction::Camera(action)).await;
    }

    /// The "Toggle camera" shortcut pressed, as a global shortcut back end reports it.
    async fn shortcut(&self) {
        self.send(CoreEvent::Shell(ShellEvent::Shortcut(ShortcutEvent {
            action: ShortcutAction::VoiceToggleCamera,
            pressed: true,
        })))
        .await;
        self.send(CoreEvent::Shell(ShellEvent::Shortcut(ShortcutEvent {
            action: ShortcutAction::VoiceToggleCamera,
            pressed: false,
        })))
        .await;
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

    /// Runs a scripted step of the scenario.
    fn trigger(&self, step: &str) {
        self.handle
            .voice_script()
            .expect("a devserver")
            .trigger(step)
            .unwrap_or_else(|error| panic!("step {step}: {error}"));
    }

    /// Every op 4 the client sent so far, in order.
    fn op4s(&self) -> Vec<Value> {
        sent_op4s(&self.record_dir)
    }

    /// The camera publications the room was asked for so far.
    fn publish_calls(&self) -> usize {
        self.room
            .calls()
            .iter()
            .filter(|call| matches!(call, FakeCall::PublishCamera { .. }))
            .count()
    }

    fn tray_model(&self) -> Option<TrayModel> {
        self.tray
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(FakeTray::last)
    }

    fn tray(&self) -> FakeTray {
        self.tray
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .expect("a tray was made")
    }

    /// Waits until the fake camera is closed.
    async fn closed(&self, after: &str) {
        poll(&format!("the camera closed after {after}"), || {
            self.camera.open_now() == 0
        })
        .await;
    }

    /// Joins `channel_id` of the guild and waits until the room is joined there.
    async fn join(&self, channel_id: Snowflake) -> AppSnapshot {
        self.act(UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id,
        })
        .await;
        self.wait_for("connected", |app| connected_to(app, channel_id))
            .await
    }

    /// The shortcut turns the camera on (without the preview) and the room publishes it.
    async fn shortcut_on(&self) -> AppSnapshot {
        self.shortcut().await;
        self.wait_for("the camera is live", live).await
    }

    /// Lets the chimes (and whatever else plays) end, then forgets what was played.
    async fn quiet_output(&self) {
        tokio::time::sleep(Duration::from_millis(2500)).await;
        self.audio.take_output();
    }

    /// The peak of what the loudspeaker played in the next 600 ms.
    async fn played_peak(&self) -> f32 {
        tokio::time::sleep(Duration::from_millis(600)).await;
        peak(&self.audio.take_output())
    }

    /// Asserts that the camera stays closed and off for a while.
    async fn nothing_opens(&self, what: &str, opened: u64) {
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(self.camera.opened(), opened, "{what}: nothing opened");
        assert_eq!(self.camera.open_now(), 0, "{what}: nothing open");
        assert!(
            !self.app().voice.camera.is_on(),
            "{what}: the camera is off"
        );
    }
}

fn logged_in(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. }) && app.guilds.by_id.contains_key(&GUILD)
}

fn connected_to(app: &App, channel_id: Snowflake) -> bool {
    matches!(&app.voice.connection, VoiceConnection::Connected { target, .. } if target.channel_id == channel_id)
}

fn live(app: &App) -> bool {
    matches!(app.voice.camera.own, OwnCamera::Live { .. })
}

fn off(app: &App) -> bool {
    app.voice.camera.own == OwnCamera::Off
}

fn sharing(app: &App) -> bool {
    matches!(
        app.voice.streams.outgoing,
        GoLive::Live {
            video_sid: Some(_),
            ..
        }
    )
}

/// The control bar's camera button, or the voice panel's.
fn button(app: &App, surface: CameraSurface) -> (CameraButtonState, String) {
    let button = camera_button_on(app, surface);
    (button.state, button.tooltip)
}

/// The users other than this one with their camera on in Hangout.
fn others_on_camera(app: &App) -> usize {
    let mut users: Vec<Snowflake> = voice_channel_participants(app, HANGOUT)
        .into_iter()
        .filter(|row| row.video && row.user_id != CHARLIE)
        .map(|row| row.user_id)
        .collect();
    users.sort_unstable();
    users.dedup();
    users.len()
}

fn own_connection(app: &App) -> String {
    app.voice
        .connection
        .connection_id()
        .expect("a connection")
        .to_owned()
}

fn has_turn_off_row(model: &TrayModel) -> bool {
    model.menu.iter().any(|item| {
        matches!(
            item,
            TrayItem::Action {
                action: TrayAction::TurnOffCamera,
                ..
            }
        )
    })
}

fn sent_op4s(record_dir: &Path) -> Vec<Value> {
    let Ok(text) = std::fs::read_to_string(record_dir.join("gateway.jsonl")) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|line| line["dir"] == "send" && line["frame"]["op"] == 4)
        .map(|line| line["frame"]["d"].clone())
        .collect()
}

fn says_video(op4: &Value) -> bool {
    op4["self_video"] == Value::Bool(true)
}

fn peak(samples: &[i16]) -> f32 {
    samples
        .iter()
        .map(|sample| f32::from(*sample).abs())
        .fold(0.0, f32::max)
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

/// A run of the camera pattern's luma bytes across an edge, from the middle row of `frame`:
/// what a frame written somewhere would contain.
fn telltale(frame: &VideoFrame) -> Vec<u8> {
    let FrameData::I420 { y, strides, .. } = &frame.data else {
        panic!("camera frames are I420");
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

/// Waits until the room has received `more` camera frames after the first `from`, then
/// checks that none of them is mirrored.
async fn room_frames_unmirrored(room: &FakeRoomControl, from: usize, more: usize, what: &str) {
    poll(&format!("camera frames reach the room ({what})"), || {
        room.camera_frames().len() >= from + more
    })
    .await;
    for frame in &room.camera_frames()[from..] {
        assert_eq!(
            is_mirrored(frame),
            Some(false),
            "the room gets the camera unmirrored ({what})"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn camera_session_end_to_end() {
    let _serial = serial().await;
    let rig = Rig::start();

    // ---- login: ada's camera icon, the fake's two cameras listed, none opened --------------
    let app = rig
        .wait_for("login, READY and the camera list", |app| {
            logged_in(app) && app.machine.voice.camera_devices.len() == 2
        })
        .await;
    let names: Vec<&str> = app
        .machine
        .voice
        .camera_devices
        .iter()
        .map(|device| device.name.as_str())
        .collect();
    assert_eq!(names, ["Integrated Camera", "USB Camera"]);
    assert_eq!(rig.camera.opened(), 0, "listing opens nothing");
    let ada_row = voice_channel_participants(&app, HANGOUT)
        .into_iter()
        .find(|row| row.user_id == ADA)
        .expect("ada is in Hangout");
    assert!(ada_row.video, "ada's row shows the camera icon");
    let token = app
        .session
        .token()
        .expect("a token")
        .expose_secret()
        .to_owned();
    assert!(token.len() >= 8, "a token worth looking for");

    // ---- outside a call: refused -----------------------------------------------------------
    assert_eq!(
        button(&app, CameraSurface::ControlBar),
        (
            CameraButtonState::Disabled(CameraDisabled::NotConnected),
            WAITING_FOR_CONNECTION.to_owned()
        )
    );
    rig.shortcut().await;
    rig.camera_action(CameraAction::TurnOn).await;
    rig.nothing_opens("outside a call", 0).await;

    // ---- join Hangout: nothing opened ------------------------------------------------------
    let app = rig.join(HANGOUT).await;
    rig.nothing_opens("joining", 0).await;
    assert_eq!(
        button(&app, CameraSurface::ControlBar),
        (CameraButtonState::Off, TURN_ON_CAMERA.to_owned())
    );
    assert!(rig.op4s().iter().all(|op4| !says_video(op4)));

    // ---- ada's camera: received while shown ------------------------------------------------
    rig.room.add_participant(ADA_IDENTITY);
    rig.room
        .publish_track(ADA_IDENTITY, ADA_CAMERA, TrackSource::Camera);
    // ada's camera sends a frame every 50 ms; the room delivers them only while subscribed.
    let feeder = {
        let room = rig.room.clone();
        tokio::spawn(async move {
            loop {
                room.play_video(ADA_IDENTITY, ADA_CAMERA, 64, 36, 1);
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
    };
    let ada_key = VideoKey::Remote {
        sid: ADA_CAMERA.to_owned(),
    };
    let ada_video = TileCamera::Video {
        key: CameraVideoKey::Remote {
            sid: ADA_CAMERA.to_owned(),
        },
        mirrored: false,
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        !rig.room.is_subscribed(ADA_IDENTITY, ADA_CAMERA),
        "not received before the call view shows it"
    );
    rig.camera_action(CameraAction::SetShown(vec![ADA_CONNECTION.to_owned()]))
        .await;
    poll("ada's camera is subscribed", || {
        rig.room.is_subscribed(ADA_IDENTITY, ADA_CAMERA)
    })
    .await;
    let bus = rig.handle.frame_bus();
    poll("ada's frames on the bus", || bus.get(&ada_key).is_some()).await;
    rig.wait_for("ada's tile shows her video", |app| {
        tile_camera(app, ADA_CONNECTION) == ada_video
    })
    .await;

    // ---- "Disable video locally": unsubscribed at once, and back ---------------------------
    let asked = Instant::now();
    rig.camera_action(CameraAction::SetDisabledLocally {
        connection_id: ADA_CONNECTION.to_owned(),
        disabled: true,
    })
    .await;
    poll("ada's camera is unsubscribed", || {
        !rig.room.is_subscribed(ADA_IDENTITY, ADA_CAMERA)
    })
    .await;
    assert!(
        asked.elapsed() < flaxative_core::voice::camera::CAMERA_UNSUBSCRIBE_GRACE,
        "disabling does not wait for the grace"
    );
    rig.wait_for("ada's tile is disabled locally", |app| {
        tile_camera(app, ADA_CONNECTION) == TileCamera::DisabledLocally
    })
    .await;
    rig.camera_action(CameraAction::SetDisabledLocally {
        connection_id: ADA_CONNECTION.to_owned(),
        disabled: false,
    })
    .await;
    poll("ada's camera is subscribed again", || {
        rig.room.is_subscribed(ADA_IDENTITY, ADA_CAMERA)
    })
    .await;
    rig.wait_for("ada's tile shows her video again", |app| {
        tile_camera(app, ADA_CONNECTION) == ada_video
    })
    .await;

    // ---- the call view hides: unsubscribed after the grace, not before ---------------------
    let hidden = Instant::now();
    rig.camera_action(CameraAction::SetShown(Vec::new())).await;
    tokio::time::sleep(Duration::from_millis(1000)).await;
    let still = rig.room.is_subscribed(ADA_IDENTITY, ADA_CAMERA);
    // Only conclusive while the grace has not run out since the hide was asked: a busy runner
    // may have slept past it.
    if hidden.elapsed() < flaxative_core::voice::camera::CAMERA_UNSUBSCRIBE_GRACE {
        assert!(still, "still received within the grace");
    }
    poll("ada's camera is unsubscribed after the grace", || {
        !rig.room.is_subscribed(ADA_IDENTITY, ADA_CAMERA)
    })
    .await;
    assert!(
        hidden.elapsed() >= flaxative_core::voice::camera::CAMERA_UNSUBSCRIBE_GRACE,
        "not before the grace"
    );
    poll("ada's frames left the bus", || bus.get(&ada_key).is_none()).await;

    // ---- the preview: the capture opens, nothing is published or announced -----------------
    rig.camera_action(CameraAction::OpenPreview).await;
    poll("the preview's frames on the bus", || {
        bus.get(&VideoKey::LocalCamera).is_some()
    })
    .await;
    assert_eq!(rig.camera.open_now(), 1);
    assert_eq!(rig.camera.opened(), 1);
    assert_eq!(
        rig.camera.running_device().as_deref(),
        Some(INTEGRATED),
        "the system default is the first camera"
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    let app = rig.app();
    assert_eq!(app.voice.camera.own, OwnCamera::Previewing { error: None });
    assert!(rig.room.camera().is_none(), "nothing published");
    assert!(rig.room.camera_frames().is_empty(), "nothing sent");
    assert!(
        rig.op4s().iter().all(|op4| !says_video(op4)),
        "the gateway is not told"
    );
    assert!(!voice_status(&app).expect("a status").self_video);
    let (_, preview_frame) = bus.get(&VideoKey::LocalCamera).expect("a preview frame");
    assert_eq!(
        is_mirrored(&preview_frame),
        Some(false),
        "the bus holds the camera as captured; only the widget mirrors"
    );
    let needle = telltale(&preview_frame);

    // ---- "Turn on camera": the same capture, publication, op 4, chime ----------------------
    rig.quiet_output().await;
    rig.room.hold_camera_publish();
    rig.camera_action(CameraAction::TurnOn).await;
    let app = rig
        .wait_for("the camera is starting", |app| {
            app.voice.camera.own == OwnCamera::Starting
        })
        .await;
    let status = voice_status(&app).expect("a status");
    assert!(status.self_video, "selfVideo from the moment it starts");
    let payload = serde_json::to_value(&status).expect("the payload serialises");
    assert_eq!(payload["selfVideo"], Value::Bool(true));
    poll("the publication is on its way", || rig.publish_calls() == 1).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        rig.op4s().iter().all(|op4| !says_video(op4)),
        "no self_video before the room confirms"
    );
    assert!(
        rig.played_peak().await < 1000.0,
        "no chime before the room confirms"
    );
    rig.room.release_camera_publish();
    let app = rig.wait_for("the camera is live", live).await;
    assert_eq!(rig.camera.opened(), 1, "the preview's capture was kept");
    assert_eq!(rig.camera.open_now(), 1);
    let published = rig.room.camera().expect("published");
    let OwnCapture::Open { width, height, fps } = app.voice.camera.capture() else {
        panic!("the capture delivers");
    };
    let expected = params::encode(
        CameraResolution::Medium,
        QualityEntitlement {
            higher_quality: false,
            bitrate_ceiling: 0,
            premium_exists: false,
        },
        published.codec,
        width,
        height,
        fps,
    );
    assert_eq!(published.encode, expected, "the preset's encoding");
    assert_eq!(published.encode.layers, params::layers(published.codec));
    assert_eq!(
        published.codec,
        params::codec(
            app.machine.voice.settings.video.preferred_video_codec,
            app.voice.streams.codecs.as_ref()
        ),
        "the preset's codec"
    );
    match &published.encode.layers {
        CameraLayers::Svc(mode) => assert_eq!(mode, params::SVC_MODE),
        CameraLayers::Simulcast | CameraLayers::Single => {}
    }
    poll("op 4 says self_video", || rig.op4s().iter().any(says_video)).await;
    let announced = rig
        .op4s()
        .into_iter()
        .find(says_video)
        .expect("an op 4 with the camera");
    for field in [
        "self_mute",
        "self_deaf",
        "self_stream",
        "viewer_stream_keys",
    ] {
        assert!(!announced[field].is_null(), "op 4 still carries {field}");
    }
    assert!(
        rig.played_peak().await > 1000.0,
        "the camera-on sound played"
    );
    assert!(voice_status(&rig.app()).expect("a status").self_video);
    poll("frames reach the room", || {
        !rig.room.camera_frames().is_empty()
    })
    .await;
    // The modal closes once the camera is on.
    rig.camera_action(CameraAction::ClosePreview).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(rig.camera.open_now(), 1, "the camera being on holds it");

    // ---- mirror off and on: the own tile follows, the room's frames never mirror -----------
    let own = own_connection(&rig.app());
    let own_video = |mirrored| TileCamera::Video {
        key: CameraVideoKey::LocalCamera,
        mirrored,
    };
    rig.wait_for("the own tile shows the camera, mirrored", |app| {
        tile_camera(app, &own) == own_video(true)
    })
    .await;
    room_frames_unmirrored(&rig.room, 0, 3, "mirror on").await;
    rig.act(UserAction::SetVoiceSetting(
        VoiceSettingChange::MirrorCamera(false),
    ))
    .await;
    rig.wait_for("the own tile is not mirrored", |app| {
        tile_camera(app, &own) == own_video(false)
    })
    .await;
    let from = rig.room.camera_frames().len();
    room_frames_unmirrored(&rig.room, from, 3, "mirror off").await;
    rig.act(UserAction::SetVoiceSetting(
        VoiceSettingChange::MirrorCamera(true),
    ))
    .await;
    rig.wait_for("the own tile is mirrored", |app| {
        tile_camera(app, &own) == own_video(true)
    })
    .await;
    let from = rig.room.camera_frames().len();
    room_frames_unmirrored(&rig.room, from, 3, "mirror on again").await;

    // ---- 480p: published anew with the preset's bitrate and layers (#997) -------------------
    let op4s_before = rig.op4s().len();
    rig.act(UserAction::SetVoiceSetting(
        VoiceSettingChange::CameraResolution(CameraResolution::Low),
    ))
    .await;
    poll("the capture runs at the low preset", || {
        rig.camera
            .running_target()
            .is_some_and(|target| (target.width, target.height, target.fps) == (640, 360, 20))
    })
    .await;
    poll("published again", || rig.publish_calls() == 2).await;
    poll("the new publication is the room's", || {
        rig.room
            .camera()
            .is_some_and(|camera| camera.sid != published.sid)
    })
    .await;
    let published = rig.room.camera().expect("published again");
    assert!(
        published.encode.width <= 640 && published.encode.height <= 360,
        "{:?}",
        published.encode
    );
    assert_eq!(
        published.encode.max_bitrate,
        params::encode(
            CameraResolution::Low,
            QualityEntitlement {
                higher_quality: false,
                bitrate_ceiling: 0,
                premium_exists: false,
            },
            published.codec,
            640,
            360,
            20,
        )
        .max_bitrate,
        "the 480p bitrate"
    );
    rig.wait_for("live on the new publication", live).await;
    assert!(
        rig.op4s().get(op4s_before..).is_none_or(|new| new
            .iter()
            .all(|op4| op4["self_video"] != Value::Bool(false))),
        "op 4 kept saying the camera is on"
    );
    assert_eq!(
        rig.camera.opened(),
        2,
        "the capture restarted in the new mode"
    );
    assert_eq!(rig.camera.open_now(), 1);

    // ---- another device: the capture restarts on it, the publication stays -----------------
    rig.camera_action(CameraAction::SelectDevice(DeviceId(USB.to_owned())))
        .await;
    poll("the capture reopened on the USB camera", || {
        rig.camera.running_device().as_deref() == Some(USB)
    })
    .await;
    assert_eq!(rig.camera.open_now(), 1, "one device open at a time");
    assert_eq!(
        rig.camera.opened(),
        3,
        "the old one closed, the new one opened"
    );
    let sent = rig.room.camera_frames().len();
    poll("frames of the USB camera reach the room", || {
        rig.room.camera_frames().len() > sent
    })
    .await;
    assert_eq!(
        rig.room.camera().map(|camera| camera.sid),
        Some(published.sid.clone()),
        "the same publication"
    );
    assert_eq!(rig.publish_calls(), 2, "not published again");

    // ---- a screen share beside it ----------------------------------------------------------
    rig.act(UserAction::OpenScreenSharePicker { switch: false })
        .await;
    rig.wait_for("the sources are listed", |app| {
        app.voice.streams.capture_sources.is_some()
    })
    .await;
    rig.act(UserAction::StartScreenShare(SourceChoice::Source(
        "screen:0".to_owned(),
    )))
    .await;
    rig.wait_for("the share is published", sharing).await;
    let screen = rig.room.screen().expect("the share's publication");
    assert_eq!(
        rig.room.camera().map(|camera| camera.sid),
        Some(published.sid.clone()),
        "both publications"
    );
    poll("the share's and the camera's frames on the bus", || {
        bus.get(&VideoKey::LocalCapture).is_some() && bus.get(&VideoKey::LocalCamera).is_some()
    })
    .await;

    // ---- the shortcut turns it off: capture closed, op 4 false, unpublished, chime ---------
    rig.quiet_output().await;
    let op4s_before = rig.op4s().len();
    rig.shortcut().await;
    rig.closed("the shortcut turned it off").await;
    rig.wait_for("the camera is off", off).await;
    poll("unpublished", || rig.room.camera().is_none()).await;
    poll("op 4 says the camera is off", || {
        rig.op4s().get(op4s_before..).is_some_and(|new| {
            new.iter()
                .any(|op4| op4["self_video"] == Value::Bool(false))
        })
    })
    .await;
    assert!(
        rig.played_peak().await > 1000.0,
        "the camera-off sound played"
    );
    poll("the own frame left the bus", || {
        bus.get(&VideoKey::LocalCamera).is_none()
    })
    .await;
    assert!(sharing(&rig.app()), "the share goes on");
    assert_eq!(
        rig.room.screen().as_ref(),
        Some(&screen),
        "the share untouched"
    );

    // ---- and on again, without the preview -------------------------------------------------
    let app = rig.shortcut_on().await;
    assert!(!app.voice.camera.preview_open(), "no preview");
    assert_eq!(rig.camera.open_now(), 1);
    assert_eq!(rig.camera.running_device().as_deref(), Some(USB));
    assert_eq!(
        rig.room.screen().as_ref(),
        Some(&screen),
        "the share untouched"
    );

    // ---- the device is lost: off, the toast, closed -----------------------------------------
    rig.camera.lose_device();
    rig.closed("the device was lost").await;
    let app = rig
        .wait_for("off with the disconnected notice", |app| {
            off(app) && app.voice.camera.notice == Some(CameraNotice::Disconnected)
        })
        .await;
    assert_eq!(
        app.voice.camera.notice.map(CameraNotice::view),
        Some(NoticeView::Toast(CAMERA_DISCONNECTED.to_owned()))
    );
    poll("unpublished", || rig.room.camera().is_none()).await;
    rig.act(UserAction::DismissVoiceError).await;

    // ---- Gaming: no STREAM, the button is disabled ------------------------------------------
    let opened = rig.camera.opened();
    let app = rig.join(GAMING).await;
    assert_eq!(
        button(&app, CameraSurface::ControlBar),
        (
            CameraButtonState::Disabled(CameraDisabled::NoPermission),
            NO_CAMERA_PERMISSION.to_owned()
        )
    );
    rig.shortcut().await;
    rig.nothing_opens("without STREAM", opened).await;

    // ---- back in Hangout: the camera cap -----------------------------------------------------
    rig.join(HANGOUT).await;
    // The shortcut turns the camera on while the room is slow to publish it; meanwhile 25
    // others turn theirs on: the op 4 that announces it is answered with the gateway's
    // VOICE_CAMERA_USER_LIMIT.
    rig.room.hold_camera_publish();
    let asked = rig.publish_calls();
    rig.shortcut().await;
    rig.wait_for("the camera is starting", |app| {
        app.voice.camera.own == OwnCamera::Starting
    })
    .await;
    poll("the publication is on its way", || {
        rig.publish_calls() > asked
    })
    .await;
    rig.trigger("fill-hangout-cameras");
    rig.wait_for("25 others on camera in Hangout", |app| {
        others_on_camera(app) >= 25
    })
    .await;
    rig.room.release_camera_publish();
    let app = rig
        .wait_for("the gateway refused the camera", |app| {
            off(app) && app.voice.camera.notice == Some(CameraNotice::CameraLimit)
        })
        .await;
    assert_eq!(
        app.voice.camera.notice.map(CameraNotice::view),
        Some(NoticeView::Toast(camera_limit_reached()))
    );
    rig.closed("the gateway's refusal").await;
    rig.act(UserAction::DismissVoiceError).await;
    let app = rig.app();
    assert_eq!(
        button(&app, CameraSurface::VoicePanel),
        (
            CameraButtonState::Disabled(CameraDisabled::CameraLimit),
            camera_limit_reached()
        ),
        "the cap tooltip"
    );
    assert_eq!(
        button(&app, CameraSurface::ControlBar),
        (
            CameraButtonState::Disabled(CameraDisabled::TooManyParticipants),
            cameras_off_above()
        ),
        "the control bar also counts the participants"
    );
    let opened = rig.camera.opened();
    rig.shortcut().await;
    rig.nothing_opens("at the cap", opened).await;
    rig.trigger("clear-hangout");
    rig.wait_for("the made-up members left", |app| {
        voice_channel_participants(app, HANGOUT).len() == 4
    })
    .await;

    // ---- Busy, then NotAllowed: each its message, off ---------------------------------------
    rig.camera.fail_next_start(CameraError::Busy);
    rig.shortcut().await;
    let app = rig
        .wait_for("in use", |app| {
            off(app) && app.voice.camera.notice == Some(CameraNotice::InUse)
        })
        .await;
    assert_eq!(
        app.voice.camera.notice.map(CameraNotice::view),
        Some(NoticeView::Toast(CAMERA_IN_USE.to_owned()))
    );
    assert_eq!(rig.camera.open_now(), 0);
    rig.act(UserAction::DismissVoiceError).await;
    rig.camera.fail_next_start(CameraError::NotAllowed);
    rig.shortcut().await;
    let app = rig
        .wait_for("not allowed", |app| {
            off(app) && app.voice.camera.notice == Some(CameraNotice::PermissionRequired)
        })
        .await;
    assert_eq!(
        app.voice.camera.notice.map(CameraNotice::view),
        Some(NoticeView::Modal {
            title: PERMISSION_REQUIRED,
            body: permission_required_body(),
        })
    );
    assert_eq!(rig.camera.open_now(), 0);
    assert!(rig.room.camera().is_none());
    rig.act(UserAction::DismissVoiceError).await;

    // ---- the window hidden with the camera on: the tray shows it and turns it off ----------
    rig.shortcut_on().await;
    rig.act(UserAction::Shell(ShellAction::Window(
        WindowRequest::Hidden,
    )))
    .await;
    poll("the tray shows the camera", || {
        rig.tray_model().is_some_and(|model| {
            has_turn_off_row(&model) && model.tooltip.ends_with(CAMERA_ON_SUFFIX)
        })
    })
    .await;
    let app = rig.app();
    assert!(
        app.voice.camera.is_on(),
        "hiding the window keeps the camera on"
    );
    assert_eq!(
        indication(&app, false, false),
        Some(Indication::Tray),
        "the tray is the indication"
    );
    let row = rig
        .tray_model()
        .and_then(|model| {
            model.menu.into_iter().find_map(|item| match item {
                TrayItem::Action {
                    label,
                    action: TrayAction::TurnOffCamera,
                    ..
                } => Some(label),
                _ => None,
            })
        })
        .expect("the row");
    assert_eq!(row, TURN_OFF_CAMERA);
    rig.tray().emit(TrayEvent::Item(TrayAction::TurnOffCamera));
    rig.closed("the tray turned it off").await;
    rig.wait_for("the camera is off", off).await;
    poll("the tray no longer shows the camera", || {
        rig.tray_model().is_some_and(|model| {
            !has_turn_off_row(&model) && !model.tooltip.ends_with(CAMERA_ON_SUFFIX)
        })
    })
    .await;
    rig.act(UserAction::Shell(ShellAction::Window(WindowRequest::Shown)))
        .await;

    // ---- leave with the camera on: closed ----------------------------------------------------
    rig.shortcut_on().await;
    rig.act(UserAction::LeaveVoice).await;
    rig.closed("leaving").await;
    rig.wait_for("the camera is off", off).await;

    // ---- STREAM taken away while live: off, no message ---------------------------------------
    rig.join(HANGOUT).await;
    rig.shortcut_on().await;
    rig.trigger("hangout-loses-stream");
    rig.closed("STREAM was taken away").await;
    let app = rig.wait_for("the camera is off", off).await;
    assert_eq!(app.voice.camera.notice, None, "no message");
    poll("unpublished", || rig.room.camera().is_none()).await;
    assert_eq!(
        button(&app, CameraSurface::ControlBar).0,
        CameraButtonState::Disabled(CameraDisabled::NoPermission)
    );

    // ---- a DM call: no permission needed -----------------------------------------------------
    rig.trigger("ada-calls");
    rig.wait_for("ada's call", |app| {
        app.voice.calls.by_channel.contains_key(&ADA_DM)
    })
    .await;
    rig.act(UserAction::AcceptCall(ADA_DM)).await;
    let app = rig
        .wait_for("in the DM call", |app| connected_to(app, ADA_DM))
        .await;
    assert_eq!(
        button(&app, CameraSurface::ControlBar),
        (CameraButtonState::Off, TURN_ON_CAMERA.to_owned())
    );
    let op4s_before = rig.op4s().len();
    rig.shortcut_on().await;
    poll("op 4 announces the camera in the DM", || {
        rig.op4s().get(op4s_before..).is_some_and(|new| {
            new.iter()
                .any(|op4| says_video(op4) && op4["guild_id"].is_null())
        })
    })
    .await;
    assert_eq!(camera_button(&rig.app()).state, CameraButtonState::On);

    // ---- shut down with the camera on and a room that does not answer ------------------------
    rig.shortcut().await;
    rig.closed("turning off in the DM").await;
    rig.wait_for("the camera is off", off).await;
    rig.room.hold_camera_publish();
    let asked = rig.publish_calls();
    rig.shortcut().await;
    rig.wait_for("the camera is starting", |app| {
        app.voice.camera.own == OwnCamera::Starting
    })
    .await;
    poll("the publication is on its way", || {
        rig.publish_calls() > asked
    })
    .await;
    assert_eq!(rig.camera.open_now(), 1);
    feeder.abort();
    let Rig {
        handle,
        camera,
        record_dir,
        ..
    } = rig;
    tokio::time::timeout(STEP, handle.shutdown())
        .await
        .expect("the shutdown does not wait for the room");
    assert_eq!(camera.open_now(), 0, "closed by the shutdown");

    // ---- the log and the recording: no frame bytes, no device id, no token -------------------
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
    assert!(
        text.contains("camera: capture started"),
        "the test saw the camera runtime's log"
    );
    assert!(
        text.contains(&device_hash(USB)),
        "the chosen device is logged as its hash"
    );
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
        for id in [INTEGRATED, USB] {
            assert!(!text.contains(id), "no device id in {where_}");
        }
        assert!(!text.contains(&token), "no token in {where_}");
    }
}

/// `cargo xtask ci` runs every test with `FLUXER_CAMERA_FORBID=1` (its own test,
/// `xtask/src/main.rs`, checks that it sets it): then this OS's real camera back end (V4L2 on
/// the Linux runner, Media Foundation on the Windows runner) refuses `start` before it opens
/// anything. Without the switch this test does nothing, so that it can never reach a camera.
#[test]
fn real_back_end_refuses_under_the_ci_switch() {
    let Some(refusal) = forbidden() else {
        eprintln!("skipped: FLUXER_CAMERA_FORBID is not set (cargo xtask ci sets it)");
        return;
    };
    let mut camera = default_camera();
    let result = camera.start(
        &CameraChoice::Default,
        CaptureTarget {
            width: 640,
            height: 360,
            fps: 30,
        },
        Box::new(|_| {}),
    );
    camera.stop();
    // Windows without Media Foundation (an N edition) and the other systems have no real
    // back end: their stand-in answers `Unsupported` with its own reason.
    assert!(
        matches!(&result, Err(CameraError::Unsupported(_))),
        "refused: {result:?}"
    );
    if cfg!(target_os = "linux") {
        assert_eq!(result, Err(refusal), "refused by the switch");
    }
}

/// #1580: under the same switch the runtime's own back end (`CameraBackend::system()`) does
/// not even list the host's cameras: it says it is unavailable, so the worker reports
/// `Failed(Unsupported)` as on a machine with no camera. Skipped without the switch.
#[test]
fn system_back_end_lists_nothing_under_the_ci_switch() {
    if forbidden().is_none() {
        eprintln!("skipped: FLUXER_CAMERA_FORBID is not set (cargo xtask ci sets it)");
        return;
    }
    let info = CameraBackend::system().info();
    assert!(info.devices.is_empty(), "no camera listed: {info:?}");
    assert!(info.backend.contains("forbidden"), "{info:?}");
}

// --- Camera backgrounds (camera backgrounds plan Task 15) ------------------------------------

/// A person in the middle of every frame: a disc of radius 80 in the model's 256 × 256
/// picture, whatever the frame shows (the real model is `the_real_segmenter_runs_end_to_end`
/// in `camera_backgrounds.rs`, and Charles's eyes).
struct DiscSegmenter;

impl Segmenter for DiscSegmenter {
    fn segment(&mut self, _input: &[f32], alphas: &mut [f32]) -> Result<(), SegmentError> {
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

fn disc_segmenter() -> SegmenterFactory {
    Arc::new(|| Ok(Box::new(DiscSegmenter) as Box<dyn Segmenter>))
}

/// The luma at `(x, y)`.
fn luma_at(frame: &VideoFrame, x: usize, y: usize) -> u8 {
    let FrameData::I420 {
        y: plane, strides, ..
    } = &frame.data
    else {
        panic!("camera frames are I420");
    };
    plane[y * strides[0] as usize + x]
}

/// Three places of the camera pattern (`flaxative_video::pattern`'s camera look, at the
/// frame's size): the left edge of the red marker, where it meets the dark ground (outside
/// the person); a point of the ground on the right (outside the person); the face's centre
/// (inside the person). Each as `(x, y)`.
struct Places {
    marker_edge: (usize, usize),
    ground: (usize, usize),
    face: (usize, usize),
}

fn places(frame: &VideoFrame) -> Places {
    let (w, h) = (frame.width as usize, frame.height as usize);
    let strip = (h / 4).max(1);
    let body = h - strip;
    // The marker's rows are [strip + 3/8 body, strip + 5/8 body); the face's centre row is
    // the same middle row.
    let row = (2 * strip + body * 3 / 8 + body * 5 / 8) / 2;
    Places {
        marker_edge: (w / 16, row),
        ground: (w * 15 / 16, row),
        face: (w / 2, strip + body / 2),
    }
}

/// The camera pattern's luma of the ground, the marker and the face.
const GROUND_Y: u8 = 50;
const MARKER_Y: u8 = 82;
const FACE_Y: u8 = 170;

/// Whether the marker's left edge is as sharp as the camera drew it (ground to marker within
/// seven pixels): a raw frame, or the raw room behind the person. A 12 px blur spreads the
/// step over some fifty pixels; a picture behind the person has no step there at all.
fn sharp_marker_edge(frame: &VideoFrame) -> bool {
    let (x, y) = places(frame).marker_edge;
    let values: Vec<u8> = (x.saturating_sub(3)..=x + 3)
        .map(|x| luma_at(frame, x, y))
        .collect();
    let (low, high) = (
        values.iter().copied().min().unwrap_or(0),
        values.iter().copied().max().unwrap_or(0),
    );
    high - low >= (MARKER_Y - GROUND_Y) * 2 / 3
}

/// Whether the person (the disc) is there as the camera drew it: the face's centre.
fn person_intact(frame: &VideoFrame) -> bool {
    let (x, y) = places(frame).face;
    luma_at(frame, x, y).abs_diff(FACE_Y) <= 2
}

/// The luma of the white picture behind the person (limited-range white).
const WHITE_Y: u8 = 235;

/// Whether the ground outside the person shows the white picture.
fn white_behind(frame: &VideoFrame) -> bool {
    let (x, y) = places(frame).ground;
    luma_at(frame, x, y) >= WHITE_Y - 10
}

/// A white picture the user picked, outside the store's folder.
fn picked_white_png(dir: &Path) -> FileRef {
    let path = dir.join("white-wall-at-home.png");
    image::RgbImage::from_pixel(64, 36, image::Rgb([255, 255, 255]))
        .save_with_format(&path, image::ImageFormat::Png)
        .expect("write the picture");
    let size = std::fs::metadata(&path).expect("metadata").len();
    FileRef {
        id: 1,
        source: FileSource::Path(path),
        name: "white-wall-at-home.png".to_owned(),
        size,
        content_type: "image/png".to_owned(),
    }
}

/// The background as stored on this machine.
fn chosen_background(app: &App) -> CameraBackground {
    app.machine.voice.settings.video.background.clone()
}

/// The newest frame on the bus under the own camera's key, once `test` accepts it.
async fn own_frame(rig: &Rig, what: &str, test: impl Fn(&VideoFrame) -> bool) -> VideoFrame {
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

/// Waits until the room has a frame after the first `from` that `test` accepts.
async fn room_frame(rig: &Rig, from: usize, what: &str, test: impl Fn(&VideoFrame) -> bool) {
    poll(what, || {
        rig.room
            .camera_frames()
            .get(from..)
            .is_some_and(|frames| frames.iter().any(&test))
    })
    .await;
}

/// Camera backgrounds end to end (spec §2; `docs/acceptance/camera-backgrounds.md` items 2, 3,
/// 4, 5 and 8): what the preview shows is what the room gets, never the raw room while a
/// background is chosen, and the choice and the gallery survive a restart.
#[tokio::test(flavor = "multi_thread")]
async fn camera_backgrounds_end_to_end() {
    let _serial = serial().await;
    let log_from = logs().lock().unwrap_or_else(PoisonError::into_inner).len();
    let dir = tempfile::tempdir().expect("temp dir");
    let home = dir.path().join("home");
    let picked = dir.path().join("picked");
    std::fs::create_dir_all(&picked).expect("a folder of the user's");

    let rig = Rig::start_in(&home, dir.path().join("record-1"), disc_segmenter());
    rig.wait_for("login, READY and the camera list", |app| {
        logged_in(app) && !app.machine.voice.camera_devices.is_empty()
    })
    .await;
    assert_eq!(chosen_background(&rig.app()), CameraBackground::None);
    // 480p keeps the effect quick in a debug build.
    rig.act(UserAction::SetVoiceSetting(
        VoiceSettingChange::CameraResolution(CameraResolution::Low),
    ))
    .await;
    rig.join(HANGOUT).await;

    // ---- the preview with "No background": the camera as it is ------------------------------
    rig.camera_action(CameraAction::OpenPreview).await;
    own_frame(&rig, "the raw preview", sharp_marker_edge).await;

    // ---- "Blur" in the preview: the room behind the person blurred at once ------------------
    rig.act(UserAction::CameraBackground(BackgroundAction::Select(
        CameraBackground::Blur,
    )))
    .await;
    rig.wait_for("Blur is chosen", |app| {
        chosen_background(app) == CameraBackground::Blur
            && app.machine.voice.settings.video.background_blur_strength == 50
    })
    .await;
    own_frame(&rig, "the blurred preview with the person", |frame| {
        !sharp_marker_edge(frame) && person_intact(frame)
    })
    .await;

    // ---- "Turn on camera": the room gets the same picture, unmirrored -----------------------
    rig.camera_action(CameraAction::TurnOn).await;
    rig.wait_for("the camera is live", live).await;
    room_frame(&rig, 0, "the person reaches the room", person_intact).await;
    let blurred = rig.room.camera_frames();
    for frame in &blurred {
        assert!(
            !sharp_marker_edge(frame),
            "no raw frame reaches the room with Blur chosen"
        );
    }
    let last = blurred.last().expect("frames reached the room");
    assert_eq!(
        is_mirrored(last),
        Some(false),
        "the room gets the blurred camera unmirrored"
    );

    // ---- a still picture uploaded while live: the room sees it behind the person ------------
    let from = blurred.len();
    rig.act(UserAction::CameraBackground(BackgroundAction::Add(
        picked_white_png(&picked),
    )))
    .await;
    let app = rig
        .wait_for("the picture is stored and chosen", |app| {
            matches!(chosen_background(app), CameraBackground::Image(_))
        })
        .await;
    let CameraBackground::Image(id) = chosen_background(&app) else {
        unreachable!("waited for a custom background");
    };
    assert_eq!(app.machine.voice.backgrounds.entries.len(), 1);
    room_frame(
        &rig,
        from,
        "the picture behind the person in the room",
        |frame| white_behind(frame) && person_intact(frame),
    )
    .await;
    for frame in &rig.room.camera_frames() {
        assert!(
            !sharp_marker_edge(frame),
            "no raw frame reaches the room while the background changes"
        );
    }
    own_frame(&rig, "the own tile shows the same picture", |frame| {
        white_behind(frame) && person_intact(frame)
    })
    .await;

    rig.camera_action(CameraAction::TurnOff).await;
    rig.camera_action(CameraAction::ClosePreview).await;
    rig.closed("turning off").await;
    rig.handle.shutdown().await;

    // ---- the restart: the choice and the gallery are kept; the shortcut turns the camera on
    // with the picture from the room's first frame ------------------------------------------
    let rig = Rig::start_in(&home, dir.path().join("record-2"), disc_segmenter());
    let app = rig
        .wait_for("login after the restart", |app| {
            logged_in(app) && !app.machine.voice.camera_devices.is_empty()
        })
        .await;
    assert_eq!(
        chosen_background(&app),
        CameraBackground::Image(id.clone()),
        "the choice survived the restart"
    );
    rig.wait_for("the gallery is listed again", |app| {
        app.machine
            .voice
            .backgrounds
            .entries
            .iter()
            .map(|entry| &entry.id)
            .eq([&id])
    })
    .await;
    rig.join(HANGOUT).await;
    rig.shortcut_on().await;
    room_frame(&rig, 0, "the person in front of the picture", |frame| {
        white_behind(frame) && person_intact(frame)
    })
    .await;
    let frames = rig.room.camera_frames();
    assert!(
        white_behind(&frames[0]),
        "the room's first frame already has the picture"
    );
    for frame in &frames {
        assert!(
            !sharp_marker_edge(frame) && white_behind(frame),
            "every frame after the restart has the picture behind the person"
        );
    }
    rig.shortcut().await;
    rig.closed("turning off after the restart").await;
    rig.handle.shutdown().await;

    // ---- the log: no picked file's name, no folder, no background id -----------------------
    let log = logs()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let text = String::from_utf8_lossy(&log[log_from..]);
    assert!(
        text.contains("camera effects: the segmenter is loaded"),
        "the test saw the effect's log"
    );
    for secret in [
        "white-wall-at-home",
        id.0.as_str(),
        &picked.display().to_string(),
        &home.display().to_string(),
    ] {
        assert!(!text.contains(secret), "the log holds no {secret:?}");
    }
}
