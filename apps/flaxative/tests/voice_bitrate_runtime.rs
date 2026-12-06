//! A voice channel's bitrate (#1561) end to end: the runtime against an in-process
//! `DevServer` playing `fixtures/scenarios/voice.toml`, with the scripted `FakeRoom` and the
//! virtual `NullHost`. Channel settings → "Voice quality" → Save sends the PATCH, the
//! devserver answers and broadcasts `CHANNEL_UPDATE`, the store keeps the new bitrate, the
//! settings show it when opened again, and the microphone of a call in that channel follows
//! it at once, without a new publish.

#![cfg(feature = "devserver")]

use std::time::Duration;

use flaxative::{AppSnapshot, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_core::admin::channel::{self, ChannelPage};
use flaxative_core::admin::{AdminAction, ChannelTab, FieldEdit, FormAction};
use flaxative_core::voice::VoiceConnection;
use flaxative_core::{App, Auth, CoreEvent, UserAction};
use flaxative_platform::Paths;
use flaxative_voice::{FakeCall, FakeRoom, FakeRoomControl};
use fluxer_proto::Snowflake;
use tokio::sync::mpsc;

/// The "Forked" guild of `fixtures/gateway/voice_ready.json`, which charlie owns.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Its voice channel "Hangout", at 64 kbit/s.
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
const STEP: Duration = Duration::from_secs(30);

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    room: FakeRoomControl,
    _dir: tempfile::TempDir,
}

fn start() -> Rig {
    let dir = tempfile::tempdir().expect("temp dir");
    let (room, room_control) = FakeRoom::new();
    let (host, audio) = NullHost::new();
    let backend = VoiceBackend::paced_null(room, host, audio);
    let config = Config {
        devserver: Some("voice".to_owned()),
        ..Config::default()
    };
    let (events, _applied, handle) = Runtime::new(config, Paths::under(&dir.path().join("home")))
        .with_voice_backend(backend)
        .start();
    Rig {
        events,
        handle,
        room: room_control,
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

async fn admin(rig: &Rig, action: AdminAction) {
    send(rig, UserAction::Admin(action)).await;
}

/// How many times the session joined a room (each join publishes the microphone anew).
fn connects(room: &FakeRoomControl) -> usize {
    room.calls()
        .iter()
        .filter(|call| matches!(call, FakeCall::Connect { .. }))
        .count()
}

fn logged_in(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. }) && app.guilds.by_id.contains_key(&GUILD)
}

/// The bitrate the store keeps for Hangout.
fn stored_bitrate(app: &App) -> Option<i32> {
    app.channels.by_id.get(&HANGOUT).and_then(|c| c.bitrate)
}

/// The bitrate the open channel settings show, in bit/s.
fn shown_bitrate(app: &App) -> Option<u32> {
    match channel::settings_model(app)?.page {
        ChannelPage::Overview(page) => page.voice.map(|voice| voice.bitrate),
        _ => None,
    }
}

async fn open_settings(rig: &Rig) {
    admin(
        rig,
        AdminAction::OpenChannelSettings {
            channel_id: HANGOUT,
            tab: Some(ChannelTab::Overview),
        },
    )
    .await;
    wait_for(&rig.handle, "the channel settings", |app| {
        shown_bitrate(app).is_some()
    })
    .await;
}

/// Sets Hangout's "Voice quality" to `kbps` in Channel settings and saves; returns once the
/// devserver's `CHANNEL_UPDATE` is in the store and the save is over.
async fn save_bitrate(rig: &Rig, kbps: u32) {
    open_settings(rig).await;
    admin(
        rig,
        AdminAction::Form(FormAction::Edit(FieldEdit::Bitrate(kbps * 1000))),
    )
    .await;
    wait_for(&rig.handle, "the draft", |app| {
        shown_bitrate(app) == Some(kbps * 1000)
    })
    .await;
    admin(rig, AdminAction::Form(FormAction::Save)).await;
    let bits = i32::try_from(kbps * 1000).expect("a bitrate");
    wait_for(&rig.handle, "the saved bitrate in the store", |app| {
        stored_bitrate(app) == Some(bits)
            && app
                .admin
                .channel_settings
                .as_ref()
                .is_some_and(|settings| !settings.overview.dirty() && !settings.overview.saving)
    })
    .await;
    admin(rig, AdminAction::CloseSettings).await;
    wait_for(&rig.handle, "the settings closed", |app| {
        app.admin.channel_settings.is_none()
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn saved_bitrate_reaches_the_store_and_the_settings() {
    let rig = start();
    wait_for(&rig.handle, "login and READY", logged_in).await;
    assert_eq!(
        stored_bitrate(&rig.handle.snapshot()),
        Some(64_000),
        "the fixture's bitrate"
    );
    save_bitrate(&rig, 96).await;
    // Opened again, the settings show what was saved.
    open_settings(&rig).await;
    assert_eq!(shown_bitrate(&rig.handle.snapshot()), Some(96_000));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_call_microphone_follows_the_channel_bitrate() {
    let rig = start();
    wait_for(&rig.handle, "login and READY", logged_in).await;
    // Joined at the channel's bitrate.
    send(
        &rig,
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
    assert_eq!(rig.room.mic_bitrate(), Some(64_000));
    let joins = connects(&rig.room);

    // Saved during the call: applied to the published microphone, in the same room.
    save_bitrate(&rig, 96).await;
    poll("the microphone at 96 kbit/s", || {
        rig.room.mic_bitrate() == Some(96_000)
    })
    .await;
    save_bitrate(&rig, 32).await;
    poll("the microphone at 32 kbit/s", || {
        rig.room.mic_bitrate() == Some(32_000)
    })
    .await;
    assert_eq!(connects(&rig.room), joins, "no new room, no new publish");
}
