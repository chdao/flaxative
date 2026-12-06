//! The appearance account (multi-instance plan, decision 11 and Task 23; spec §6.5): the
//! window's appearance (theme, zoom, the message list's display) is the first account's in
//! rail order, whichever account is in front. Another account coming to the front changes
//! none of it, a pick on any account writes the first account's queue, and moving another
//! account to the top of the list is the only way the window's theme changes.
//!
//! Two accounts on the devserver's two worlds, as `client_accounts.rs` builds them: `charles`
//! on the first world (`127.0.0.1`, `a1`, the appearance account) and `otto` on the second
//! (`localhost`, `a2`, in front). Every instance here is a local one: nothing in
//! `flaxative-core` sends anything.

use flaxative_core::notif_settings::Clock;
use flaxative_core::selectors::settings_pages;
use flaxative_core::settings::appearance::{AppearanceAction, Resolved};
use flaxative_core::settings::{PrefsChange, SettingsAction};
use flaxative_core::{
    AccountKey, AccountsStored, ApiResult, App, Client, ClientAction, ClientEvent, ClientLoad,
    CoreConfig, CoreEvent, Effect, LocalSettings, MachineRequest, MachineSettings, UserAction,
};
use fluxer_proto::models::UserSettingsPatch;
use fluxer_proto::{GatewayEvent, LoginResponse, Theme, Timestamp, WellKnown};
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

/// The client's clock: 2026-11-21T19:00:00Z.
const T0: i64 = 1_795_287_600_000;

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

fn ready(fixture: &str) -> CoreEvent {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    CoreEvent::Gateway(GatewayEvent::from_dispatch("READY", frame["d"].clone()).expect("READY"))
}

/// A client from storage with nothing in it: the login screen on the first world.
fn empty_client() -> Client {
    let load = ClientLoad {
        machine: machine_settings(),
        stored: AccountsStored::default(),
        accounts: Vec::new(),
    };
    let mut client = Client::from_load(CoreConfig::new(first()), load).0;
    client.set_clock(Clock::Fixed(
        Timestamp::from_unix_millis(T0).expect("timestamp"),
    ));
    client
}

/// Signs account `account` in on `instance` with the login fixture `fixture`, then its
/// `READY`.
fn sign_in(client: &mut Client, account: AccountKey, instance: &Url, fixture: &str, frame: &str) {
    for event in [
        CoreEvent::User(UserAction::SetInstance(instance.clone())),
        CoreEvent::User(UserAction::SubmitLogin {
            login: "someone@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        }),
        CoreEvent::Api(ApiResult::Discover(well_known(instance))),
        CoreEvent::Api(ApiResult::Login(login(fixture))),
        ready(frame),
    ] {
        client.apply(ClientEvent::Account(account, event));
    }
}

/// `charles` on the first world (`a1`), signed in alone.
fn one_account() -> Client {
    let mut client = empty_client();
    let a = client.shown().key;
    sign_in(&mut client, a, &first(), LOGIN_CHARLES, READY);
    assert_eq!(a, key(1));
    client
}

/// Two accounts: `charles` on the first world (`a1`) and `otto` on the second (`a2`, in
/// front).
fn two_worlds() -> Client {
    let mut client = one_account();
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(second()),
    }));
    let b = client.adding().expect("an account is being added").key;
    sign_in(&mut client, b, &second(), LOGIN_OTTO, SECOND_READY);
    assert_eq!(b, key(2));
    assert_eq!(client.front(), Some(b));
    client
}

fn app(client: &Client, account: AccountKey) -> &App {
    &client.account(account).expect("an account").app
}

/// A change the server tells the account `account` of (another device's).
fn remote(client: &mut Client, account: AccountKey, d: Value) -> Out {
    let event = GatewayEvent::from_dispatch("USER_SETTINGS_UPDATE", d).expect("dispatch");
    client.apply(ClientEvent::Account(account, CoreEvent::Gateway(event)))
}

/// A write of the account `account`'s own (its own settings page, not an appearance pick).
fn write(client: &mut Client, account: AccountKey, action: SettingsAction) -> Out {
    client.apply(ClientEvent::Account(
        account,
        CoreEvent::User(UserAction::Settings(action)),
    ))
}

/// An appearance pick, made on the account in front.
fn pick(client: &mut Client, action: AppearanceAction) -> Out {
    client.apply(ClientEvent::Front(CoreEvent::User(UserAction::Settings(
        SettingsAction::Appearance(action),
    ))))
}

/// The two accounts with every appearance value different: `a1` Light, Dense, 18 px, its
/// avatars shown, 50 % saturation, 4 px of Dense spacing; `a2` Coal, Comfy, 12 px.
fn two_looks() -> Client {
    let mut client = two_worlds();
    let (a, b) = (key(1), key(2));
    write(
        &mut client,
        a,
        SettingsAction::Write(Box::new(UserSettingsPatch {
            theme: Some(Theme::Light),
            message_display_compact: Some(true),
            ..UserSettingsPatch::default()
        })),
    );
    write(
        &mut client,
        a,
        SettingsAction::WritePrefs(vec![
            PrefsChange::FontSize(18.0),
            PrefsChange::SaturationFactor(0.5),
            PrefsChange::CompactMessageGroupSpacing(4.0),
            PrefsChange::ShowUserAvatarsInCompactMode(true),
        ]),
    );
    write(
        &mut client,
        b,
        SettingsAction::Write(Box::new(UserSettingsPatch {
            theme: Some(Theme::Coal),
            message_display_compact: Some(false),
            ..UserSettingsPatch::default()
        })),
    );
    write(
        &mut client,
        b,
        SettingsAction::WritePrefs(vec![PrefsChange::FontSize(12.0)]),
    );
    client
}

/// What `a1`'s settings resolve to in [`two_looks`].
fn first_look(client: &Client) -> Resolved {
    let resolved = settings_pages::own_appearance(app(client, key(1)));
    assert_eq!(resolved.theme, Theme::Light);
    assert!(resolved.compact);
    assert!((resolved.font_size - 18.0).abs() < f64::EPSILON);
    resolved
}

#[test]
fn window_theme_is_the_first_accounts() {
    let client = two_looks();
    let (a, b) = (key(1), key(2));
    assert_eq!(client.front(), Some(b), "the second account is in front");
    let expected = first_look(&client);
    let machine = client.machine();
    assert_eq!(machine.appearance.account, Some(a));
    assert_eq!(machine.appearance.values, expected);
    // Every account reads the same values, the one in front included.
    for account in [a, b] {
        let store = app(&client, account);
        assert_eq!(settings_pages::appearance(store), expected, "{account}");
        assert_eq!(
            settings_pages::theme_choice(store),
            Theme::Light,
            "{account}"
        );
        let display = settings_pages::message_display(store);
        assert!(display.compact, "{account}");
        assert!((display.font_size - 18.0).abs() < f32::EPSILON, "{account}");
        assert!(
            (display.group_spacing - 4.0).abs() < f32::EPSILON,
            "{account}"
        );
        assert!(display.show_avatars, "{account}");
    }
    // The second account's own settings are untouched: they are what it would draw alone.
    let own = settings_pages::own_appearance(app(&client, b));
    assert_eq!(own.theme, Theme::Coal);
    assert!(!own.compact);
}

#[test]
fn bringing_another_account_forward_changes_no_appearance_value() {
    let mut client = two_looks();
    let (a, b) = (key(1), key(2));
    let before = settings_pages::appearance(&client.shown().app);
    let display_before = settings_pages::message_display(&client.shown().app);
    for front in [a, b, a] {
        client.apply(ClientEvent::Client(ClientAction::BringToFront(front)));
        assert_eq!(client.front(), Some(front));
        let after = settings_pages::appearance(&client.shown().app);
        // Every field, named, so that a field added later is compared too.
        let Resolved {
            theme,
            saturation_factor,
            zoom,
            compact,
            font_size,
            message_group_spacing,
            compact_message_group_spacing,
            show_user_avatars_in_compact_mode,
        } = after;
        assert_eq!(theme, before.theme, "theme, {front} in front");
        assert!(
            (saturation_factor - before.saturation_factor).abs() < f64::EPSILON,
            "saturation, {front} in front"
        );
        assert_eq!(zoom, before.zoom, "zoom, {front} in front");
        assert_eq!(compact, before.compact, "density, {front} in front");
        assert!(
            (font_size - before.font_size).abs() < f64::EPSILON,
            "font size, {front} in front"
        );
        assert!(
            (message_group_spacing - before.message_group_spacing).abs() < f64::EPSILON,
            "Comfy spacing, {front} in front"
        );
        assert!(
            (compact_message_group_spacing - before.compact_message_group_spacing).abs()
                < f64::EPSILON,
            "Dense spacing, {front} in front"
        );
        assert_eq!(
            show_user_avatars_in_compact_mode, before.show_user_avatars_in_compact_mode,
            "avatars, {front} in front"
        );
        assert_eq!(after, before, "{front} in front");
        assert_eq!(
            settings_pages::message_display(&client.shown().app),
            display_before,
            "{front} in front"
        );
        assert_eq!(client.machine().appearance.account, Some(a));
    }
}

#[test]
fn pick_while_another_account_is_in_front_writes_the_first_accounts_queue() {
    let mut client = two_worlds();
    let (a, b) = (key(1), key(2));
    assert_eq!(client.front(), Some(b));
    let second_before = settings_pages::own_appearance(app(&client, b));
    assert_ne!(second_before.theme, Theme::Coal);

    let out = pick(&mut client, AppearanceAction::SetTheme(Theme::Coal));
    assert_eq!(app(&client, a).user_settings.account_theme(), Theme::Coal);
    assert_eq!(
        settings_pages::theme_choice(&client.shown().app),
        Theme::Coal
    );
    assert!(
        out.iter().all(|(owner, _)| *owner != Some(b)),
        "nothing of the pick is the second account's: {out:?}"
    );
    assert!(
        out.iter()
            .any(|(owner, effect)| *owner == Some(a) && matches!(effect, Effect::Api { .. })),
        "the first account's queue sends it: {out:?}"
    );

    pick(&mut client, AppearanceAction::SetFontSize(20.0));
    pick(&mut client, AppearanceAction::SetCompact(true));
    pick(&mut client, AppearanceAction::SetGroupSpacing(8.0));
    pick(&mut client, AppearanceAction::SetHideAvatars(false));
    let first = settings_pages::own_appearance(app(&client, a));
    assert!((first.font_size - 20.0).abs() < f64::EPSILON);
    assert!(first.compact);
    assert!((first.compact_message_group_spacing - 8.0).abs() < f64::EPSILON);
    assert!(first.show_user_avatars_in_compact_mode);
    assert_eq!(client.machine().appearance.values, first);
    // The account in front kept its own.
    assert_eq!(
        settings_pages::own_appearance(app(&client, b)),
        second_before
    );

    // A zoom key is this machine's: the table changes, no account's settings do.
    pick(&mut client, AppearanceAction::ZoomIn);
    assert_eq!(client.machine().appearance.values.zoom, 110);
    assert_eq!(settings_pages::own_appearance(app(&client, b)).zoom, 110);
}

#[test]
fn saturation_pick_writes_the_appearance_accounts_queue() {
    // #1391: Accessibility → "Saturation" is the window's look: picked with a2 in front, it
    // is a1's that changes, and the window follows; a2 keeps its own.
    let mut client = two_worlds();
    let (a, b) = (key(1), key(2));
    assert_eq!(client.front(), Some(b));
    let second_before = settings_pages::own_appearance(app(&client, b)).saturation_factor;
    let out = pick(&mut client, AppearanceAction::SetSaturation(0.2));
    let first = settings_pages::own_appearance(app(&client, a));
    assert!((first.saturation_factor - 0.2).abs() < f64::EPSILON);
    assert!((client.machine().appearance.values.saturation_factor - 0.2).abs() < f64::EPSILON);
    assert!(
        (settings_pages::appearance(&client.shown().app).saturation_factor - 0.2).abs()
            < f64::EPSILON
    );
    assert!(
        (settings_pages::own_appearance(app(&client, b)).saturation_factor - second_before).abs()
            < f64::EPSILON
    );
    assert!(
        out.iter().all(|(owner, _)| *owner != Some(b)),
        "nothing of the pick is the second account's: {out:?}"
    );
    // Out of range is clamped.
    pick(&mut client, AppearanceAction::SetSaturation(3.0));
    assert!(
        (settings_pages::own_appearance(app(&client, a)).saturation_factor - 1.0).abs()
            < f64::EPSILON
    );
}

#[test]
fn pick_leaves_the_store_as_a_machine_request() {
    let client = two_worlds();
    let mut store = (*client.shown().app).clone();
    let mut next_id = 1_000;
    let output = store.apply_account(
        CoreEvent::User(UserAction::Settings(SettingsAction::Appearance(
            AppearanceAction::SetTheme(Theme::Light),
        ))),
        &mut next_id,
    );
    assert!(output.follow_ups.is_empty(), "{:?}", output.follow_ups);
    assert!(
        output.requests.iter().any(|request| matches!(
            request,
            MachineRequest::AppearanceWrite(AppearanceAction::SetTheme(Theme::Light))
        )),
        "{:?}",
        output.requests
    );
    assert_eq!(
        format!(
            "{:?}",
            MachineRequest::AppearanceWrite(AppearanceAction::ZoomIn)
        ),
        "AppearanceWrite(ZoomIn)"
    );
}

#[test]
fn remote_theme_change_on_a_non_first_account_changes_nothing() {
    // No write of the client's is on its way: what the server says is what each shows.
    let mut client = two_worlds();
    let (a, b) = (key(1), key(2));
    let before = client.machine().appearance.clone();
    assert_ne!(before.values.theme, Theme::Light);
    assert!(!before.values.compact);
    let out = remote(
        &mut client,
        b,
        json!({"theme": "light", "message_display_compact": true}),
    );
    let own = settings_pages::own_appearance(app(&client, b));
    assert_eq!(own.theme, Theme::Light, "the second account took it");
    assert!(own.compact);
    assert_eq!(client.machine().appearance, before, "{out:?}");
    assert_eq!(
        settings_pages::appearance(&client.shown().app),
        before.values
    );

    // The same change on the first account is the window's.
    remote(&mut client, a, json!({"theme": "light"}));
    assert_eq!(client.machine().appearance.values.theme, Theme::Light);
    assert_eq!(
        settings_pages::theme_choice(&client.shown().app),
        Theme::Light
    );
}

#[test]
fn moving_an_account_to_the_top_makes_it_the_appearance_account() {
    let mut client = two_looks();
    let (a, b) = (key(1), key(2));
    assert_eq!(client.machine().appearance.account, Some(a));
    client.apply(ClientEvent::Client(ClientAction::Move { key: b, up: true }));
    assert_eq!(
        client
            .accounts()
            .iter()
            .map(|account| account.key)
            .collect::<Vec<_>>(),
        [b, a]
    );
    let machine = client.machine();
    assert_eq!(machine.appearance.account, Some(b));
    assert_eq!(
        machine.appearance.values,
        settings_pages::own_appearance(app(&client, b))
    );
    assert_eq!(machine.appearance.values.theme, Theme::Coal);
    // And back.
    client.apply(ClientEvent::Client(ClientAction::Move {
        key: b,
        up: false,
    }));
    assert_eq!(client.machine().appearance.account, Some(a));
    assert_eq!(client.machine().appearance.values.theme, Theme::Light);
}

#[test]
fn removing_the_first_account_hands_the_appearance_to_the_next() {
    let mut client = two_looks();
    let (a, b) = (key(1), key(2));
    client.apply(ClientEvent::Client(ClientAction::Remove(a)));
    assert_eq!(client.machine().appearance.account, Some(b));
    assert_eq!(client.machine().appearance.values.theme, Theme::Coal);
}

#[test]
fn one_account_resolution_unchanged() {
    // The appearance rules' own tests (`settings_rules.rs`, `settings_appearance.rs` of the
    // UI) run on a store on its own; here the client's one account draws exactly what that
    // store would, through every kind of change.
    let mut client = one_account();
    // The store on its own: a copy of the account, with nothing resolved for it.
    let mut solo = (*client.shown().app).clone();
    std::sync::Arc::make_mut(&mut solo.machine).appearance = Default::default();
    let a = key(1);
    let check = |client: &Client, solo: &App, what: &str| {
        assert_eq!(client.machine().appearance.account, Some(a), "{what}");
        let alone = settings_pages::appearance(solo);
        assert_eq!(alone, settings_pages::own_appearance(solo), "{what}");
        assert_eq!(
            settings_pages::appearance(&client.shown().app),
            alone,
            "{what}"
        );
        assert_eq!(client.machine().appearance.values, alone, "{what}");
        assert_eq!(
            settings_pages::message_display(&client.shown().app),
            settings_pages::message_display(solo),
            "{what}"
        );
        assert_eq!(
            settings_pages::appearance_page(&client.shown().app),
            settings_pages::appearance_page(solo),
            "{what}"
        );
    };
    check(&client, &solo, "after READY");
    let events = [
        CoreEvent::User(UserAction::Settings(SettingsAction::Appearance(
            AppearanceAction::SetTheme(Theme::Light),
        ))),
        CoreEvent::User(UserAction::Settings(SettingsAction::Appearance(
            AppearanceAction::SetThemeSync(false),
        ))),
        CoreEvent::User(UserAction::Settings(SettingsAction::Appearance(
            AppearanceAction::SetTheme(Theme::Coal),
        ))),
        CoreEvent::User(UserAction::Settings(SettingsAction::Appearance(
            AppearanceAction::SetThemeSync(true),
        ))),
        CoreEvent::User(UserAction::Settings(SettingsAction::Appearance(
            AppearanceAction::ZoomIn,
        ))),
        CoreEvent::User(UserAction::Settings(SettingsAction::Appearance(
            AppearanceAction::SetFontSize(14.0),
        ))),
        CoreEvent::User(UserAction::Settings(SettingsAction::Appearance(
            AppearanceAction::SetCompact(true),
        ))),
        CoreEvent::User(UserAction::Settings(SettingsAction::Appearance(
            AppearanceAction::SetGroupSpacing(24.0),
        ))),
        CoreEvent::User(UserAction::Settings(SettingsAction::Appearance(
            AppearanceAction::SetHideAvatars(false),
        ))),
        CoreEvent::User(UserAction::Settings(SettingsAction::WritePrefs(vec![
            PrefsChange::SaturationFactor(0.25),
        ]))),
        CoreEvent::Gateway(
            GatewayEvent::from_dispatch("USER_SETTINGS_UPDATE", json!({"theme": "dark"}))
                .expect("dispatch"),
        ),
    ];
    for event in events {
        let what = format!("{event:?}");
        let alone = solo.apply(event.clone());
        let together: Vec<Effect> = client
            .apply(ClientEvent::Front(event))
            .into_iter()
            .map(|(_, effect)| effect)
            .collect();
        // The same effects (their ids are each counter's own).
        assert_eq!(
            alone.len(),
            together.len(),
            "{what}: {alone:?} {together:?}"
        );
        check(&client, &solo, &what);
    }
}
