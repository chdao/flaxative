//! What one event costs the client (finding 2 of the whole-branch review of multi-instance):
//! an event that changes nothing machine-wide copies no machine and asks for no machine
//! write, and an account's event copies no other account's store. The UI holds the last
//! snapshot (as the runtime's `watch` channel does), so every store or machine the event
//! writes is copied once; `Arc::ptr_eq` against that snapshot says which were.
//!
//! Every instance here is a local one: nothing in `flaxative-core` sends anything.

use std::sync::Arc;

use flaxative_core::notif_settings::Clock;
use flaxative_core::{
    AccountKey, AccountsStored, ApiResult, Client, ClientAction, ClientEvent, ClientLoad,
    ClientSnapshot, CoreConfig, CoreEvent, LocalSettings, MachineRequest, UserAction,
};
use fluxer_proto::{GatewayEvent, Snowflake, Timestamp, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const MESSAGE_CREATE: &str = include_str!("../../../fixtures/gateway/message_create.json");

/// "general" of `ready.json`, where `message_create.json` is posted.
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// The user of `ready.json`.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// 2026-11-21T19:00:00Z.
const T0: i64 = 1_795_287_600_000;

/// The `n`th local instance (a port of its own: five accounts of the same user are five
/// accounts, identities being origin and user id).
fn instance(n: u16) -> Url {
    Url::parse(&format!("http://127.0.0.1:{}/", 4567 + n)).expect("instance URL")
}

fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

fn gateway(t: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch"))
}

fn well_known(instance: &Url) -> WellKnown {
    let base = instance.as_str().trim_end_matches('/');
    let text = WELL_KNOWN
        .replace("wss://fluxer.forked.io", &base.replacen("http", "ws", 1))
        .replace("https://fluxer.forked.io", base);
    serde_json::from_str(&text).expect("well_known fixture")
}

fn key(n: u32) -> AccountKey {
    AccountKey::from_stored(n).expect("a key")
}

/// A client from a fresh install with `count` accounts signed in, each on an instance of its
/// own, after its `READY`; the last one is in front.
fn client_of(count: u16) -> Client {
    let mut settings = LocalSettings::new(Uuid::from_u128(7), String::new());
    settings.instance_url = instance(0);
    let load = ClientLoad {
        machine: settings.split().0,
        stored: AccountsStored::default(),
        accounts: Vec::new(),
    };
    let (mut client, _) = Client::from_load(CoreConfig::new(instance(0)), load);
    client.set_clock(Clock::Fixed(
        Timestamp::from_unix_millis(T0).expect("timestamp"),
    ));
    for n in 0..count {
        if client.adding().is_none() {
            client.apply(ClientEvent::Client(ClientAction::StartAdding {
                instance: Some(instance(n)),
            }));
        }
        let account = client.adding().expect("an account is being added").key;
        for event in [
            CoreEvent::User(UserAction::SubmitLogin {
                login: "charlie@example.com".to_owned(),
                password: SecretString::from("correct horse"),
            }),
            CoreEvent::Api(ApiResult::Discover(well_known(&instance(n)))),
            CoreEvent::Api(ApiResult::Login(
                serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
            )),
            gateway("READY", payload(READY)),
        ] {
            client.apply(ClientEvent::Account(account, event));
        }
        assert_eq!(account, key(u32::from(n) + 1));
        assert!(
            client
                .account(account)
                .is_some_and(|a| a.app.session.user().is_some())
        );
    }
    assert_eq!(client.accounts().len(), usize::from(count));
    client
}

/// A message in "general" from someone else, newer than any of the fixture's.
fn message(id: u64, mention_me: bool) -> CoreEvent {
    let mut d = payload(MESSAGE_CREATE);
    d["id"] = json!(id.to_string());
    if mention_me {
        d["content"] = json!(format!("<@{}> look", CHARLIE.0));
        d["mentions"] = json!([{
            "id": CHARLIE.0.to_string(),
            "username": "charlie",
            "discriminator": "0001",
        }]);
    }
    assert_eq!(d["channel_id"], json!(GENERAL.0.to_string()));
    gateway("MESSAGE_CREATE", d)
}

/// What `event` on account `on` copied, against the snapshot the UI held before it: whether
/// the machine was, and which accounts' stores.
fn copied(client: &mut Client, on: AccountKey, event: CoreEvent) -> (bool, Vec<AccountKey>) {
    let held: ClientSnapshot = client.snapshot();
    client.apply(ClientEvent::Account(on, event));
    let machine = !Arc::ptr_eq(&held.machine, client.machine());
    let stores = held
        .accounts
        .iter()
        .filter(|(key, app)| {
            client
                .account(*key)
                .is_some_and(|account| !Arc::ptr_eq(app, &account.app))
        })
        .map(|(key, _)| *key)
        .collect();
    (machine, stores)
}

#[test]
fn a_message_on_the_only_account_writes_no_machine() {
    let mut client = client_of(1);
    // The account's own reducers ask for no machine write.
    let mut app = (*client.account(key(1)).expect("a1").app).clone();
    let mut next_id = 1_000_000;
    let output = app.apply_account(message(1_554_260_000_000_000_001, false), &mut next_id);
    assert!(
        !output
            .requests
            .iter()
            .any(|request| matches!(request, MachineRequest::Write(_))),
        "{:?}",
        output.requests
    );
    // Through the client: the machine is not copied; the account's own store is.
    let (machine, stores) = copied(
        &mut client,
        key(1),
        message(1_554_260_000_000_000_002, false),
    );
    assert!(!machine, "the machine was copied");
    assert_eq!(stores, vec![key(1)]);
    assert!(Arc::ptr_eq(
        &client.account(key(1)).expect("a1").app.machine,
        client.machine()
    ));
}

#[test]
fn a_message_on_one_of_five_accounts_copies_no_other_store() {
    let mut client = client_of(5);
    assert_eq!(client.front(), Some(key(5)));
    // On the account in front, and on one behind it: only that account's store is copied.
    for on in [key(5), key(1)] {
        let (machine, stores) = copied(&mut client, on, message(1_554_260_000_000_000_010, false));
        assert!(!machine, "{on}: the machine was copied");
        assert_eq!(stores, vec![on], "{on}");
    }
}

#[test]
fn a_mention_on_the_front_account_of_five_copies_no_other_store() {
    let mut client = client_of(5);
    // A mention changes the badge, a machine fact: the machine is written, and no other
    // account's store is copied for it (none of them reads the badge).
    let (machine, stores) = copied(
        &mut client,
        key(5),
        message(1_554_260_000_000_000_020, true),
    );
    assert!(machine, "the badge is the machine's");
    assert_eq!(stores, vec![key(5)]);
    assert!(Arc::ptr_eq(&client.shown().app.machine, client.machine()));
    // On an account behind the front one: the account shown takes the new machine (the
    // window draws it), no other.
    let (machine, stores) = copied(
        &mut client,
        key(1),
        message(1_554_260_000_000_000_021, true),
    );
    assert!(machine, "the badge is the machine's");
    assert_eq!(stores, vec![key(1), key(5)]);
}
