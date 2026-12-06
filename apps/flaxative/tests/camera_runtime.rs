//! The camera runtime (Camera plan, Task 12; spec §5.5, §13, §14 "Runtime") against an
//! in-process `DevServer` playing `fixtures/scenarios/camera.toml`, with the fake camera
//! (`flaxative_capture::camera::fake`: the camera test pattern from scripted devices), the
//! scripted `FakeRoom`, the virtual `NullHost` and the fake screen capture. No camera, no
//! display, no sound card, no LiveKit server: nothing here can open a real device.
//!
//! What is checked: frames reach the `FrameBus` while the capture is open and the room only
//! while the camera is published; the device is closed (`open_now() == 0`) after every way a
//! camera ends, after the runtime is dropped and after a shutdown with a room that hangs;
//! listing, joining and reconnecting open nothing; a device change reopens on the new device;
//! the stream-preview uploader's frame (`LocalCapture`) is never the camera's; a share and the
//! camera run side by side; no frame byte reaches the log or `--record`; `--debug-info` names
//! the back end and the devices; the two camera sounds play.

#![cfg(feature = "devserver")]

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use flaxative::camera_rt::CameraInfo;
use flaxative::debug_info::MediaInfo;
use flaxative::{
    AppSnapshot, CameraBackend, CaptureBackend, CaptureInfo, Config, Handle, Runtime, VoiceBackend,
};
use flaxative_audio::{NullControl, NullHost};
use flaxative_capture::camera::fake::FakeCameraControl;
use flaxative_capture::fake::FakeCaptureControl;
use flaxative_core::voice::camera::{CameraAction, OwnCamera};
use flaxative_core::voice::stream::GoLive;
use flaxative_core::voice::{
    DeviceId, DisconnectReason, SourceChoice, TrackSource, VoiceConnection,
};
use flaxative_core::{App, Auth, CoreEvent, UserAction};
use flaxative_platform::Paths;
use flaxative_video::pattern::read_counter;
use flaxative_video::{FrameData, VideoFrame, VideoKey};
use flaxative_voice::{FakeRoom, FakeRoomControl};
use fluxer_proto::Snowflake;
use tokio::sync::mpsc;

/// The "Forked" guild of `fixtures/gateway/camera_ready.json`.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Its voice channel "Hangout", where ada has her camera on.
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
const ADA_CONNECTION: &str = "amber-kestrel";
const ADA_IDENTITY: &str = "user_1554240000000000002_amber-kestrel";
const ADA_CAMERA: &str = "TR_ada_camera";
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
            .unwrap_or_else(std::sync::PoisonError::into_inner)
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
    _dir: tempfile::TempDir,
}

fn start(record: Option<PathBuf>) -> Rig {
    logs();
    let dir = tempfile::tempdir().expect("temp dir");
    let (room, room_control) = FakeRoom::new();
    let (host, audio) = NullHost::new();
    let voice = VoiceBackend::paced_null(room, host, audio.clone());
    let camera = FakeCameraControl::new();
    let config = Config {
        devserver: Some("camera".to_owned()),
        record,
        ..Config::default()
    };
    let (events, _applied, handle) = Runtime::new(config, Paths::under(&dir.path().join("home")))
        .with_voice_backend(voice)
        .with_capture_backend(CaptureBackend::fake(FakeCaptureControl::new()))
        .with_camera_backend(CameraBackend::fake(camera.clone()))
        .start();
    Rig {
        events,
        handle,
        room: room_control,
        audio,
        camera,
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

async fn camera(rig: &Rig, action: CameraAction) {
    send(rig, UserAction::Camera(action)).await;
}

fn logged_in(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. }) && app.guilds.by_id.contains_key(&GUILD)
}

fn connected(app: &App) -> bool {
    matches!(app.voice.connection, VoiceConnection::Connected { .. })
}

fn live(app: &App) -> bool {
    matches!(app.voice.camera.own, OwnCamera::Live { .. })
}

/// Logs in and waits for the camera list the runtime sends at startup.
async fn logged_in_with_cameras(rig: &Rig) {
    wait_for(&rig.handle, "login, READY and the camera list", |app| {
        logged_in(app) && !app.machine.voice.camera_devices.is_empty()
    })
    .await;
}

/// Logs in and joins Hangout; returns once the room is joined.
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
    wait_for(&rig.handle, "connected to Hangout", connected).await;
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

/// Turns the camera on from the preview and waits until the room published it.
async fn turn_on(rig: &Rig) {
    open_preview(rig).await;
    camera(rig, CameraAction::TurnOn).await;
    wait_for(&rig.handle, "the camera is live", live).await;
}

/// Waits until the fake camera is closed.
async fn closed(rig: &Rig, after: &str) {
    poll(&format!("the camera closed after {after}"), || {
        rig.camera.open_now() == 0
    })
    .await;
}

fn peak(samples: &[i16]) -> f32 {
    samples
        .iter()
        .map(|sample| f32::from(*sample).abs())
        .fold(0.0, f32::max)
}

/// Waits for the chimes of what came before to be over: 2.5 s, then until the loudspeaker
/// has been quiet for 300 ms (bounded by [`STEP`]), as `voice_runtime.rs` does (#1457): on
/// a loaded machine a chime can still be playing after any fixed wait (#1544).
async fn quiet_output(audio: &NullControl) {
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let deadline = tokio::time::Instant::now() + STEP;
    let mut silent_polls = 0;
    while silent_polls < 3 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for: the loudspeaker to go quiet"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
        if peak(&audio.take_output()) < 1.0 {
            silent_polls += 1;
        } else {
            silent_polls = 0;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn frames_reach_bus_in_preview_and_room_only_when_published() {
    let rig = start(None);
    join_hangout(&rig).await;
    let bus = rig.handle.frame_bus();

    // The preview: frames on the bus, none in the room.
    open_preview(&rig).await;
    assert_eq!(rig.camera.open_now(), 1);
    let (_, frame) = bus.get(&VideoKey::LocalCamera).expect("a preview frame");
    assert!(read_counter(&frame).is_some(), "the camera test pattern");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        rig.room.camera_frames().is_empty(),
        "nothing reaches the room before the camera is published"
    );

    // On: the room gets frames once the publication is confirmed.
    rig.room.hold_camera_publish();
    camera(&rig, CameraAction::TurnOn).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        rig.room.camera_frames().is_empty(),
        "nothing reaches the room while the publication is on its way"
    );
    rig.room.release_camera_publish();
    wait_for(&rig.handle, "the camera is live", live).await;
    poll("frames reach the room", || {
        !rig.room.camera_frames().is_empty()
    })
    .await;
    assert_eq!(rig.camera.open_now(), 1, "the preview's capture was kept");

    // Off with the preview still open: the bus keeps frames, the room gets no more.
    camera(&rig, CameraAction::TurnOff).await;
    wait_for(&rig.handle, "the camera is off", |app| {
        !app.voice.camera.is_on()
    })
    .await;
    poll("the room unpublished the camera", || {
        rig.room.camera().is_none()
    })
    .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let sent = rig.room.camera_frames().len();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        rig.room.camera_frames().len(),
        sent,
        "no frame reaches the room after the unpublish"
    );
    let generation = bus.generation(&VideoKey::LocalCamera);
    poll("the preview still gets frames", || {
        bus.generation(&VideoKey::LocalCamera) != generation
    })
    .await;

    // The preview closes: the device closes and the key leaves the bus.
    camera(&rig, CameraAction::ClosePreview).await;
    closed(&rig, "the preview closed").await;
    poll("the key left the bus", || {
        bus.get(&VideoKey::LocalCamera).is_none()
    })
    .await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn open_now_is_zero_after_turn_off() {
    let rig = start(None);
    join_hangout(&rig).await;
    turn_on(&rig).await;
    camera(&rig, CameraAction::ClosePreview).await;
    assert_eq!(rig.camera.open_now(), 1, "the camera being on holds it");
    camera(&rig, CameraAction::TurnOff).await;
    closed(&rig, "turning off").await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn open_now_is_zero_after_toggle_off() {
    let rig = start(None);
    join_hangout(&rig).await;
    camera(&rig, CameraAction::Toggle).await;
    wait_for(&rig.handle, "the camera is live", live).await;
    assert_eq!(rig.camera.open_now(), 1);
    camera(&rig, CameraAction::Toggle).await;
    closed(&rig, "the shortcut turned it off").await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn open_now_is_zero_after_leave() {
    let rig = start(None);
    join_hangout(&rig).await;
    turn_on(&rig).await;
    camera(&rig, CameraAction::ClosePreview).await;
    send(&rig, UserAction::LeaveVoice).await;
    closed(&rig, "leaving").await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn open_now_is_zero_after_room_lost() {
    let rig = start(None);
    join_hangout(&rig).await;
    turn_on(&rig).await;
    camera(&rig, CameraAction::ClosePreview).await;
    rig.room.drop_connection(DisconnectReason::RoomDeleted);
    closed(&rig, "the room was lost").await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn open_now_is_zero_after_device_lost() {
    let rig = start(None);
    join_hangout(&rig).await;
    turn_on(&rig).await;
    camera(&rig, CameraAction::ClosePreview).await;
    rig.camera.lose_device();
    closed(&rig, "the device was lost").await;
    wait_for(&rig.handle, "the camera is off", |app| {
        !app.voice.camera.is_on()
    })
    .await;
    poll("the key left the bus", || {
        rig.handle.frame_bus().get(&VideoKey::LocalCamera).is_none()
    })
    .await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn open_now_is_zero_after_publish_refused() {
    let rig = start(None);
    join_hangout(&rig).await;
    rig.room
        .fail_next_publish_camera("refused by the fake room");
    camera(&rig, CameraAction::Toggle).await;
    poll("the capture opened", || rig.camera.open_now() == 1).await;
    // The session reports nothing for a publication it could not make: the store gives up
    // after its publish timeout.
    let deadline = tokio::time::Instant::now() + STEP;
    while rig.camera.open_now() != 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the camera closed after the refused publication"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // The device closes a moment before the store has taken the report of it.
    wait_for(&rig.handle, "the camera is off", |app| {
        !app.voice.camera.is_on()
    })
    .await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn open_now_is_zero_after_preview_closed() {
    let rig = start(None);
    logged_in_with_cameras(&rig).await;
    // The preview needs no call (the settings' camera test).
    open_preview(&rig).await;
    assert_eq!(rig.camera.open_now(), 1);
    camera(&rig, CameraAction::ClosePreview).await;
    closed(&rig, "the preview closed").await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn open_now_is_zero_after_runtime_dropped() {
    let rig = start(None);
    join_hangout(&rig).await;
    turn_on(&rig).await;
    let Rig {
        handle,
        camera,
        events,
        ..
    } = rig;
    // Dropping the handle aborts the runtime's task without its shutdown path: the camera
    // runtime's `Drop` closes the device.
    drop(events);
    drop(handle);
    poll("the camera closed with the runtime", || {
        camera.open_now() == 0
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn open_now_is_zero_after_shutdown_with_a_stuck_room() {
    let rig = start(None);
    join_hangout(&rig).await;
    open_preview(&rig).await;
    // The room never answers the publication: the session hangs in it.
    rig.room.hold_camera_publish();
    camera(&rig, CameraAction::TurnOn).await;
    wait_for(&rig.handle, "the camera is starting", |app| {
        app.voice.camera.own == OwnCamera::Starting
    })
    .await;
    poll("the publication is on its way", || {
        rig.room
            .calls()
            .iter()
            .any(|call| matches!(call, flaxative_voice::FakeCall::PublishCamera { .. }))
    })
    .await;
    let camera = rig.camera.clone();
    tokio::time::timeout(STEP, rig.handle.shutdown())
        .await
        .expect("the shutdown does not wait for the room");
    assert_eq!(camera.open_now(), 0, "closed by the shutdown");
}

#[tokio::test(flavor = "multi_thread")]
async fn listing_at_startup_opens_nothing() {
    let rig = start(None);
    let app = wait_for(&rig.handle, "the camera list", |app| {
        !app.machine.voice.camera_devices.is_empty()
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
    assert!(rig.camera.listed() >= 1, "the runtime listed the cameras");
    assert_eq!(rig.camera.opened(), 0, "listing opens nothing");

    // A camera plugged in is listed again (the watch), still opening nothing.
    rig.camera.plug(flaxative_capture::camera::CameraDevice {
        id: "fake:capture-card".to_owned(),
        name: "Capture Card".to_owned(),
    });
    wait_for(&rig.handle, "the new camera is listed", |app| {
        app.machine
            .voice
            .camera_devices
            .iter()
            .any(|device| device.name == "Capture Card")
    })
    .await;
    assert_eq!(rig.camera.opened(), 0, "a hot-plug opens nothing");
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_opens_on_join_or_reconnect() {
    let rig = start(None);
    join_hangout(&rig).await;
    rig.room.start_reconnect();
    wait_for(&rig.handle, "reconnecting", |app| {
        matches!(app.voice.connection, VoiceConnection::Reconnecting { .. })
    })
    .await;
    rig.room.finish_reconnect();
    wait_for(&rig.handle, "connected again", connected).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        rig.camera.opened(),
        0,
        "joining and reconnecting open nothing"
    );
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn device_change_restarts_on_new_device() {
    let rig = start(None);
    join_hangout(&rig).await;
    turn_on(&rig).await;
    assert_eq!(
        rig.camera.running_device().as_deref(),
        Some("fake:integrated"),
        "the system default is the first camera"
    );
    let published = rig.room.camera().expect("published").sid;
    camera(
        &rig,
        CameraAction::SelectDevice(DeviceId("fake:usb".to_owned())),
    )
    .await;
    poll("the capture reopened on the USB camera", || {
        rig.camera.running_device().as_deref() == Some("fake:usb")
    })
    .await;
    assert_eq!(rig.camera.open_now(), 1, "one device open at a time");
    assert_eq!(
        rig.camera.opened(),
        2,
        "the old one closed, the new one opened"
    );
    // The publication stays; frames of the new camera keep reaching the room.
    let sent = rig.room.camera_frames().len();
    poll("frames of the new camera reach the room", || {
        rig.room.camera_frames().len() > sent
    })
    .await;
    assert_eq!(
        rig.room.camera().map(|camera| camera.sid),
        Some(published),
        "the publication was kept"
    );
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn preview_uploader_never_reads_camera() {
    let rig = start(None);
    join_hangout(&rig).await;
    turn_on(&rig).await;
    let bus = rig.handle.frame_bus();
    poll("the camera's frames on the bus", || {
        bus.get(&VideoKey::LocalCamera).is_some()
    })
    .await;
    // The stream-preview uploader reads `LocalCapture` and nothing else: the camera never
    // puts a frame there.
    assert!(
        bus.get(&VideoKey::LocalCapture).is_none(),
        "the camera is not the share's frame"
    );
    assert!(
        bus.keys()
            .iter()
            .all(|key| !matches!(key, VideoKey::Preview { .. } | VideoKey::LocalCapture)),
        "nor a stream preview"
    );
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn remote_camera_reaches_bus_only_while_shown() {
    let rig = start(None);
    join_hangout(&rig).await;
    rig.room.add_participant(ADA_IDENTITY);
    rig.room
        .publish_track(ADA_IDENTITY, ADA_CAMERA, TrackSource::Camera);
    let bus = rig.handle.frame_bus();
    let key = VideoKey::Remote {
        sid: ADA_CAMERA.to_owned(),
    };
    // Not shown: not subscribed, nothing on the bus.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(rig.room.play_video(ADA_IDENTITY, ADA_CAMERA, 64, 36, 3), 0);
    camera(
        &rig,
        CameraAction::SetShown(vec![ADA_CONNECTION.to_owned()]),
    )
    .await;
    poll("ada's camera is subscribed", || {
        rig.room.is_subscribed(ADA_IDENTITY, ADA_CAMERA)
    })
    .await;
    poll("ada's camera reaches the bus", || {
        rig.room.play_video(ADA_IDENTITY, ADA_CAMERA, 64, 36, 1);
        bus.get(&key).is_some()
    })
    .await;
    // Gone from the set: off the bus once the grace is over.
    camera(&rig, CameraAction::SetShown(Vec::new())).await;
    poll("ada's camera left the bus", || bus.get(&key).is_none()).await;
    // The picture leaves the bus when the runtime drops the tile; the room hears of the
    // unsubscription a moment later (CI run 420 caught it in between).
    poll("ada's camera is unsubscribed", || {
        !rig.room.is_subscribed(ADA_IDENTITY, ADA_CAMERA)
    })
    .await;
    assert_eq!(rig.room.play_video(ADA_IDENTITY, ADA_CAMERA, 64, 36, 1), 0);
    assert!(bus.get(&key).is_none());
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn share_and_camera_run_together() {
    let rig = start(None);
    join_hangout(&rig).await;
    // The share first.
    send(&rig, UserAction::OpenScreenSharePicker { switch: false }).await;
    wait_for(&rig.handle, "the sources are listed", |app| {
        app.voice.streams.capture_sources.is_some()
    })
    .await;
    send(
        &rig,
        UserAction::StartScreenShare(SourceChoice::Source("screen:0".to_owned())),
    )
    .await;
    let sharing = |app: &App| {
        matches!(
            app.voice.streams.outgoing,
            GoLive::Live {
                video_sid: Some(_),
                ..
            }
        )
    };
    wait_for(&rig.handle, "the share is published", sharing).await;
    // Then the camera beside it.
    turn_on(&rig).await;
    let bus = rig.handle.frame_bus();
    poll("both frames on the bus", || {
        bus.get(&VideoKey::LocalCapture).is_some() && bus.get(&VideoKey::LocalCamera).is_some()
    })
    .await;
    poll("both reach the room", || {
        !rig.room.video_frames().is_empty() && !rig.room.camera_frames().is_empty()
    })
    .await;
    // The camera's frames are its own: never the share's track.
    let camera_frame = rig.room.camera_frames().pop().expect("a camera frame");
    let share_frame = rig.room.video_frames().pop().expect("a share frame");
    assert_ne!(
        (camera_frame.width, camera_frame.height),
        (0, 0),
        "a camera frame"
    );
    assert!(
        rig.room
            .video_frames()
            .iter()
            .all(|frame| !same_pixels(frame, &camera_frame)),
        "no camera frame on the share's track"
    );
    let _ = share_frame;

    // The camera goes off: the share goes on.
    camera(&rig, CameraAction::TurnOff).await;
    camera(&rig, CameraAction::ClosePreview).await;
    closed(&rig, "turning off beside a share").await;
    let app = wait_for(&rig.handle, "the camera is off", |app| {
        !app.voice.camera.is_on()
    })
    .await;
    assert!(sharing(&app), "the share is still live");
    let shared = rig.room.video_frames().len();
    poll("the share still reaches the room", || {
        rig.room.video_frames().len() > shared
    })
    .await;
    assert!(rig.room.screen().is_some());
    rig.handle.shutdown().await;
}

fn same_pixels(a: &VideoFrame, b: &VideoFrame) -> bool {
    a.width == b.width && a.height == b.height && a.data == b.data
}

/// A run of the camera pattern's luma bytes across an edge (two values or more), from the
/// middle row of `frame`: what a frame written somewhere would contain.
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

#[tokio::test(flavor = "multi_thread")]
async fn log_and_recording_hold_no_frame_bytes() {
    let dir = tempfile::tempdir().expect("temp dir");
    let record_dir = dir.path().join("record");
    let rig = start(Some(record_dir.clone()));
    join_hangout(&rig).await;
    turn_on(&rig).await;
    poll("frames reach the room", || {
        rig.room.camera_frames().len() > 5
    })
    .await;
    let (_, frame) = rig
        .handle
        .frame_bus()
        .get(&VideoKey::LocalCamera)
        .expect("a frame");
    let needle = telltale(&frame);
    // The same bytes as `Debug` would print them.
    let printed = format!("{needle:?}");
    let printed = printed
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_owned();
    camera(&rig, CameraAction::TurnOff).await;
    camera(&rig, CameraAction::ClosePreview).await;
    closed(&rig, "turning off").await;
    rig.handle.shutdown().await;

    let log = logs()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let text = String::from_utf8_lossy(&log);
    assert!(
        text.contains("camera: capture started"),
        "the test saw the camera runtime's log"
    );
    assert!(!contains(&log, &needle), "no frame bytes in the log");
    assert!(
        !text.contains(&printed),
        "no printed frame bytes in the log"
    );
    let recorded = files_under(&record_dir);
    assert!(!recorded.is_empty(), "the session was recorded");
    for (path, bytes) in recorded {
        assert!(
            !contains(&bytes, &needle),
            "no frame bytes in {}",
            path.display()
        );
        assert!(
            !String::from_utf8_lossy(&bytes).contains(&printed),
            "no printed frame bytes in {}",
            path.display()
        );
    }
}

#[test]
fn debug_info_names_backend_and_devices() {
    let control = FakeCameraControl::new();
    let mut backend = CameraBackend::fake(control.clone());
    let info = backend.info();
    assert_eq!(control.opened(), 0, "naming the cameras opens none");
    assert_eq!(
        info,
        CameraInfo {
            backend: "fake (camera test pattern)".to_owned(),
            devices: vec!["Integrated Camera".to_owned(), "USB Camera".to_owned()],
        }
    );
    let media = MediaInfo::new(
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
    .with_camera(info);
    let text = media.render();
    for line in [
        "camera: fake (camera test pattern)",
        "camera device: Integrated Camera",
        "camera device: USB Camera",
    ] {
        assert!(text.lines().any(|l| l == line), "{line} in:\n{text}");
    }
    assert!(!text.contains("fake:integrated"), "no device id:\n{text}");

    // A back end that cannot capture says why.
    let mut unsupported = CameraBackend::unsupported("no camera here");
    assert_eq!(
        unsupported.info(),
        CameraInfo {
            backend: "unavailable: no camera here".to_owned(),
            devices: Vec::new(),
        }
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn camera_chimes_play() {
    let rig = start(None);
    join_hangout(&rig).await;
    open_preview(&rig).await;
    quiet_output(&rig.audio).await;
    camera(&rig, CameraAction::TurnOn).await;
    wait_for(&rig.handle, "the camera is live", live).await;
    // Polled, not read once after a fixed wait: a busy runner may play it late.
    poll("the camera-on sound played", || {
        peak(&rig.audio.take_output()) > 1000.0
    })
    .await;
    quiet_output(&rig.audio).await;
    camera(&rig, CameraAction::TurnOff).await;
    poll("the camera-off sound played", || {
        peak(&rig.audio.take_output()) > 1000.0
    })
    .await;
    rig.handle.shutdown().await;
}
