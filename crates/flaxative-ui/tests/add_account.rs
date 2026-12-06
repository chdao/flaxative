//! Adding an account and an account that is not fine (multi-instance plan Task 21; spec §6.3,
//! §6.4): the login screen of the account being added beside the rail, with "Back"; the
//! refused account's login screen with its username and "Remove this account"; the
//! unreachable instance named on the start-up screen. The clients are `flaxative-core`'s own,
//! driven with the fixtures of the devserver's two worlds on local addresses; nothing is
//! sent anywhere (the shell's events go into a queue the tests read).

use std::sync::Arc;

use flaxative_core::persist::LocalSettings;
use flaxative_core::{
    AccountKey, AccountsStored, ApiResult, App, Client, ClientAction, ClientEvent, ClientLoad,
    ClientSnapshot, CoreConfig, CoreError, CoreEvent, Effect, GatewayState, PersistResult,
    UserAction,
};
use flaxative_ui::app::TestDaemon;
use flaxative_ui::files::{FileError, SoundFileReader};
use flaxative_ui::screens::login;
use flaxative_ui::screens::main::account_state::{self, AccountState};
use flaxative_ui::screens::settings::accounts;
use flaxative_ui::shell::WindowSystem;
use flaxative_ui::{Services, UiMessage, view_client};
use flaxative_video::FrameBus;
use fluxer_proto::{GatewayEvent, LoginResponse, WellKnown};
use iced::futures::future::BoxFuture;
use iced::{Point, Rectangle, mouse};
use secrecy::SecretString;
use serde_json::Value;
use tokio::sync::{mpsc, watch};
use url::Url;
use uuid::Uuid;

mod headless;

use headless::Harness;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_CHARLES: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const SECOND_WELL_KNOWN: &str = include_str!("../../../fixtures/worlds/second/well_known.json");
const LOGIN_OTTO: &str = include_str!("../../../fixtures/worlds/second/login_ok.json");
const SECOND_READY: &str = include_str!("../../../fixtures/worlds/second/ready.json");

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

fn ready(fixture: &str) -> CoreEvent {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    CoreEvent::Gateway(
        GatewayEvent::from_dispatch("READY", frame["d"].clone()).expect("well-formed READY"),
    )
}

/// A client from storage with nothing in it, on the first world: the login screen.
fn empty_client() -> Client {
    let mut settings = LocalSettings::new(Uuid::from_u128(7), String::new());
    settings.instance_url = first();
    let load = ClientLoad {
        machine: settings.split().0,
        stored: AccountsStored::default(),
        accounts: Vec::new(),
    };
    Client::from_load(CoreConfig::new(first()), load).0
}

/// Signs account `account` in on `instance` with the login fixture `fixture`, then its
/// `READY` (`ready`) comes.
fn sign_in(client: &mut Client, account: AccountKey, instance: &Url, fixture: &str, ready: &str) {
    let login: LoginResponse = serde_json::from_str(fixture).expect("login fixture");
    for event in [
        CoreEvent::User(UserAction::SetInstance(instance.clone())),
        CoreEvent::User(UserAction::SubmitLogin {
            login: "someone@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        }),
        CoreEvent::Api(ApiResult::Discover(well_known(instance))),
        CoreEvent::Api(ApiResult::Login(login)),
    ] {
        client.apply(ClientEvent::Account(account, event));
    }
    client.apply(ClientEvent::Account(account, self::ready(ready)));
}

/// `charles` on the first world (`a1`), signed in and in front.
fn one_account() -> Client {
    let mut client = empty_client();
    let a = client.shown().key;
    sign_in(&mut client, a, &first(), LOGIN_CHARLES, READY);
    assert_eq!(client.front(), Some(key(1)));
    client
}

/// [`one_account`] and `otto` on the second world (`a2`, in front).
fn two_worlds() -> Client {
    let mut client = one_account();
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(second()),
    }));
    let b = client.adding().expect("an account being added").key;
    sign_in(&mut client, b, &second(), LOGIN_OTTO, SECOND_READY);
    assert_eq!(client.front(), Some(key(2)));
    client
}

/// [`two_worlds`] with `a2`'s token refused by its gateway.
fn rejected() -> Client {
    let mut client = two_worlds();
    client.apply(ClientEvent::Account(
        key(2),
        CoreEvent::GatewayState(GatewayState::AuthFailed),
    ));
    client
}

struct NoFiles;

impl SoundFileReader for NoFiles {
    fn read(
        &self,
        _path: std::path::PathBuf,
        _max_bytes: usize,
    ) -> BoxFuture<'static, Result<flaxative_core::voice::SoundBytes, FileError>> {
        Box::pin(async { Err(FileError::Unsupported) })
    }
}

/// A shell booted on `client`, with what it sends.
struct Booted {
    daemon: TestDaemon,
    sent: mpsc::Receiver<ClientEvent>,
    _snapshots: watch::Sender<Arc<ClientSnapshot>>,
}

impl Booted {
    fn new(client: ClientSnapshot) -> Self {
        let (snapshots_tx, snapshots) = watch::channel(Arc::new(client));
        let (events, sent) = mpsc::channel(256);
        let services = Services::new(Arc::new(NoFiles), FrameBus::new());
        let daemon = TestDaemon::boot(snapshots, events, services, WindowSystem::X11);
        let mut booted = Self {
            daemon,
            sent,
            _snapshots: snapshots_tx,
        };
        // What booting sent (the system's reduced-motion answer) is not what the tests are
        // about.
        let _ = booted.drain();
        booted
    }

    fn show(&mut self, client: ClientSnapshot) {
        self.daemon.update(UiMessage::Snapshot(Arc::new(client)));
    }

    fn drain(&mut self) -> Vec<ClientEvent> {
        let mut sent = Vec::new();
        while let Ok(event) = self.sent.try_recv() {
            sent.push(event);
        }
        sent
    }

    /// The texts the window shows.
    fn texts(&self, harness: &mut Harness) -> Vec<String> {
        let mut frame = harness.frame(self.daemon.view());
        harness.texts(&mut frame)
    }

    /// Clicks the text `label` in the window and hands the shell what that sent.
    fn click(&mut self, harness: &mut Harness, label: &str) {
        let messages = {
            let mut frame = harness.frame(self.daemon.view());
            let bounds: Rectangle = harness
                .placed(&mut frame)
                .into_iter()
                .find_map(|(text, bounds)| (text == label).then_some(bounds))
                .unwrap_or_else(|| panic!("{label:?} is on screen"));
            harness.click(&mut frame, bounds.center(), mouse::Button::Left)
        };
        assert!(!messages.is_empty(), "a click on {label:?} does something");
        for message in messages {
            self.daemon.update(message);
        }
    }
}

/// Plan Task 21: "Add an account" with one account signed in shows the login screen of the
/// account being added on the instance of the account in front, with "Back", beside the
/// rail.
#[test]
fn add_account_prefills_the_front_instance() {
    let mut client = one_account();
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: None,
    }));
    let adding = client.adding().expect("an account being added").key;
    assert_ne!(adding, key(1));
    let snapshot = client.snapshot();
    let (shown, app) = snapshot.shown();
    assert_eq!(shown, adding);
    assert_eq!(login::model(app).instance, first().to_string());

    let mut harness = Harness::new();
    let mut booted = Booted::new(snapshot);
    assert_eq!(booted.daemon.shown(), adding);
    let texts = booted.texts(&mut harness);
    for wanted in ["Welcome back", "Instance", login::BACK, "Register"] {
        assert!(
            texts.iter().any(|text| text == wanted),
            "{wanted:?} on the add-account screen: {texts:?}"
        );
    }
    assert!(
        !texts.iter().any(|text| text == login::REMOVE_ACCOUNT),
        "nothing to remove while adding: {texts:?}"
    );
    // The login card sits right of the rail, which stays.
    let mut frame = harness.frame(booted.daemon.view());
    let welcome = harness
        .placed(&mut frame)
        .into_iter()
        .find_map(|(text, bounds)| (text == "Welcome back").then_some(bounds))
        .expect("the title");
    let rail = flaxative_ui::theme::DARK.layout.guild_list_width;
    assert!(
        welcome.x > rail,
        "the card is in the content area: {welcome:?}"
    );
    drop(frame);

    // Issue #1304 (registration, #1349): "Need an account? Register" opens the registration
    // form of the instance being added, on the account being added.
    booted.click(&mut harness, "Register");
    let sent = booted.drain();
    assert!(
        matches!(
            sent.as_slice(),
            [ClientEvent::Account(to, CoreEvent::User(UserAction::OpenRegistration))]
                if *to == adding
        ),
        "{sent:?}"
    );
}

/// "Back" gives the adding up: the client is told `CancelAdding`, and once it has been, the
/// front account shows again where it was.
#[test]
fn back_cancels_and_returns_to_the_front_account() {
    let mut client = one_account();
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: None,
    }));
    let mut harness = Harness::new();
    let mut booted = Booted::new(client.snapshot());
    booted.click(&mut harness, login::BACK);
    let sent = booted.drain();
    assert!(
        matches!(
            sent.as_slice(),
            [ClientEvent::Client(ClientAction::CancelAdding)]
        ),
        "Back cancels the adding: {sent:?}"
    );
    for event in sent {
        client.apply(event);
    }
    assert!(client.adding().is_none());
    booted.show(client.snapshot());
    assert_eq!(booted.daemon.shown(), key(1));
    let texts = booted.texts(&mut harness);
    assert!(
        !texts
            .iter()
            .any(|text| text == login::BACK || text == "Welcome back"),
        "the front account's screens again: {texts:?}"
    );
}

/// A press in the rail beside the account being added gives the adding up, then goes to the
/// front account as a press there: the DM button opens its direct messages.
#[test]
fn rail_press_while_adding_leaves_and_goes_to_the_front_account() {
    let mut client = one_account();
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: None,
    }));
    let mut harness = Harness::new();
    let mut booted = Booted::new(client.snapshot());
    let messages = {
        let mut frame = harness.frame(booted.daemon.view());
        let rail = flaxative_ui::theme::DARK.layout.guild_list_width;
        // The DM button: the rail's first item.
        harness.click(
            &mut frame,
            Point::new(rail / 2.0, 30.0),
            mouse::Button::Left,
        )
    };
    for message in messages {
        booted.daemon.update(message);
    }
    let sent = booted.drain();
    assert!(
        matches!(
            sent.as_slice(),
            [
                ClientEvent::Client(ClientAction::CancelAdding),
                ClientEvent::Account(to, CoreEvent::User(UserAction::SelectGuild(None))),
            ] if *to == key(1)
        ),
        "the adding is given up, then the DM button is the front account's: {sent:?}"
    );
}

/// [`two_worlds`] (`a2` in front) with an account being added (`a3`), and a shell showing it.
fn adding_beside_two() -> (Client, Booted) {
    let mut client = two_worlds();
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: None,
    }));
    assert_eq!(client.adding().map(|adding| adding.key), Some(key(3)));
    let booted = Booted::new(client.snapshot());
    assert_eq!(booted.daemon.shown(), key(3));
    (client, booted)
}

/// Clicks the DM button of the rail group whose label starts with `label` (the grouped rail
/// of plan Task 20) and returns what the click published.
fn click_group_home(harness: &mut Harness, booted: &Booted, label: &str) -> Vec<UiMessage> {
    let mut frame = harness.frame(booted.daemon.view());
    let placed = harness.placed(&mut frame);
    let (_, bounds) = placed
        .iter()
        .find(|(text, _)| text.starts_with(label))
        .unwrap_or_else(|| panic!("the group label {label:?} is drawn: {placed:?}"));
    let home = Point::new(36.0, bounds.y + bounds.height + 6.0 + 24.0);
    harness.click(&mut frame, home, mouse::Button::Left)
}

/// Beside the account being added the rail is the listed accounts', grouped (plan Task 20).
/// A press in a group that is not in front gives the adding up, brings that account to the
/// front and is done there: the client ends on that account, the adding gone.
#[test]
fn rail_press_in_another_group_while_adding_cancels_and_reaches_that_account() {
    let (mut client, mut booted) = adding_beside_two();
    let mut harness = Harness::new();
    // a1 (`127.0.0.1:4567`) is the first group, a2 (`localhost:4568`) is in front.
    let published = click_group_home(&mut harness, &booted, "127.0");
    assert!(
        published.iter().any(|message| matches!(
            message,
            UiMessage::LeaveAdding { then: Some((to, flaxative_ui::screens::main::Message::SelectGuild(None))) }
                if *to == key(1)
        )),
        "the press is a1's, beside the adding: {published:?}"
    );
    for message in published {
        booted.daemon.update(message);
    }
    let sent = booted.drain();
    assert!(
        matches!(
            sent.as_slice(),
            [
                ClientEvent::Client(ClientAction::CancelAdding),
                ClientEvent::Client(ClientAction::BringToFront(front)),
                ClientEvent::Account(to, CoreEvent::User(UserAction::SelectGuild(None))),
            ] if *front == key(1) && *to == key(1)
        ),
        "the adding is given up, a1 comes to the front, its DM button is pressed: {sent:?}"
    );
    for event in sent {
        client.apply(event);
    }
    assert!(client.adding().is_none());
    assert_eq!(client.front(), Some(key(1)));
    booted.show(client.snapshot());
    assert_eq!(booted.daemon.shown(), key(1));
}

/// #1576: a press on a group's label beside the account being added collapses that group
/// and keeps the adding: nothing is given up, nothing comes to the front.
#[test]
fn label_press_while_adding_collapses_and_keeps_the_adding() {
    let (_client, mut booted) = adding_beside_two();
    let mut harness = Harness::new();
    let mut frame = harness.frame(booted.daemon.view());
    let placed = harness.placed(&mut frame);
    let (_, bounds) = placed
        .iter()
        .find(|(text, _)| text.starts_with("127.0"))
        .unwrap_or_else(|| panic!("the first group's label is drawn: {placed:?}"));
    let published = harness.click(&mut frame, bounds.center(), mouse::Button::Left);
    drop(frame);
    assert!(
        !published.is_empty()
            && published.iter().all(|message| matches!(
                message,
                UiMessage::Main(flaxative_ui::screens::main::Message::SetRailCollapsed {
                    key: to,
                    collapsed: true
                }) if *to == key(1)
            )),
        "{published:?}"
    );
    for message in published {
        booted.daemon.update(message);
    }
    let sent = booted.drain();
    assert!(
        matches!(
            sent.as_slice(),
            [ClientEvent::Client(ClientAction::SetCollapsed { key: to, collapsed: true })]
                if *to == key(1)
        ),
        "{sent:?}"
    );
    assert_eq!(booted.daemon.shown(), key(3), "still adding");
}

/// A press in the front group beside the account being added is the front account's, never
/// the one being added (`RailGroup::front` marks the front account, which is not the shown
/// one while adding; PR #1383).
#[test]
fn rail_press_in_the_front_group_while_adding_reaches_the_front_account() {
    let (mut client, mut booted) = adding_beside_two();
    let mut harness = Harness::new();
    let published = click_group_home(&mut harness, &booted, "localh");
    assert!(!published.is_empty(), "the DM button is pressed");
    for message in published {
        booted.daemon.update(message);
    }
    let sent = booted.drain();
    assert!(
        matches!(
            sent.as_slice(),
            [
                ClientEvent::Client(ClientAction::CancelAdding),
                ClientEvent::Account(to, CoreEvent::User(UserAction::SelectGuild(None))),
            ] if *to == key(2)
        ),
        "the adding is given up, then the press is a2's, not a3's: {sent:?}"
    );
    for event in sent {
        client.apply(event);
    }
    assert!(client.adding().is_none());
    booted.show(client.snapshot());
    assert_eq!(booted.daemon.shown(), key(2));
}

/// What only the view does in the rail beside the account being added ("Create or join a
/// community", a menu) is done as a press there would be once the adding is given up: it
/// waits until a snapshot shows that account with the adding gone (PR #1385 review, nit 3).
/// "Add an account" there keeps the screen and what was typed.
#[test]
fn view_only_rail_press_while_adding_opens_on_that_account_after_leaving() {
    use flaxative_core::{AddGuildAction, AddGuildStep};
    use flaxative_ui::screens::main::{self, modals::add_guild};

    let (mut client, mut booted) = adding_beside_two();
    let adding_snapshot = client.snapshot();

    booted
        .daemon
        .update(UiMessage::Main(main::Message::AddAccount));
    assert!(booted.drain().is_empty(), "already adding: nothing is sent");
    assert_eq!(booted.daemon.shown(), key(3));

    booted.daemon.update(UiMessage::LeaveAdding {
        then: Some((key(1), main::Message::AddGuild(add_guild::Message::Open))),
    });
    let sent = booted.drain();
    assert!(
        matches!(
            sent.as_slice(),
            [
                ClientEvent::Client(ClientAction::CancelAdding),
                ClientEvent::Client(ClientAction::BringToFront(front)),
            ] if *front == key(1)
        ),
        "{sent:?}"
    );
    // A snapshot from before (still adding) changes nothing.
    booted.show(adding_snapshot);
    assert!(booted.drain().is_empty());
    for event in sent {
        client.apply(event);
    }
    booted.show(client.snapshot());
    assert_eq!(booted.daemon.shown(), key(1));
    let sent = booted.drain();
    assert!(
        matches!(
            sent.as_slice(),
            [ClientEvent::Account(
                to,
                CoreEvent::User(UserAction::AddGuild(AddGuildAction::Open(AddGuildStep::Landing)))
            )] if *to == key(1)
        ),
        "the dialog opens on a1 once it shows: {sent:?}"
    );
    // Done once.
    booted.show(client.snapshot());
    assert!(booted.drain().is_empty());
}

/// The refused account's rail group, beside its login screen, has only its home button (no
/// community items and no "+", which a signed-out account could not use; PR #1385 review,
/// nit 4), also while it signs in again.
#[test]
fn refused_group_beside_its_login_has_only_home() {
    use flaxative_core::machine::AccountHealth;

    let mut client = rejected();
    for snapshot in [client.snapshot(), {
        client.apply(ClientEvent::Account(
            key(2),
            CoreEvent::User(UserAction::SubmitLogin {
                login: "otto".to_owned(),
                password: SecretString::from("correct horse"),
            }),
        ));
        client.snapshot()
    }] {
        let state = account_state::state(&snapshot).expect("a2 is not fine");
        let rail = account_state::rail(&snapshot, &state);
        assert!(rail.grouped());
        let group = rail
            .groups
            .iter()
            .find(|group| group.key == key(2))
            .expect("a2's group");
        assert_eq!(group.health, AccountHealth::Rejected);
        assert!(group.guilds.is_empty() && group.rail_dms.is_empty());
        let other = rail
            .groups
            .iter()
            .find(|group| group.key == key(1))
            .expect("a1's group");
        assert!(!other.guilds.is_empty(), "the other group is whole");
    }
}

/// The login screen without options is today's: the same pixels as `login::view`, and none
/// of the new rows (the `login*` goldens are unchanged too).
#[test]
fn login_without_options_is_todays() {
    let app = App::new(CoreConfig::new(first()));
    let form = login::Form::default();
    let model = login::model(&app);
    let registration = login::register::model(&app, login::today(&app));
    let mut harness = Harness::new();
    let today = {
        let frame = harness.frame(login::view(&model, &registration, &form));
        harness.draw(&frame, Point::ORIGIN, "login_today")
    };
    let mut frame = harness.frame(login::view_with(
        &model,
        &registration,
        &form,
        login::Options::default(),
    ));
    let with_defaults = harness.draw(&frame, Point::ORIGIN, "login_defaults");
    assert!(
        today == with_defaults,
        "the default options draw today's screen"
    );
    let texts = harness.texts(&mut frame);
    assert!(
        !texts
            .iter()
            .any(|text| text == login::BACK || text == login::REMOVE_ACCOUNT),
        "{texts:?}"
    );

    let mut frame = harness.frame(login::view_with(
        &model,
        &registration,
        &form,
        login::Options {
            back: true,
            remove: true,
        },
    ));
    let texts = harness.texts(&mut frame);
    assert!(
        texts.iter().any(|text| text == login::BACK)
            && texts.iter().any(|text| text == login::REMOVE_ACCOUNT),
        "{texts:?}"
    );
}

/// Spec §6.4: the account whose token was refused, in front among two, shows the login
/// screen of its instance with its username filled in and "Remove this account", which
/// asks first and then removes that account only. With one account the login screen stays today's.
#[test]
fn rejected_login_prefills_username_and_offers_remove() {
    let client = rejected();
    let snapshot = client.snapshot();
    assert_eq!(
        account_state::state(&snapshot),
        Some(AccountState::Rejected {
            key: key(2),
            username: Some("otto".to_owned()),
        })
    );
    let mut harness = Harness::new();
    let mut booted = Booted::new(snapshot);
    assert_eq!(booted.daemon.shown(), key(2));
    assert_eq!(booted.daemon.local().login.login(), "otto");
    let (_, app) = booted.daemon.client().shown();
    assert_eq!(login::model(app).instance, second().to_string());
    let texts = booted.texts(&mut harness);
    assert!(
        texts.iter().any(|text| text == login::REMOVE_ACCOUNT)
            && !texts.iter().any(|text| text == login::BACK),
        "{texts:?}"
    );

    // What the user types stays; a snapshot does not fill the name in again.
    booted.daemon.update(UiMessage::Login(
        login::Message::LoginChanged(String::new()),
    ));
    booted.show(client.snapshot());
    assert_eq!(booted.daemon.local().login.login(), "");

    // "Remove this account" asks first, with the Accounts tab's confirm (review of #1455,
    // finding 1); "Cancel", Escape (the key in the window, and the shell's Escape) and the
    // backdrop give it up and send nothing; only "Remove" removes.
    let before = booted.texts(&mut harness);
    booted.click(&mut harness, login::REMOVE_ACCOUNT);
    assert!(booted.drain().is_empty(), "the confirm asks first");
    assert_eq!(booted.daemon.local().removing_account, Some(key(2)));
    let texts = booted.texts(&mut harness);
    for wanted in [
        "Remove otto",
        accounts::REMOVE_DESCRIPTION,
        accounts::CANCEL,
        accounts::REMOVE,
    ] {
        assert!(
            texts.iter().any(|text| text == wanted),
            "{wanted:?} in the confirm: {texts:?}"
        );
    }
    booted.click(&mut harness, accounts::CANCEL);
    assert!(booted.drain().is_empty());
    assert_eq!(
        booted.texts(&mut harness),
        before,
        "Cancel closes the confirm"
    );

    booted.click(&mut harness, login::REMOVE_ACCOUNT);
    let escape = {
        let mut frame = harness.frame(booted.daemon.view());
        harness.event(&mut frame, Point::new(10.0, 10.0), &press_escape())
    };
    assert!(
        matches!(
            escape.as_slice(),
            [UiMessage::AccountRemoval(accounts::Message::CancelRemove)]
        ),
        "{escape:?}"
    );
    for message in escape {
        booted.daemon.update(message);
    }
    assert!(booted.drain().is_empty());
    assert_eq!(booted.daemon.local().removing_account, None);

    booted.click(&mut harness, login::REMOVE_ACCOUNT);
    booted
        .daemon
        .update(UiMessage::Window(flaxative_ui::WindowEvent::Escape));
    assert!(booted.drain().is_empty());
    assert_eq!(
        booted.daemon.local().removing_account,
        None,
        "the shell's Escape"
    );

    booted.click(&mut harness, login::REMOVE_ACCOUNT);
    let backdrop = {
        let mut frame = harness.frame(booted.daemon.view());
        harness.click(&mut frame, Point::new(5.0, 5.0), mouse::Button::Left)
    };
    assert!(
        matches!(
            backdrop.as_slice(),
            [UiMessage::AccountRemoval(accounts::Message::CancelRemove)]
        ),
        "{backdrop:?}"
    );
    for message in backdrop {
        booted.daemon.update(message);
    }
    assert!(booted.drain().is_empty());
    assert_eq!(booted.texts(&mut harness), before);

    booted.click(&mut harness, login::REMOVE_ACCOUNT);
    booted.click(&mut harness, accounts::REMOVE);
    let sent = booted.drain();
    assert!(
        matches!(
            sent.as_slice(),
            [ClientEvent::Client(ClientAction::Remove(removed))] if *removed == key(2)
        ),
        "{sent:?}"
    );
    assert_eq!(booted.daemon.local().removing_account, None);

    // The other account brought to the front: its screens, and nothing typed for the
    // refused account follows it.
    booted
        .daemon
        .update(UiMessage::Login(login::Message::LoginChanged(
            "otto@elsewhere.example".to_owned(),
        )));
    assert_eq!(
        booted.daemon.local().login.login(),
        "otto@elsewhere.example"
    );
    let mut client = client;
    client.apply(ClientEvent::Client(ClientAction::BringToFront(key(1))));
    booted.show(client.snapshot());
    assert_eq!(booted.daemon.local().login.login(), "");
    assert_eq!(account_state::state(&client.snapshot()), None);

    // The refused account in front again: its username is filled in again.
    client.apply(ClientEvent::Client(ClientAction::BringToFront(key(2))));
    booted.show(client.snapshot());
    assert_eq!(booted.daemon.local().login.login(), "otto");

    // The refused account alone: today's login screen, no "Remove this account".
    let alone = ClientSnapshot::from_parts(
        Arc::clone(&snapshot_machine(&client)),
        client
            .snapshot()
            .accounts
            .into_iter()
            .filter(|(listed, _)| *listed == key(2))
            .collect(),
        Some(key(2)),
        None,
    )
    .expect("the snapshot has an account")
    .with_records(client.records().to_vec());
    assert_eq!(account_state::state(&alone), None);
    let local = flaxative_ui::Local::default();
    let mut frame = harness.frame(view_client(&alone, &local));
    let texts = harness.texts(&mut frame);
    assert!(
        texts.iter().any(|text| text == "Welcome back")
            && !texts.iter().any(|text| text == login::REMOVE_ACCOUNT),
        "{texts:?}"
    );
}

/// With one account and its record kept, "Log out" keeps it (Charles, 2026-11-25): the
/// same account, signed out, shows the one-account login screen (no rail, no "Remove this
/// account"), and the login field keeps what was typed to sign in, as before the
/// multi-instance work (the plan's anti-goal: one account behaves as today; PR #1385
/// review).
#[test]
fn logout_of_the_only_account_keeps_the_login_field() {
    let mut client = empty_client();
    let a = client.shown().key;
    let mut booted = Booted::new(client.snapshot());
    booted
        .daemon
        .update(UiMessage::Login(login::Message::LoginChanged(
            "someone@example.com".to_owned(),
        )));
    sign_in(&mut client, a, &first(), LOGIN_CHARLES, READY);
    booted.show(client.snapshot());
    assert_eq!(booted.daemon.shown(), a);

    client.apply(ClientEvent::Account(a, CoreEvent::User(UserAction::Logout)));
    let snapshot = client.snapshot();
    assert_eq!(snapshot.accounts.len(), 1, "the account is kept");
    assert!(snapshot.adding.is_none());
    assert_eq!(snapshot.shown().0, a);
    assert_eq!(
        account_state::state(&snapshot),
        None,
        "the one-account screens"
    );
    booted.show(snapshot);
    assert_eq!(booted.daemon.shown(), a);
    assert_eq!(booted.daemon.local().login.login(), "someone@example.com");
    let mut harness = Harness::new();
    let texts = booted.texts(&mut harness);
    assert!(
        texts.iter().any(|text| text == "Welcome back")
            && !texts.iter().any(|text| text == login::REMOVE_ACCOUNT),
        "{texts:?}"
    );
}

fn snapshot_machine(client: &Client) -> Arc<flaxative_core::Machine> {
    Arc::clone(&client.snapshot().machine)
}

/// A store on the second world whose stored token is being checked and whose instance could
/// not be reached: the check waits to start again (`restore_retrying`).
fn unreachable_app() -> App {
    let mut app = App::new(CoreConfig::new(second()));
    let mut settings = LocalSettings::new(Uuid::nil(), "status-token".to_owned());
    settings.instance_url = second();
    let effects = app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: Some(SecretString::from(
            "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0",
        )),
        settings,
        cached_ready: None,
    }));
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api { id, .. } => Some(*id),
            _ => None,
        })
        .expect("the discovery request");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("connection refused".to_owned()),
    });
    assert!(app.session.restore_retrying());
    app
}

/// Spec §6.4: the account in front among two whose instance cannot be reached shows today's
/// start-up screen with the instance's host in its connection-issues row, beside the rail.
/// With one account the row is today's.
#[test]
fn unreachable_banner_names_the_host() {
    let front = one_account().snapshot();
    let first_app = Arc::clone(front.shown().1);
    let accounts = vec![(key(1), first_app), (key(2), Arc::new(unreachable_app()))];
    let snapshot = ClientSnapshot::from_parts(
        Arc::clone(&front.machine),
        accounts.clone(),
        Some(key(2)),
        None,
    )
    .expect("the snapshot has an account");
    assert_eq!(
        account_state::state(&snapshot),
        Some(AccountState::Connecting {
            host: Some("localhost:4568".to_owned()),
        })
    );
    let mut harness = Harness::new();
    let booted = Booted::new(snapshot);
    let texts = booted.texts(&mut harness);
    assert!(
        texts
            .iter()
            .any(|text| text == "Connection issues with localhost:4568?"),
        "{texts:?}"
    );

    // Alone, it is today's start-up screen.
    let alone = ClientSnapshot::from_parts(
        Arc::clone(&front.machine),
        accounts.into_iter().skip(1).collect(),
        Some(key(2)),
        None,
    )
    .expect("the snapshot has an account");
    assert_eq!(account_state::state(&alone), None);
    let booted = Booted::new(alone);
    let texts = booted.texts(&mut harness);
    assert!(
        texts.iter().any(|text| text == "Connection issues?"),
        "{texts:?}"
    );
}

/// The host as the row names it: without `www.`, with an explicit port.
#[test]
fn host_drops_www_and_keeps_the_port() {
    let host = |url: &str| account_state::host(&Url::parse(url).expect("a URL"));
    assert_eq!(host("https://www.example.org/"), "example.org");
    assert_eq!(host("http://localhost:4568/"), "localhost:4568");
    assert_eq!(host("https://fluxer.example/"), "fluxer.example");
}

/// Escape pressed in the window.
fn press_escape() -> iced::Event {
    use iced::keyboard::{self, key};
    iced::Event::Keyboard(keyboard::Event::KeyPressed {
        modified_key: keyboard::Key::Named(key::Named::Escape),
        key: keyboard::Key::Named(key::Named::Escape),
        physical_key: key::Physical::Code(key::Code::Escape),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::empty(),
        text: None,
        repeat: false,
    })
}
