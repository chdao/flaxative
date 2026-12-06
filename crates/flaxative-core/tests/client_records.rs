//! The client built from what storage holds (multi-instance plan, Task 14): the account
//! records, the front, the next key and each account's half of the settings, token and
//! cached `READY`; the record writes it emits (`PersistOp::SaveAccounts`), and the one
//! request to file the token under the user id (`PersistOp::RekeyToken`).
//!
//! Every instance here is a local one: nothing in `flaxative-core` sends anything, and no test
//! names the live instance.

use std::sync::Arc;

use flaxative_core::browser_signin::BrowserAction;
use flaxative_core::notif_settings::Clock;
use flaxative_core::{
    AccountKey, AccountLocal, AccountRecord, AccountsStored, ApiRequest, ApiResult, App, Client,
    ClientEvent, ClientLoad, CoreConfig, CoreEvent, Effect, LoadedAccount, LocalSettings,
    MachineSettings, PersistOp, PersistResult, RecoveryAction, UserAction,
};
use fluxer_proto::{GatewayEvent, ReadyPayload, Snowflake, Timestamp, UserPrivate, WellKnown};
use secrecy::SecretString;
use serde_json::Value;
use url::Url;
use uuid::Uuid;

mod solo_replay;

use solo_replay::{READY, T0, WELL_KNOWN, corpus, payload, same_store, shown, timers, untagged};

const FIXTURE_TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";

/// The devserver's first world.
fn local() -> Url {
    Url::parse("http://127.0.0.1:4567/").expect("instance URL")
}

/// The devserver's second world.
fn other() -> Url {
    Url::parse("http://localhost:4568/").expect("instance URL")
}

fn key(n: u32) -> AccountKey {
    AccountKey::from_stored(n).expect("a key")
}

fn config() -> CoreConfig {
    CoreConfig::new(local())
}

/// Fresh settings on the local instance.
fn settings() -> LocalSettings {
    let mut settings = LocalSettings::new(Uuid::from_u128(7), String::new());
    settings.instance_url = local();
    settings
}

fn machine_settings() -> MachineSettings {
    settings().split().0
}

fn ready() -> ReadyPayload {
    serde_json::from_value(payload(READY)).expect("READY payload")
}

/// The user of the `READY` fixture, as `GET /users/@me` returns it.
fn me() -> UserPrivate {
    ready().user
}

fn record(n: u32, instance: Url) -> AccountRecord {
    AccountRecord {
        key: key(n),
        instance,
        user_id: None,
        username: None,
        avatar: None,
        collapsed: false,
    }
}

/// The record of the `READY` fixture's user.
fn known_record(n: u32) -> AccountRecord {
    let me = me();
    AccountRecord {
        user_id: Some(me.id),
        username: Some(me.username),
        avatar: me.avatar,
        ..record(n, local())
    }
}

fn kept(n: u32, instance: Url, token: Option<&str>) -> LoadedAccount {
    LoadedAccount {
        key: key(n),
        token: token.map(SecretString::from),
        local: AccountLocal::new(instance),
        cached_ready: None,
        token_unreadable: false,
    }
}

fn load(stored: AccountsStored, accounts: Vec<LoadedAccount>) -> ClientLoad {
    ClientLoad {
        machine: machine_settings(),
        stored,
        accounts,
    }
}

/// The account lists the effects save, in order.
fn saved(effects: &[(Option<AccountKey>, Effect)]) -> Vec<AccountsStored> {
    effects
        .iter()
        .filter_map(|(key, effect)| match effect {
            Effect::Persist(PersistOp::SaveAccounts(stored)) => {
                assert_eq!(*key, None, "the account list is the machine's");
                Some(stored.clone())
            }
            _ => None,
        })
        .collect()
}

/// The re-key requests among the effects: the account each is for and the user id.
fn rekeys(effects: &[(Option<AccountKey>, Effect)]) -> Vec<(Option<AccountKey>, Snowflake)> {
    effects
        .iter()
        .filter_map(|(key, effect)| match effect {
            Effect::Persist(PersistOp::RekeyToken { user_id }) => Some((*key, *user_id)),
            _ => None,
        })
        .collect()
}

/// The API requests among the effects, with the account each is for.
fn requests(effects: &[(Option<AccountKey>, Effect)]) -> Vec<(Option<AccountKey>, String)> {
    effects
        .iter()
        .filter_map(|(key, effect)| match effect {
            Effect::Api { req, .. } => Some((*key, format!("{req:?}"))),
            _ => None,
        })
        .collect()
}

fn well_known() -> WellKnown {
    // The fixture's endpoints are the live instance's; these are the devserver's.
    let local = WELL_KNOWN
        .replace("wss://fluxer.forked.io", "ws://127.0.0.1:4567")
        .replace("https://fluxer.forked.io", "http://127.0.0.1:4567");
    serde_json::from_str(&local).expect("well_known fixture")
}

/// Signs `a<n>` in with its stored token: discovery, then `Me`. Returns every effect.
fn restore(client: &mut Client, n: u32) -> Vec<(Option<AccountKey>, Effect)> {
    let mut effects = client.apply(ClientEvent::Account(
        key(n),
        CoreEvent::Api(ApiResult::Discover(well_known())),
    ));
    effects.extend(client.apply(ClientEvent::Account(
        key(n),
        CoreEvent::Api(ApiResult::Me(Box::new(me()))),
    )));
    effects
}

fn live_ready(n: u32) -> ClientEvent {
    ClientEvent::Account(
        key(n),
        CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))),
    )
}

#[test]
fn load_builds_accounts_in_record_order_with_front() {
    let mut first = kept(3, other(), Some(FIXTURE_TOKEN));
    first.local.drafts.insert(Snowflake(10), "on a3".to_owned());
    let mut second = kept(1, local(), None);
    second
        .local
        .drafts
        .insert(Snowflake(10), "on a1".to_owned());
    let mut machine = machine_settings();
    machine.sidebar_width = 300;
    let stored = AccountsStored {
        accounts: vec![record(3, other()), record(1, local())],
        front: Some(key(1)),
        next_key: 5,
        last_instance: None,
    };
    // Kept in another order than the records: the records' is the rail's.
    let stored_load = ClientLoad {
        machine,
        stored,
        accounts: vec![second, first],
    };
    let (client, effects) = Client::from_load(config(), stored_load);

    let keys: Vec<AccountKey> = client.accounts().iter().map(|a| a.key).collect();
    assert_eq!(keys, vec![key(3), key(1)]);
    assert_eq!(client.front(), Some(key(1)));
    assert_eq!(client.machine().front, Some(key(1)));
    assert_eq!(client.shown().key, key(1));
    assert!(client.snapshot().adding.is_none());
    // Each account has its own half and instance, and reads the client's machine.
    for (n, instance, draft) in [(3, other(), "on a3"), (1, local(), "on a1")] {
        let app = &client.account(key(n)).expect("loaded").app;
        let local = app.local.as_ref().expect("the account's half is loaded");
        assert_eq!(local.instance_url, instance, "a{n}");
        assert_eq!(app.session.instance, instance, "a{n}");
        assert_eq!(
            local.drafts.get(&Snowflake(10)).map(String::as_str),
            Some(draft)
        );
        assert!(Arc::ptr_eq(&app.machine, client.machine()), "a{n}");
    }
    assert_eq!(client.machine().ui.sidebar_width, 300);
    // Only the account with a token checks it, and its request carries its key.
    assert_eq!(
        requests(&effects),
        vec![(Some(key(3)), format!("{:?}", ApiRequest::Discover))]
    );
    // Nothing about the records was written: they are as stored.
    assert!(saved(&effects).is_empty(), "{effects:?}");
    assert!(rekeys(&effects).is_empty(), "{effects:?}");

    // A front that names no account is the first one; the next key is past every key.
    let without_files = load(
        AccountsStored {
            accounts: vec![record(2, local()), record(7, other())],
            front: Some(key(4)),
            next_key: 0,
            last_instance: None,
        },
        Vec::new(),
    );
    let (mut client, _) = Client::from_load(config(), without_files);
    assert_eq!(client.front(), Some(key(2)));
    // An account without kept files starts with nothing on its record's instance.
    let app = &client.account(key(7)).expect("loaded").app;
    assert_eq!(app.local.as_ref().map(|l| &l.instance_url), Some(&other()));
    assert!(app.local.as_ref().is_some_and(|l| l.drafts.is_empty()));
    // The next key shows in the list the first sign-in saves.
    let mut effects = client.apply(ClientEvent::Account(
        key(2),
        CoreEvent::User(flaxative_core::UserAction::SubmitLogin {
            login: "charlie@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        }),
    ));
    effects.extend(client.apply(ClientEvent::Account(
        key(2),
        CoreEvent::Api(ApiResult::Discover(well_known())),
    )));
    effects.extend(client.apply(ClientEvent::Account(
        key(2),
        CoreEvent::Api(ApiResult::Login(
            serde_json::from_str(solo_replay::LOGIN_OK).expect("login_ok fixture"),
        )),
    )));
    let lists = saved(&effects);
    assert_eq!(lists.len(), 1, "{effects:?}");
    assert_eq!(lists[0].next_key, 8);
    assert_eq!(lists[0].front, Some(key(2)));
}

#[test]
fn no_accounts_starts_adding_with_the_default_instance() {
    let (client, effects) = Client::from_load(config(), load(AccountsStored::default(), vec![]));
    assert!(client.accounts().is_empty());
    assert_eq!(client.front(), None);
    assert_eq!(client.machine().front, None);
    let snapshot = client.snapshot();
    let (adding, app) = snapshot.adding.clone().expect("an account is being added");
    assert_eq!(adding, AccountKey::FIRST);
    assert_eq!(client.shown().key, AccountKey::FIRST);
    assert_eq!(snapshot.shown().0, AccountKey::FIRST);
    // The login screen, on the client's instance, with the machine's settings loaded.
    assert!(app.session.user().is_none());
    assert_eq!(app.session.instance, local());
    assert_eq!(
        app.local.as_ref().map(|l| &l.instance_url),
        Some(&local()),
        "the account's half is a new one on the default instance"
    );
    assert_eq!(app.machine.settings, Some(machine_settings()));
    // Nothing is checked, saved or re-keyed.
    assert!(requests(&effects).is_empty(), "{effects:?}");
    assert!(saved(&effects).is_empty(), "{effects:?}");
    assert!(rekeys(&effects).is_empty(), "{effects:?}");
    for (key, _) in &effects {
        assert!(matches!(key, None | Some(AccountKey::FIRST)), "{effects:?}");
    }
}

/// A fresh install names no instance (#1556): the account being added is on none, and
/// nothing is asked of any instance until the login screen names one.
#[test]
fn no_instance_starts_adding_on_none_and_sends_nothing() {
    let (mut client, effects) = Client::from_load(
        CoreConfig::without_instance(),
        load(AccountsStored::default(), vec![]),
    );
    assert!(requests(&effects).is_empty(), "{effects:?}");
    let snapshot = client.snapshot();
    let (_, app) = snapshot.adding.clone().expect("an account is being added");
    assert!(!app.session.has_instance());
    assert!(flaxative_core::is_no_instance(&app.session.instance));

    // Every way of asking the instance something is ignored without one.
    let mut effects = Vec::new();
    for action in [
        UserAction::SubmitLogin {
            login: "someone@example.com".to_owned(),
            password: SecretString::from("made up"),
        },
        UserAction::OpenRegistration,
        UserAction::Recovery(RecoveryAction::Open),
        UserAction::BrowserSignIn(BrowserAction::Start { login: None }),
    ] {
        effects.extend(client.apply(ClientEvent::Front(CoreEvent::User(action))));
    }
    assert!(requests(&effects).is_empty(), "{effects:?}");
    assert!(!client.shown().app.session.has_instance());

    // Once the user names one, a login asks it.
    let mut effects = Vec::new();
    for action in [
        UserAction::SetInstance(local()),
        UserAction::SubmitLogin {
            login: "someone@example.com".to_owned(),
            password: SecretString::from("made up"),
        },
    ] {
        effects.extend(client.apply(ClientEvent::Front(CoreEvent::User(action))));
    }
    assert_eq!(client.shown().app.session.instance, local());
    let sent = requests(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert!(sent[0].1.starts_with("Discover"), "{sent:?}");
}

#[test]
fn login_while_adding_records_the_first_account() {
    let (mut client, _) = Client::from_load(config(), load(AccountsStored::default(), vec![]));
    let mut effects = Vec::new();
    for event in solo_replay::login() {
        effects.extend(client.apply(ClientEvent::Front(event)));
    }
    assert_eq!(client.front(), Some(AccountKey::FIRST));
    assert_eq!(client.machine().front, Some(AccountKey::FIRST));
    assert!(client.snapshot().adding.is_none());
    let keys: Vec<AccountKey> = client.accounts().iter().map(|a| a.key).collect();
    assert_eq!(keys, vec![AccountKey::FIRST]);
    // The user the login names (the `READY` fixture is another user's: the record keeps the
    // first, plan Task 16 decides what another user on the account is).
    let login: Value = serde_json::from_str(solo_replay::LOGIN_OK).expect("login_ok fixture");
    let user: UserPrivate = serde_json::from_value(login["user"].clone()).expect("user");
    let lists = saved(&effects);
    assert_eq!(lists.len(), 1, "saved once: {effects:?}");
    assert_eq!(
        lists[0],
        AccountsStored {
            accounts: vec![AccountRecord {
                key: AccountKey::FIRST,
                instance: local(),
                user_id: Some(user.id),
                username: Some(user.username.clone()),
                avatar: user.avatar.clone(),
                collapsed: false,
            }],
            front: Some(AccountKey::FIRST),
            next_key: 2,
            last_instance: None,
        }
    );
    assert_eq!(rekeys(&effects), vec![(Some(AccountKey::FIRST), user.id)]);
    // The token is saved before it is asked to move.
    let save = effects
        .iter()
        .position(|(_, e)| matches!(e, Effect::Persist(PersistOp::SaveToken(_))))
        .expect("the token is saved");
    let rekey = effects
        .iter()
        .position(|(_, e)| matches!(e, Effect::Persist(PersistOp::RekeyToken { .. })))
        .expect("re-keyed");
    assert!(save < rekey, "{effects:?}");
}

/// The user the login fixture signs in.
fn login_user() -> UserPrivate {
    let login: Value = serde_json::from_str(solo_replay::LOGIN_OK).expect("login_ok fixture");
    serde_json::from_value(login["user"].clone()).expect("user")
}

/// Picks `instance` on the logged-out `a<n>`, then signs in there. Returns every effect.
fn sign_in_on(client: &mut Client, n: u32, instance: Url) -> Vec<(Option<AccountKey>, Effect)> {
    let mut effects = client.apply(ClientEvent::Account(
        key(n),
        CoreEvent::User(flaxative_core::UserAction::SetInstance(instance)),
    ));
    for event in [
        CoreEvent::User(flaxative_core::UserAction::SubmitLogin {
            login: "charlie@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        }),
        CoreEvent::Api(ApiResult::Discover(well_known())),
        CoreEvent::Api(ApiResult::Login(
            serde_json::from_str(solo_replay::LOGIN_OK).expect("login_ok fixture"),
        )),
    ] {
        effects.extend(client.apply(ClientEvent::Account(key(n), event)));
    }
    effects
}

#[test]
fn sign_in_on_another_instance_on_a_record_without_a_user_takes_it_over() {
    // A record without a user (an upgraded install signed out, or without a cached `READY`):
    // the user picks another instance on the login screen and signs in there. The record
    // follows its login screen (as storage's `follow_login_instance` does) and the login takes
    // it over: its half and cache stay with it, as in the one-account build, and no record is
    // ever dropped, so storage never deletes its folder (review of #1408, F1; before, the
    // login became a new account and the record was dropped with its data).
    let stored = AccountsStored {
        accounts: vec![record(1, local())],
        front: Some(key(1)),
        next_key: 2,
        last_instance: None,
    };
    let mut kept = kept(1, local(), None);
    kept.local
        .drafts
        .insert(Snowflake(10), "on the first world".to_owned());
    let (mut client, _) = Client::from_load(config(), load(stored, vec![kept]));
    let effects = sign_in_on(&mut client, 1, other());
    assert_eq!(client.shown().key, key(1));
    assert_eq!(client.shown().app.session.instance, other());
    assert!(
        client
            .shown()
            .app
            .local
            .as_ref()
            .is_some_and(|local| local.drafts.contains_key(&Snowflake(10))),
        "the record's half stays with it"
    );
    let user = login_user();
    let lists = saved(&effects);
    assert!(!lists.is_empty(), "{effects:?}");
    for list in &lists {
        assert_eq!(list.accounts.len(), 1, "{list:?}");
        assert_eq!(list.accounts[0].key, key(1));
    }
    // The record names the instance its token is for.
    assert_eq!(
        lists.last().expect("saved").accounts,
        vec![AccountRecord {
            key: key(1),
            instance: other(),
            user_id: Some(user.id),
            username: Some(user.username),
            avatar: user.avatar,
            collapsed: false,
        }]
    );
    let listed: Vec<AccountKey> = client.accounts().iter().map(|a| a.key).collect();
    assert_eq!(listed, vec![key(1)]);
    assert_eq!(client.front(), Some(key(1)));
    assert!(client.adding().is_none());
    assert_eq!(rekeys(&effects), vec![(Some(key(1)), user.id)]);
}

#[test]
fn a_recorded_user_signing_in_on_another_instance_leaves_the_record() {
    // The record's user, on its own instance; the same user id on another instance is
    // another user: the record is kept as it is (its old username included), and the login
    // is an account of its own (plan Task 16).
    let user = login_user();
    let recorded = AccountRecord {
        key: key(1),
        instance: local(),
        user_id: Some(user.id),
        username: Some("old-name".to_owned()),
        avatar: user.avatar,
        collapsed: false,
    };
    let stored = AccountsStored {
        accounts: vec![recorded],
        front: Some(key(1)),
        next_key: 2,
        last_instance: None,
    };
    let (mut client, _) = Client::from_load(config(), load(stored, vec![kept(1, local(), None)]));
    let effects = sign_in_on(&mut client, 1, other());
    let lists = saved(&effects);
    assert_eq!(lists.len(), 1, "{effects:?}");
    assert_eq!(lists[0].accounts[0].key, key(1));
    assert_eq!(lists[0].accounts[0].instance, local());
    assert_eq!(lists[0].accounts[0].username.as_deref(), Some("old-name"));
    assert_eq!(lists[0].accounts[1].key, key(2));
    assert_eq!(lists[0].accounts[1].instance, other());
    assert_eq!(rekeys(&effects), vec![(Some(key(2)), user.id)]);
}

#[test]
fn load_builds_each_account_on_its_record_instance() {
    // The kept half names another instance than the record: the token is the record's
    // instance's, so the account starts there and only there.
    let stored = AccountsStored {
        accounts: vec![record(1, other())],
        front: Some(key(1)),
        next_key: 2,
        last_instance: None,
    };
    let (client, effects) = Client::from_load(
        config(),
        load(stored, vec![kept(1, local(), Some(FIXTURE_TOKEN))]),
    );
    let app = &client.account(key(1)).expect("loaded").app;
    assert_eq!(app.session.instance, other());
    assert_eq!(app.local.as_ref().map(|l| &l.instance_url), Some(&other()));
    assert_eq!(
        requests(&effects),
        vec![(Some(key(1)), format!("{:?}", ApiRequest::Discover))]
    );
}

#[test]
fn first_ready_fills_the_record_and_asks_for_rekey_once() {
    let mut cached = kept(1, local(), Some(FIXTURE_TOKEN));
    cached.cached_ready = Some(Box::new(ready()));
    let stored = AccountsStored {
        accounts: vec![record(1, local())],
        front: Some(key(1)),
        next_key: 2,
        last_instance: None,
    };
    let (mut client, effects) = Client::from_load(config(), load(stored, vec![cached]));
    // The cached `READY` is not a live one: the record stays as it is.
    assert!(client.shown().app.stale);
    assert!(saved(&effects).is_empty(), "{effects:?}");
    assert!(rekeys(&effects).is_empty(), "{effects:?}");

    let effects = restore(&mut client, 1);
    let me = me();
    assert_eq!(
        saved(&effects),
        vec![AccountsStored {
            accounts: vec![AccountRecord {
                user_id: Some(me.id),
                username: Some(me.username.clone()),
                avatar: me.avatar.clone(),
                ..record(1, local())
            }],
            front: Some(key(1)),
            next_key: 2,
            last_instance: None,
        }]
    );
    assert_eq!(rekeys(&effects), vec![(Some(key(1)), me.id)]);

    // The live `READY`, a second `Me`, the same user again: nothing more.
    let mut later = client.apply(live_ready(1));
    later.extend(client.apply(ClientEvent::Account(
        key(1),
        CoreEvent::Api(ApiResult::Me(Box::new(me.clone()))),
    )));
    assert!(saved(&later).is_empty(), "{later:?}");
    assert!(rekeys(&later).is_empty(), "{later:?}");

    // Without a cached `READY` and before `Me`, the live `READY` is what names the user.
    let stored = AccountsStored {
        accounts: vec![record(1, local())],
        front: Some(key(1)),
        next_key: 2,
        last_instance: None,
    };
    let (mut client, _) = Client::from_load(
        config(),
        load(stored, vec![kept(1, local(), Some(FIXTURE_TOKEN))]),
    );
    let effects = restore(&mut client, 1);
    assert_eq!(rekeys(&effects), vec![(Some(key(1)), me.id)]);
    let effects = client.apply(live_ready(1));
    assert!(rekeys(&effects).is_empty(), "{effects:?}");
}

#[test]
fn username_change_saves_the_record_without_rekey() {
    let mut old = known_record(1);
    old.username = Some("old-name".to_owned());
    let stored = AccountsStored {
        accounts: vec![old],
        front: Some(key(1)),
        next_key: 2,
        last_instance: None,
    };
    let (mut client, _) = Client::from_load(
        config(),
        load(stored, vec![kept(1, local(), Some(FIXTURE_TOKEN))]),
    );
    let effects = restore(&mut client, 1);
    let lists = saved(&effects);
    assert_eq!(lists.len(), 1, "{effects:?}");
    assert_eq!(lists[0].accounts, vec![known_record(1)]);
    assert!(rekeys(&effects).is_empty(), "{effects:?}");

    // A new avatar from the gateway saves the list again, still without a re-key.
    let mut updated = me();
    updated.avatar = Some("0123abcd".to_owned());
    let event = ClientEvent::Account(
        key(1),
        CoreEvent::Gateway(GatewayEvent::UserUpdate(Box::new(updated.clone()))),
    );
    let mut effects = client.apply(live_ready(1));
    assert!(saved(&effects).is_empty(), "the same user: {effects:?}");
    effects = client.apply(event.clone());
    let lists = saved(&effects);
    assert_eq!(lists.len(), 1, "{effects:?}");
    assert_eq!(lists[0].accounts[0].avatar.as_deref(), Some("0123abcd"));
    assert_eq!(lists[0].accounts[0].username, Some(updated.username));
    assert!(rekeys(&effects).is_empty(), "{effects:?}");
    // The same update again changes nothing.
    let effects = client.apply(event);
    assert!(saved(&effects).is_empty(), "{effects:?}");
}

#[test]
fn account_events_after_load_are_as_today() {
    for (name, events) in corpus() {
        // The corpus starts with the startup load; here it comes from a `ClientLoad`, on the
        // local instance, with the record of the user the corpus signs in.
        let (first, rest) = events.split_first().expect("a sequence");
        assert!(
            matches!(first, CoreEvent::Persisted(PersistResult::Loaded { .. })),
            "{name} starts with the load"
        );
        let (machine, local) = settings().split();
        // The record names the user the corpus signs in (a login of another user would be
        // another account, plan Task 16).
        let user = login_user();
        let load = ClientLoad {
            machine,
            stored: AccountsStored {
                accounts: vec![AccountRecord {
                    user_id: Some(user.id),
                    username: Some(user.username),
                    avatar: user.avatar,
                    ..record(1, self::local())
                }],
                front: Some(AccountKey::FIRST),
                next_key: 2,
                last_instance: None,
            },
            accounts: vec![LoadedAccount {
                key: AccountKey::FIRST,
                token: None,
                local,
                cached_ready: None,
                token_unreadable: false,
            }],
        };
        let (client, loaded) = Client::from_load(config(), load);
        replay_recorded(client, loaded, name, rest);
    }
}

/// The production client of one account from its first start (a fresh install: nothing
/// stored, so the login screen is the account being added) against the store on its own,
/// over the whole corpus, every field of the store compared (`solo_replay::same_store`).
/// Only the record writes differ ([`step_recorded`]).
#[test]
fn client_from_load_with_one_account_matches_solo_apply() {
    for (name, events) in corpus() {
        let (first, rest) = events.split_first().expect("a sequence");
        assert!(
            matches!(first, CoreEvent::Persisted(PersistResult::Loaded { .. })),
            "{name} starts with the load"
        );
        let (client, loaded) = Client::from_load(config(), load(AccountsStored::default(), vec![]));
        assert!(client.accounts().is_empty(), "{name}");
        assert_eq!(client.shown().key, AccountKey::FIRST, "{name}");
        let rekeyed = replay_recorded(client, loaded, name, rest);
        assert_eq!(
            rekeyed, 1,
            "{name}: the first user known files the token under its id, once"
        );
    }
}

/// Replays `rest` on `client` (made by `Client::from_load`, whose load's effects are
/// `loaded`) and on a store on its own that loaded the same settings, then fires the timers
/// they started, comparing every step ([`step_recorded`]). Returns how many token re-keys the
/// client asked for.
fn replay_recorded(
    mut client: Client,
    loaded: Vec<(Option<AccountKey>, Effect)>,
    name: &str,
    rest: &[CoreEvent],
) -> usize {
    // The load did what the store on its own does with the same load.
    let mut alone = App::new(config());
    // A store on its own has no front; a listed account is in it, an account being added
    // has none.
    Arc::make_mut(&mut alone.machine).front = client.front();
    let alone_effects = alone.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: settings(),
        cached_ready: None,
    }));
    assert_eq!(shown(&alone_effects), shown(&untagged(loaded)), "{name}");
    same_store(&alone, &client.shown().app, &format!("{name}: the load"));

    client.set_clock(Clock::Fixed(
        Timestamp::from_unix_millis(T0).expect("timestamp"),
    ));
    let mut solo = (*client.shown().app).clone();
    let mut pending = Vec::new();
    let mut rekeyed = 0;
    let mut logged_out = 0;
    for event in rest {
        let step = step_recorded(&mut client, &mut solo, name, event);
        rekeyed += step.rekeyed;
        logged_out += usize::from(step.logged_out);
        pending.extend(step.timers);
    }
    for _ in 0..3 {
        for timer in std::mem::take(&mut pending) {
            // A timer of the account signed out of is still its own: it is listed.
            let step = step_recorded(&mut client, &mut solo, name, &CoreEvent::Timer(timer));
            assert!(!step.logged_out, "{name}: a timer signs nobody out");
            rekeyed += step.rekeyed;
            pending.extend(step.timers);
        }
    }
    assert!(
        rest.iter()
            .all(|event| !matches!(event, CoreEvent::User(flaxative_core::UserAction::Logout)))
            || logged_out > 0,
        "{name}: the corpus's sign-out signs the account out"
    );
    rekeyed
}

/// What one step of [`step_recorded`] found.
struct Step {
    timers: Vec<flaxative_core::TimerId>,
    /// The token re-keys the client asked for.
    rekeyed: usize,
    /// The event signed the account out ("Log out" of a signed-in account).
    logged_out: bool,
}

/// `solo_replay::step` for a client that keeps records. The effects are the store's own,
/// in order, but for the record writes, which a store on its own never makes and which are
/// only of these kinds: `SaveAccounts` (the record took a user, a name or an avatar) and
/// `RekeyToken` (the first user known). Every field of the store is compared, after "Log
/// out" too: it is the store's own logout (Charles, 2026-11-25), and what the client adds to
/// it is only [`logout_as_released`]'s.
#[track_caller]
fn step_recorded(client: &mut Client, solo: &mut App, name: &str, event: &CoreEvent) -> Step {
    let alone = solo.apply(event.clone());
    let key = client.shown().key;
    let signed_in = client.shown().app.session.user().is_some();
    let effects = client.apply(solo_replay::client_event(key, event));
    let mut own = Vec::new();
    let mut records = Vec::new();
    for (owner, effect) in effects {
        if matches!(
            effect,
            Effect::Persist(PersistOp::SaveAccounts(_) | PersistOp::RekeyToken { .. })
        ) {
            records.push((owner, effect));
        } else {
            own.push((owner, effect));
        }
    }
    assert_eq!(shown(&alone), shown(&untagged(own)), "{name}: {event:?}");
    let rekeyed = rekeys(&records).len();
    let logged_out =
        signed_in && matches!(event, CoreEvent::User(flaxative_core::UserAction::Logout));
    if logged_out {
        logout_as_released(client, key, &records, name);
    }
    for (owner, effect) in &records {
        match effect {
            Effect::Persist(PersistOp::SaveAccounts(stored)) => {
                assert_eq!(*owner, None, "{name}: {event:?}");
                assert_eq!(stored.accounts.len(), 1, "{name}: {event:?}");
                let record = &stored.accounts[0];
                let user = client.shown().app.session.user().expect("a user to record");
                assert_eq!(
                    (record.key, record.user_id, record.username.as_ref()),
                    (key, Some(user.id), Some(&user.username)),
                    "{name}: {event:?}"
                );
            }
            Effect::Persist(PersistOp::RekeyToken { user_id }) => {
                assert_eq!(*owner, Some(key), "{name}: {event:?}");
                assert_eq!(
                    Some(*user_id),
                    client.shown().app.session.user().map(|user| user.id),
                    "{name}: {event:?}"
                );
            }
            other => unreachable!("{other:?}"),
        }
    }
    same_store(solo, &client.shown().app, &format!("{name}: {event:?}"));
    Step {
        timers: timers(&alone),
        rekeyed,
        logged_out,
    }
}

/// What "Log out" of the only account of a client that keeps records adds to the store's
/// own logout (which [`step_recorded`] compares in full: the token cleared, the account's
/// half kept in memory, as the released one-account build): nothing is written about the
/// account list, the account stays listed under its key, in front and shown (no account is
/// being added), and its record still names the user it was signed in as. That record is
/// what still differs from the released build, which kept no record: storage keeps the
/// account's `accounts/<key>/account.toml` for it (the released build kept its half in
/// `settings.toml`), a login as the same user goes back into it, and a login as another
/// user adds a second account instead of replacing it (`docs/parity/multi-instance.md`,
/// "Account states (2)").
#[track_caller]
fn logout_as_released(
    client: &Client,
    key: AccountKey,
    records: &[(Option<AccountKey>, Effect)],
    name: &str,
) {
    assert!(records.is_empty(), "{name}: {records:?}");
    let listed: Vec<AccountKey> = client.accounts().iter().map(|a| a.key).collect();
    assert_eq!(listed, vec![key], "{name}");
    assert_eq!(client.front(), Some(key), "{name}");
    assert!(client.adding().is_none(), "{name}");
    assert_eq!(client.shown().key, key, "{name}");
    let record = client
        .records()
        .iter()
        .find(|record| record.key == key)
        .expect("the record stays");
    assert!(
        record.user_id.is_some(),
        "{name}: the record keeps its user"
    );
}

#[test]
fn loaded_event_rebuilds_the_client_as_from_load() {
    let stored = AccountsStored {
        accounts: vec![record(2, local()), record(1, other())],
        front: Some(key(1)),
        next_key: 3,
        last_instance: None,
    };
    let accounts = vec![
        kept(2, local(), Some(FIXTURE_TOKEN)),
        kept(1, other(), None),
    ];
    let (built, from_load) = Client::from_load(config(), load(stored.clone(), accounts.clone()));
    let mut client = Client::new(config());
    let applied = client.apply(ClientEvent::Loaded(Box::new(load(stored, accounts))));
    let keys =
        |client: &Client| -> Vec<AccountKey> { client.accounts().iter().map(|a| a.key).collect() };
    assert_eq!(keys(&client), keys(&built));
    assert_eq!(client.front(), built.front());
    let tagged = |effects: &[(Option<AccountKey>, Effect)]| -> Vec<String> {
        effects.iter().map(|e| format!("{e:?}")).collect()
    };
    assert_eq!(tagged(&applied), tagged(&from_load));
    assert_eq!(format!("{client:?}"), format!("{built:?}"));
}

#[test]
fn load_debug_shows_no_token_or_username() {
    let mut account = kept(1, local(), Some(FIXTURE_TOKEN));
    account
        .local
        .drafts
        .insert(Snowflake(10), "secret draft".to_owned());
    account.cached_ready = Some(Box::new(ready()));
    let stored = AccountsStored {
        accounts: vec![known_record(1)],
        front: Some(key(1)),
        next_key: 2,
        last_instance: None,
    };
    let kept_load = load(stored.clone(), vec![account]);
    let username = me().username;
    for text in [
        format!("{kept_load:?}"),
        format!("{:?}", ClientEvent::Loaded(Box::new(kept_load.clone()))),
        format!("{:?}", PersistOp::SaveAccounts(stored)),
        format!("{:?}", PersistOp::RekeyToken { user_id: me().id }),
    ] {
        assert!(!text.contains(FIXTURE_TOKEN), "{text}");
        assert!(!text.contains(&username), "{text}");
        assert!(!text.contains("secret draft"), "{text}");
        assert!(!text.contains(&me().id.to_string()), "{text}");
    }
    let (client, _) = Client::from_load(config(), kept_load);
    let text = format!("{client:?}");
    assert!(
        !text.contains(FIXTURE_TOKEN) && !text.contains(&username),
        "{text}"
    );
}

/// Signs `a1` in from a stored token with a draft kept, as a start does. Returns the client.
fn signed_in_with_a_draft() -> Client {
    let mut kept = kept(1, local(), Some(FIXTURE_TOKEN));
    kept.local.drafts.insert(
        Snowflake(1_554_245_923_565_993_984),
        "half a thought".to_owned(),
    );
    let stored = AccountsStored {
        accounts: vec![known_record(1)],
        front: Some(key(1)),
        next_key: 2,
        last_instance: None,
    };
    let (mut client, _) = Client::from_load(config(), load(stored, vec![kept]));
    restore(&mut client, 1);
    assert!(client.shown().app.session.user().is_some());
    client
}

/// Signs `a<n>` in on its login screen as the `READY` fixture's user (its record's, as
/// `known_record` names it). Returns every effect.
fn sign_in_as_me(client: &mut Client, n: u32) -> Vec<(Option<AccountKey>, Effect)> {
    let mut answer: Value = serde_json::from_str(solo_replay::LOGIN_OK).expect("login_ok");
    let me = me();
    answer["user_id"] = Value::String(me.id.0.to_string());
    answer["user"]["id"] = Value::String(me.id.0.to_string());
    answer["user"]["username"] = Value::String(me.username.clone());
    let mut effects = Vec::new();
    for event in [
        CoreEvent::User(flaxative_core::UserAction::SubmitLogin {
            login: "charlie@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        }),
        CoreEvent::Api(ApiResult::Discover(well_known())),
        CoreEvent::Api(ApiResult::Login(
            serde_json::from_value(answer).expect("a login answer"),
        )),
    ] {
        effects.extend(client.apply(ClientEvent::Account(key(n), event)));
    }
    effects
}

/// The drafts account `a<n>` has in memory.
fn drafts(client: &Client, n: u32) -> usize {
    client
        .account(key(n))
        .and_then(|account| account.app.local.as_ref())
        .map_or(0, |local| local.drafts.len())
}

/// Charles's decision of 2026-11-25 (finding 1 of the whole-branch review of
/// multi-instance): "Log out" keeps the account's local data, as the released one-account
/// build does; only "Remove this account" deletes it.
///
/// "Log out" of the only account is the store's own logout (the server's logout, the
/// gateway, the token: storage then empties its cache too): the account stays listed under
/// its key, in front, signed out, its record still naming its user, and nothing is written
/// about the account list (so storage keeps `accounts/<key>/`: drafts, last channels and
/// place, per-user volumes, soundboard favourites, stream audio choices, trusted domains,
/// forum filters, recent searches). Its screen is its login screen. Signing in again as the
/// same user goes back into it: same key, the draft still there, the record as it was.
#[test]
fn logout_of_the_only_account_keeps_it_and_its_local_data() {
    let mut client = signed_in_with_a_draft();
    assert_eq!(drafts(&client, 1), 1, "the draft was loaded");
    let effects = client.apply(ClientEvent::Front(CoreEvent::User(
        flaxative_core::UserAction::Logout,
    )));
    assert!(
        requests(&effects)
            .iter()
            .any(|(k, req)| *k == Some(key(1)) && req.starts_with("Logout")),
        "{effects:?}"
    );
    assert!(
        effects.iter().any(|(k, e)| {
            *k == Some(key(1)) && matches!(e, Effect::Persist(PersistOp::ClearToken))
        }),
        "the token is cleared: {effects:?}"
    );
    assert!(
        saved(&effects).is_empty(),
        "the list is not touched: {effects:?}"
    );
    assert!(rekeys(&effects).is_empty(), "{effects:?}");
    // Still listed, in front and shown; nothing is being added; signed out.
    let listed: Vec<AccountKey> = client.accounts().iter().map(|a| a.key).collect();
    assert_eq!(listed, vec![key(1)]);
    assert_eq!(client.front(), Some(key(1)));
    assert!(client.adding().is_none());
    assert_eq!(client.shown().key, key(1));
    let app = &client.shown().app;
    assert!(app.session.user().is_none());
    assert!(matches!(
        app.session.auth,
        flaxative_core::Auth::LoggedOut { error: None }
    ));
    assert_eq!(app.session.instance, local());
    assert_eq!(drafts(&client, 1), 1, "the account's half stays");
    assert_eq!(client.records(), [known_record(1)]);
    // Listed and signed out: the state of a refused token (not drawn with one account).
    assert_eq!(
        client.machine().accounts[0].health,
        flaxative_core::machine::AccountHealth::Rejected
    );

    // Signing in again as the same user goes back into the account.
    let effects = sign_in_as_me(&mut client, 1);
    assert!(
        effects.iter().any(|(k, e)| {
            *k == Some(key(1)) && matches!(e, Effect::Persist(PersistOp::SaveToken(_)))
        }),
        "the new token is the account's: {effects:?}"
    );
    // The record stays the same account and user (it follows the login's name and avatar).
    assert!(
        saved(&effects).iter().all(|list| {
            list.accounts.len() == 1
                && (list.accounts[0].key, list.accounts[0].user_id) == (key(1), Some(me().id))
                && list.front == Some(key(1))
        }),
        "the record is the same account's: {effects:?}"
    );
    assert!(
        rekeys(&effects).is_empty(),
        "filed under its user already: {effects:?}"
    );
    let listed: Vec<AccountKey> = client.accounts().iter().map(|a| a.key).collect();
    assert_eq!(listed, vec![key(1)]);
    assert!(client.adding().is_none());
    assert_eq!(client.shown().key, key(1));
    assert_eq!(
        client.shown().app.session.user().map(|user| user.id),
        Some(me().id)
    );
    assert_eq!(drafts(&client, 1), 1, "the draft is back with the account");
    assert_eq!(
        client
            .records()
            .iter()
            .map(|record| (record.key, record.user_id))
            .collect::<Vec<_>>(),
        vec![(key(1), Some(me().id))]
    );
}

#[test]
fn signing_in_as_another_user_after_a_log_out_adds_an_account() {
    // Signed out of the recorded user on the first world, then signed in on the login screen
    // as another user on the second: that user is a new account (spec §6.4, as after a
    // refused token), recorded there with its token re-keyed there, and the account signed
    // out of stays listed with its record and its data, its token untouched.
    let mut client = signed_in_with_a_draft();
    client.apply(ClientEvent::Front(CoreEvent::User(
        flaxative_core::UserAction::Logout,
    )));
    let effects = sign_in_on(&mut client, 1, other());
    let user = login_user();
    let new = AccountRecord {
        key: key(2),
        instance: other(),
        user_id: Some(user.id),
        username: Some(user.username),
        avatar: user.avatar,
        collapsed: false,
    };
    assert_eq!(
        saved(&effects).last(),
        Some(&AccountsStored {
            accounts: vec![known_record(1), new],
            front: Some(key(2)),
            next_key: 3,
            last_instance: None,
        })
    );
    assert_eq!(rekeys(&effects), vec![(Some(key(2)), user.id)]);
    // Nothing touches the signed-out account's token; its half is written only by the
    // login screen's instance field (which a restart puts back on the record's instance).
    assert!(
        effects.iter().all(|(k, e)| *k != Some(key(1))
            || !matches!(
                e,
                Effect::Persist(
                    PersistOp::SaveToken(_) | PersistOp::ClearToken | PersistOp::RekeyToken { .. }
                )
            )),
        "nothing is written under the account signed out of: {effects:?}"
    );
    let listed: Vec<AccountKey> = client.accounts().iter().map(|a| a.key).collect();
    assert_eq!(listed, vec![key(1), key(2)]);
    assert_eq!(client.front(), Some(key(2)));
    assert!(
        client
            .account(key(1))
            .is_some_and(|a| a.app.session.user().is_none())
    );
    assert_eq!(
        drafts(&client, 1),
        1,
        "the account signed out of keeps its data"
    );
    assert_eq!(client.records()[0], known_record(1));
}

/// "Remove this account" on the login screen of an account signed out with "Log out": the
/// record goes (storage then deletes its folder, its cache and its keyring entries), and
/// with it the only account, so an account is being added on its instance.
#[test]
fn remove_after_a_log_out_forgets_the_account() {
    let mut client = signed_in_with_a_draft();
    client.apply(ClientEvent::Front(CoreEvent::User(
        flaxative_core::UserAction::Logout,
    )));
    let effects = client.apply(ClientEvent::Client(flaxative_core::ClientAction::Remove(
        key(1),
    )));
    assert!(
        requests(&effects).is_empty(),
        "signed out already: no second logout request: {effects:?}"
    );
    assert!(
        effects.iter().any(|(k, e)| {
            *k == Some(key(1)) && matches!(e, Effect::Persist(PersistOp::ClearToken))
        }),
        "{effects:?}"
    );
    assert_eq!(
        saved(&effects),
        vec![AccountsStored {
            accounts: vec![],
            front: None,
            next_key: 2,
            last_instance: Some(local()),
        }]
    );
    assert!(client.accounts().is_empty());
    assert!(client.account(key(1)).is_none());
    assert_eq!(client.shown().key, key(2));
    assert_eq!(
        drafts(&client, 2),
        0,
        "nothing of the removed account follows"
    );
}

#[test]
fn a_rejected_token_keeps_the_record() {
    // A token the server refuses is not a sign-out (spec §10.2): the record stays.
    let mut client = signed_in_with_a_draft();
    let effects = client.apply(ClientEvent::Account(
        key(1),
        CoreEvent::GatewayState(flaxative_core::GatewayState::AuthFailed),
    ));
    assert!(client.shown().app.session.user().is_none());
    assert!(
        effects
            .iter()
            .any(|(_, e)| matches!(e, Effect::Persist(PersistOp::ClearToken))),
        "{effects:?}"
    );
    assert!(saved(&effects).is_empty(), "{effects:?}");
}

/// Finding 6 of the branch review, an intended deviation (`docs/parity/multi-instance.md`,
/// "Account states (2)"): the only account's token is rejected and the user signs in on its
/// login screen as another user; that user becomes a second account, and the rejected one
/// stays, with its record and its data.
#[test]
fn a_rejected_only_account_signed_in_as_another_user_becomes_two() {
    let mut client = signed_in_with_a_draft();
    client.apply(ClientEvent::Account(
        key(1),
        CoreEvent::GatewayState(flaxative_core::GatewayState::AuthFailed),
    ));
    assert!(client.shown().app.session.user().is_none());
    // `login_ok.json` is another user than the record's (`ready.json`'s).
    assert_ne!(Some(login_user().id), known_record(1).user_id);
    sign_in_on(&mut client, 1, local());
    let keys: Vec<AccountKey> = client.accounts().iter().map(|a| a.key).collect();
    assert_eq!(keys, vec![key(1), key(2)]);
    assert_eq!(client.front(), Some(key(2)));
    let rejected = &client.account(key(1)).expect("a1").app;
    assert!(rejected.session.user().is_none());
    assert!(
        rejected
            .local
            .as_ref()
            .is_some_and(|local| !local.drafts.is_empty()),
        "the rejected account keeps its data"
    );
    assert_eq!(client.records()[0], known_record(1));
}
