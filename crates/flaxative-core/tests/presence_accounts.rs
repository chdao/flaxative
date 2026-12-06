//! Presence across accounts (multi-instance plan, Task 26; spec §9, §7): idle is one machine
//! fact that every account's own presence answers, the detected game is one machine fact
//! that each account sends or not by its own state (its status and its instance's
//! capability), streaming privacy masks the game on every account, the tray's status choices
//! set every account's status and the user area's picker only the front one's.
//!
//! Two accounts on the devserver's two worlds, as `client_accounts.rs` builds them: `charles`
//! on the first world (`127.0.0.1`, `a1`) and `otto` on the second (`localhost`, `a2`, in
//! front). A machine event comes through the account shown (`a2`), so `a1` is the account
//! that only learns of it through `App::machine_changed`. Every instance here is a local
//! one: nothing in `flaxative-core` sends anything.

use std::time::Duration;

use flaxative_core::games::{
    GameKey, GamesAction, GamesEvent, GamesSettingChange, SeenGame, Source,
};
use flaxative_core::notif_settings::Clock;
use flaxative_core::presence::{self, IDLE_AFTER};
use flaxative_core::settings::{LocalChange, SettingsAction, StreamerKey};
use flaxative_core::shell::{ShellAction, TrayAction};
use flaxative_core::{
    AccountKey, AccountsStored, ApiRequest, ApiResult, Client, ClientAction, ClientEvent,
    ClientLoad, CoreConfig, CoreEvent, Effect, IdleState, LocalSettings, MachineSettings,
    UserAction,
};
use fluxer_proto::gateway::{Opcode, PresenceUpdate};
use fluxer_proto::{GatewayEvent, LoginResponse, Timestamp, UserStatus, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

/// Effects as `Client::apply` returns them.
type Out = Vec<(Option<AccountKey>, Effect)>;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_CHARLES: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const SECOND_WELL_KNOWN: &str = include_str!("../../../fixtures/worlds/second/well_known.json");
const LOGIN_OTTO: &str = include_str!("../../../fixtures/worlds/second/login_ok.json");
const SECOND_READY: &str = include_str!("../../../fixtures/worlds/second/ready.json");

/// The made-up game of the game activity tests.
const NAME: &str = "Example Quest";
const APP_ID: u32 = 4_242_420;
/// The client's clock when these tests start: 2026-11-21T19:00:00Z.
const T0: u64 = 1_795_287_600_000;
/// The scan period of the runtime (game activity spec §6.0).
const SCAN: u64 = 15_000;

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

fn ts(ms: u64) -> Timestamp {
    Timestamp::from_unix_millis(i64::try_from(ms).expect("in range")).expect("timestamp")
}

fn machine_settings() -> MachineSettings {
    let mut settings = LocalSettings::new(Uuid::from_u128(7), String::new());
    settings.instance_url = first();
    settings.split().0
}

/// The discovery document of `instance`: the fixture's endpoints moved there.
fn well_known(instance: &Url) -> WellKnown {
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
    serde_json::from_str(&text).expect("well_known fixture")
}

fn login(fixture: &str) -> LoginResponse {
    serde_json::from_str(fixture).expect("login fixture")
}

/// The `READY` of a fixture frame; with `activities` its gateway announces the capability
/// (`presence_activities`), without it none.
fn ready(fixture: &str, activities: bool) -> CoreEvent {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    let mut d = frame["d"].clone();
    d["gateway_features"] = if activities {
        json!(["presence_activities"])
    } else {
        json!([])
    };
    CoreEvent::Gateway(GatewayEvent::from_dispatch("READY", d).expect("well-formed dispatch"))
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

/// Signs account `account` in on `instance` with the login fixture `fixture`.
fn sign_in(client: &mut Client, account: AccountKey, instance: &Url, fixture: &str) {
    for event in [
        CoreEvent::User(UserAction::SetInstance(instance.clone())),
        CoreEvent::User(UserAction::SubmitLogin {
            login: "someone@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        }),
        CoreEvent::Api(ApiResult::Discover(well_known(instance))),
        CoreEvent::Api(ApiResult::Login(login(fixture))),
    ] {
        client.apply(ClientEvent::Account(account, event));
    }
}

/// Two accounts: `charles` on the first world (`a1`) and `otto` on the second (`a2`, in
/// front), each after its own `READY`; each instance accepts activities as its flag says.
fn two_worlds(first_activities: bool, second_activities: bool) -> Client {
    let mut client = empty_client();
    let a = client.shown().key;
    sign_in(&mut client, a, &first(), LOGIN_CHARLES);
    client.apply(ClientEvent::Account(a, ready(READY, first_activities)));
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(second()),
    }));
    let b = client.adding().expect("an account is being added").key;
    sign_in(&mut client, b, &second(), LOGIN_OTTO);
    client.apply(ClientEvent::Account(
        b,
        ready(SECOND_READY, second_activities),
    ));
    assert_eq!((a, b), (key(1), key(2)));
    assert_eq!(client.front(), Some(b));
    for account in [a, b] {
        let app = &client.account(account).expect("an account").app;
        assert!(app.session.user().is_some(), "{account} is signed in");
        assert_eq!(
            presence::own_status(app),
            Some(UserStatus::Online),
            "{account}"
        );
    }
    client
}

/// [`two_worlds`] with "Detect the games I run" on (a machine setting, picked in front).
fn detecting(first_activities: bool, second_activities: bool) -> Client {
    let mut client = two_worlds(first_activities, second_activities);
    client.apply(ClientEvent::Front(CoreEvent::User(UserAction::Games(
        GamesAction::Set(GamesSettingChange::Detect(true)),
    ))));
    client
}

fn quest() -> SeenGame {
    SeenGame {
        key: GameKey::Steam(APP_ID),
        name: NAME.to_owned(),
        source: Source::Steam,
        pids: vec![7],
        started_ms: None,
    }
}

/// Two scans one period apart that see "Example Quest", from [`T0`]: the tracker counts it
/// running after the second. Returns every effect of both.
fn start_game(client: &mut Client) -> Out {
    let mut out = Vec::new();
    for at_ms in [T0, T0 + SCAN] {
        client.set_clock(Clock::Fixed(ts(at_ms)));
        out.extend(
            client.apply(ClientEvent::Machine(CoreEvent::Games(GamesEvent::Scan {
                at_ms,
                games: vec![quest()],
            }))),
        );
    }
    out
}

/// The op 3 frames among `effects` for `account`, in order.
fn op3s(effects: &Out, account: AccountKey) -> Vec<PresenceUpdate> {
    effects
        .iter()
        .filter_map(|(owner, effect)| match effect {
            Effect::SendGateway(envelope)
                if *owner == Some(account) && envelope.op == Opcode::PresenceUpdate =>
            {
                envelope.d.clone()
            }
            _ => None,
        })
        .map(|d| serde_json::from_value(d).expect("op 3"))
        .collect()
}

/// The names each of `account`'s op 3 frames carries in `activities`; `None` for a frame
/// without the key.
fn sent_names(effects: &Out, account: AccountKey) -> Vec<Option<Vec<String>>> {
    op3s(effects, account)
        .into_iter()
        .map(|frame| {
            frame.activities.map(|activities| {
                activities
                    .into_iter()
                    .map(|activity| activity.name)
                    .collect()
            })
        })
        .collect()
}

/// The statuses `account`'s settings writes among `effects` set, in order.
fn status_writes(effects: &Out, account: AccountKey) -> Vec<UserStatus> {
    effects
        .iter()
        .filter_map(|(owner, effect)| match effect {
            Effect::Api {
                req: ApiRequest::PatchUserSettings(patch),
                ..
            } if *owner == Some(account) => patch.status.clone(),
            _ => None,
        })
        .collect()
}

fn own_status(client: &Client, account: AccountKey) -> Option<UserStatus> {
    presence::own_status(&client.account(account).expect("an account").app)
}

// ---------------------------------------------------------------------------------------
// Idle
// ---------------------------------------------------------------------------------------

#[test]
fn idle_reaches_every_account() {
    let mut client = two_worlds(true, true);
    let (a, b) = (key(1), key(2));
    // The machine event comes through the account shown, `b`: `a` is not its host and
    // learns of it only through the machine (review notes of Task 10).
    assert_eq!(client.shown().key, b);
    let idle = client.apply(ClientEvent::Machine(CoreEvent::Idle(IdleState {
        idle_for: IDLE_AFTER + Duration::from_secs(1),
    })));
    for account in [a, b] {
        let frames = op3s(&idle, account);
        assert_eq!(frames.len(), 1, "{account}: one op 3 for idle, {idle:?}");
        assert_eq!(frames[0].status, UserStatus::Idle, "{account}");
    }
    assert_eq!(
        client.machine().idle_for,
        IDLE_AFTER + Duration::from_secs(1)
    );

    // Back at the keyboard, measured through `a` this time: `b` is the one that learns of it
    // through the machine.
    let back = client.apply(ClientEvent::Account(
        a,
        CoreEvent::Idle(IdleState {
            idle_for: Duration::ZERO,
        }),
    ));
    for account in [a, b] {
        let frames = op3s(&back, account);
        assert_eq!(
            frames.len(),
            1,
            "{account}: one op 3 for activity, {back:?}"
        );
        assert_eq!(frames[0].status, UserStatus::Online, "{account}");
    }
}

// ---------------------------------------------------------------------------------------
// The game
// ---------------------------------------------------------------------------------------

#[test]
fn game_sent_only_by_accounts_that_allow_it() {
    let mut client = detecting(true, true);
    let (a, b) = (key(1), key(2));
    // `a` is invisible: a game never goes out while it is (game activity spec §9). The
    // status is the account's own; `b` stays online.
    client.apply(ClientEvent::Account(
        a,
        CoreEvent::User(UserAction::SetStatus {
            status: UserStatus::Invisible,
            duration: None,
        }),
    ));
    assert_eq!(own_status(&client, a), Some(UserStatus::Invisible));
    assert_eq!(own_status(&client, b), Some(UserStatus::Online));

    let effects = start_game(&mut client);
    assert_eq!(
        sent_names(&effects, b),
        vec![Some(vec![NAME.to_owned()])],
        "the online account shows the game"
    );
    assert!(
        sent_names(&effects, a)
            .iter()
            .all(|names| names.as_ref().is_none_or(Vec::is_empty)),
        "the invisible account sends no game: {effects:?}"
    );
    let shown = |account| {
        client
            .account(account)
            .expect("an account")
            .app
            .presence
            .me
            .last_sent
            .clone()
            .and_then(|frame| frame.activities)
            .unwrap_or_default()
    };
    assert!(shown(a).is_empty());
    assert_eq!(shown(b).len(), 1);

    // Online again, `a` sends the game too: it was the account's own choice.
    let effects = client.apply(ClientEvent::Account(
        a,
        CoreEvent::User(UserAction::SetStatus {
            status: UserStatus::Online,
            duration: None,
        }),
    ));
    assert_eq!(sent_names(&effects, a), vec![Some(vec![NAME.to_owned()])]);
    assert!(op3s(&effects, b).is_empty(), "{effects:?}");
}

#[test]
fn instance_without_activities_gets_none() {
    // The first world accepts activities, the second (in front, the scans' host) does not.
    let mut client = detecting(true, false);
    let (a, b) = (key(1), key(2));
    assert!(
        client
            .account(a)
            .expect("a")
            .app
            .session
            .presence_activities
    );
    assert!(
        !client
            .account(b)
            .expect("b")
            .app
            .session
            .presence_activities
    );

    let effects = start_game(&mut client);
    assert_eq!(sent_names(&effects, a), vec![Some(vec![NAME.to_owned()])]);
    // As today: the frame of an instance without the capability has no `activities` key,
    // and nothing changed in it, so none is sent.
    assert!(
        sent_names(&effects, b).iter().all(Option::is_none),
        "{effects:?}"
    );
    assert!(op3s(&effects, b).is_empty(), "{effects:?}");
}

#[test]
fn streaming_privacy_masks_the_game_on_every_account() {
    let mut client = detecting(true, true);
    let (a, b) = (key(1), key(2));
    let effects = start_game(&mut client);
    for account in [a, b] {
        assert_eq!(
            sent_names(&effects, account),
            vec![Some(vec![NAME.to_owned()])],
            "{account}"
        );
    }

    // Streaming privacy on, picked in front: one machine switch, every account clears its
    // game at once (no pace for a removal).
    let effects = client.apply(ClientEvent::Front(CoreEvent::User(UserAction::Settings(
        SettingsAction::Local(LocalChange::Streamer(StreamerKey::Enabled, true)),
    ))));
    for account in [a, b] {
        assert_eq!(
            sent_names(&effects, account),
            vec![Some(Vec::new())],
            "{account}: {effects:?}"
        );
    }
}

// ---------------------------------------------------------------------------------------
// The status
// ---------------------------------------------------------------------------------------

#[test]
fn tray_status_sets_all_accounts() {
    // The runtime sends the tray's rows as machine events (the shell runtime's sink); the
    // front path is checked too.
    type Wrap = fn(CoreEvent) -> ClientEvent;
    let paths: [(&str, Wrap); 2] = [
        ("machine", ClientEvent::Machine),
        ("front", ClientEvent::Front),
    ];
    for (path, wrap) in paths {
        tray_status_sets_all_accounts_through(path, wrap);
    }
}

fn tray_status_sets_all_accounts_through(path: &str, wrap: fn(CoreEvent) -> ClientEvent) {
    let mut client = two_worlds(true, true);
    let (a, b) = (key(1), key(2));
    let effects = client.apply(wrap(CoreEvent::User(UserAction::Shell(ShellAction::Tray(
        TrayAction::SetStatus(UserStatus::Dnd),
    )))));
    for account in [a, b] {
        assert_eq!(
            status_writes(&effects, account),
            vec![UserStatus::Dnd],
            "{path}: {account}: one write, {effects:?}"
        );
        assert_eq!(
            own_status(&client, account),
            Some(UserStatus::Dnd),
            "{path}: {account}"
        );
        let frames = op3s(&effects, account);
        assert_eq!(frames.len(), 1, "{path}: {account}");
        assert_eq!(frames[0].status, UserStatus::Dnd, "{path}: {account}");
    }
    // The account the tray's row came through (the front) first, then the others in rail
    // order.
    let owners: Vec<_> = effects
        .iter()
        .filter(|(_, effect)| {
            matches!(
                effect,
                Effect::Api {
                    req: ApiRequest::PatchUserSettings(_),
                    ..
                }
            )
        })
        .map(|(owner, _)| *owner)
        .collect();
    assert_eq!(owners, vec![Some(b), Some(a)], "{path}");
}

#[test]
fn user_area_status_sets_only_the_front() {
    let mut client = two_worlds(true, true);
    let (a, b) = (key(1), key(2));
    let effects = client.apply(ClientEvent::Front(CoreEvent::User(UserAction::SetStatus {
        status: UserStatus::Dnd,
        duration: None,
    })));
    assert_eq!(status_writes(&effects, b), vec![UserStatus::Dnd]);
    assert_eq!(own_status(&client, b), Some(UserStatus::Dnd));
    assert!(status_writes(&effects, a).is_empty(), "{effects:?}");
    assert!(op3s(&effects, a).is_empty(), "{effects:?}");
    assert_eq!(own_status(&client, a), Some(UserStatus::Online));
}
