//! The member list after the gateway connection drops (#706), against an in-process
//! `DevServer` playing `fixtures/scenarios/basic.toml`: the server cuts the connection, a
//! member's status changes while the client is away, and once the client is back the list
//! must show it, whether the session was resumed or a new one was identified.
//!
//! The real server does not replay `GUILD_MEMBER_LIST_UPDATE` on a resume
//! (`session_dispatch.erl` `should_skip_replay_buffer`), and it answers a subscription to
//! ranges the session already holds with nothing (`guild_member_list_subscribe.erl`
//! `compute_ranges_to_sync`); the devserver does the same.

#![cfg(feature = "devserver")]

use std::time::Duration;

use flaxative::{AppSnapshot, Config, Handle, Runtime};
use flaxative_core::selectors::members::{MemberGroupKind, member_list};
use flaxative_core::{App, Auth, CoreEvent, GatewayState, UserAction};
use flaxative_platform::Paths;
use fluxer_devserver::GatewayControl;
use fluxer_proto::{Snowflake, UserStatus};
use tokio::sync::mpsc;

/// The first guild in `fixtures/gateway/ready.json`.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// `#general` of that guild.
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// The signed-in user, with the guild's hoisted role.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// Idle in `READY`, then `dnd` once the `basic` timeline has played.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// Offline in the fixtures.
const RELAY: Snowflake = Snowflake(1_554_240_000_000_000_003);
/// Generous: the whole `basic` timeline takes about 3.5 s.
const STEP: Duration = Duration::from_secs(30);

/// The member list as the user sees it: each group with its members.
type Groups = Vec<(MemberGroupKind, Vec<Snowflake>)>;

fn groups(app: &App) -> Groups {
    member_list(app, GUILD)
        .into_iter()
        .map(|group| {
            (
                group.kind,
                group
                    .members
                    .iter()
                    .map(|(member, _)| member.user.id())
                    .collect(),
            )
        })
        .collect()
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

/// Waits until the member list is `expected`; on timeout fails with the list it shows.
async fn wait_for_list(handle: &Handle, what: &str, expected: &Groups) {
    let mut snapshots = handle.snapshots();
    let reached =
        tokio::time::timeout(STEP, snapshots.wait_for(|app| groups(app) == *expected)).await;
    if reached.is_err() {
        let shown = groups(&handle.snapshot());
        panic!("{what}: the member list shows {shown:?}, expected {expected:?}");
    }
}

/// Waits until the devserver says `condition`.
async fn wait_on_server(
    gateway: &GatewayControl,
    what: &str,
    condition: impl Fn(&GatewayControl) -> bool,
) {
    let waited = tokio::time::timeout(STEP, async {
        while !condition(gateway) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        waited.is_ok(),
        "timed out waiting for the devserver: {what}"
    );
}

async fn send(events: &mpsc::Sender<CoreEvent>, action: UserAction) {
    events
        .send(CoreEvent::User(action))
        .await
        .expect("the runtime is running");
}

/// Logs in, shows `#general` and its member list, lets the timeline play, cuts the
/// connection (`resumable` or not), brings `relay` online while the client is away, and
/// checks the list once the client is back, then that later changes still arrive.
async fn member_list_survives_a_drop(resumable: bool) {
    let dir = tempfile::tempdir().expect("temp dir");
    let config = Config {
        devserver: Some("basic".to_owned()),
        ..Config::default()
    };
    let (events, _applied, handle) = Runtime::new(config, Paths::under(dir.path())).start();
    wait_for(&handle, "login and READY", |app| {
        matches!(app.session.auth, Auth::LoggedIn { .. }) && !app.guilds.by_id.is_empty()
    })
    .await;
    let gateway = handle.devserver_gateway().expect("the devserver runs");

    send(&events, UserAction::SelectGuild(Some(GUILD))).await;
    send(&events, UserAction::SelectChannel(GENERAL)).await;
    // The timeline's last event makes ada `dnd`: after it nothing else changes.
    wait_for(&handle, "ada's presence change of the timeline", |app| {
        app.presence.status(ADA) == UserStatus::Dnd
    })
    .await;
    wait_for_list(
        &handle,
        "before the drop",
        &vec![
            (MemberGroupKind::Role, vec![CHARLIE]),
            (MemberGroupKind::Online, vec![ADA]),
            (MemberGroupKind::Offline, vec![RELAY]),
        ],
    )
    .await;
    assert_eq!((gateway.identifies(), gateway.resumes()), (1, 0));

    // The network drops; relay comes online while the client cannot hear it.
    gateway.drop_connections(resumable);
    wait_on_server(&gateway, "the connection is down", |gateway| {
        gateway.live_connections() == 0
    })
    .await;
    gateway.set_member_status(RELAY, UserStatus::Online);

    if resumable {
        wait_on_server(&gateway, "the session resumed", |gateway| {
            gateway.resumes() == 1
        })
        .await;
    } else {
        wait_on_server(&gateway, "a new session", |gateway| {
            gateway.identifies() == 2
        })
        .await;
    }
    wait_for(&handle, "the gateway ready again", |app| {
        matches!(app.session.gateway, GatewayState::Ready { .. })
    })
    .await;
    assert_eq!(
        (gateway.identifies(), gateway.resumes()),
        if resumable { (1, 1) } else { (2, 0) },
        "the reconnect took the path under test"
    );
    wait_for_list(
        &handle,
        "after the reconnect",
        &vec![
            (MemberGroupKind::Role, vec![CHARLIE]),
            (MemberGroupKind::Online, vec![ADA, RELAY]),
        ],
    )
    .await;
    let app = handle.snapshot();
    assert_eq!(app.presence.status(RELAY), UserStatus::Online);
    assert_ne!(app.presence.status(ADA), UserStatus::Offline);

    // The subscription is live again: a change made now arrives.
    gateway.set_member_status(ADA, UserStatus::Offline);
    wait_for_list(
        &handle,
        "a change after the reconnect",
        &vec![
            (MemberGroupKind::Role, vec![CHARLIE]),
            (MemberGroupKind::Online, vec![RELAY]),
            (MemberGroupKind::Offline, vec![ADA]),
        ],
    )
    .await;
    let app = handle.snapshot();
    assert_eq!(app.presence.status(ADA), UserStatus::Offline);
    // And her row is drawn offline, from the list's own presence (#1537).
    let ada_row = member_list(&app, GUILD)
        .into_iter()
        .filter(|group| group.kind == MemberGroupKind::Offline)
        .flat_map(|group| group.members)
        .find(|(member, _)| member.user.id() == ADA)
        .map(|(_, status)| status);
    assert_eq!(ada_row, Some(UserStatus::Offline));

    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_member_list_is_current_after_a_resume() {
    member_list_survives_a_drop(true).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_member_list_is_current_after_a_new_session() {
    member_list_survives_a_drop(false).await;
}
