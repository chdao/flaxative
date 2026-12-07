//! The unread counts capability (unread counts plan, Task 10; spec §5.1 and the plan's
//! capability rule):
//!
//! - `Session::unread_counts` is the answer of the **last live READY** (its
//!   `gateway_features` hold `unread_counts`): never set by discovery alone, kept across a
//!   disconnect, `false` before the first READY, after a logout and when the instance changes;
//! - `App::unread_counts_supported()` (`Session::unread_counts_live()`) is that answer **and**
//!   the gateway live on the connection that gave it;
//! - while it is `false` the account sends no `ApiRequest::UnreadCounts`, uses no
//!   `unread_count` of a payload and has no community number. There is no probe.
//!
//! Every instance here is a local one (the devserver's two worlds, `127.0.0.1:4567` and
//! `localhost:4568`); `flaxative-core` sends nothing itself, and no effect of these tests is
//! carried out.

use flaxative_core::notif_settings::Clock;
use flaxative_core::{
    AccountKey, AccountsStored, ApiRequest, ApiResult, App, ChannelUnread, Client, ClientAction,
    ClientEvent, ClientLoad, CoreConfig, CoreEvent, Effect, GatewayState, LocalSettings,
    MachineSettings, UserAction, guild_unread_count, unread_count,
};
use fluxer_proto::models::{UnreadCountsRequest, UnreadCountsResponse};
use fluxer_proto::{GatewayEvent, LoginResponse, Snowflake, Timestamp, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
/// A READY whose read states carry `unread_count` and `unread_through` on some rows.
const READY_COUNTS: &str = include_str!("../../../fixtures/dailyuse/ready_unread_counts.json");
const SECOND_WELL_KNOWN: &str = include_str!("../../../fixtures/worlds/second/well_known.json");
const LOGIN_OTTO: &str = include_str!("../../../fixtures/worlds/second/login_ok.json");
const SECOND_READY: &str = include_str!("../../../fixtures/worlds/second/ready.json");
const MESSAGE_CREATE: &str = include_str!("../../../fixtures/gateway/message_create.json");
const MESSAGE_DELETE: &str = include_str!("../../../fixtures/gateway/message_delete.json");
const MESSAGE_DELETE_BULK: &str =
    include_str!("../../../fixtures/gateway/message_delete_bulk.json");
const PASSIVE_UPDATES: &str = include_str!("../../../fixtures/gateway/passive_updates.json");
const UNREAD_COUNTS_RESPONSE: &str =
    include_str!("../../../fixtures/dailyuse/unread_counts_response.json");

/// The READY guild and its `#general`, whose read state says 7 unread.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);

/// The client's clock: 2026-12-07T12:00:00Z.
const T0: i64 = 1_796_644_800_000;

const WITH: &[&str] = &["presence_activities", "unread_counts"];
const WITHOUT: &[&str] = &["presence_activities"];

/// The devserver's first world.
fn first() -> Url {
    Url::parse("http://127.0.0.1:4567/").expect("instance URL")
}

/// The devserver's second world.
fn second() -> Url {
    Url::parse("http://localhost:4568/").expect("instance URL")
}

fn key(n: u32) -> AccountKey {
    AccountKey::from_stored(n).expect("a key")
}

/// The discovery document of `instance`: the fixture's endpoints moved there, with
/// `features.unread_counts` as `advertised`.
fn well_known(instance: &Url, advertised: bool) -> WellKnown {
    let base = instance.as_str().trim_end_matches('/');
    let ws = base.replacen("http", "ws", 1);
    let text = if instance.host_str() == Some("localhost") {
        SECOND_WELL_KNOWN
            .replace("wss://elsewhere.example", &ws)
            .replace("https://elsewhere.example", base)
    } else {
        WELL_KNOWN
            .replace("wss://fluxer.forked.io", &ws)
            .replace("https://fluxer.forked.io", base)
    };
    let mut document: Value = serde_json::from_str(&text).expect("well_known fixture");
    document["features"]["unread_counts"] = json!(advertised);
    serde_json::from_value(document).expect("well_known document")
}

fn login(fixture: &str) -> LoginResponse {
    serde_json::from_str(fixture).expect("login fixture")
}

/// The READY of a fixture frame, of the connection `session`, with `features` as its
/// `gateway_features` (`None`: the key is absent, a gateway from before the list).
fn ready_payload(fixture: &str, session: &str, features: Option<&[&str]>) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    let mut d = frame["d"].clone();
    d["session_id"] = json!(session);
    let payload = d.as_object_mut().expect("READY payload");
    match features {
        Some(list) => {
            payload.insert("gateway_features".to_owned(), json!(list));
        }
        None => {
            payload.remove("gateway_features");
        }
    }
    d
}

fn dispatch(name: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(name, d).expect("well-formed dispatch"))
}

/// A fixture frame's dispatch.
fn frame(fixture: &str) -> CoreEvent {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    dispatch(
        frame["t"].as_str().expect("a dispatch name"),
        frame["d"].clone(),
    )
}

/// A connection becoming live with `session`'s READY, as the runtime reports it: the state
/// first, then the dispatch.
fn connect(app: &mut App, session: &str, features: Option<&[&str]>) -> Vec<Effect> {
    let mut effects = app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: session.to_owned(),
    }));
    effects.extend(app.apply(dispatch(
        "READY",
        ready_payload(READY_COUNTS, session, features),
    )));
    effects
}

fn state(app: &mut App, state: GatewayState) -> Vec<Effect> {
    app.apply(CoreEvent::GatewayState(state))
}

fn submit_login() -> CoreEvent {
    CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    })
}

/// A store on the first world, discovery saying `advertised`, logged in, before any READY.
fn logged_in(advertised: bool) -> App {
    let mut app = App::new(CoreConfig::new(first()));
    app.apply(submit_login());
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known(
        &first(),
        advertised,
    ))));
    app.apply(CoreEvent::Api(ApiResult::Login(login(LOGIN_OK))));
    assert!(app.session.user().is_some(), "logged in");
    app
}

/// Asserts the flag, its live half and what the store answers with agree on `expected`.
fn assert_supported(app: &App, granted: bool, live: bool) {
    assert_eq!(app.session.unread_counts, granted, "the READY's answer");
    assert_eq!(
        app.session.unread_counts_live(),
        live,
        "live on this connection"
    );
    assert_eq!(app.unread_counts_supported(), live);
}

#[test]
fn discovery_alone_does_not_grant_it() {
    let app = logged_in(true);
    assert!(app.session.unread_counts_advertised, "reported");
    assert_supported(&app, false, false);

    let quiet = logged_in(false);
    assert!(!quiet.session.unread_counts_advertised);
    assert_supported(&quiet, false, false);
}

#[test]
fn a_live_ready_grants_it() {
    let mut app = logged_in(true);
    connect(&mut app, "s1", Some(WITH));
    assert_supported(&app, true, true);

    // Discovery saying no does not stop a live READY from granting it (it is only reported).
    let mut quiet = logged_in(false);
    connect(&mut quiet, "s1", Some(WITH));
    assert!(!quiet.session.unread_counts_advertised);
    assert_supported(&quiet, true, true);
}

#[test]
fn a_ready_without_the_entry_takes_it_back() {
    let mut app = logged_in(true);
    connect(&mut app, "s1", Some(WITH));
    assert_supported(&app, true, true);
    connect(&mut app, "s2", Some(WITHOUT));
    assert_supported(&app, false, false);

    // A gateway from before `gateway_features` says no as well.
    connect(&mut app, "s3", Some(WITH));
    assert_supported(&app, true, true);
    connect(&mut app, "s4", None);
    assert_supported(&app, false, false);
}

#[test]
fn kept_across_a_disconnect() {
    let mut app = logged_in(true);
    connect(&mut app, "s1", Some(WITH));

    // The connection drops: the answer is kept (the rail does not flicker), nothing sends.
    state(&mut app, GatewayState::Reconnecting);
    assert_supported(&app, true, false);
    state(&mut app, GatewayState::Resuming);
    assert_supported(&app, true, false);

    // RESUMED keeps the READY it resumes.
    state(
        &mut app,
        GatewayState::Ready {
            session_id: "s1".to_owned(),
        },
    );
    app.apply(CoreEvent::Gateway(GatewayEvent::Resumed));
    assert_supported(&app, true, true);

    // A new connection: live only once its own READY says so.
    state(&mut app, GatewayState::Reconnecting);
    state(&mut app, GatewayState::Identifying);
    state(
        &mut app,
        GatewayState::Ready {
            session_id: "s2".to_owned(),
        },
    );
    assert_supported(&app, true, false);
    app.apply(dispatch(
        "READY",
        ready_payload(READY_COUNTS, "s2", Some(WITH)),
    ));
    assert_supported(&app, true, true);
}

#[test]
fn logout_and_instance_change_clear_it() {
    let mut app = logged_in(true);
    connect(&mut app, "s1", Some(WITH));
    assert_supported(&app, true, true);
    app.apply(CoreEvent::User(UserAction::Logout));
    assert!(app.session.user().is_none(), "logged out");
    assert_supported(&app, false, false);
    assert!(!app.session.unread_counts_advertised, "after logout");

    // A logged-out session holds neither, so changing the instance (allowed only then) has
    // nothing left to clear; the other instance's READY decides anew.
    app.apply(CoreEvent::User(UserAction::SetInstance(second())));
    assert!(!app.session.unread_counts_advertised, "another instance");
    assert_supported(&app, false, false);
}

fn ts(ms: i64) -> Timestamp {
    Timestamp::from_unix_millis(ms).expect("timestamp")
}

fn machine_settings() -> MachineSettings {
    let mut settings = LocalSettings::new(Uuid::from_u128(10), String::new());
    settings.instance_url = first();
    settings.split().0
}

/// A client from storage with nothing in it: the login screen on the first world.
fn empty_client() -> Client {
    let load = ClientLoad {
        machine: machine_settings(),
        stored: AccountsStored::default(),
        accounts: Vec::new(),
    };
    let mut client = Client::from_load(CoreConfig::new(first()), load).0;
    client.set_clock(Clock::Fixed(ts(T0)));
    client
}

/// Signs `account` in on `instance` with the login fixture `fixture`.
fn sign_in(client: &mut Client, account: AccountKey, instance: &Url, fixture: &str) {
    for event in [
        CoreEvent::User(UserAction::SetInstance(instance.clone())),
        submit_login(),
        CoreEvent::Api(ApiResult::Discover(well_known(instance, true))),
        CoreEvent::Api(ApiResult::Login(login(fixture))),
    ] {
        client.apply(ClientEvent::Account(account, event));
    }
}

/// `account`'s connection `session` becoming live with the READY of `fixture`.
fn client_connect(
    client: &mut Client,
    account: AccountKey,
    fixture: &str,
    session: &str,
    features: &[&str],
) {
    client.apply(ClientEvent::Account(
        account,
        CoreEvent::GatewayState(GatewayState::Ready {
            session_id: session.to_owned(),
        }),
    ));
    client.apply(ClientEvent::Account(
        account,
        dispatch("READY", ready_payload(fixture, session, Some(features))),
    ));
}

fn supported(client: &Client, account: AccountKey) -> bool {
    client
        .account(account)
        .expect("an account")
        .app
        .unread_counts_supported()
}

#[test]
fn two_accounts_keep_their_own_flag() {
    // `charles` on the first world (`a1`), which counts, and `otto` on the second (`a2`, in
    // front), which does not.
    let mut client = empty_client();
    let a = client.shown().key;
    sign_in(&mut client, a, &first(), LOGIN_OK);
    client_connect(&mut client, a, READY_COUNTS, "a-1", WITH);
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(second()),
    }));
    let b = client.adding().expect("an account is being added").key;
    sign_in(&mut client, b, &second(), LOGIN_OTTO);
    client_connect(&mut client, b, SECOND_READY, "b-1", WITHOUT);
    assert_eq!((a, b), (key(1), key(2)));
    assert_eq!(client.front(), Some(b));
    assert!(supported(&client, a), "the first world counts");
    assert!(!supported(&client, b), "the second world does not");

    // Another READY of one account changes only that account's flag.
    client_connect(&mut client, b, SECOND_READY, "b-2", WITH);
    assert!(supported(&client, a));
    assert!(supported(&client, b), "the second world now says yes");
    client_connect(&mut client, a, READY_COUNTS, "a-2", WITHOUT);
    assert!(!supported(&client, a), "the first world now says no");
    assert!(supported(&client, b));

    // One account's logout leaves the other's flag.
    client_connect(&mut client, a, READY_COUNTS, "a-3", WITH);
    client.apply(ClientEvent::Client(ClientAction::LogOut(b)));
    assert!(!supported(&client, b), "logged out");
    assert!(supported(&client, a));
}

/// The unread counts requests among `effects`, as their `Debug`.
fn unread_requests(effects: &[Effect]) -> Vec<String> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { req, .. } if req.is_unread_counts() => Some(format!("{req:?}")),
            _ => None,
        })
        .collect()
}

/// The timers among `effects`.
fn timers(effects: &[Effect]) -> Vec<CoreEvent> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, .. } => Some(CoreEvent::Timer(*id)),
            _ => None,
        })
        .collect()
}

/// Asserts that no channel of the store has a known count and no community a number.
fn assert_no_number(app: &App) {
    for guild in app.guilds.by_id.keys() {
        assert_eq!(guild_unread_count(app, *guild), None, "guild {guild}");
    }
    for channel in app.channels.by_id.keys() {
        assert!(
            !matches!(unread_count(app, *channel), ChannelUnread::Known(_)),
            "channel {channel}"
        );
    }
}

/// Charles's rule: "make sure the server emits that capability to the client so that we don't
/// poke servers that don't have it." Spec §5.1: no probe.
#[test]
fn no_unread_count_request_without_capability() {
    // Discovery says yes (a mixed deploy), the READY's rows carry counts, but the READY does
    // not list the feature: only the READY decides.
    let mut app = logged_in(true);
    let mut effects = connect(&mut app, "s1", Some(WITHOUT));
    assert!(!app.unread_counts_supported());
    assert!(app.guilds.by_id.contains_key(&GUILD), "the READY landed");
    assert!(
        flaxative_core::read_state::unread(&app, GENERAL),
        "#general is unread, and its row says 7"
    );
    assert_no_number(&app);

    let general = GENERAL.to_string();
    let mut events = vec![
        frame(MESSAGE_CREATE),
        frame(MESSAGE_DELETE),
        frame(MESSAGE_DELETE_BULK),
        frame(PASSIVE_UPDATES),
        dispatch(
            "MESSAGE_ACK",
            json!({
                "channel_id": general,
                "message_id": "1554250000000000001",
                "mention_count": 0
            }),
        ),
        dispatch(
            "MESSAGE_ACK",
            json!({
                "channel_id": general,
                "message_id": "1554245000000000000",
                "mention_count": 0
            }),
        ),
        CoreEvent::User(UserAction::MarkUnread {
            channel_id: GENERAL,
            message_id: Snowflake(1_554_250_000_000_000_002),
        }),
        CoreEvent::User(UserAction::MarkGuildRead(GUILD)),
        // An answer nobody asked for is not used.
        CoreEvent::Api(ApiResult::UnreadCounts(
            serde_json::from_str::<UnreadCountsResponse>(UNREAD_COUNTS_RESPONSE)
                .expect("the response fixture"),
        )),
        // A disconnect and a resume on the same session.
        CoreEvent::GatewayState(GatewayState::Reconnecting),
        CoreEvent::GatewayState(GatewayState::Ready {
            session_id: "s1".to_owned(),
        }),
        CoreEvent::Gateway(GatewayEvent::Resumed),
        // A new READY that still does not list it.
        dispatch("READY", ready_payload(READY_COUNTS, "s1", Some(WITHOUT))),
    ];
    // Every timer the store set fires, twice over.
    for _ in 0..2 {
        events.extend(timers(&effects));
        let mut next = Vec::new();
        for event in events.drain(..) {
            let out = app.apply(event);
            assert_eq!(unread_requests(&out), Vec::<String>::new());
            next.extend(out);
            assert_no_number(&app);
        }
        effects = next;
    }
    assert_eq!(unread_requests(&effects), Vec::<String>::new());
    assert!(!app.unread_counts_supported());
}

#[test]
fn the_request_is_marked() {
    let request = ApiRequest::UnreadCounts(UnreadCountsRequest {
        channel_ids: vec![GENERAL],
    });
    assert!(request.is_unread_counts());
    assert!(!request.is_cosmetics());
    assert!(!request.needs_personal_nameplates());
    assert!(!request.needs_guild_tags());
    assert!(!ApiRequest::Me.is_unread_counts());
}
