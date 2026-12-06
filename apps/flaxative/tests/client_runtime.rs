//! The runtime drives a `flaxative_core::Client` (multi-instance plan, Task 12): the UI's sender
//! still drives the one account, the client's events reach it through `Handle::client_events`,
//! the client snapshot and the store snapshot agree, and a timer comes back to whoever started
//! it. Against an in-process `DevServer` playing `fixtures/scenarios/basic.toml`; nothing here
//! leaves the loopback interface, touches the OS keyring or writes outside a temporary
//! directory.

#![cfg(feature = "devserver")]

use std::sync::Arc;
use std::time::Duration;

use flaxative::{AppSnapshot, ClientEvent, ClientSnapshot, Config, Handle, Runtime};
use flaxative_core::{AccountKey, App, Auth, CoreEvent, MessageState, UserAction};
use flaxative_platform::Paths;
use fluxer_proto::Snowflake;
use tokio::sync::mpsc;

/// `#general` of the first guild in `fixtures/gateway/ready.json`.
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// Generous: the whole `basic` timeline takes about 3.5 s, the updater's first check 10 s.
const STEP: Duration = Duration::from_secs(30);

fn devserver_config() -> Config {
    Config {
        devserver: Some("basic".to_owned()),
        ..Config::default()
    }
}

/// Waits until the published store snapshot satisfies `condition` and returns it.
async fn wait_for(handle: &Handle, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
    let mut snapshots = handle.snapshots();
    let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
        .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
    AppSnapshot::clone(&snapshot)
}

/// Waits until the published client snapshot satisfies `condition` and returns it.
async fn wait_for_client(
    handle: &Handle,
    what: &str,
    condition: impl Fn(&ClientSnapshot) -> bool,
) -> Arc<ClientSnapshot> {
    let mut snapshots = handle.client_snapshots();
    let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|client| condition(client)))
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
        .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
    Arc::clone(&snapshot)
}

/// Waits until an applied event satisfies `matches`.
async fn applied(
    applied: &mut mpsc::Receiver<CoreEvent>,
    what: &str,
    matches: impl Fn(&CoreEvent) -> bool,
) {
    tokio::time::timeout(STEP, async {
        loop {
            let event = applied.recv().await.expect("the runtime is running");
            if matches(&event) {
                return;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for: {what}"));
}

fn logged_in_with_guilds(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. }) && !app.guilds.by_id.is_empty()
}

async fn send(events: &mpsc::Sender<ClientEvent>, event: ClientEvent) {
    events.send(event).await.expect("the runtime is running");
}

/// `ui_events_fetch_history_and_send_a_message` of `tests/runtime.rs`, through
/// `Handle::client_events` with `ClientEvent::Front`.
#[tokio::test(flavor = "multi_thread")]
async fn front_sender_still_drives_the_account() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (_events, _applied, handle) =
        Runtime::new(devserver_config(), Paths::under(dir.path())).start();
    let events = handle.client_events();
    wait_for(&handle, "login and READY", logged_in_with_guilds).await;

    let front = |action| ClientEvent::Front(CoreEvent::User(action));
    send(&events, front(UserAction::SelectChannel(GENERAL))).await;
    let app = wait_for(&handle, "the first page of #general", |app| {
        app.messages
            .by_channel
            .get(&GENERAL)
            .is_some_and(|channel| channel.items.len() >= 50)
    })
    .await;
    assert_eq!(app.ui.selected_channel, Some(GENERAL));

    let text = "hello from the client runtime test";
    send(
        &events,
        front(UserAction::DraftChanged {
            channel_id: GENERAL,
            text: text.to_owned(),
        }),
    )
    .await;
    send(&events, front(UserAction::SendDraft(GENERAL))).await;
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

#[tokio::test(flavor = "multi_thread")]
async fn client_snapshot_and_app_snapshot_agree() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (_events, _applied, handle) =
        Runtime::new(devserver_config(), Paths::under(dir.path())).start();

    let client = wait_for_client(&handle, "login and READY in the client", |client| {
        logged_in_with_guilds(client.shown().1)
    })
    .await;
    assert_eq!(client.accounts.len(), 1);
    assert_eq!(client.front, Some(AccountKey::FIRST));
    assert!(client.adding.is_none());
    let (key, shown) = client.shown();
    assert_eq!(key, AccountKey::FIRST);
    assert!(Arc::ptr_eq(shown, &client.accounts[0].1));
    assert!(Arc::ptr_eq(&shown.machine, &client.machine));

    // Both are published from one snapshot: the store snapshot is the client's shown store.
    // A batch may land between the two reads; the next read sees them agree.
    let deadline = tokio::time::Instant::now() + STEP;
    loop {
        let app = handle.snapshot();
        let client = Arc::clone(&handle.client_snapshots().borrow());
        if Arc::ptr_eq(&app, client.shown().1) {
            assert!(logged_in_with_guilds(&app));
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the two snapshots never agreed"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    handle.shutdown().await;
}

/// The composer's draft save is the account's timer: the draft reaches the account's local
/// half of the settings only once that timer came back to the account.
#[tokio::test(flavor = "multi_thread")]
async fn timer_returns_to_its_account() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (_events, _applied, handle) =
        Runtime::new(devserver_config(), Paths::under(dir.path())).start();
    let events = handle.client_events();
    wait_for(&handle, "login and READY", logged_in_with_guilds).await;

    let account = |action| ClientEvent::Account(AccountKey::FIRST, CoreEvent::User(action));
    send(&events, account(UserAction::SelectChannel(GENERAL))).await;
    let text = "a draft kept by its account";
    send(
        &events,
        account(UserAction::ComposerEdited {
            channel_id: GENERAL,
            text: text.to_owned(),
            cursor: text.len(),
        }),
    )
    .await;
    let app = wait_for(&handle, "the draft saved after its timer", |app| {
        app.local_settings().as_ref().is_some_and(|settings| {
            settings.chat.drafts.get(&GENERAL).map(String::as_str) == Some(text)
        })
    })
    .await;
    assert!(logged_in_with_guilds(&app));

    handle.shutdown().await;
}

/// In phase A1 every timer carries its host account's key (`flaxative_core::effect_scope`):
/// there is no timer without one. The updater's first check is a timer the machine itself
/// starts (on `UpdateEvent::Started`, a machine event); it comes back and the machine's
/// updater checks the feed.
#[tokio::test(flavor = "multi_thread")]
async fn machine_timer_returns_to_the_machine() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (_events, mut applied_rx, handle) =
        Runtime::new(devserver_config(), Paths::under(dir.path())).start();

    let client = wait_for_client(&handle, "the updater's first check scheduled", |client| {
        client.machine.update.next_check.is_some()
    })
    .await;
    let timer = client
        .machine
        .update
        .next_check
        .expect("the first check is scheduled");
    applied(
        &mut applied_rx,
        "the first check's timer",
        |event| matches!(event, CoreEvent::Timer(id) if *id == timer),
    )
    .await;
    wait_for_client(&handle, "the machine's updater to check", |client| {
        client.machine.update.next_check != Some(timer)
    })
    .await;
    let feed = handle.update_feed().expect("the devserver runs");
    let checks = || {
        feed.requests()
            .iter()
            .filter(|request| request.path == "/_update/feed/nightly.json")
            .count()
    };
    let deadline = tokio::time::Instant::now() + STEP;
    while checks() == 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the feed was never checked"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    handle.shutdown().await;
}
