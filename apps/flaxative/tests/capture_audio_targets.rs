//! The "Audio sources" listing (Text chat 52) under `--devserver`: the default fake capture
//! backend answers `CaptureCommand::ListAudioTargets` with its targets, so the submenu shows
//! without PipeWire. No display, no sound server.

#![cfg(feature = "devserver")]

use std::time::Duration;

use flaxative::{Config, Runtime};
use flaxative_core::voice::AudioNode;
use flaxative_core::voice::stream::AudioTargets;
use flaxative_core::{App, Auth, CoreEvent, UserAction};
use flaxative_platform::Paths;

const STEP: Duration = Duration::from_secs(30);

fn logged_in(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. })
}

fn name(node: &AudioNode, key: &str) -> Option<String> {
    node.0.get(key).cloned()
}

#[tokio::test(flavor = "multi_thread")]
async fn devserver_lists_fake_audio_targets() {
    let dir = tempfile::tempdir().expect("temp dir");
    let config = Config {
        devserver: Some("screenshare".to_owned()),
        ..Config::default()
    };
    // No capture backend given: `--devserver` picks the fake one by itself.
    let (events, _applied, handle) =
        Runtime::new(config, Paths::under(&dir.path().join("home"))).start();
    let mut snapshots = handle.snapshots();
    tokio::time::timeout(STEP, snapshots.wait_for(|app| logged_in(app)))
        .await
        .expect("logged in in time")
        .expect("the runtime is running");

    events
        .send(CoreEvent::User(UserAction::RefreshAudioSources))
        .await
        .expect("the runtime is running");
    let snapshot = tokio::time::timeout(
        STEP,
        snapshots
            .wait_for(|app| matches!(app.voice.streams.audio_targets, AudioTargets::Listed(_))),
    )
    .await
    .expect("the targets are listed in time")
    .expect("the runtime is running");
    let AudioTargets::Listed(nodes) = &snapshot.voice.streams.audio_targets else {
        unreachable!("waited for a listing");
    };
    let apps: Vec<_> = nodes
        .iter()
        .filter_map(|node| name(node, "application.name"))
        .collect();
    assert_eq!(apps, ["Firefox", "mpv"]);
    assert!(
        nodes
            .iter()
            .any(|node| name(node, "media.class").as_deref() == Some("Audio/Sink")),
        "the fake's speakers are listed too: {nodes:?}"
    );
    drop(snapshot);
    handle.shutdown().await;
}
