//! What the new views read about the accounts (multi-instance plan, Task 17; spec §6.1,
//! §6.2, §6.5): the Accounts tab's rows, the settings sidebar's header, the quick switcher's
//! "Switch to" rows and the mentions a group's home button carries.
//!
//! Accounts are added through `ClientAction::StartAdding` and the login fixtures of the
//! devserver's two worlds: the first world on `127.0.0.1` (personas `charles` and `dora`),
//! the second on `localhost` (`otto`). Every instance here is a local one: nothing in
//! `flaxative-core` sends anything, and no test names the live instance.

use std::sync::Arc;

use flaxative_core::chat::MediaCommand;
use flaxative_core::machine::AccountHealth;
use flaxative_core::selectors::accounts::{
    AccountRow, accounts_tab, group_label, home_mentions, settings_header,
};
use flaxative_core::switcher::{SwitcherModel, SwitcherRowKind, switcher};
use flaxative_core::{
    AccountKey, AccountsStored, ApiResult, App, Client, ClientAction, ClientEvent, ClientLoad,
    ClientView, CoreConfig, CoreEvent, Effect, GatewayState, LocalSettings, Machine,
    MachineSettings, PersistOp, SwitcherAction, UserAction,
};
use fluxer_proto::{GatewayEvent, LoginResponse, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

mod solo_replay;

/// Effects as `Client::apply` returns them.
type Out = Vec<(Option<AccountKey>, Effect)>;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_CHARLES: &str = include_str!("../../../fixtures/rest/login_ok.json");
const LOGIN_DORA: &str = include_str!("../../../fixtures/rest/login_ok_demo2.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const SECOND_WELL_KNOWN: &str = include_str!("../../../fixtures/worlds/second/well_known.json");
const LOGIN_OTTO: &str = include_str!("../../../fixtures/worlds/second/login_ok.json");
const SECOND_READY: &str = include_str!("../../../fixtures/worlds/second/ready.json");

/// The DM with Ada of `ready.json`.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// Its last message.
const DM_LAST: u64 = 1_554_250_000_000_000_003;
/// A group DM added to `ready.json` here.
const GROUP: Snowflake = Snowflake(1_554_246_065_299_914_800);
/// Older than the DMs' last messages.
const OLD: u64 = 1_554_249_000_000_000_000;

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

/// The username a login fixture signs in.
fn login_username(fixture: &str) -> String {
    let login: Value = serde_json::from_str(fixture).expect("login fixture");
    login["user"]["username"]
        .as_str()
        .expect("a username")
        .to_owned()
}

/// The data of a fixture frame.
fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

fn gateway(t: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch"))
}

/// The gateway's `READY` (`d`) on `account`, then its session live: the account is online.
fn connect(client: &mut Client, account: AccountKey, d: Value) {
    client.apply(ClientEvent::Account(account, gateway("READY", d)));
    client.apply(ClientEvent::Account(
        account,
        CoreEvent::GatewayState(GatewayState::Ready {
            session_id: "fixture-session".to_owned(),
        }),
    ));
}

/// A client from storage with nothing in it: the login screen on the first world.
fn empty_client() -> Client {
    let load = ClientLoad {
        machine: machine_settings(),
        stored: AccountsStored::default(),
        accounts: Vec::new(),
    };
    Client::from_load(CoreConfig::new(first()), load).0
}

/// Signs account `account` (logged out) in on `instance` with the login fixture `fixture`.
fn sign_in(client: &mut Client, account: AccountKey, instance: &Url, fixture: &str) -> Out {
    let mut out = Vec::new();
    for event in [
        CoreEvent::User(UserAction::SetInstance(instance.clone())),
        CoreEvent::User(UserAction::SubmitLogin {
            login: "someone@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        }),
        CoreEvent::Api(ApiResult::Discover(well_known(instance))),
        CoreEvent::Api(ApiResult::Login(login(fixture))),
    ] {
        out.extend(client.apply(ClientEvent::Account(account, event)));
    }
    out
}

/// Adds an account on `instance`, signed in with `fixture`; returns its key.
fn add(client: &mut Client, instance: &Url, fixture: &str) -> AccountKey {
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(instance.clone()),
    }));
    let adding = client.adding().expect("an account is being added").key;
    sign_in(client, adding, instance, fixture);
    adding
}

/// One account, `charles` on the first world (`a1`), after its `READY`.
fn one_account() -> Client {
    let mut client = empty_client();
    let a = client.shown().key;
    sign_in(&mut client, a, &first(), LOGIN_CHARLES);
    connect(&mut client, a, payload(READY));
    assert_eq!(client.front(), Some(key(1)));
    client
}

/// `charles` on the first world (`a1`) and `otto` on the second (`a2`, in front), each after
/// its own `READY`.
fn two_worlds() -> Client {
    let mut client = one_account();
    let b = add(&mut client, &second(), LOGIN_OTTO);
    connect(&mut client, b, payload(SECOND_READY));
    assert_eq!(b, key(2));
    assert_eq!(client.front(), Some(b));
    client
}

/// [`two_worlds`] and `dora` on the first world (`a3`, in front, no `READY` yet).
fn three_accounts() -> Client {
    let mut client = two_worlds();
    let c = add(&mut client, &first(), LOGIN_DORA);
    assert_eq!(c, key(3));
    assert_eq!(client.front(), Some(c));
    client
}

fn app(client: &Client, n: u32) -> &App {
    &client.account(key(n)).expect("the account").app
}

/// The account lists the effects save, in order.
fn saved(effects: &Out) -> Vec<AccountsStored> {
    effects
        .iter()
        .filter_map(|(_, effect)| match effect {
            Effect::Persist(PersistOp::SaveAccounts(stored)) => Some(stored.clone()),
            _ => None,
        })
        .collect()
}

fn switcher_act(client: &mut Client, account: AccountKey, action: SwitcherAction) -> Out {
    client.apply(ClientEvent::Account(
        account,
        CoreEvent::User(UserAction::Switcher(action)),
    ))
}

/// The switcher of `account`, opened with `query`.
fn open_with(client: &mut Client, account: AccountKey, query: &str) -> SwitcherModel {
    switcher_act(client, account, SwitcherAction::Open);
    switcher_act(client, account, SwitcherAction::Edit(query.to_owned()));
    switcher(&client.account(account).expect("the account").app)
}

/// The "Switch to" rows of a model: the account each opens and its title.
fn account_rows(model: &SwitcherModel) -> Vec<(AccountKey, String)> {
    model
        .sections
        .iter()
        .flat_map(|section| &section.rows)
        .filter_map(|row| match row.kind {
            SwitcherRowKind::Account { key } => Some((key, row.title.clone())),
            _ => None,
        })
        .collect()
}

/// The index of `account`'s "Switch to" row among the model's rows.
fn account_row_index(model: &SwitcherModel, account: AccountKey) -> Option<usize> {
    model
        .sections
        .iter()
        .flat_map(|section| &section.rows)
        .position(|row| row.kind == SwitcherRowKind::Account { key: account })
}

#[test]
fn accounts_tab_rows_in_rail_order_with_state() {
    let client = three_accounts();
    let rows = accounts_tab(&client.view(), client.records());
    let keys: Vec<AccountKey> = rows.iter().map(|row| row.key).collect();
    assert_eq!(keys, vec![key(1), key(2), key(3)]);

    let usernames: Vec<String> = rows.iter().map(|row| row.username.clone()).collect();
    assert_eq!(
        usernames,
        vec![
            login_username(LOGIN_CHARLES),
            login_username(LOGIN_OTTO),
            login_username(LOGIN_DORA)
        ]
    );
    let hosts: Vec<&str> = rows.iter().map(|row| row.host.as_str()).collect();
    assert_eq!(
        hosts,
        vec!["127.0.0.1:4567", "localhost:4568", "127.0.0.1:4567"]
    );
    let healths: Vec<AccountHealth> = rows.iter().map(|row| row.health).collect();
    assert_eq!(
        healths,
        vec![
            AccountHealth::Online,
            AccountHealth::Online,
            AccountHealth::Connecting
        ]
    );
    let fronts: Vec<bool> = rows.iter().map(|row| row.front).collect();
    assert_eq!(fronts, vec![false, false, true]);
    // The avatar is the record's, the user's avatar hash.
    for (row, record) in rows.iter().zip(client.records()) {
        assert_eq!(row.key, record.key);
        assert_eq!(row.avatar, record.avatar);
    }

    // The health is the one the rail shows (the briefs).
    let briefs: Vec<AccountHealth> = client.machine().accounts.iter().map(|b| b.health).collect();
    assert_eq!(briefs, healths);

    // A rejected token shows as such; a move shows in the rows' order.
    let mut client = client;
    client.apply(ClientEvent::Account(
        key(2),
        CoreEvent::GatewayState(GatewayState::AuthFailed),
    ));
    client.apply(ClientEvent::Client(ClientAction::Move {
        key: key(2),
        up: true,
    }));
    let rows = accounts_tab(&client.view(), client.records());
    let order: Vec<(AccountKey, AccountHealth)> =
        rows.iter().map(|row| (row.key, row.health)).collect();
    assert_eq!(
        order,
        vec![
            (key(2), AccountHealth::Rejected),
            (key(1), AccountHealth::Online),
            (key(3), AccountHealth::Connecting),
        ]
    );
}

#[test]
fn first_row_cannot_move_up_last_cannot_move_down() {
    let client = three_accounts();
    let rows = accounts_tab(&client.view(), client.records());
    let moves: Vec<(bool, bool)> = rows
        .iter()
        .map(|row| (row.can_move_up, row.can_move_down))
        .collect();
    assert_eq!(moves, vec![(false, true), (true, true), (true, false)]);

    let client = two_worlds();
    let rows = accounts_tab(&client.view(), client.records());
    let moves: Vec<(bool, bool)> = rows
        .iter()
        .map(|row| (row.can_move_up, row.can_move_down))
        .collect();
    assert_eq!(moves, vec![(false, true), (true, false)]);
}

#[test]
fn one_account_tab_has_one_row() {
    let client = one_account();
    let rows = accounts_tab(&client.view(), client.records());
    assert_eq!(
        rows,
        vec![AccountRow {
            key: key(1),
            username: login_username(LOGIN_CHARLES),
            avatar: client.records()[0].avatar.clone(),
            host: "127.0.0.1:4567".to_owned(),
            health: AccountHealth::Online,
            front: true,
            can_move_up: false,
            can_move_down: false,
        }]
    );

    // A store on its own (no records): the same row, from its session.
    let solo = app(&client, 1).clone();
    let rows = accounts_tab(&ClientView::solo(&solo), &[]);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].key, AccountKey::FIRST);
    let user = solo.session.user().expect("signed in");
    assert_eq!(rows[0].username, user.username);
    assert_eq!(rows[0].avatar, user.avatar);
    assert_eq!(rows[0].host, "127.0.0.1:4567");
    assert_eq!(rows[0].health, AccountHealth::Online);
    assert!(rows[0].front);
    assert!(!rows[0].can_move_up && !rows[0].can_move_down);
}

#[test]
fn switcher_lists_other_accounts_only_with_several() {
    // One account: no "Switch to" row, whatever is typed.
    let mut client = one_account();
    for query in ["", "127", "switch"] {
        let model = open_with(&mut client, key(1), query);
        assert!(account_rows(&model).is_empty(), "{query:?}: {model:?}");
    }

    // Two: the front account's switcher lists the other one, not itself.
    let mut client = two_worlds();
    let model = open_with(&mut client, key(2), "");
    assert_eq!(
        account_rows(&model),
        vec![(key(1), "Switch to 127.0.0.1:4567".to_owned())]
    );
    // After the switcher's own rows.
    let last = model
        .sections
        .last()
        .and_then(|section| section.rows.last())
        .expect("a row");
    assert_eq!(last.kind, SwitcherRowKind::Account { key: key(1) });

    // A query matches the label; one that does not leaves the row out.
    let model = open_with(&mut client, key(2), "127.0");
    assert_eq!(account_rows(&model).len(), 1, "{model:?}");
    let model = open_with(&mut client, key(2), "zzzz");
    assert!(account_rows(&model).is_empty());
    // A prefix mode searches its own kind only.
    for query in ["#", "@", "!", "*", "#127"] {
        let model = open_with(&mut client, key(2), query);
        assert!(account_rows(&model).is_empty(), "{query:?}");
    }

    // Three, two on one origin: their labels are usernames.
    let mut client = three_accounts();
    let model = open_with(&mut client, key(3), "");
    let charles = login_username(LOGIN_CHARLES);
    assert_eq!(
        account_rows(&model),
        vec![
            (key(1), format!("Switch to {charles}")),
            (key(2), "Switch to localhost:4568".to_owned()),
        ]
    );
    let row = model
        .sections
        .iter()
        .flat_map(|section| &section.rows)
        .find(|row| row.kind == SwitcherRowKind::Account { key: key(1) })
        .expect("a1's row");
    assert_eq!(row.subtitle.as_deref(), Some("127.0.0.1:4567"));
    assert_eq!(row.mentions, 0);
    assert!(!row.unread);
}

#[test]
fn switch_to_row_brings_that_account_forward() {
    let mut client = two_worlds();
    let model = open_with(&mut client, key(2), "");
    let index = account_row_index(&model, key(1)).expect("a \"Switch to\" row");
    let effects = switcher_act(&mut client, key(2), SwitcherAction::Select(Some(index)));
    assert_eq!(client.front(), Some(key(1)));
    assert_eq!(client.machine().front, Some(key(1)));
    assert_eq!(
        saved(&effects).last().and_then(|list| list.front),
        Some(key(1))
    );
    // The switcher closed; nothing was opened on the account that chose the row.
    let b = app(&client, 2);
    assert!(!b.switcher.open);
    assert!(b.switcher.query.is_empty());

    // Enter on the highlighted row does the same, and the account leaving the front closes
    // its players (plan Decision 7), as it does for a click in the rail.
    let mut opened = Vec::new();
    for event in solo_replay::open_text_and_play() {
        for (owner, effect) in client.apply(ClientEvent::Account(key(1), event)) {
            if let Effect::Media(MediaCommand::Open { id, .. }) = effect {
                assert_eq!(owner, Some(key(1)));
                opened.push(id);
            }
        }
    }
    assert_eq!(opened.len(), 1, "the song plays on a1");
    let model = open_with(&mut client, key(1), "localhost");
    let index = account_row_index(&model, key(2)).expect("a \"Switch to\" row");
    for _ in 0..index {
        switcher_act(&mut client, key(1), SwitcherAction::Down);
    }
    let effects = switcher_act(&mut client, key(1), SwitcherAction::Select(None));
    assert_eq!(client.front(), Some(key(2)));
    assert!(!app(&client, 1).switcher.open);
    let closed: Vec<_> = effects
        .iter()
        .filter_map(|(owner, effect)| match effect {
            Effect::Media(MediaCommand::Close(id)) => Some((*owner, *id)),
            _ => None,
        })
        .collect();
    assert_eq!(
        closed,
        opened
            .iter()
            .map(|id| (Some(key(1)), *id))
            .collect::<Vec<_>>(),
        "{effects:?}"
    );
}

/// The switcher's models for the queries the existing switcher tests type.
fn models(app: &mut App) -> Vec<SwitcherModel> {
    let queries = [
        "", "gen", "general", "#", "#gen", "@", "@@", "@ada", "!", "*", "*for", "ada", "zzzz",
    ];
    queries
        .iter()
        .map(|query| {
            app.apply(CoreEvent::User(UserAction::Switcher(SwitcherAction::Open)));
            app.apply(CoreEvent::User(UserAction::Switcher(SwitcherAction::Edit(
                (*query).to_owned(),
            ))));
            let model = switcher(app);
            app.apply(CoreEvent::User(UserAction::Switcher(SwitcherAction::Close)));
            model
        })
        .collect()
}

#[test]
fn switcher_with_one_account_unchanged() {
    let client = one_account();
    // The account as the client holds it: one brief, in front.
    let mut listed = app(&client, 1).clone();
    assert_eq!(listed.machine.accounts.len(), 1);
    assert_eq!(listed.machine.front, Some(key(1)));
    // The same store with a machine that knows no account, as before multi-instance.
    let mut solo = listed.clone();
    {
        let machine = Arc::make_mut(&mut solo.machine);
        machine.accounts.clear();
        machine.front = None;
    }
    let with_brief = models(&mut listed);
    let without = models(&mut solo);
    assert_eq!(with_brief, without);
    assert!(
        with_brief
            .iter()
            .all(|model| account_rows(model).is_empty())
    );
    // The switcher opened on something: the comparison is not of empty models.
    assert!(with_brief[0].sections.iter().any(|s| !s.rows.is_empty()));

    // Selecting a channel row of the one account goes where it went.
    let mut client = one_account();
    let model = open_with(&mut client, key(1), "general");
    assert!(!model.sections.is_empty());
    switcher_act(&mut client, key(1), SwitcherAction::Select(Some(0)));
    assert_eq!(client.front(), Some(key(1)));
    assert!(app(&client, 1).ui.selected_channel.is_some());
}

#[test]
fn settings_header_names_the_account_only_with_several() {
    assert_eq!(settings_header(&Machine::default()), None);
    let client = one_account();
    assert_eq!(settings_header(client.machine()), None);

    let mut client = two_worlds();
    assert_eq!(
        settings_header(client.machine()),
        Some("localhost:4568".to_owned())
    );
    client.apply(ClientEvent::Client(ClientAction::BringToFront(key(1))));
    assert_eq!(
        settings_header(client.machine()),
        Some("127.0.0.1:4567".to_owned())
    );
    // It is the rail's label: a username when two accounts share an origin.
    let client = three_accounts();
    assert_eq!(
        settings_header(client.machine()),
        Some(group_label(client.records(), key(3)).0)
    );
    assert_eq!(
        settings_header(client.machine()),
        Some(login_username(LOGIN_DORA))
    );
}

/// `READY` with the DM with Ada unread with `dm` mentions, a group DM unread with `group`
/// mentions, and "general"'s guild mention of the fixture.
fn ready_with_dm_mentions(dm: u32, group: u32) -> Value {
    let mut d = payload(READY);
    let mut group_dm = d["private_channels"][0].clone();
    group_dm["id"] = json!(GROUP.to_string());
    group_dm["type"] = json!(3);
    group_dm["name"] = json!("Crew");
    group_dm["last_message_id"] = json!(DM_LAST.to_string());
    if let Some(private) = d["private_channels"].as_array_mut() {
        private.push(group_dm);
    }
    if let Some(states) = d["read_states"].as_array_mut() {
        for state in states.iter_mut() {
            if state["id"] == json!(DM.to_string()) {
                state["mention_count"] = json!(dm);
                state["last_message_id"] = json!(OLD.to_string());
            }
        }
        states.push(json!({
            "id": GROUP.to_string(),
            "mention_count": group,
            "last_message_id": OLD.to_string(),
            "last_pin_timestamp": null,
        }));
    }
    d
}

fn app_with(ready: Value) -> App {
    let mut client = empty_client();
    let a = client.shown().key;
    sign_in(&mut client, a, &first(), LOGIN_CHARLES);
    client.apply(ClientEvent::Account(a, gateway("READY", ready)));
    app(&client, 1).clone()
}

#[test]
fn home_mentions_sums_dm_mentions() {
    // The fixture: "general" has a guild mention, the DM none.
    let plain = app_with(payload(READY));
    assert_eq!(home_mentions(&plain), 0);
    assert_eq!(
        flaxative_core::read_state::mention_count(&plain, Snowflake(1_554_245_923_565_993_984)),
        1
    );

    // Two in the DM and three in the group DM; the guild's mention is not the home's.
    let app = app_with(ready_with_dm_mentions(2, 3));
    assert_eq!(home_mentions(&app), 5);
    let app = app_with(ready_with_dm_mentions(0, 4));
    assert_eq!(home_mentions(&app), 4);

    // Logged out: nothing.
    let client = empty_client();
    assert_eq!(home_mentions(&client.shown().app), 0);
}
