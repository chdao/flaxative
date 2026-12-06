//! Op 12 from the gateway reaches the core: an in-process `DevServer` playing
//! `fixtures/scenarios/voice.toml` refuses an op 4, the gateway connection yields the error,
//! the runtime hands it to the store as `CoreEvent::GatewayError`, and the join ends at once
//! instead of waiting out the join timeout (#108). `VOICE_CHANNEL_NOT_FOUND` has a refusal
//! modal ("This voice channel is no longer available."), so the first join ends without a
//! panel and only the modal says why, as the original aborts it (#634); a refusal without a
//! modal would fail with `VoiceFailure::Gateway` instead (`flaxative-core`'s `voice_connection`).

#![cfg(feature = "devserver")]

use std::time::Duration;

use flaxative::{AppSnapshot, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_core::voice::{JOIN_TIMEOUT, RefusalModal, VoiceConnection, voice_refusal};
use flaxative_core::{App, Auth, CoreEvent, UserAction};
use flaxative_platform::Paths;
use flaxative_voice::FakeRoom;
use fluxer_proto::Snowflake;
use fluxer_proto::gateway::GatewayErrorCode;

/// The "Forked" guild of `fixtures/gateway/voice_ready.json`.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// A channel id the devserver does not know, so it refuses the op 4 with
/// `VOICE_CHANNEL_NOT_FOUND`.
const NOWHERE: Snowflake = Snowflake(1_554_245_999_999_999_999);
const STEP: Duration = Duration::from_secs(30);

async fn wait_for(handle: &Handle, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
    let mut snapshots = handle.snapshots();
    let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
        .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
    AppSnapshot::clone(&snapshot)
}

fn logged_in(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. }) && app.guilds.by_id.contains_key(&GUILD)
}

#[tokio::test(flavor = "multi_thread")]
async fn devserver_refusal_reaches_core_as_gateway_error() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (room, _room_control) = FakeRoom::new();
    let (host, audio) = NullHost::new();
    let config = Config {
        devserver: Some("voice".to_owned()),
        ..Config::default()
    };
    let (events, mut applied, handle) =
        Runtime::new(config, Paths::under(&dir.path().join("home")))
            .with_voice_backend(VoiceBackend::paced_null(room, host, audio))
            .start();
    wait_for(&handle, "login and READY", logged_in).await;

    events
        .send(CoreEvent::User(UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: NOWHERE,
        }))
        .await
        .expect("the runtime is running");

    // Well within the join timeout: the refusal itself, not the timer, ends the join.
    let within = JOIN_TIMEOUT / 3;
    let error = tokio::time::timeout(within, async {
        loop {
            if let CoreEvent::GatewayError(error) =
                applied.recv().await.expect("the runtime is running")
            {
                return error;
            }
        }
    })
    .await
    .expect("no gateway error reached the core");
    assert_eq!(error.code, GatewayErrorCode::VoiceChannelNotFound);

    let modal = RefusalModal::for_code(&GatewayErrorCode::VoiceChannelNotFound);
    assert!(
        modal.is_some(),
        "VOICE_CHANNEL_NOT_FOUND has a refusal modal"
    );
    let snapshot = wait_for(&handle, "the join ended with the refusal modal", |app| {
        voice_refusal(app) == modal
    })
    .await;
    assert!(
        matches!(snapshot.voice.connection, VoiceConnection::Idle),
        "a first join refused with a modal ends: {:?}",
        snapshot.voice.connection
    );
    drop(events);
    handle.shutdown().await;
}
