//! The runtime against an in-process `DevServer` playing `fixtures/scenarios/basic.toml`
//! (`Config::devserver`). Nothing here leaves the loopback interface, touches the OS keyring
//! or writes outside a temporary directory.

#![cfg(feature = "devserver")]

use std::path::{Path, PathBuf};
use std::time::Duration;

use flaxative::{AppSnapshot, Config, Handle, Runtime};
use flaxative_core::{App, Auth, CoreEvent, GatewayState, MessageState, PersistResult, UserAction};
use flaxative_platform::Paths;
use fluxer_proto::Snowflake;
use secrecy::ExposeSecret;
use tokio::sync::mpsc;

/// The first guild in `fixtures/gateway/ready.json`.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// `#general` of that guild.
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// Generous: the whole `basic` timeline takes about 3.5 s.
const STEP: Duration = Duration::from_secs(30);

fn devserver_config(record: Option<PathBuf>) -> Config {
    Config {
        devserver: Some("basic".to_owned()),
        record,
        ..Config::default()
    }
}

/// Waits until the published snapshot satisfies `condition` and returns it.
async fn wait_for(handle: &Handle, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
    let mut snapshots = handle.snapshots();
    let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
        .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
    AppSnapshot::clone(&snapshot)
}

fn logged_in_with_guilds(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. }) && !app.guilds.by_id.is_empty()
}

/// Every file below `dir`, with its content.
fn files_under(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in std::fs::read_dir(&next).expect("read the record directory") {
            let path = entry.expect("directory entry").path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let bytes = std::fs::read(&path).expect("read a recorded file");
                found.push((path, String::from_utf8_lossy(&bytes).into_owned()));
            }
        }
    }
    found
}

#[tokio::test(flavor = "multi_thread")]
async fn runtime_logs_in_against_devserver_and_reaches_ready() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (_events, mut applied, handle) =
        Runtime::new(devserver_config(None), Paths::under(dir.path())).start();

    let app = wait_for(&handle, "login and READY", logged_in_with_guilds).await;
    assert!(app.session.user().is_some());
    assert!(!app.channels.by_id.is_empty());
    assert!(!app.stale, "the live READY replaces any cached state");

    let app = wait_for(&handle, "gateway ready", |app| {
        matches!(app.session.gateway, GatewayState::Ready { .. })
    })
    .await;
    assert!(logged_in_with_guilds(&app));

    // The startup load is the first event the store sees.
    let first = tokio::time::timeout(STEP, applied.recv())
        .await
        .expect("an applied event in time")
        .expect("the runtime is running");
    assert!(
        matches!(first, CoreEvent::Persisted(PersistResult::Loaded { .. })),
        "{first:?}"
    );

    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn ui_events_fetch_history_and_send_a_message() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (events, _applied, handle) =
        Runtime::new(devserver_config(None), Paths::under(dir.path())).start();
    wait_for(&handle, "login and READY", logged_in_with_guilds).await;

    send(&events, UserAction::SelectChannel(GENERAL)).await;
    let app = wait_for(&handle, "the first page of #general", |app| {
        app.messages
            .by_channel
            .get(&GENERAL)
            .is_some_and(|channel| channel.items.len() >= 50)
    })
    .await;
    assert_eq!(app.ui.selected_channel, Some(GENERAL));

    let text = "hello from the runtime test";
    send(
        &events,
        UserAction::DraftChanged {
            channel_id: GENERAL,
            text: text.to_owned(),
        },
    )
    .await;
    send(&events, UserAction::SendDraft(GENERAL)).await;
    wait_for(
        &handle,
        "the sent message, confirmed by the server",
        |app| {
            app.messages
                .by_channel
                .get(&GENERAL)
                .is_some_and(|channel| {
                    channel.pending.is_empty()
                        && channel.items.values().any(|record| {
                            record.message.content == text && record.state == MessageState::Sent
                        })
                })
        },
    )
    .await;

    handle.shutdown().await;
}

/// As on the real server, `READY` has only the user's own member: the others, and their
/// presences, come with the member list the client subscribes to when it shows a channel.
#[tokio::test(flavor = "multi_thread")]
async fn the_member_list_arrives_after_subscribing() {
    use flaxative_core::selectors::members::{MemberGroupKind, member_list};
    use fluxer_proto::UserStatus;

    let dir = tempfile::tempdir().expect("temp dir");
    let (events, _applied, handle) =
        Runtime::new(devserver_config(None), Paths::under(dir.path())).start();
    let app = wait_for(&handle, "login and READY", logged_in_with_guilds).await;
    let me = app.session.user().expect("logged in").id;
    assert!(
        app.guilds.by_id[&GUILD].members.keys().all(|id| *id == me),
        "READY carries only the user's own member"
    );

    send(&events, UserAction::SelectGuild(Some(GUILD))).await;
    send(&events, UserAction::SelectChannel(GENERAL)).await;
    let app = wait_for(&handle, "the member list of #general", |app| {
        member_list(app, GUILD)
            .iter()
            .map(|group| group.members.len())
            .sum::<usize>()
            == 3
    })
    .await;
    let groups: Vec<(MemberGroupKind, u64)> = member_list(&app, GUILD)
        .iter()
        .map(|group| (group.kind, group.count))
        .collect();
    assert_eq!(
        groups,
        [
            (MemberGroupKind::Role, 1),
            (MemberGroupKind::Online, 1),
            (MemberGroupKind::Offline, 1),
        ]
    );
    let ada = Snowflake(1_554_240_000_000_000_002);
    assert_ne!(
        app.presence.status(ada),
        UserStatus::Offline,
        "ada's presence came with the list"
    );

    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn logout_disconnects_and_returns_to_the_login_screen() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (events, _applied, handle) =
        Runtime::new(devserver_config(None), Paths::under(dir.path())).start();
    wait_for(&handle, "login and READY", logged_in_with_guilds).await;

    send(&events, UserAction::Logout).await;
    let app = wait_for(&handle, "logged out and disconnected", |app| {
        matches!(app.session.auth, Auth::LoggedOut { error: None })
            && app.session.gateway == GatewayState::Disconnected
    })
    .await;
    assert!(app.guilds.by_id.is_empty());

    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn record_mode_redacts_tokens() {
    let dir = tempfile::tempdir().expect("temp dir");
    let record_dir = dir.path().join("record");
    let (events, _applied, handle) = Runtime::new(
        devserver_config(Some(record_dir.clone())),
        Paths::under(&dir.path().join("home")),
    )
    .start();

    let app = wait_for(&handle, "login and READY", logged_in_with_guilds).await;
    let token = app
        .session
        .token()
        .expect("a logged-in session has a token")
        .expose_secret()
        .to_owned();
    assert!(
        token.starts_with("flx_"),
        "the devserver issues the fixture token"
    );
    send(&events, UserAction::SelectChannel(GENERAL)).await;
    wait_for(&handle, "the first page of #general", |app| {
        app.messages
            .by_channel
            .get(&GENERAL)
            .is_some_and(|channel| !channel.items.is_empty())
    })
    .await;
    // Stopping the runtime closes the recording.
    handle.shutdown().await;

    let files = files_under(&record_dir);
    let all: String = files.iter().map(|(_, text)| text.as_str()).collect();
    assert!(!files.is_empty(), "nothing was recorded");
    for (path, text) in &files {
        assert!(
            !text.contains(&token),
            "{} holds the session token",
            path.display()
        );
        assert!(
            !text.contains("charlie@example.com"),
            "{} holds an e-mail address",
            path.display()
        );
    }
    // The exchanges that carry secrets were recorded, with the secrets replaced.
    assert!(all.contains("/api/v1/auth/login"), "the login exchange");
    assert!(all.contains("\"READY\""), "the READY dispatch");
    assert!(all.contains("\"token\":\"<redacted>\""), "redacted tokens");
    assert!(all.contains("\"password\":\"<redacted>\""), "the password");
    assert!(all.contains("/messages"), "the history request");
}

/// The UI shell may call `start` from a thread that is not in a tokio runtime (iced owns the
/// main thread); the handle then keeps the runtime it made.
#[test]
fn start_outside_a_tokio_runtime_brings_its_own() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (_events, _applied, handle) =
        Runtime::new(devserver_config(None), Paths::under(dir.path())).start();
    assert!(handle.is_running());

    let deadline = std::time::Instant::now() + STEP;
    while !logged_in_with_guilds(&handle.snapshot()) {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for login and READY"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    // Dropping the handle stops the runtime without blocking.
    drop(handle);
}

async fn send(events: &mpsc::Sender<CoreEvent>, action: UserAction) {
    events
        .send(CoreEvent::User(action))
        .await
        .expect("the runtime is running");
}
