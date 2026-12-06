//! The machine runtime and the account links (multi-instance plan, Task 13): a machine
//! effect is executed once by the machine runtime, whichever way its event came in. Against
//! an in-process `DevServer` playing `fixtures/scenarios/basic.toml`; nothing here leaves the
//! loopback interface, touches the OS keyring or writes outside a temporary directory.
//!
//! The links' own tests (an earlier session's answer dropped, an account's effect on its own
//! link, a logout ending only that link's uploads and identity check token) are unit tests of
//! `src/account_link.rs`: a link is the crate's own type.

#![cfg(feature = "devserver")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use flaxative::desktop_rt::LinkOpener;
use flaxative::{AppSnapshot, ClientEvent, Config, Desktop, Handle, Runtime};
use flaxative_core::{AccountKey, App, Auth, CoreEvent, UserAction};
use flaxative_platform::Paths;
use url::Url;

/// Generous: the whole `basic` timeline takes about 3.5 s.
const STEP: Duration = Duration::from_secs(30);

/// The links the store asked to open.
#[derive(Default)]
struct Links(Mutex<Vec<String>>);

impl LinkOpener for Links {
    fn open(&self, url: &Url) {
        self.0.lock().unwrap().push(url.to_string());
    }
}

impl Links {
    fn opened(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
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

async fn until(what: &str, condition: impl Fn() -> bool) {
    tokio::time::timeout(STEP, async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for: {what}"));
}

/// "Open this link" is a machine effect (`Effect::OpenUrl`): asked through the account, then
/// through the front, the link opens once each time, never once per link.
#[tokio::test(flavor = "multi_thread")]
async fn machine_effect_runs_once() {
    let dir = tempfile::tempdir().expect("temp dir");
    let links = Arc::new(Links::default());
    let config = Config {
        devserver: Some("basic".to_owned()),
        ..Config::default()
    };
    let (_events, _applied, handle) = Runtime::new(config, Paths::under(dir.path()))
        .with_desktop(Desktop::new().with_link_opener(Arc::clone(&links) as Arc<dyn LinkOpener>))
        .start();
    wait_for(&handle, "login and READY", |app| {
        matches!(app.session.auth, Auth::LoggedIn { .. }) && !app.guilds.by_id.is_empty()
    })
    .await;
    let events = handle.client_events();
    let open = |url: &str| CoreEvent::User(UserAction::OpenUrl(Url::parse(url).expect("a URL")));

    events
        .send(ClientEvent::Account(
            AccountKey::FIRST,
            open("https://example.org/first"),
        ))
        .await
        .expect("the runtime is running");
    until("the first link opened", || !links.opened().is_empty()).await;
    events
        .send(ClientEvent::Front(open("https://example.org/second")))
        .await
        .expect("the runtime is running");
    until("the second link opened", || links.opened().len() >= 2).await;
    // Nothing more comes.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        links.opened(),
        ["https://example.org/first", "https://example.org/second"]
    );

    handle.shutdown().await;
}
