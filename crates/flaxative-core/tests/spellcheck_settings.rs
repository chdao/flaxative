//! The account's spellcheck preferences in the store (i18n Task 30, #1240, spec §8.4):
//! `settings::spellcheck`'s actions, their normalisation (the original's
//! `Spellcheck.ts:36-51, 191-217`), the writes through the settings queue on block 101 of the
//! synced preferences, and `selectors::settings_pages::spellcheck`, which reads the account in
//! view.
//!
//! Two accounts on the devserver's two worlds, as `appearance_account.rs` builds them, for the
//! last test; every instance is a local one and nothing in `flaxative-core` sends anything.

use std::path::PathBuf;

use flaxative_core::notif_settings::Clock;
use flaxative_core::persist::{LocalSettings, PersistResult};
use flaxative_core::selectors::settings_pages;
use flaxative_core::settings::SettingsAction;
use flaxative_core::settings::queue::PrefsBase;
use flaxative_core::settings::spellcheck::{self, SpellcheckAction};
use flaxative_core::{
    AccountKey, AccountsStored, ApiRequest, ApiResult, App, Auth, Client, ClientAction,
    ClientEvent, ClientLoad, CoreConfig, CoreEvent, Effect, MachineSettings, UserAction,
};
use fluxer_proto::models::UserSettingsPatch;
use fluxer_proto::prefs::{SpellcheckPrefs, SyncedPreferences, wire};
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, Timestamp, UserSettings, WellKnown};
use secrecy::SecretString;
use serde_json::Value;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const SECOND_WELL_KNOWN: &str = include_str!("../../../fixtures/worlds/second/well_known.json");
const LOGIN_OTTO: &str = include_str!("../../../fixtures/worlds/second/login_ok.json");
const SECOND_READY: &str = include_str!("../../../fixtures/worlds/second/ready.json");

// --- One account -------------------------------------------------------------------------

fn ready() -> ReadyPayload {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready")
}

/// A store signed in after `READY`, its account's settings with `patch` laid over them.
fn app_with(patch: &UserSettingsPatch) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "token".to_owned()),
        cached_ready: None,
    }));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "someone@example.com".to_owned(),
        password: SecretString::from("made up"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    let mut ready = ready();
    ready.user_settings.apply(patch);
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app
}

/// The account's settings with this synced-preferences snapshot.
fn with_prefs(prefs: &SyncedPreferences) -> UserSettingsPatch {
    UserSettingsPatch {
        synced_preferences: Some(Some(prefs.encode())),
        ..UserSettingsPatch::default()
    }
}

/// A snapshot holding these spellcheck values.
fn snapshot(value: &SpellcheckPrefs) -> SyncedPreferences {
    let mut prefs = SyncedPreferences::default();
    prefs.set_spellcheck(value);
    SyncedPreferences::from_bytes(prefs.to_bytes()).expect("decodes")
}

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|word| (*word).to_owned()).collect()
}

fn prefs(languages: &[&str], personal: &[&str]) -> SpellcheckPrefs {
    SpellcheckPrefs {
        languages: words(languages),
        personal_dictionary: words(personal),
        ..SpellcheckPrefs::default()
    }
}

fn act(app: &mut App, action: SpellcheckAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::Spellcheck(action),
    )))
}

/// The settings writes among `effects`: their `seq`, patch and base.
fn writes(effects: &[Effect]) -> Vec<(u64, UserSettingsPatch, Option<PrefsBase>)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req:
                    ApiRequest::WriteUserSettings {
                        seq,
                        patch,
                        prefs_base,
                    },
                ..
            } => Some((*seq, (**patch).clone(), prefs_base.clone())),
            _ => None,
        })
        .collect()
}

fn synced_sent(patch: &UserSettingsPatch) -> SyncedPreferences {
    SyncedPreferences::decode(
        patch
            .synced_preferences
            .as_ref()
            .expect("a synced member")
            .as_deref()
            .unwrap_or(""),
    )
    .expect("decodes")
}

/// The server took the write `seq`: its answer is the settings it was sent with.
fn answer(app: &mut App, seq: u64, patch: &UserSettingsPatch) {
    let mut settings = app
        .user_settings
        .queue
        .settings()
        .expect("settings")
        .clone();
    settings.apply(patch);
    app.apply(CoreEvent::Api(ApiResult::UserSettingsWritten {
        seq,
        settings: Box::new(settings),
    }));
}

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/prefs")
        .join(format!("{name}.bin"));
    std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

/// A message's fields as `(field number, whole occurrence)`, in wire order.
fn chunks(raw: &[u8]) -> Vec<(u32, Vec<u8>)> {
    wire::fields(raw)
        .expect("well-formed message")
        .into_iter()
        .map(|field| (field.number, field.bytes.to_vec()))
        .collect()
}

/// The payload of top-level field 101.
fn block(raw: &[u8]) -> Vec<u8> {
    wire::fields(raw)
        .expect("well-formed snapshot")
        .into_iter()
        .find(|field| field.number == 101)
        .map(|field| match field.value {
            wire::WireValue::Len(payload) => payload.to_vec(),
            other => panic!("field 101 is not length-delimited: {other:?}"),
        })
        .unwrap_or_default()
}

#[test]
fn defaults_are_on_and_detect() {
    let defaults = spellcheck::values(None);
    assert!(defaults.enabled, "spellcheck is on by default");
    assert!(defaults.auto_detect, "detect while typing is on by default");
    assert!(defaults.languages.is_empty());
    assert!(defaults.personal_dictionary.is_empty());
    assert_eq!(defaults, SpellcheckPrefs::default());

    // An account whose snapshot has no block 101 reads the same.
    let app = app_with(&with_prefs(&SyncedPreferences::default()));
    assert_eq!(settings_pages::spellcheck(&app), SpellcheckPrefs::default());

    // Turned off, then on again: the write carries the member.
    let mut app = app;
    let sent = writes(&act(&mut app, SpellcheckAction::SetEnabled(false)));
    assert_eq!(sent.len(), 1);
    assert!(!synced_sent(&sent[0].1).spellcheck().enabled);
    assert!(!settings_pages::spellcheck(&app).enabled, "shown at once");
    act(&mut app, SpellcheckAction::SetAutoDetect(false));
    let shown = settings_pages::spellcheck(&app);
    assert!(!shown.enabled && !shown.auto_detect);
}

#[test]
fn toggle_language_is_case_insensitive() {
    let mut value = prefs(&["en-US", "fr"], &[]);
    SpellcheckAction::ToggleLanguage("EN-us".to_owned()).apply(&mut value);
    assert_eq!(value.languages, words(&["fr"]), "removed whatever its case");
    SpellcheckAction::ToggleLanguage("pt-BR".to_owned()).apply(&mut value);
    assert_eq!(
        value.languages,
        words(&["fr", "pt-BR"]),
        "appended as given"
    );
    SpellcheckAction::ToggleLanguage("PT-br".to_owned()).apply(&mut value);
    assert_eq!(value.languages, words(&["fr"]));

    // Through the store, on the account's block.
    let mut app = app_with(&with_prefs(&snapshot(&prefs(&["en-US", "de"], &[]))));
    let sent = writes(&act(
        &mut app,
        SpellcheckAction::ToggleLanguage("en-us".to_owned()),
    ));
    assert_eq!(sent.len(), 1);
    assert_eq!(
        synced_sent(&sent[0].1).spellcheck().languages,
        words(&["de"])
    );
    assert_eq!(settings_pages::spellcheck(&app).languages, words(&["de"]));
}

#[test]
fn add_word_trims_dedupes_and_keeps_order() {
    let mut value = prefs(&[], &["zeta", "alpha"]);
    for word in ["  Flaxative ", "alpha", "Flaxative", "   ", "", "beta"] {
        SpellcheckAction::AddWord(word.to_owned()).apply(&mut value);
    }
    assert_eq!(
        value.personal_dictionary,
        words(&["zeta", "alpha", "Flaxative", "beta"]),
        "trimmed, each once, in the order added"
    );

    // What the account holds is read as the original normalises it.
    let messy = SpellcheckPrefs {
        languages: words(&["en-US", "", "en-US", "fr"]),
        personal_dictionary: words(&[" one", "two ", "one", "  ", "three"]),
        ..SpellcheckPrefs::default()
    };
    let read = spellcheck::values(Some(&snapshot(&messy)));
    assert_eq!(read.languages, words(&["en-US", "fr"]));
    assert_eq!(read.personal_dictionary, words(&["one", "two", "three"]));

    // Through the store: a word already there sends nothing.
    let mut app = app_with(&with_prefs(&snapshot(&prefs(&[], &["one"]))));
    let sent = writes(&act(
        &mut app,
        SpellcheckAction::AddWord(" two ".to_owned()),
    ));
    assert_eq!(sent.len(), 1);
    assert_eq!(
        synced_sent(&sent[0].1).spellcheck().personal_dictionary,
        words(&["one", "two"])
    );
    answer(&mut app, sent[0].0, &sent[0].1);
    let again = act(&mut app, SpellcheckAction::AddWord("one".to_owned()));
    assert!(writes(&again).is_empty(), "nothing changed, nothing sent");
    assert!(
        !app.user_settings.queue.busy(),
        "and nothing waits: {again:?}"
    );
}

#[test]
fn remove_word() {
    let mut value = prefs(&[], &["one", "two", "three"]);
    SpellcheckAction::RemoveWord(" two ".to_owned()).apply(&mut value);
    assert_eq!(value.personal_dictionary, words(&["one", "three"]));
    SpellcheckAction::RemoveWord("absent".to_owned()).apply(&mut value);
    SpellcheckAction::RemoveWord("   ".to_owned()).apply(&mut value);
    SpellcheckAction::RemoveWord("ONE".to_owned()).apply(&mut value);
    assert_eq!(
        value.personal_dictionary,
        words(&["one", "three"]),
        "case matters for words, as in the original"
    );

    let mut app = app_with(&with_prefs(&snapshot(&prefs(&[], &["one", "two"]))));
    let sent = writes(&act(
        &mut app,
        SpellcheckAction::RemoveWord("one".to_owned()),
    ));
    assert_eq!(sent.len(), 1);
    assert_eq!(
        synced_sent(&sent[0].1).spellcheck().personal_dictionary,
        words(&["two"])
    );
    assert_eq!(
        settings_pages::spellcheck(&app).personal_dictionary,
        words(&["two"])
    );
}

#[test]
fn a_write_rewrites_only_block_101() {
    // Other top-level fields around a block with `engine` and members this client does not
    // know, as the original's desktop app may have written it.
    let raw = fixture("spellcheck_unknown_members");
    let account = SyncedPreferences::from_bytes(raw.clone()).expect("fixture decodes");
    let mut app = app_with(&with_prefs(&account));
    let sent = writes(&act(
        &mut app,
        SpellcheckAction::AddWord("Flaxative".to_owned()),
    ));
    assert_eq!(sent.len(), 1);
    let (_, patch, base) = &sent[0];
    assert_eq!(
        base.as_ref().map(|base| base.0.clone()),
        Some(account.to_bytes()),
        "built on the account's snapshot"
    );
    let written = synced_sent(patch).to_bytes();

    let outside = |raw: &[u8]| -> Vec<(u32, Vec<u8>)> {
        chunks(raw).into_iter().filter(|(n, _)| *n != 101).collect()
    };
    assert_eq!(
        outside(&written),
        outside(&account.to_bytes()),
        "every other field byte for byte"
    );
    let inside = |raw: &[u8]| -> Vec<(u32, Vec<u8>)> {
        chunks(&block(raw))
            .into_iter()
            .filter(|(n, _)| *n != 3)
            .collect()
    };
    assert_eq!(
        inside(&written),
        inside(&account.to_bytes()),
        "engine, the unknown members and the other owned members untouched"
    );
    let mut expected = account.spellcheck().personal_dictionary;
    expected.push("Flaxative".to_owned());
    assert_eq!(
        SyncedPreferences::from_bytes(written)
            .expect("decodes")
            .spellcheck()
            .personal_dictionary,
        expected
    );
}

#[test]
fn an_unreadable_snapshot_is_not_overwritten() {
    let mut app = app_with(&UserSettingsPatch {
        synced_preferences: Some(Some("!!! not a snapshot".to_owned())),
        ..UserSettingsPatch::default()
    });
    assert!(app.user_settings.queue.prefs_unreadable());
    assert_eq!(
        settings_pages::spellcheck(&app),
        SpellcheckPrefs::default(),
        "the defaults are shown"
    );
    let mut sent = Vec::new();
    for action in [
        SpellcheckAction::SetEnabled(false),
        SpellcheckAction::ToggleLanguage("fr".to_owned()),
        SpellcheckAction::AddWord("word".to_owned()),
    ] {
        sent.extend(writes(&act(&mut app, action)));
    }
    assert!(
        sent.iter()
            .all(|(_, patch, base)| patch.synced_preferences.is_none() && base.is_none()),
        "nothing synced is written over it: {sent:?}"
    );
    assert_eq!(
        app.user_settings
            .queue
            .settings()
            .and_then(UserSettings::synced_preferences),
        Some("!!! not a snapshot"),
        "the account's snapshot is shown as it is"
    );
}

#[test]
fn a_remote_update_replaces_the_values() {
    let mut app = app_with(&with_prefs(&snapshot(&prefs(&["en-US"], &["one"]))));
    let mut remote = ready().user_settings;
    let elsewhere = SpellcheckPrefs {
        enabled: false,
        auto_detect: false,
        languages: words(&["de", "fr"]),
        personal_dictionary: words(&["two"]),
    };
    remote.apply(&with_prefs(&snapshot(&elsewhere)));
    app.apply(CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(
        remote.clone(),
    )));
    assert_eq!(settings_pages::spellcheck(&app), elsewhere);

    // A change on its way is laid over the newer values, not over the ones it was made on.
    let sent = writes(&act(
        &mut app,
        SpellcheckAction::AddWord("three".to_owned()),
    ));
    assert_eq!(sent.len(), 1);
    let newer = SpellcheckPrefs {
        languages: words(&["it"]),
        ..elsewhere.clone()
    };
    remote.apply(&with_prefs(&snapshot(&newer)));
    app.apply(CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(remote)));
    let shown = settings_pages::spellcheck(&app);
    assert_eq!(shown.languages, words(&["it"]));
    assert_eq!(shown.personal_dictionary, words(&["two", "three"]));
}

// --- Two accounts ------------------------------------------------------------------------

/// The devserver's first world.
fn first() -> Url {
    Url::parse("http://127.0.0.1:4567/").expect("instance URL")
}

/// The devserver's second world.
fn second() -> Url {
    Url::parse("http://localhost:4568/").expect("instance URL")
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

/// Signs `account` in on `instance` with the login fixture `login`, then the `READY` of
/// `frame` with `patch` laid over its settings.
fn sign_in(
    client: &mut Client,
    account: AccountKey,
    instance: &Url,
    (login, frame): (&str, &str),
    patch: &UserSettingsPatch,
) {
    let login: LoginResponse = serde_json::from_str(login).expect("login fixture");
    let frame: Value = serde_json::from_str(frame).expect("fixture frame");
    let mut ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready");
    ready.user_settings.apply(patch);
    for event in [
        CoreEvent::User(UserAction::SetInstance(instance.clone())),
        CoreEvent::User(UserAction::SubmitLogin {
            login: "someone@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        }),
        CoreEvent::Api(ApiResult::Discover(well_known(instance))),
        CoreEvent::Api(ApiResult::Login(login)),
        CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))),
    ] {
        client.apply(ClientEvent::Account(account, event));
    }
}

#[test]
fn the_account_in_view_decides() {
    let mut settings = LocalSettings::new(Uuid::from_u128(7), String::new());
    settings.instance_url = first();
    let machine: MachineSettings = settings.split().0;
    let load = ClientLoad {
        machine,
        stored: AccountsStored::default(),
        accounts: Vec::new(),
    };
    let mut client = Client::from_load(CoreConfig::new(first()), load).0;
    client.set_clock(Clock::Fixed(
        Timestamp::from_unix_millis(1_795_287_600_000).expect("timestamp"),
    ));

    let charles = prefs(&["en-GB"], &["Flaxative"]);
    let otto = SpellcheckPrefs {
        enabled: false,
        ..prefs(&["de"], &[])
    };
    let a = client.shown().key;
    sign_in(
        &mut client,
        a,
        &first(),
        (LOGIN_OK, READY),
        &with_prefs(&snapshot(&charles)),
    );
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(second()),
    }));
    let b = client.adding().expect("an account is being added").key;
    sign_in(
        &mut client,
        b,
        &second(),
        (LOGIN_OTTO, SECOND_READY),
        &with_prefs(&snapshot(&otto)),
    );
    assert_eq!(client.front(), Some(b));

    assert_eq!(settings_pages::spellcheck(&client.shown().app), otto);
    // A word added in view goes to that account's block alone.
    let out = client.apply(ClientEvent::Front(CoreEvent::User(UserAction::Settings(
        SettingsAction::Spellcheck(SpellcheckAction::AddWord("Hampus".to_owned())),
    ))));
    let effects: Vec<Effect> = out
        .iter()
        .filter(|(key, _)| *key == Some(b))
        .map(|(_, effect)| effect.clone())
        .collect();
    assert_eq!(writes(&effects).len(), 1, "the front account writes");
    assert!(
        out.iter()
            .all(|(key, effect)| *key == Some(b) || !matches!(effect, Effect::Api { .. })),
        "the other account sends nothing"
    );
    let first_app = &client.account(a).expect("charles").app;
    assert_eq!(settings_pages::spellcheck(first_app), charles);

    client.apply(ClientEvent::Client(ClientAction::BringToFront(a)));
    assert_eq!(client.shown().key, a);
    assert_eq!(settings_pages::spellcheck(&client.shown().app), charles);
    assert_eq!(
        settings_pages::spellcheck(&client.account(b).expect("otto").app).personal_dictionary,
        words(&["Hampus"])
    );
}
