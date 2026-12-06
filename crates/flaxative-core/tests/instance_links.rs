//! Links to instances across accounts (multi-instance plan, Task 27; spec §7, last point,
//! and §11): a link without a host goes to the front account; a link to a signed-in
//! instance goes to the front account if it is on it, else to the first account on it; a
//! link to an instance with no account starts adding one there and runs at its login; an
//! invite link in a message of another account's instance opens on that account.
//!
//! The accounts sign in with the login fixtures of the devserver's two worlds: the first on
//! `127.0.0.1:4567` (personas `charles` and `dora`), the second on `localhost:4568`
//! (`otto`). Every instance here is a local one: nothing in `flaxative-core` sends anything,
//! and no test names the live instance.

use flaxative_core::shell::links::{self, DeepLink, LinkError};
use flaxative_core::shell::{InstanceMessage, ShellAction, ShellEvent};
use flaxative_core::{
    AccountKey, AccountsStored, ApiRequest, ApiResult, App, Client, ClientAction, ClientEvent,
    ClientLoad, CoreConfig, CoreEvent, Effect, GatewayState, LocalSettings, MachineRequest,
    MachineSettings, PersistOp, SettingsTab, UserAction, WindowCommand,
};
use fluxer_proto::{GatewayEvent, LoginResponse, WellKnown};
use secrecy::SecretString;
use serde_json::Value;
use url::Url;
use uuid::Uuid;

/// Effects as `Client::apply` returns them.
type Out = Vec<(Option<AccountKey>, Effect)>;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_CHARLES: &str = include_str!("../../../fixtures/rest/login_ok.json");
const LOGIN_DORA: &str = include_str!("../../../fixtures/rest/login_ok_demo2.json");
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

fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

fn gateway(t: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch"))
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

/// Picks `instance` on account `account` (logged out), then signs in there.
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

/// Starts adding an account on `instance` and signs it in; returns its key.
fn add(client: &mut Client, instance: &Url, fixture: &str) -> AccountKey {
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(instance.clone()),
    }));
    let adding = client.adding().expect("an account is being added").key;
    sign_in(client, adding, instance, fixture);
    adding
}

/// `charles` on the first world (`a1`), after its `READY`.
fn one_account() -> Client {
    let mut client = empty_client();
    let a = client.shown().key;
    sign_in(&mut client, a, &first(), LOGIN_CHARLES);
    client.apply(ClientEvent::Account(a, gateway("READY", payload(READY))));
    assert_eq!(client.front(), Some(key(1)));
    client
}

/// `charles` on the first world (`a1`) and `otto` on the second (`a2`, in front).
fn two_worlds() -> Client {
    let mut client = one_account();
    let b = add(&mut client, &second(), LOGIN_OTTO);
    client.apply(ClientEvent::Account(
        b,
        gateway("READY", payload(SECOND_READY)),
    ));
    assert_eq!(b, key(2));
    assert_eq!(client.front(), Some(b));
    client
}

/// [`two_worlds`] and `dora` on the first world (`a3`, in front).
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

/// A link as a second launch brings it.
fn second_launch(url: &str) -> ClientEvent {
    ClientEvent::Machine(CoreEvent::Shell(ShellEvent::Instance(
        InstanceMessage::OpenUrl(url.to_owned()),
    )))
}

/// A link as the link action brings it.
fn link(url: &str) -> ClientEvent {
    ClientEvent::Machine(CoreEvent::User(UserAction::Shell(ShellAction::Link(
        url.to_owned(),
    ))))
}

/// A click on a web link in a message of account `from`.
fn clicked(from: AccountKey, url: &str) -> ClientEvent {
    ClientEvent::Account(
        from,
        CoreEvent::User(UserAction::OpenExternal {
            url: url.to_owned(),
        }),
    )
}

fn settings_of(client: &Client) -> Vec<Option<SettingsTab>> {
    client
        .accounts()
        .iter()
        .map(|account| account.app.ui.settings)
        .collect()
}

fn raises(effects: &Out) -> usize {
    effects
        .iter()
        .filter(|(_, effect)| matches!(effect, Effect::Window(WindowCommand::Raise)))
        .count()
}

fn opens_browser(effects: &Out) -> bool {
    effects
        .iter()
        .any(|(_, effect)| matches!(effect, Effect::OpenUrl(_)))
}

/// Whether an effect carries a secret: a token, a password or a code.
fn carries_secret(effect: &Effect) -> bool {
    match effect {
        Effect::ConnectGateway { .. } | Effect::Persist(PersistOp::SaveToken(_)) => true,
        Effect::Api { req, .. } => matches!(
            req,
            ApiRequest::Login { .. }
                | ApiRequest::ChangePassword { .. }
                | ApiRequest::EnableTotp { .. }
                | ApiRequest::DisableTotp { .. }
        ),
        _ => false,
    }
}

#[test]
fn hostless_link_goes_to_front() {
    let mut client = two_worlds();
    let effects = client.apply(link("fluxer://settings/user?tab=keybinds"));
    assert_eq!(raises(&effects), 1, "{effects:?}");
    assert_eq!(client.front(), Some(key(2)));
    assert_eq!(settings_of(&client), [None, Some(SettingsTab::Keybinds)]);

    // With the other account in front, the same kind of link goes to it.
    client.apply(ClientEvent::Front(CoreEvent::User(
        UserAction::CloseSettings,
    )));
    client.apply(ClientEvent::Client(ClientAction::BringToFront(key(1))));
    client.apply(second_launch("flaxative://settings/user?tab=appearance"));
    assert_eq!(client.front(), Some(key(1)));
    assert_eq!(settings_of(&client), [Some(SettingsTab::Appearance), None]);
    assert!(client.adding().is_none(), "a hostless link adds nothing");
}

#[test]
fn link_to_front_instance_stays_in_front() {
    // a1 and a3 on the first world, a3 in front: a link to the first world stays on a3.
    let mut client = three_accounts();
    let effects = client.apply(link("http://127.0.0.1:4567/settings/user?tab=keybinds"));
    assert_eq!(raises(&effects), 1, "{effects:?}");
    assert_eq!(client.front(), Some(key(3)));
    assert_eq!(
        settings_of(&client),
        [None, None, Some(SettingsTab::Keybinds)]
    );
    assert!(client.adding().is_none());

    // Its web app with one account: the link opens there and nothing is added.
    let mut client = one_account();
    client.apply(second_launch(
        "http://127.0.0.1:4567/settings/user?tab=appearance",
    ));
    assert_eq!(client.front(), Some(key(1)));
    assert_eq!(settings_of(&client), [Some(SettingsTab::Appearance)]);
    assert!(client.adding().is_none());
}

#[test]
fn link_to_other_signed_in_instance_goes_to_its_first_account() {
    let mut client = three_accounts();
    // a2 (second world) in front: a link to the first world goes to a1, the first on it.
    client.apply(ClientEvent::Client(ClientAction::BringToFront(key(2))));
    let effects = client.apply(link("http://127.0.0.1:4567/settings/user?tab=keybinds"));
    assert_eq!(client.front(), Some(key(1)), "{effects:?}");
    assert_eq!(
        settings_of(&client),
        [Some(SettingsTab::Keybinds), None, None]
    );
    // The new front is saved, as a click in the rail.
    assert!(
        effects.iter().any(|(owner, effect)| owner.is_none()
            && matches!(effect, Effect::Persist(PersistOp::SaveAccounts(stored)) if stored.front == Some(key(1)))),
        "{effects:?}"
    );

    // And one to the second world from there goes to a2.
    client.apply(second_launch(
        "http://localhost:4568/settings/user?tab=appearance",
    ));
    assert_eq!(client.front(), Some(key(2)));
    assert_eq!(app(&client, 2).ui.settings, Some(SettingsTab::Appearance));
    assert!(client.adding().is_none());
}

#[test]
fn link_to_unknown_instance_starts_adding_and_survives_login() {
    let mut client = one_account();
    let effects = client.apply(link("http://localhost:4568/settings/user?tab=keybinds"));
    assert_eq!(raises(&effects), 1, "{effects:?}");
    let adding = client.adding().expect("an account is being added");
    let adding_key = adding.key;
    assert_eq!(adding.app.session.instance.origin(), second().origin());
    assert_eq!(client.shown().key, adding_key, "the login screen is shown");
    assert_eq!(adding.app.ui.settings, None);
    assert_eq!(
        settings_of(&client),
        [None],
        "the first account is untouched"
    );
    assert_eq!(
        client.machine().shell.links.pending_for(),
        Some(adding_key),
        "kept for the account being added"
    );

    // The same link again adds nothing more.
    client.apply(link("http://localhost:4568/settings/user?tab=keybinds"));
    assert_eq!(client.adding().map(|adding| adding.key), Some(adding_key));

    // Another account's login does not take it: a1's token is rejected, a1 signs in again.
    client.apply(ClientEvent::Account(
        key(1),
        CoreEvent::GatewayState(GatewayState::AuthFailed),
    ));
    assert!(app(&client, 1).session.user().is_none());
    sign_in(&mut client, key(1), &first(), LOGIN_CHARLES);
    assert!(app(&client, 1).session.user().is_some());
    assert_eq!(settings_of(&client), [None]);
    assert_eq!(client.machine().shell.links.pending_for(), Some(adding_key));

    // The login on the new account runs it there.
    sign_in(&mut client, adding_key, &second(), LOGIN_OTTO);
    assert!(client.adding().is_none());
    assert_eq!(client.front(), Some(adding_key));
    assert_eq!(
        client.account(adding_key).expect("added").app.ui.settings,
        Some(SettingsTab::Keybinds)
    );
    assert_eq!(app(&client, 1).ui.settings, None);
    assert_eq!(client.machine().shell.links.pending_for(), None);
}

#[test]
fn same_host_other_port_link_is_another_instance() {
    let mut client = one_account();
    client.apply(link("http://127.0.0.1:4569/settings/user?tab=keybinds"));
    let adding = client.adding().expect("another port is another instance");
    assert_eq!(
        adding.app.session.instance.origin(),
        Url::parse("http://127.0.0.1:4569/").expect("url").origin()
    );
    assert_eq!(settings_of(&client), [None]);

    // Another scheme on the same host and port is another instance too.
    let mut client = one_account();
    client.apply(link("https://127.0.0.1:4567/settings/user?tab=keybinds"));
    assert!(client.adding().is_some());
    assert_eq!(settings_of(&client), [None]);

    // And the second world's host on the first world's port.
    let mut client = two_worlds();
    client.apply(link("http://localhost:4567/settings/user?tab=keybinds"));
    assert!(client.adding().is_some());
    assert_eq!(settings_of(&client), [None, None]);
}

#[test]
fn invite_in_message_to_other_instance_opens_there() {
    let mut client = two_worlds();
    client.apply(ClientEvent::Client(ClientAction::BringToFront(key(1))));
    let effects = client.apply(clicked(key(1), "http://localhost:4568/invite/otto-code"));
    assert!(!opens_browser(&effects), "{effects:?}");
    assert_eq!(client.front(), Some(key(2)));
    assert_eq!(
        app(&client, 2)
            .invites
            .modal
            .as_ref()
            .map(|modal| modal.code.as_str()),
        Some("otto-code")
    );
    assert!(app(&client, 1).invites.modal.is_none());
    assert!(app(&client, 1).chat.link_warning.is_none());
    // Never joins by itself.
    assert!(
        !effects.iter().any(|(_, effect)| matches!(
            effect,
            Effect::Api {
                req: ApiRequest::AcceptInvite { .. },
                ..
            }
        )),
        "{effects:?}"
    );

    // An invite of the account's own instance opens on it, as today.
    let mut client = two_worlds();
    client.apply(ClientEvent::Client(ClientAction::BringToFront(key(1))));
    client.apply(clicked(key(1), "http://127.0.0.1:4567/invite/forked"));
    assert_eq!(client.front(), Some(key(1)));
    assert_eq!(
        app(&client, 1)
            .invites
            .modal
            .as_ref()
            .map(|modal| modal.code.as_str()),
        Some("forked")
    );
    assert!(app(&client, 2).invites.modal.is_none());

    // Another web link to the other instance is a web link, as today.
    let mut client = two_worlds();
    client.apply(ClientEvent::Client(ClientAction::BringToFront(key(1))));
    client.apply(clicked(key(1), "http://localhost:4568/channels/@me"));
    assert_eq!(client.front(), Some(key(1)));
    assert!(app(&client, 1).chat.link_warning.is_some());
    assert!(app(&client, 2).invites.modal.is_none());

    // And an invite of an instance with no account is a web link too.
    let mut client = one_account();
    client.apply(clicked(key(1), "http://localhost:4568/invite/otto-code"));
    assert!(client.adding().is_none());
    assert!(app(&client, 1).invites.modal.is_none());

    // The request's `Debug` never shows the link.
    let request = MachineRequest::OpenOnInstance(
        Url::parse("http://localhost:4568/invite/secret").expect("url"),
    );
    assert_eq!(format!("{request:?}"), "OpenOnInstance(…)");
}

/// Review of PR #1384: an invite link in a message is another account's only when, as a
/// whole, it is an invite link of that account's instance, compared by whole origin (scheme,
/// host and port). Anything else is a web link of the account it was clicked in: it never
/// starts adding an account and never opens on another one.
#[test]
fn invite_in_message_is_matched_by_whole_origin() {
    for url in [
        // The other instance's invite inside another origin's path.
        "http://evil.example/localhost:4568/invite/abc",
        // The other instance's host and port under another scheme.
        "https://localhost:4568/invite/abc",
        // The other instance's invite inside its own path.
        "http://localhost:4568/channels/localhost:4568/invite/abc",
    ] {
        let mut client = two_worlds();
        client.apply(ClientEvent::Client(ClientAction::BringToFront(key(1))));
        client.apply(clicked(key(1), url));
        assert!(client.adding().is_none(), "{url}");
        assert_eq!(client.front(), Some(key(1)), "{url}");
        assert!(app(&client, 2).invites.modal.is_none(), "{url}");
        assert!(app(&client, 1).invites.modal.is_none(), "{url}");
        assert!(app(&client, 1).chat.link_warning.is_some(), "{url}");
    }
}

/// Review of PR #1384: a link kept for the account being added on the instance it named
/// does not run there when the instance is changed before the login.
#[test]
fn kept_link_of_a_discarded_add_is_dropped_or_handed_over() {
    // #1381: the account being added keeps a link to world 2; on its login screen the user
    // picks world 1 and signs in as `charles`, signed in already as a1: a1 comes to the front
    // and the link, which named another instance, is dropped on purpose.
    let mut client = one_account();
    client.apply(link("http://localhost:4568/settings/user?tab=keybinds"));
    let adding_key = client.adding().expect("an account is being added").key;
    assert_eq!(client.machine().shell.links.pending_for(), Some(adding_key));
    sign_in(&mut client, adding_key, &first(), LOGIN_CHARLES);
    assert!(client.adding().is_none());
    assert_eq!(client.front(), Some(key(1)));
    assert_eq!(client.machine().shell.links.pending_for(), None);
    assert_eq!(settings_of(&client), [None]);

    // "Back" out of the add: the link kept for it goes with it.
    client.apply(link("http://localhost:4568/settings/user?tab=appearance"));
    assert!(client.machine().shell.links.pending_for().is_some());
    client.apply(ClientEvent::Client(ClientAction::CancelAdding));
    assert!(client.adding().is_none());
    assert_eq!(client.machine().shell.links.pending_for(), None);

    // A new add in its place: the same.
    client.apply(link(
        "http://localhost:4568/settings/user?tab=notifications",
    ));
    assert!(client.machine().shell.links.pending_for().is_some());
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(first()),
    }));
    assert_eq!(client.machine().shell.links.pending_for(), None);

    // A link bound to no instance (a hostless one, kept by the login screen shown) goes to
    // the account the login brings to the front, signed in: it runs there at once.
    let mut client = two_worlds();
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(second()),
    }));
    let adding_key = client.adding().expect("an account is being added").key;
    client.apply(link("fluxer://settings/user?tab=keybinds"));
    assert_eq!(client.machine().shell.links.pending_for(), Some(adding_key));
    sign_in(&mut client, adding_key, &second(), LOGIN_OTTO);
    assert!(client.adding().is_none());
    assert_eq!(client.front(), Some(key(2)));
    assert_eq!(settings_of(&client), [None, Some(SettingsTab::Keybinds)]);
    assert_eq!(client.machine().shell.links.pending_for(), None);
}

#[test]
fn kept_link_does_not_follow_a_changed_instance() {
    let mut client = one_account();
    client.apply(link("http://localhost:4568/invite/otto-code"));
    let adding_key = client.adding().expect("an account is being added").key;
    assert_eq!(client.machine().shell.links.pending_for(), Some(adding_key));

    // The user picks the first world instead, and signs in there.
    let effects = sign_in(&mut client, adding_key, &first(), LOGIN_DORA);
    assert!(client.adding().is_none());
    let added = client.account(adding_key).expect("added");
    assert_eq!(added.app.session.instance.origin(), first().origin());
    assert!(added.app.invites.modal.is_none());
    assert!(
        !effects.iter().any(|(_, effect)| matches!(
            effect,
            Effect::Api {
                req: ApiRequest::FetchInvite { .. },
                ..
            }
        )),
        "{effects:?}"
    );
    assert_eq!(client.machine().shell.links.pending_for(), None);

    // Signed in on the instance the link named, it runs as before.
    let mut client = one_account();
    client.apply(link("http://localhost:4568/invite/otto-code"));
    let adding_key = client.adding().expect("an account is being added").key;
    sign_in(&mut client, adding_key, &second(), LOGIN_OTTO);
    assert_eq!(
        client
            .account(adding_key)
            .expect("added")
            .app
            .invites
            .modal
            .as_ref()
            .map(|modal| modal.code.as_str()),
        Some("otto-code")
    );
}

#[test]
fn link_never_carries_a_token() {
    let mut effects: Out = Vec::new();
    let mut client = three_accounts();
    client.apply(ClientEvent::Client(ClientAction::BringToFront(key(2))));
    effects.extend(client.apply(link("http://127.0.0.1:4567/settings/user?tab=keybinds")));
    effects.extend(client.apply(link("fluxer://channels/@me")));
    effects.extend(client.apply(clicked(key(1), "http://localhost:4568/invite/otto-code")));
    effects.extend(client.apply(link("http://127.0.0.1:4569/invite/elsewhere")));
    effects.extend(client.apply(second_launch("http://localhost:4570/channels/@me")));
    assert!(!effects.is_empty());
    for (owner, effect) in &effects {
        assert!(!carries_secret(effect), "{owner:?}: {effect:?}");
    }
    let text = format!("{effects:?}");
    for token in ["flx_FIXTURE", "correct horse"] {
        assert!(!text.contains(token), "{text}");
    }
    // An account being added for a link starts signed out: nothing of another's session.
    let adding = client.adding().expect("an account is being added");
    assert!(adding.app.session.user().is_none());
    assert!(adding.app.session.endpoints.is_none());
}

#[test]
fn existing_link_tests_unchanged() {
    // `parse` still refuses every link to an instance and every designation of one.
    for url in [
        "https://fluxer.forked.io/invite/forked",
        "http://127.0.0.1:4567/invite/forked",
    ] {
        assert_eq!(links::parse(url), Err(LinkError::Scheme), "{url}");
    }
    assert_eq!(
        links::parse("fluxer://invite/forked?instance=evil.example"),
        Err(LinkError::DesignatesInstance)
    );
    assert_eq!(
        links::parse("fluxer://invite/forked"),
        Ok(DeepLink::Invite("forked".to_owned()))
    );

    // `link_origin`: only `http`/`https` links name an instance.
    let origin = |text: &str| links::link_origin(&Url::parse(text).expect("url"));
    assert_eq!(origin("fluxer://invite/forked"), None);
    assert_eq!(origin("flaxative:invite/forked"), None);
    assert_eq!(origin("file:///etc/passwd"), None);
    assert_eq!(
        origin("http://localhost:4568/invite/x"),
        Some(second().origin())
    );
    assert_ne!(
        origin("http://127.0.0.1:4568/"),
        origin("http://127.0.0.1:4567/")
    );

    // `hostless`: the path and query, held to `parse`'s rules.
    let hostless = |text: &str, invite: Option<&str>| {
        links::hostless(text, &Url::parse(text).expect("url"), invite)
    };
    assert_eq!(
        hostless("http://localhost:4568/channels/@me?x=1#frag", None).as_deref(),
        Ok("fluxer:/channels/@me?x=1")
    );
    assert_eq!(
        hostless("http://localhost:4568/i/abc", Some("abc")).as_deref(),
        Ok("fluxer:/invite/abc")
    );
    for (text, error) in [
        (
            "http://localhost:4568/invite/x?instance=evil.example",
            LinkError::DesignatesInstance,
        ),
        (
            "http://localhost:4568/invite/x?apiEndpoint=evil",
            LinkError::DesignatesInstance,
        ),
        (
            "http://user:secret@localhost:4568/invite/x",
            LinkError::Malformed,
        ),
        (
            "http://localhost:4568/invite/x|y",
            LinkError::ForbiddenCharacter,
        ),
        ("fluxer://invite/x", LinkError::Scheme),
    ] {
        assert_eq!(hostless(text, None), Err(error), "{text}");
    }
    let long = format!("http://localhost:4568/invite/{}", "a".repeat(2048));
    assert_eq!(hostless(&long, None), Err(LinkError::TooLong));

    // Through the client, a refused link does nothing at all, and the store on its own
    // still refuses a link to an instance.
    let mut client = two_worlds();
    for url in [
        "fluxer://invite/forked?instance=evil.example",
        "http://localhost:4568/invite/x?instance=evil.example",
        "http://user:secret@127.0.0.1:4567/invite/forked",
        "javascript:alert(1)",
    ] {
        let effects = client.apply(link(url));
        assert!(effects.is_empty(), "{url}: {effects:?}");
        assert!(client.adding().is_none(), "{url}");
        assert_eq!(client.front(), Some(key(2)), "{url}");
    }
    let mut solo = app(&one_account(), 1).clone();
    let effects = solo.apply(CoreEvent::User(UserAction::Shell(ShellAction::Link(
        "http://127.0.0.1:4567/settings/user?tab=keybinds".to_owned(),
    ))));
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(solo.ui.settings, None);
}

/// #1550: an admin's registration link of an instance with no account starts adding one there
/// and opens its registration form with the link's code, also on a closed instance; the form
/// sends the code. Nothing is kept until a login.
#[test]
fn registration_link_opens_the_form_on_the_account_being_added() {
    let mut client = one_account();
    let effects = client.apply(second_launch(
        "http://localhost:4568/register?registration_url=%20admin-link%20",
    ));
    assert_eq!(raises(&effects), 1, "{effects:?}");
    let adding = client.adding().expect("an account is being added");
    let adding_key = adding.key;
    assert_eq!(adding.app.session.instance.origin(), second().origin());
    let registration = &adding.app.session.registration;
    assert!(registration.open);
    assert_eq!(
        registration.link.as_ref().map(|code| code.as_str()),
        Some("admin-link")
    );
    assert!(
        effects.iter().any(|(to, effect)| *to == Some(adding_key)
            && matches!(
                effect,
                Effect::Api {
                    req: ApiRequest::Discover,
                    ..
                }
            )),
        "{effects:?}"
    );
    assert_eq!(client.machine().shell.links.pending_for(), None);
    // Nothing in the logs or the snapshot's `Debug` shows the code.
    assert!(!format!("{registration:?}").contains("admin-link"));

    // The instance is closed to the public, but the link lets the form through.
    let mut closed = serde_json::to_value(well_known(&second())).expect("a document");
    closed["registration"] =
        serde_json::json!({"mode": "closed", "admin_registration_urls_enabled": true});
    client.apply(ClientEvent::Account(
        adding_key,
        CoreEvent::Api(ApiResult::Discover(
            serde_json::from_value(closed).expect("a discovery document"),
        )),
    ));
    let registration = &client
        .adding()
        .expect("still adding")
        .app
        .session
        .registration;
    assert!(registration.open);
    assert!(!registration.closed());
    let effects = client.apply(ClientEvent::Account(
        adding_key,
        CoreEvent::User(UserAction::SubmitRegistration(Box::new(
            flaxative_core::RegistrationForm {
                username: Some("newcomer".to_owned()),
                password: SecretString::from("correct horse battery staple"),
                ..flaxative_core::RegistrationForm::default()
            },
        ))),
    ));
    let sent = effects.iter().find_map(|(_, effect)| match effect {
        Effect::Api {
            req: ApiRequest::Register(form),
            ..
        } => Some(form.request()),
        _ => None,
    });
    assert_eq!(
        sent.expect("the form is sent")
            .registration_url_code
            .as_deref(),
        Some("admin-link")
    );
}

/// #1550: signed in, a registration link only raises the window; a link without a code is a
/// link to nowhere.
#[test]
fn registration_link_while_signed_in_opens_nothing() {
    assert!(matches!(
        links::parse("fluxer://register?registration_url=abc"),
        Ok(DeepLink::Register(_))
    ));
    for nowhere in [
        "fluxer://register",
        "fluxer://register?registration_url=%20",
        "fluxer://register/extra?registration_url=abc",
    ] {
        assert_eq!(links::parse(nowhere), Ok(DeepLink::Unknown), "{nowhere}");
    }
    let too_long = format!("fluxer://register?registration_url={}", "a".repeat(129));
    assert_eq!(links::parse(&too_long), Ok(DeepLink::Unknown));
    assert_eq!(
        format!(
            "{:?}",
            links::parse("fluxer://register?registration_url=abc")
        ),
        "Ok(Register(…))"
    );

    let mut client = one_account();
    let effects = client.apply(link("fluxer://register?registration_url=abc"));
    assert_eq!(raises(&effects), 1, "{effects:?}");
    assert!(client.adding().is_none());
    assert!(!app(&client, 1).session.registration.open);
    assert_eq!(client.machine().shell.links.pending_for(), None);
}
