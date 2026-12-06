//! `Client` with exactly one account (multi-instance plan, Task 9): the account in front,
//! events reaching it, its effects carrying its key, one id counter for effects and timers,
//! snapshots sharing the stores, and a `Debug` that names keys and counts only.

use std::sync::Arc;

use flaxative_core::update::{BuildInfo, InstallCapability, UpdateEvent};
use flaxative_core::{
    AccountKey, ApiRequest, ApiResult, App, Auth, Client, ClientEvent, ClientView, CoreConfig,
    CoreEvent, Effect, EffectId, LocalSettings, PersistResult, UserAction,
};
use fluxer_proto::update::{Channel, PlatformKey};
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, WellKnown};
use secrecy::SecretString;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const LOGIN_MFA: &str = include_str!("../../../fixtures/rest/login_mfa.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

const FIXTURE_TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const LOGIN: &str = "charles@example.com";
const PASSWORD: &str = "correct horse";

fn config() -> CoreConfig {
    CoreConfig::new(Url::parse("https://fluxer.forked.io").expect("instance URL"))
}

fn well_known() -> WellKnown {
    serde_json::from_str(WELL_KNOWN).expect("well_known fixture")
}

fn login_ok() -> LoginResponse {
    serde_json::from_str(LOGIN_OK).expect("login_ok fixture")
}

fn login_mfa() -> LoginResponse {
    serde_json::from_str(LOGIN_MFA).expect("login_mfa fixture")
}

fn ready() -> ReadyPayload {
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

fn submit_login() -> CoreEvent {
    CoreEvent::User(UserAction::SubmitLogin {
        login: LOGIN.to_owned(),
        password: SecretString::from(PASSWORD),
    })
}

fn front(client: &mut Client, event: CoreEvent) -> Vec<(Option<AccountKey>, Effect)> {
    client.apply(ClientEvent::Front(event))
}

/// The ids of the `Api` and `Schedule` effects, in order.
fn ids(effects: &[Effect]) -> Vec<u64> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { id, .. } => Some(id.0),
            Effect::Schedule { id, .. } => Some(id.0),
            _ => None,
        })
        .collect()
}

fn untagged(effects: Vec<(Option<AccountKey>, Effect)>) -> Vec<Effect> {
    effects.into_iter().map(|(_, effect)| effect).collect()
}

/// The one `Api` effect's id; panics on anything else.
fn single_api(effects: &[Effect]) -> (EffectId, &ApiRequest) {
    match effects {
        [Effect::Api { id, req }] => (*id, req),
        other => panic!("expected exactly one Api effect, got {other:?}"),
    }
}

#[test]
fn new_client_has_one_account_in_front() {
    let client = Client::new(config());
    let keys: Vec<AccountKey> = client
        .accounts()
        .iter()
        .map(|account| account.key)
        .collect();
    assert_eq!(keys, vec![AccountKey::FIRST]);
    assert_eq!(client.front(), Some(AccountKey::FIRST));
    assert_eq!(client.shown().key, AccountKey::FIRST);
    let account = client
        .account(AccountKey::FIRST)
        .expect("the first account");
    assert!(Arc::ptr_eq(&account.app, &client.shown().app));
    assert!(matches!(
        account.app.session.auth,
        Auth::LoggedOut { error: None }
    ));
    assert_eq!(
        account.app.session.instance.as_str(),
        "https://fluxer.forked.io/"
    );
    assert!(
        client
            .account(AccountKey::from_stored(2).expect("a key"))
            .is_none()
    );
    assert!(
        Arc::ptr_eq(client.machine(), &account.app.machine),
        "the account reads the client's machine"
    );
    assert_eq!(client.machine().front, Some(AccountKey::FIRST));
}

#[test]
fn front_event_reaches_the_account() {
    let mut client = Client::new(config());
    let effects = untagged(front(&mut client, submit_login()));
    assert!(matches!(single_api(&effects).1, ApiRequest::Discover));
    assert!(matches!(client.shown().app.session.auth, Auth::Discovering));

    // Addressed by key, the account gets it the same way.
    let effects = untagged(client.apply(ClientEvent::Account(
        AccountKey::FIRST,
        CoreEvent::Api(ApiResult::Discover(well_known())),
    )));
    assert!(matches!(single_api(&effects).1, ApiRequest::Login { .. }));
    assert!(matches!(
        client
            .account(AccountKey::FIRST)
            .expect("a1")
            .app
            .session
            .auth,
        Auth::LoggingIn
    ));

    // An account the client does not have gets nothing, and nothing changes.
    let other = AccountKey::from_stored(9).expect("a key");
    let effects = client.apply(ClientEvent::Account(
        other,
        CoreEvent::User(UserAction::Logout),
    ));
    assert!(effects.is_empty(), "{effects:?}");
    assert!(matches!(client.shown().app.session.auth, Auth::LoggingIn));
}

#[test]
fn effects_carry_the_account_key() {
    let mut client = Client::new(config());
    let mut seen = 0;
    for event in [
        submit_login(),
        CoreEvent::Api(ApiResult::Discover(well_known())),
        CoreEvent::Api(ApiResult::Login(login_ok())),
    ] {
        for (key, _) in front(&mut client, event) {
            assert_eq!(key, Some(AccountKey::FIRST));
            seen += 1;
        }
    }
    assert!(seen >= 3, "discover, login, save token and connect: {seen}");
}

#[test]
fn effect_ids_continue_across_events_from_one_counter() {
    let mut client = Client::new(config());
    let first = untagged(front(&mut client, submit_login()));
    let second = untagged(front(
        &mut client,
        CoreEvent::Api(ApiResult::Discover(well_known())),
    ));
    let mfa = untagged(front(
        &mut client,
        CoreEvent::Api(ApiResult::Login(login_mfa())),
    ));
    assert!(
        ids(&mfa).is_empty(),
        "the MFA answer asks for nothing: {mfa:?}"
    );
    let third = untagged(front(
        &mut client,
        CoreEvent::User(UserAction::SubmitTotp {
            code: "123456".to_owned(),
        }),
    ));
    let got: Vec<EffectId> = [&first, &second, &third]
        .iter()
        .map(|effects| single_api(effects).0)
        .collect();
    assert_eq!(got, vec![EffectId(1), EffectId(2), EffectId(3)]);
}

#[test]
fn timer_ids_and_effect_ids_share_the_counter() {
    let started = || {
        CoreEvent::Update(UpdateEvent::Started {
            build: BuildInfo {
                version: Some("2026.1101.7".parse().expect("a release version")),
                channel: Channel::Nightly,
                commit: "0123456789ab".to_owned(),
                platform: Some(PlatformKey::LinuxX86_64),
            },
            install: InstallCapability::Restart,
            install_location: None,
            now_ms: 1_000,
        })
    };
    let loaded = || {
        CoreEvent::Persisted(PersistResult::Loaded {
            token: None,
            settings: LocalSettings::new(Uuid::from_u128(7), String::new()),
            cached_ready: None,
        })
    };
    let events = || {
        vec![
            loaded(),
            started(),
            submit_login(),
            CoreEvent::Api(ApiResult::Discover(well_known())),
        ]
    };

    let mut client = Client::new(config());
    let mut client_ids = Vec::new();
    let mut timers = 0;
    let mut apis = 0;
    for event in events() {
        let effects = untagged(front(&mut client, event));
        timers += effects
            .iter()
            .filter(|effect| matches!(effect, Effect::Schedule { .. }))
            .count();
        apis += effects
            .iter()
            .filter(|effect| matches!(effect, Effect::Api { .. }))
            .count();
        client_ids.extend(ids(&effects));
    }
    assert!(
        timers >= 1 && apis >= 2,
        "a timer and two calls: {client_ids:?}"
    );
    let expected: Vec<u64> = (1..=u64::try_from(client_ids.len()).expect("few")).collect();
    assert_eq!(client_ids, expected, "one counter, no gap, no reuse");

    // As `App` counts on its own.
    let mut app = App::new(config());
    let app_ids: Vec<u64> = events()
        .into_iter()
        .flat_map(|event| ids(&app.apply(event)))
        .collect();
    assert_eq!(client_ids, app_ids);
}

#[test]
fn snapshot_shares_the_apps() {
    let mut client = Client::new(config());
    front(&mut client, submit_login());
    let snapshot = client.snapshot();
    let account = client.account(AccountKey::FIRST).expect("a1");
    assert_eq!(snapshot.accounts.len(), 1);
    assert_eq!(snapshot.accounts[0].0, AccountKey::FIRST);
    assert!(Arc::ptr_eq(&snapshot.accounts[0].1, &account.app));
    assert!(Arc::ptr_eq(&snapshot.machine, client.machine()));
    assert_eq!(snapshot.front, Some(AccountKey::FIRST));
    assert!(snapshot.adding.is_none());
    let (key, shown) = snapshot.shown();
    assert_eq!(key, AccountKey::FIRST);
    assert!(Arc::ptr_eq(shown, &account.app));
    assert!(Arc::ptr_eq(
        snapshot.front_app().expect("a front app"),
        &account.app
    ));

    // A change leaves the snapshot as it was.
    front(
        &mut client,
        CoreEvent::Api(ApiResult::Discover(well_known())),
    );
    assert!(matches!(snapshot.shown().1.session.auth, Auth::Discovering));
    assert!(matches!(client.shown().app.session.auth, Auth::LoggingIn));
}

#[test]
fn client_debug_shows_no_token() {
    let mut client = Client::new(config());
    front(&mut client, submit_login());
    front(
        &mut client,
        CoreEvent::Api(ApiResult::Discover(well_known())),
    );
    front(&mut client, CoreEvent::Api(ApiResult::Login(login_ok())));
    front(
        &mut client,
        CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))),
    );
    assert!(matches!(
        client.shown().app.session.auth,
        Auth::LoggedIn { .. }
    ));
    let snapshot = client.snapshot();
    for text in [
        format!("{client:?}"),
        format!("{snapshot:?}"),
        format!("{:?}", client.shown()),
        format!("{:?}", client.view()),
    ] {
        assert!(!text.contains(FIXTURE_TOKEN), "{text}");
        assert!(!text.contains("charles"), "{text}");
        assert!(!text.contains("charlie"), "{text}");
        assert!(!text.contains(LOGIN), "{text}");
        assert!(text.contains("a1"), "names the account by key: {text}");
    }
}

#[test]
fn view_solo_has_one_account_in_front() {
    let app = App::new(config());
    let view = ClientView::solo(&app);
    assert_eq!(view.front, Some(AccountKey::FIRST));
    assert_eq!(view.accounts.len(), 1);
    assert_eq!(view.accounts[0].0, AccountKey::FIRST);
    assert!(std::ptr::eq(view.accounts[0].1, &app));
    assert!(std::ptr::eq(view.machine, &*app.machine));
    assert!(std::ptr::eq(view.front_app().expect("a front app"), &app));

    // The client's own view says the same.
    let client = Client::new(config());
    let view = client.view();
    assert_eq!(view.front, Some(AccountKey::FIRST));
    assert_eq!(view.accounts.len(), 1);
    assert_eq!(view.accounts[0].0, AccountKey::FIRST);
    assert!(std::ptr::eq(
        view.front_app().expect("a front app"),
        &*client.shown().app
    ));
}
