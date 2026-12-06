//! Keeping the display awake while sharing (#913), through the runtime against an in-process
//! `DevServer` playing `fixtures/scenarios/screenshare.toml`, with the scripted `FakeRoom`,
//! the virtual `NullHost`, the fake capture and a `FakeKeepAwake` (no desktop is reached).
//!
//! The inhibition is acquired once when the share starts (or a stream is watched) and
//! released once when the last reason ends, whichever way it ends; a source switch and a room reconnect keep the one held, and a share
//! after a lost room takes a new one only after the old one was released.

#![cfg(feature = "devserver")]

use std::sync::Arc;
use std::time::Duration;

use flaxative::{AppSnapshot, CaptureBackend, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_capture::fake::FakeCaptureControl;
use flaxative_core::shell::WindowRequest;
use flaxative_core::voice::stream::GoLive;
use flaxative_core::voice::{DisconnectReason, SourceChoice, TrackSource, VoiceConnection};
use flaxative_core::{App, Auth, CoreEvent, ShellAction, UserAction};
use flaxative_platform::Paths;
use flaxative_platform::keep_awake::fake::FakeKeepAwake;
use flaxative_voice::{FakeRoom, FakeRoomControl};
use fluxer_proto::Snowflake;
use fluxer_proto::stream::StreamKey;
use tokio::sync::mpsc;

/// The "Forked" guild of `fixtures/gateway/screenshare_ready.json`.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Its voice channel "Hangout", where ada streams.
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
const ADA_CONNECTION: &str = "amber-kestrel";
const ADA_IDENTITY: &str = "user_1554240000000000002_amber-kestrel";
const ADA_SCREEN: &str = "TR_ada_screen";
const STEP: Duration = Duration::from_secs(30);

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    room: FakeRoomControl,
    awake: FakeKeepAwake,
    _capture: FakeCaptureControl,
    _dir: tempfile::TempDir,
}

fn start() -> Rig {
    start_with_retry(Vec::new())
}

/// [`start`], asking again for a refused inhibition after the waits of `retry`.
fn start_with_retry(retry: Vec<Duration>) -> Rig {
    let dir = tempfile::tempdir().expect("temp dir");
    let (room, room_control) = FakeRoom::new();
    let (host, audio) = NullHost::new();
    let voice = VoiceBackend::paced_null(room, host, audio);
    let capture = FakeCaptureControl::new();
    let awake = FakeKeepAwake::new();
    let config = Config {
        devserver: Some("screenshare".to_owned()),
        ..Config::default()
    };
    let (events, applied, handle) = Runtime::new(config, Paths::under(&dir.path().join("home")))
        .with_voice_backend(voice)
        .with_capture_backend(CaptureBackend::fake(capture.clone()))
        .with_keep_awake(Arc::new(awake.clone()))
        .with_keep_awake_retry(retry)
        .start();
    drop(applied);
    Rig {
        events,
        handle,
        room: room_control,
        awake,
        _capture: capture,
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

/// Waits until the fake has seen `acquired` acquisitions and `released` releases.
async fn counts(rig: &Rig, what: &str, acquired: usize, released: usize) {
    let deadline = tokio::time::Instant::now() + STEP;
    while (rig.awake.acquired(), rig.awake.released()) != (acquired, released) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for: {what} (acquired {}, released {}, wanted {acquired}, {released})",
            rig.awake.acquired(),
            rig.awake.released()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// The counts stay as they are for a while.
async fn still(rig: &Rig, what: &str, acquired: usize, released: usize) {
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        (rig.awake.acquired(), rig.awake.released()),
        (acquired, released),
        "{what}"
    );
}

async fn send(rig: &Rig, action: UserAction) {
    rig.events
        .send(CoreEvent::User(action))
        .await
        .expect("the runtime is running");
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

async fn join_hangout(rig: &Rig) {
    wait_for(&rig.handle, "login and READY", logged_in).await;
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

async fn go_live(rig: &Rig) {
    send(rig, UserAction::OpenScreenSharePicker { switch: false }).await;
    wait_for(&rig.handle, "the sources are listed", |app| {
        app.voice.streams.capture_sources.is_some()
    })
    .await;
    send(
        rig,
        UserAction::StartScreenShare(SourceChoice::Source("screen:0".to_owned())),
    )
    .await;
    wait_for(&rig.handle, "the share is published", live).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn acquired_once_while_sharing_and_released_once_when_it_stops() {
    let rig = start();
    join_hangout(&rig).await;
    still(&rig, "a call alone keeps nothing awake", 0, 0).await;

    go_live(&rig).await;
    counts(&rig, "the share keeps the display awake", 1, 0).await;

    // Switching the source keeps the share and the inhibition.
    send(&rig, UserAction::OpenScreenSharePicker { switch: true }).await;
    wait_for(&rig.handle, "the switch picker is open", |app| {
        app.voice.streams.outgoing == GoLive::Picking { switch: true }
    })
    .await;
    still(
        &rig,
        "the share goes on while the switch picker is open",
        1,
        0,
    )
    .await;
    send(
        &rig,
        UserAction::ChangeScreenShareSource(SourceChoice::Source("screen:0".to_owned())),
    )
    .await;
    wait_for(&rig.handle, "live again", live).await;
    still(&rig, "a source switch is not a new share", 1, 0).await;

    send(&rig, UserAction::StopScreenShare).await;
    counts(&rig, "stopping releases at once", 1, 1).await;
    wait_for(&rig.handle, "the share is over", |app| {
        app.voice.streams.outgoing == GoLive::Idle
    })
    .await;
    still(&rig, "nothing more after the share", 1, 1).await;
    assert_eq!(rig.awake.most_held(), 1);
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_room_reconnect_keeps_it_and_a_lost_room_releases_it() {
    let rig = start();
    join_hangout(&rig).await;
    go_live(&rig).await;
    counts(&rig, "live", 1, 0).await;

    // LiveKit reconnects the room: the share goes on, and so does the one inhibition.
    rig.room.start_reconnect();
    wait_for(&rig.handle, "the room reconnects", |app| {
        matches!(app.voice.connection, VoiceConnection::Reconnecting { .. })
    })
    .await;
    rig.room.finish_reconnect();
    wait_for(&rig.handle, "the room is back", connected).await;
    assert!(live(&rig.handle.snapshot()));
    still(&rig, "a reconnect is not a new share", 1, 0).await;

    // The room is lost: the share ends with it.
    rig.room.drop_connection(DisconnectReason::ConnectionLost);
    counts(&rig, "a lost room releases", 1, 1).await;
    wait_for(&rig.handle, "the share is over", |app| {
        app.voice.streams.outgoing == GoLive::Idle
    })
    .await;

    // Back in the call and sharing again: a new inhibition, the old one long gone.
    if !connected(&rig.handle.snapshot()) {
        send(&rig, UserAction::LeaveVoice).await;
        wait_for(&rig.handle, "out of the call", |app| {
            matches!(app.voice.connection, VoiceConnection::Idle)
        })
        .await;
        join_hangout(&rig).await;
    }
    go_live(&rig).await;
    counts(&rig, "the new share keeps the display awake", 2, 1).await;
    send(&rig, UserAction::LeaveVoice).await;
    counts(&rig, "leaving the call releases", 2, 2).await;
    assert_eq!(rig.awake.most_held(), 1);
    rig.handle.shutdown().await;
}

/// ada's screen share is in the room and this client watches it.
async fn watch_ada(rig: &Rig) -> StreamKey {
    rig.room.add_participant(ADA_IDENTITY);
    rig.room
        .publish_track(ADA_IDENTITY, ADA_SCREEN, TrackSource::ScreenShare);
    let key = StreamKey::new(Some(GUILD), Some(HANGOUT), ADA_CONNECTION);
    send(rig, UserAction::WatchStream(key.clone())).await;
    wait_for(&rig.handle, "watching ada", |app| {
        app.voice.streams.is_watching(&key)
    })
    .await;
    key
}

#[tokio::test(flavor = "multi_thread")]
async fn watching_keeps_it_until_the_stream_ends() {
    let rig = start();
    join_hangout(&rig).await;
    let key = watch_ada(&rig).await;
    counts(&rig, "watching keeps the display awake", 1, 0).await;

    // The publication goes: the tile shows "ended" and the watch lasts the republish grace,
    // then ends, and with it the inhibition.
    rig.room.unpublish_track(ADA_IDENTITY, ADA_SCREEN);
    wait_for(&rig.handle, "the watch ends", |app| {
        !app.voice.streams.is_watching(&key)
    })
    .await;
    counts(&rig, "the stream ended", 1, 1).await;
    still(&rig, "nothing more", 1, 1).await;
    rig.handle.shutdown().await;
}

async fn window(rig: &Rig, request: WindowRequest) {
    send(rig, UserAction::Shell(ShellAction::Window(request))).await;
}

/// Watching keeps the display awake only while the window is shown (#916): minimised or in
/// the tray it is released, shown again it is acquired once more.
#[tokio::test(flavor = "multi_thread")]
async fn a_hidden_window_releases_it_while_watching() {
    let rig = start();
    join_hangout(&rig).await;
    watch_ada(&rig).await;
    counts(&rig, "watching keeps the display awake", 1, 0).await;

    window(&rig, WindowRequest::Minimized).await;
    counts(&rig, "minimised: released", 1, 1).await;
    window(&rig, WindowRequest::Shown).await;
    counts(&rig, "shown again: acquired once more", 2, 1).await;
    window(&rig, WindowRequest::Hidden).await;
    counts(&rig, "in the tray: released", 2, 2).await;
    window(&rig, WindowRequest::Shown).await;
    counts(&rig, "shown again", 3, 2).await;
    still(&rig, "nothing more", 3, 2).await;
    rig.handle.shutdown().await;
}

/// The own share keeps it whatever the window does (#916).
#[tokio::test(flavor = "multi_thread")]
async fn a_hidden_window_keeps_it_while_sharing() {
    let rig = start();
    join_hangout(&rig).await;
    go_live(&rig).await;
    counts(&rig, "sharing keeps the display awake", 1, 0).await;
    window(&rig, WindowRequest::Minimized).await;
    wait_for(&rig.handle, "minimised", |app| {
        app.machine.shell.window.minimized
    })
    .await;
    still(&rig, "minimised: kept", 1, 0).await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_reasons_hold_one_inhibition_and_a_handover_keeps_it() {
    let rig = start();
    join_hangout(&rig).await;
    let key = watch_ada(&rig).await;
    counts(&rig, "watching", 1, 0).await;

    // Sharing too: still the one inhibition.
    go_live(&rig).await;
    still(&rig, "watching and sharing", 1, 0).await;

    // Stop watching while sharing: the reason changes, the inhibition stays.
    send(&rig, UserAction::StopWatching(key.clone())).await;
    wait_for(&rig.handle, "no longer watching", |app| {
        !app.voice.streams.is_watching(&key)
    })
    .await;
    still(&rig, "sharing alone", 1, 0).await;

    // And back: watch again, then stop the share.
    send(&rig, UserAction::WatchStream(key.clone())).await;
    wait_for(&rig.handle, "watching again", |app| {
        app.voice.streams.is_watching(&key)
    })
    .await;
    send(&rig, UserAction::StopScreenShare).await;
    wait_for(&rig.handle, "the share is over", |app| {
        app.voice.streams.outgoing == GoLive::Idle
    })
    .await;
    still(&rig, "watching alone", 1, 0).await;

    send(&rig, UserAction::StopWatching(key)).await;
    counts(&rig, "no reason left", 1, 1).await;
    assert_eq!(rig.awake.most_held(), 1);
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn quitting_while_sharing_releases_it() {
    let rig = start();
    join_hangout(&rig).await;
    go_live(&rig).await;
    counts(&rig, "live", 1, 0).await;
    let awake = rig.awake.clone();
    rig.handle.shutdown().await;
    // The holder thread releases once the runtime is gone.
    let deadline = std::time::Instant::now() + STEP;
    while awake.released() != 1 {
        assert!(std::time::Instant::now() < deadline, "not released on quit");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!((awake.acquired(), awake.held()), (1, 0));
}

/// Polls `condition` on the fake until it holds (a bound against a hang, not a timing claim).
async fn until(what: &str, condition: impl Fn() -> bool) {
    let deadline = tokio::time::Instant::now() + STEP;
    while !condition() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for: {what}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// #913, CI run 392: a refused inhibition, then the share stopped and another started. However
/// the runtime happens to see the states in between (it may never see the display free), the
/// new share asks again at once: the retry wait here is an hour, so only that can take it.
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_inhibitor_does_not_stop_the_share_and_the_next_share_asks_again() {
    let rig = start_with_retry(vec![Duration::from_secs(3600)]);
    rig.awake.refuse(true);
    join_hangout(&rig).await;
    go_live(&rig).await;
    until("the inhibitor was asked", || rig.awake.attempts() >= 1).await;
    assert_eq!(rig.awake.held(), 0);
    assert!(live(&rig.handle.snapshot()), "the share goes on");

    rig.awake.refuse(false);
    send(&rig, UserAction::StopScreenShare).await;
    wait_for(&rig.handle, "the share is over", |app| {
        app.voice.streams.outgoing == GoLive::Idle
    })
    .await;
    go_live(&rig).await;
    until("the next share keeps the display awake", || {
        rig.awake.held() == 1
    })
    .await;
    rig.handle.shutdown().await;
    until("released on quit", || rig.awake.held() == 0).await;
    assert_eq!(rig.awake.most_held(), 1);
}

/// An inhibitor that refuses at first (a portal not up yet at login) is asked again while the
/// share goes on, with nothing else changing.
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_inhibitor_is_asked_again_while_the_share_goes_on() {
    let rig = start_with_retry(vec![Duration::from_millis(20)]);
    rig.awake.refuse(true);
    join_hangout(&rig).await;
    go_live(&rig).await;
    until("asked again after refusals", || rig.awake.attempts() >= 3).await;
    assert_eq!(rig.awake.held(), 0);
    rig.awake.refuse(false);
    until("taken once the inhibitor answers", || rig.awake.held() == 1).await;
    assert!(live(&rig.handle.snapshot()));
    send(&rig, UserAction::StopScreenShare).await;
    until("released when the share stops", || rig.awake.held() == 0).await;
    assert_eq!((rig.awake.acquired(), rig.awake.released()), (1, 1));
    rig.handle.shutdown().await;
}
