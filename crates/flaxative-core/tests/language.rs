//! The machine's interface language and its rules (i18n spec §5.5, §5.6, §3.4; plan Task 6):
//! where the language starts, the picker, the account's `locale` adopted or not, a refused
//! patch, the formatting locale and the Language page's two pickers.
//!
//! No test sets the process's language: a test that needs another one runs under
//! `flaxative_i18n::with_language` or `with_catalogue`, on its own thread.

use std::sync::LazyLock;

use flaxative_core::language::{
    ACCOUNT_NOT_UPDATED, ChosenLanguage, REGIONAL_TAGS, resolve_regional_format, search_matches,
};
use flaxative_core::notif_settings::Clock;
use flaxative_core::selectors::language_page::{
    LanguageOption, language_options, regional_format, regional_options,
};
use flaxative_core::settings::SettingsAction;
use flaxative_core::{
    AccountKey, AccountsStored, ApiRequest, ApiResult, App, Client, ClientAction, ClientEvent,
    ClientLoad, CoreConfig, CoreError, CoreEvent, Effect, LanguageAction, LocalSettings,
    MachineSettings, PersistOp, PersistResult, UserAction, formatting_locale, startup_language,
};
use flaxative_i18n::{Catalogue, with_catalogue, with_language};
use fluxer_proto::models::UserSettingsPatch;
use fluxer_proto::{
    GatewayEvent, LoginResponse, ReadyPayload, RegionalFormat, Snowflake, Timestamp, WellKnown,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const SECOND_WELL_KNOWN: &str = include_str!("../../../fixtures/worlds/second/well_known.json");
const LOGIN_OTTO: &str = include_str!("../../../fixtures/worlds/second/login_ok.json");
const SECOND_READY: &str = include_str!("../../../fixtures/worlds/second/ready.json");

/// A French catalogue of the test's own: a few of the page's messages.
static FRENCH: LazyLock<Catalogue> = LazyLock::new(|| {
    Catalogue::from_po(concat!(
        "msgid \"\"\nmsgstr \"\"\n\n",
        "msgid \"French\"\nmsgstr \"Français\"\n\n",
        "msgid \"German\"\nmsgstr \"Allemand\"\n\n",
        "msgid \"Same as language\"\nmsgstr \"Identique à la langue\"\n\n",
        "msgid \"Canadian French\"\nmsgstr \"Français canadien\"\n\n",
        "msgid \"The language changed on this device, but your account could not be updated.\"\n",
        "msgstr \"La langue a changé sur cet appareil, mais pas sur votre compte.\"\n",
    ))
    .expect("the test catalogue parses")
});

// --- A store on its own ---------------------------------------------------------------------

fn local_settings() -> LocalSettings {
    LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned())
}

fn ready_with(user_settings: Value) -> ReadyPayload {
    let mut frame: Value = serde_json::from_str(READY).expect("ready fixture");
    for (key, value) in user_settings.as_object().expect("an object") {
        frame["d"]["user_settings"][key] = value.clone();
    }
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

/// Loaded from `settings`, logged in, then `READY` with these members of its settings
/// changed. Returns the store and `READY`'s effects.
fn signed_in(settings: LocalSettings, user_settings: Value) -> (App, Vec<Effect>) {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(
        ready_with(user_settings),
    ))));
    (app, effects)
}

fn choose(app: &mut App, code: &'static str) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Language(
        LanguageAction::Choose(code),
    )))
}

fn machine_language(app: &App) -> Option<String> {
    app.machine
        .settings
        .as_ref()
        .and_then(|s| s.language())
        .map(|language| language.code().to_owned())
}

fn applied(effects: &[Effect]) -> Vec<&'static str> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::ApplyLanguage(code) => Some(*code),
            _ => None,
        })
        .collect()
}

fn saved_machines(effects: &[Effect]) -> Vec<MachineSettings> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Persist(PersistOp::SaveMachineSettings(settings)) => Some((**settings).clone()),
            _ => None,
        })
        .collect()
}

/// The settings queue's writes among `effects`, with their ids.
fn writes(effects: &[Effect]) -> Vec<(flaxative_core::EffectId, UserSettingsPatch)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::WriteUserSettings { patch, .. },
            } => Some((*id, (**patch).clone())),
            _ => None,
        })
        .collect()
}

fn shown_locale(app: &App) -> Option<String> {
    app.user_settings
        .queue
        .settings()
        .and_then(|settings| settings.locale().map(str::to_owned))
}

fn settings_update(d: Value) -> CoreEvent {
    CoreEvent::Gateway(
        GatewayEvent::from_dispatch("USER_SETTINGS_UPDATE", d).expect("USER_SETTINGS_UPDATE"),
    )
}

/// The account's settings of `READY` with `changes` laid over them, as a whole
/// `USER_SETTINGS_UPDATE` carries them.
fn full_settings(changes: Value) -> Value {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    let mut settings = frame["d"]["user_settings"].clone();
    for (key, value) in changes.as_object().expect("an object") {
        settings[key] = value.clone();
    }
    settings
}

// --- Start ----------------------------------------------------------------------------------

#[test]
fn a_chosen_language_is_a_listed_code() {
    for locale in flaxative_i18n::LOCALES {
        let chosen = ChosenLanguage::from_code(locale.code).expect("listed");
        assert_eq!(chosen.code(), locale.code);
    }
    assert_eq!(ChosenLanguage::from_code("fr-FR"), None);
    assert_eq!(ChosenLanguage::from_code("Français"), None);
    assert_eq!(ChosenLanguage::from_code(""), None);
    assert_eq!(
        format!("{:?}", ChosenLanguage::from_code("pt-BR")),
        "Some(ChosenLanguage(pt-BR))"
    );
}

#[test]
fn the_chosen_language_is_stored_as_its_code() {
    use flaxative_core::settings::AppearanceLocal;
    use flaxative_core::voice::StoredValue;

    // Nobody chose: the table is written as before the key existed.
    let table = AppearanceLocal::default();
    assert!(!table.stored().iter().any(|(name, _)| *name == "language"));
    // Chosen: its code, at the end of the table, and read back.
    let chosen = AppearanceLocal {
        language: ChosenLanguage::from_code("pt-BR"),
        ..AppearanceLocal::default()
    };
    let written = chosen.stored();
    assert_eq!(
        written.last(),
        Some(&("language", StoredValue::Text("pt-BR".to_owned())))
    );
    let mut read = AppearanceLocal::default();
    read.apply_stored(written);
    assert_eq!(read, chosen);
    // A code this version does not list, or another type, leaves it as it was.
    let mut read = chosen;
    read.apply_stored(vec![("language", StoredValue::Text("xx-YY".to_owned()))]);
    read.apply_stored(vec![("language", StoredValue::Int(3))]);
    assert_eq!(read, chosen);
    // The machine's half.
    let mut settings = local_settings();
    settings.appearance.language = ChosenLanguage::from_code("fr");
    let (machine, _) = settings.split();
    assert_eq!(machine.language().map(ChosenLanguage::code), Some("fr"));
}

#[test]
fn startup_prefers_forced_then_machine_then_system_then_english() {
    assert_eq!(startup_language(Some("de"), "fr-CA", Some("ja")), "ja");
    // A forced language that is none of the list does not count.
    assert_eq!(startup_language(Some("de"), "fr-CA", Some("zz")), "de");
    assert_eq!(startup_language(Some("de"), "fr-CA", None), "de");
    // The machine's code read back as the original resolves it.
    assert_eq!(startup_language(Some("pt-br"), "fr-CA", None), "pt-BR");
    assert_eq!(startup_language(Some("zz"), "fr-CA", None), "fr");
    assert_eq!(startup_language(None, "fr-CA", None), "fr");
    assert_eq!(startup_language(None, "zh_Hant_HK", None), "zh-TW");
    assert_eq!(startup_language(None, "nb-NO", None), "no");
    assert_eq!(startup_language(None, "pt-AO", None), "pt-PT");
    assert_eq!(startup_language(None, "", None), "en-US");
    assert_eq!(startup_language(None, "xx-YY", None), "en-US");
}

// --- The picker -----------------------------------------------------------------------------

#[test]
fn choose_writes_machine_and_patches_the_account_in_view() {
    let (mut app, _) = signed_in(local_settings(), json!({}));
    assert_eq!(
        machine_language(&app),
        None,
        "en-US is the language already"
    );
    let effects = choose(&mut app, "fr");
    assert_eq!(machine_language(&app).as_deref(), Some("fr"));
    assert_eq!(applied(&effects), vec!["fr"]);
    let saved = saved_machines(&effects);
    assert_eq!(saved.len(), 1, "{effects:?}");
    assert_eq!(saved[0].language().map(ChosenLanguage::code), Some("fr"));
    let writes = writes(&effects);
    assert_eq!(writes.len(), 1, "{effects:?}");
    assert_eq!(writes[0].1.locale.as_deref(), Some("fr"));
    assert_eq!(writes[0].1.regional_format, None, "only the locale");
    assert_eq!(shown_locale(&app).as_deref(), Some("fr"));

    // The answer is the account's own echo: nothing more is applied.
    let mut answered = app
        .user_settings
        .queue
        .settings()
        .expect("settings")
        .clone();
    answered.apply(&writes[0].1);
    let effects = app.apply(CoreEvent::Api(ApiResult::UserSettingsWritten {
        seq: 1,
        settings: Box::new(answered),
    }));
    assert!(applied(&effects).is_empty(), "{effects:?}");
}

#[test]
fn choosing_signed_out_writes_the_machine_only() {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: local_settings(),
        cached_ready: None,
    }));
    let effects = choose(&mut app, "de");
    assert_eq!(applied(&effects), vec!["de"]);
    assert_eq!(machine_language(&app).as_deref(), Some("de"));
    assert!(writes(&effects).is_empty());
}

#[test]
fn a_failed_write_keeps_the_language_and_toasts() {
    let (mut app, _) = signed_in(local_settings(), json!({}));
    let effects = choose(&mut app, "fr");
    let (id, _) = writes(&effects)[0].clone();
    let effects = app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 400,
            code: Some("INVALID_FORM_BODY".to_owned()),
            message: "Invalid form body".to_owned(),
        },
    });
    assert_eq!(machine_language(&app).as_deref(), Some("fr"), "kept here");
    assert!(applied(&effects).is_empty(), "the language stays as chosen");
    assert!(saved_machines(&effects).is_empty());
    assert_eq!(
        shown_locale(&app).as_deref(),
        Some("en-US"),
        "the account's own"
    );
    assert_eq!(app.admin.toast.as_deref(), Some(ACCOUNT_NOT_UPDATED));

    // In French, the toast is French.
    let (mut app, _) = signed_in(local_settings(), json!({}));
    let effects = choose(&mut app, "fr");
    let (id, _) = writes(&effects)[0].clone();
    with_catalogue("fr", &FRENCH, || {
        app.apply(CoreEvent::EffectFailed {
            id,
            error: CoreError::Http {
                status: 400,
                code: None,
                message: "Invalid form body".to_owned(),
            },
        });
    });
    assert_eq!(
        app.admin.toast.as_deref(),
        Some("La langue a changé sur cet appareil, mais pas sur votre compte.")
    );
}

#[test]
fn a_rate_limited_write_is_not_a_refusal() {
    let (mut app, _) = signed_in(local_settings(), json!({}));
    let effects = choose(&mut app, "fr");
    let (id, _) = writes(&effects)[0].clone();
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::RateLimited {
            retry_after: std::time::Duration::from_secs(2),
        },
    });
    assert_eq!(app.admin.toast, None);
    assert_eq!(
        shown_locale(&app).as_deref(),
        Some("fr"),
        "sent again later"
    );
}

// --- The account's locale -------------------------------------------------------------------

#[test]
fn first_sign_in_adopts_when_never_chosen() {
    let (app, effects) = signed_in(local_settings(), json!({"locale": "fr"}));
    assert_eq!(applied(&effects), vec!["fr"]);
    assert_eq!(machine_language(&app).as_deref(), Some("fr"));
    let saved = saved_machines(&effects);
    assert_eq!(
        saved
            .last()
            .and_then(|s| s.language())
            .map(ChosenLanguage::code),
        Some("fr"),
        "written to the machine file"
    );
    // The account's settings are not written back.
    assert!(writes(&effects).is_empty());
}

#[test]
fn first_sign_in_adopts_not_when_chosen() {
    let mut settings = local_settings();
    settings.appearance.language = ChosenLanguage::from_code("de");
    let (app, effects) = signed_in(settings, json!({"locale": "fr"}));
    assert!(applied(&effects).is_empty(), "{effects:?}");
    assert_eq!(machine_language(&app).as_deref(), Some("de"));
    // The account keeps its own until the user picks here.
    assert_eq!(shown_locale(&app).as_deref(), Some("fr"));
}

#[test]
fn the_account_in_language_already_changes_nothing() {
    let (app, effects) = signed_in(local_settings(), json!({}));
    assert!(
        applied(&effects).is_empty(),
        "en-US is the language already"
    );
    assert_eq!(machine_language(&app), None, "still never chosen");
}

#[test]
fn a_remote_locale_change_is_adopted() {
    let mut settings = local_settings();
    settings.appearance.language = ChosenLanguage::from_code("de");
    let (mut app, _) = signed_in(settings, json!({"locale": "de"}));
    let effects = app.apply(settings_update(full_settings(json!({"locale": "ja"}))));
    assert_eq!(applied(&effects), vec!["ja"]);
    assert_eq!(machine_language(&app).as_deref(), Some("ja"));
    // The same again: nothing.
    let effects = app.apply(settings_update(full_settings(json!({"locale": "ja"}))));
    assert!(applied(&effects).is_empty());
    // A change of another member: nothing.
    let effects = app.apply(settings_update(full_settings(
        json!({"locale": "ja", "theme": "light"}),
    )));
    assert!(applied(&effects).is_empty());
    // A code none of the list: nothing.
    let effects = app.apply(settings_update(full_settings(json!({"locale": "zz"}))));
    assert!(applied(&effects).is_empty());
    assert_eq!(machine_language(&app).as_deref(), Some("ja"));
}

#[test]
fn a_pending_choice_outlives_an_older_echo() {
    let (mut app, _) = signed_in(local_settings(), json!({}));
    choose(&mut app, "fr");
    // The server's copy of another device's earlier change, while "fr" is on its way: the
    // shown copy keeps "fr", nothing is adopted.
    let effects = app.apply(settings_update(full_settings(json!({"locale": "de"}))));
    assert!(applied(&effects).is_empty(), "{effects:?}");
    assert_eq!(machine_language(&app).as_deref(), Some("fr"));
}

// --- Two accounts ---------------------------------------------------------------------------

/// The client's clock: 2026-11-21T19:00:00Z.
const T0: i64 = 1_795_287_600_000;

fn first() -> Url {
    Url::parse("http://127.0.0.1:4567/").expect("instance URL")
}

fn second() -> Url {
    Url::parse("http://localhost:4568/").expect("instance URL")
}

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

fn sign_in(client: &mut Client, account: AccountKey, instance: &Url, login: &str, ready: &str) {
    let login: LoginResponse = serde_json::from_str(login).expect("login fixture");
    let frame: Value = serde_json::from_str(ready).expect("fixture frame");
    let ready = GatewayEvent::from_dispatch("READY", frame["d"].clone()).expect("READY");
    for event in [
        CoreEvent::User(UserAction::SetInstance(instance.clone())),
        CoreEvent::User(UserAction::SubmitLogin {
            login: "someone@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        }),
        CoreEvent::Api(ApiResult::Discover(well_known(instance))),
        CoreEvent::Api(ApiResult::Login(login)),
        CoreEvent::Gateway(ready),
    ] {
        client.apply(ClientEvent::Account(account, event));
    }
}

/// `charles` on the first world (`a1`) and `otto` on the second (`a2`, in front).
fn two_accounts() -> Client {
    let mut settings = LocalSettings::new(Uuid::from_u128(7), String::new());
    settings.instance_url = first();
    let load = ClientLoad {
        machine: settings.split().0,
        stored: AccountsStored::default(),
        accounts: Vec::new(),
    };
    let mut client = Client::from_load(CoreConfig::new(first()), load).0;
    client.set_clock(Clock::Fixed(
        Timestamp::from_unix_millis(T0).expect("timestamp"),
    ));
    let a = client.shown().key;
    sign_in(&mut client, a, &first(), LOGIN_OK, READY);
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(second()),
    }));
    let b = client.adding().expect("an account is being added").key;
    sign_in(&mut client, b, &second(), LOGIN_OTTO, SECOND_READY);
    assert_eq!(client.front(), Some(b));
    client
}

fn client_language(client: &Client) -> Option<String> {
    client
        .machine()
        .settings
        .as_ref()
        .and_then(|s| s.language())
        .map(|language| language.code().to_owned())
}

fn client_applied(out: &[(Option<AccountKey>, Effect)]) -> Vec<&'static str> {
    out.iter()
        .filter_map(|(_, effect)| match effect {
            Effect::ApplyLanguage(code) => Some(*code),
            _ => None,
        })
        .collect()
}

#[test]
fn only_the_account_in_view_changes_the_language() {
    let mut client = two_accounts();
    let a = AccountKey::FIRST;
    let b = client.front().expect("a front account");
    assert_ne!(a, b);

    // The account behind: its own change stays its own.
    let event = settings_update(full_settings(json!({"locale": "de"})));
    let out = client.apply(ClientEvent::Account(a, event));
    assert!(client_applied(&out).is_empty(), "{out:?}");
    assert_eq!(client_language(&client), None);

    // The account in front: adopted, for the whole machine.
    let event = settings_update(full_settings(json!({"locale": "ja"})));
    let out = client.apply(ClientEvent::Account(b, event));
    assert_eq!(client_applied(&out), vec!["ja"]);
    assert_eq!(client_language(&client).as_deref(), Some("ja"));
    for account in [a, b] {
        let app = &client.account(account).expect("an account").app;
        assert_eq!(
            app.machine
                .settings
                .as_ref()
                .and_then(|s| s.language())
                .map(ChosenLanguage::code),
            Some("ja"),
            "every account reads the machine's"
        );
    }

    // Choosing on the front account patches that account only.
    let out = client.apply(ClientEvent::Front(CoreEvent::User(UserAction::Language(
        LanguageAction::Choose("it"),
    ))));
    assert_eq!(client_applied(&out), vec!["it"]);
    let patched: Vec<Option<AccountKey>> = out
        .iter()
        .filter_map(|(key, effect)| match effect {
            Effect::Api {
                req: ApiRequest::WriteUserSettings { patch, .. },
                ..
            } if patch.locale.as_deref() == Some("it") => Some(*key),
            _ => None,
        })
        .collect();
    assert_eq!(patched, vec![Some(b)]);
    assert_eq!(client_language(&client).as_deref(), Some("it"));
}

// --- Nothing stored is translated -----------------------------------------------------------

#[test]
fn language_change_leaves_stored_state_alone() {
    let mut settings = local_settings();
    settings.chat.drafts.insert(
        Snowflake(1_461_116_838_445_015_040),
        "Same as language".to_owned(),
    );
    let (mut app, _) = signed_in(settings, json!({}));
    let local_before = app.local.clone();
    let machine_before = app.machine.settings.clone().expect("machine settings");
    let user_settings_before = app.user_settings.queue.settings().cloned();

    let effects = with_catalogue("fr", &FRENCH, || {
        let effects = choose(&mut app, "fr");
        // Views follow the language at once.
        let options = regional_options(&app);
        assert_eq!(options[0].name, "Identique à la langue");
        effects
    });

    // The account's half (drafts included) is untouched.
    assert_eq!(app.local, local_before);
    // The machine's half differs by the code only.
    let mut machine_after = app.machine.settings.clone().expect("machine settings");
    assert_eq!(
        machine_after.language().map(ChosenLanguage::code),
        Some("fr")
    );
    machine_after.appearance.language = None;
    assert_eq!(machine_after, machine_before);
    // What is persisted and sent holds codes, never names.
    for saved in saved_machines(&effects) {
        assert_eq!(saved.language().map(ChosenLanguage::code), Some("fr"));
    }
    for (_, patch) in writes(&effects) {
        assert_eq!(patch.locale.as_deref(), Some("fr"));
        let body = serde_json::to_value(&patch).expect("a patch serializes");
        assert_eq!(body, json!({"locale": "fr"}));
    }
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Persist(PersistOp::SaveAccountLocal(_))))
    );
    // The account's other members are as they were.
    let shown = app
        .user_settings
        .queue
        .settings()
        .cloned()
        .expect("settings");
    let mut before = user_settings_before.expect("settings");
    before.apply(&UserSettingsPatch {
        locale: Some("fr".to_owned()),
        ..UserSettingsPatch::default()
    });
    assert_eq!(shown, before);
}

// --- Formats ----------------------------------------------------------------------------------

#[test]
fn formatting_locale_follows_null_system_and_tag() {
    // The rules on their own.
    let same = RegionalFormat::SameAsLanguage;
    assert_eq!(resolve_regional_format(&same, "fr", Some("de-DE")), "fr");
    assert_eq!(
        resolve_regional_format(&RegionalFormat::System, "fr", Some("de_DE.UTF-8")),
        "de-DE"
    );
    assert_eq!(
        resolve_regional_format(&RegionalFormat::System, "fr", None),
        "en-US"
    );
    let tag = RegionalFormat::Tag("fr-CA".to_owned());
    assert_eq!(resolve_regional_format(&tag, "de", None), "fr-CA");
    let broken = RegionalFormat::Tag("not a tag".to_owned());
    assert_eq!(resolve_regional_format(&broken, "de", None), "en-US");

    // Through the store: the account's member, the language, the system's locale.
    let (mut app, _) = signed_in(local_settings(), json!({}));
    assert_eq!(formatting_locale(&app), "en-US");
    with_language("ja", || assert_eq!(formatting_locale(&app), "ja"));
    app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::Write(Box::new(UserSettingsPatch {
            regional_format: Some(RegionalFormat::System),
            ..UserSettingsPatch::default()
        })),
    )));
    assert_eq!(regional_format(&app), RegionalFormat::System);
    assert_eq!(formatting_locale(&app), "en-US", "no system locale yet");
    app.apply(CoreEvent::User(UserAction::Language(
        LanguageAction::SystemLocale("pt-BR".to_owned()),
    )));
    assert_eq!(formatting_locale(&app), "pt-BR");
    app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::Write(Box::new(UserSettingsPatch {
            regional_format: Some(RegionalFormat::Tag("en-GB".to_owned())),
            ..UserSettingsPatch::default()
        })),
    )));
    assert_eq!(formatting_locale(&app), "en-GB");
    // "Same as language" is written as `null`.
    app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::Write(Box::new(UserSettingsPatch {
            regional_format: Some(RegionalFormat::SameAsLanguage),
            ..UserSettingsPatch::default()
        })),
    )));
    with_language("de", || assert_eq!(formatting_locale(&app), "de"));
}

#[test]
fn the_system_locale_leads_while_nothing_is_chosen() {
    let (mut app, _) = signed_in(local_settings(), json!({}));
    let effects = app.apply(CoreEvent::User(UserAction::Language(
        LanguageAction::SystemLocale("fr-CA".to_owned()),
    )));
    assert_eq!(applied(&effects), vec!["fr"]);
    assert_eq!(machine_language(&app), None, "the system's, not a choice");
    assert_eq!(app.machine.system_locale.as_deref(), Some("fr-CA"));

    choose(&mut app, "de");
    let effects = app.apply(CoreEvent::User(UserAction::Language(
        LanguageAction::SystemLocale("ja-JP".to_owned()),
    )));
    assert!(applied(&effects).is_empty(), "the choice wins");
}

/// `RegionalFormatLocales` of `fork:packages/constants/src/Locales.ts:80-153`.
const ORIGINAL_TAGS: [&str; 72] = [
    "ar-AE", "ar-EG", "ar-SA", "be-BY", "bg-BG", "bn-BD", "bn-IN", "ca-ES", "cs-CZ", "da-DK",
    "de-AT", "de-CH", "de-DE", "el-GR", "en-AU", "en-CA", "en-GB", "en-IE", "en-IN", "en-NZ",
    "en-PH", "en-SG", "en-US", "en-ZA", "es-419", "es-AR", "es-CL", "es-CO", "es-ES", "es-MX",
    "es-US", "et-EE", "fi-FI", "fil-PH", "fr-BE", "fr-CA", "fr-CH", "fr-FR", "he-IL", "hi-IN",
    "hr-HR", "hu-HU", "id-ID", "is-IS", "it-CH", "it-IT", "ja-JP", "ko-KR", "lt-LT", "lv-LV",
    "ms-MY", "nb-NO", "nl-BE", "nl-NL", "pl-PL", "pt-BR", "pt-PT", "ro-RO", "ru-RU", "sk-SK",
    "sl-SI", "sq-AL", "sr-RS", "sv-FI", "sv-SE", "th-TH", "tr-TR", "uk-UA", "vi-VN", "zh-CN",
    "zh-HK", "zh-TW",
];

/// The 72 sorted by their `en-US` names as `Intl.Collator('en-US', {sensitivity: 'base'})`
/// sorts `Intl.DisplayNames`' names (Node 22, ICU 78).
const SORTED_IN_ENGLISH: [&str; 72] = [
    "sq-AL", "en-US", "ar-EG", "ar-SA", "ar-AE", "en-AU", "de-AT", "bn-BD", "bn-IN", "be-BY",
    "pt-BR", "en-GB", "bg-BG", "en-CA", "fr-CA", "ca-ES", "zh-CN", "zh-HK", "zh-TW", "hr-HR",
    "cs-CZ", "da-DK", "nl-NL", "en-IN", "en-IE", "en-NZ", "en-PH", "en-SG", "en-ZA", "et-EE",
    "pt-PT", "es-ES", "fil-PH", "fi-FI", "nl-BE", "fr-BE", "fr-FR", "de-DE", "el-GR", "he-IL",
    "hi-IN", "hu-HU", "is-IS", "id-ID", "it-IT", "it-CH", "ja-JP", "ko-KR", "es-419", "lv-LV",
    "lt-LT", "ms-MY", "es-MX", "nb-NO", "pl-PL", "ro-RO", "ru-RU", "sr-RS", "sk-SK", "sl-SI",
    "es-AR", "es-CL", "es-CO", "es-US", "sv-FI", "sv-SE", "fr-CH", "de-CH", "th-TH", "tr-TR",
    "uk-UA", "vi-VN",
];

#[test]
fn the_72_regional_tags_are_the_original() {
    let tags: Vec<&str> = REGIONAL_TAGS.iter().map(|regional| regional.tag).collect();
    assert_eq!(tags, ORIGINAL_TAGS);
    for tag in ORIGINAL_TAGS {
        assert_eq!(
            RegionalFormat::from_wire(tag),
            Some(RegionalFormat::Tag(tag.to_owned())),
            "{tag} is what the server takes"
        );
    }

    let (app, _) = signed_in(local_settings(), json!({}));
    let options = regional_options(&app);
    assert_eq!(options.len(), 74);
    assert_eq!(options[0].value, RegionalFormat::SameAsLanguage);
    assert_eq!(options[0].name, "Same as language");
    assert_eq!(options[1].value, RegionalFormat::System);
    assert_eq!(options[1].name, "System format");
    let sorted: Vec<String> = options[2..]
        .iter()
        .map(|option| match &option.value {
            RegionalFormat::Tag(tag) => tag.clone(),
            other => panic!("a tag, not {other:?}"),
        })
        .collect();
    assert_eq!(sorted, SORTED_IN_ENGLISH);
    // The original's sample line, in `en-US` (every locale's until the formats by locale).
    assert_eq!(options[0].sample, "11/24/2026, 2:30 PM · 1,234.56");

    // A tag the account holds that is not among them is listed with them.
    let (app, _) = signed_in(local_settings(), json!({"regional_format": "fr-LU"}));
    let options = regional_options(&app);
    assert_eq!(options.len(), 75);
    assert!(
        options.iter().any(|option| option.name == "fr-LU"
            && option.value == RegionalFormat::Tag("fr-LU".to_owned()))
    );
}

// --- The pickers ----------------------------------------------------------------------------

/// The 44 codes as `getSortedLocales` sorts them (`localeCompare`, Node 22).
const SORTED_CODES: [&str; 44] = [
    "ar", "be", "bg", "bn", "ca", "cs", "da", "de", "el", "en-GB", "en-US", "es-419", "es-ES",
    "fi", "fil", "fr", "he", "hi", "hr", "hu", "id", "it", "ja", "ko", "lt", "lv", "nl", "no",
    "pl", "pt-BR", "pt-PT", "ro", "ru", "sk", "sl", "sq", "sv-SE", "th", "tok", "tr", "uk", "vi",
    "zh-CN", "zh-TW",
];

fn found<'a>(options: &'a [LanguageOption], query: &str) -> Vec<&'a str> {
    options
        .iter()
        .filter(|option| search_matches(&option.search, query))
        .map(|option| option.code)
        .collect()
}

#[test]
fn options_search_ignores_case_and_accents() {
    let (app, _) = signed_in(local_settings(), json!({}));
    let options = language_options(&app);
    let codes: Vec<&str> = options.iter().map(|option| option.code).collect();
    assert_eq!(codes, SORTED_CODES);
    let french = options.iter().find(|o| o.code == "fr").expect("French");
    assert_eq!(french.name, "French");
    assert_eq!(french.native_name, "Français");
    assert_eq!(french.flag, Some("🇫🇷"));

    assert_eq!(found(&options, ""), SORTED_CODES);
    assert_eq!(found(&options, "  FRANCAIS "), vec!["fr"]);
    assert_eq!(found(&options, "français"), vec!["fr"]);
    assert_eq!(found(&options, "cestina"), vec!["cs"]);
    assert_eq!(
        found(&options, "ELLHNIKA"),
        Vec::<&str>::new(),
        "no transliteration"
    );
    assert_eq!(found(&options, "ελληνικα"), vec!["el"]);
    assert_eq!(found(&options, "tieng viet"), vec!["vi"]);
    assert_eq!(found(&options, "PT-br"), vec!["pt-BR"]);
    assert!(found(&options, "espanol").contains(&"es-ES"));
    assert!(found(&options, "espanol").contains(&"es-419"));

    // The name is the current language's; the search follows it.
    with_catalogue("fr", &FRENCH, || {
        let options = language_options(&app);
        let german = options.iter().find(|o| o.code == "de").expect("German");
        assert_eq!(german.name, "Allemand");
        assert_eq!(found(&options, "allemand"), vec!["de"]);
        assert_eq!(found(&options, "deutsch"), vec!["de"]);
    });

    // The regional formats: by name, tag or, for "System format", the system's locale.
    let regional = regional_options(&app);
    let found_regional = |query: &str| -> Vec<RegionalFormat> {
        regional
            .iter()
            .filter(|option| search_matches(&option.search, query))
            .map(|option| option.value.clone())
            .collect()
    };
    assert_eq!(
        found_regional("BOKMAL"),
        vec![RegionalFormat::Tag("nb-NO".to_owned())]
    );
    assert_eq!(
        found_regional("turkiye"),
        vec![RegionalFormat::Tag("tr-TR".to_owned())]
    );
    assert_eq!(
        found_regional("fr-ca"),
        vec![RegionalFormat::Tag("fr-CA".to_owned())]
    );
    assert_eq!(found_regional("system"), vec![RegionalFormat::System]);
    with_catalogue("fr", &FRENCH, || {
        let regional = regional_options(&app);
        let canadian = regional
            .iter()
            .find(|o| o.value == RegionalFormat::Tag("fr-CA".to_owned()))
            .expect("fr-CA");
        assert_eq!(canadian.name, "Français canadien");
        assert!(search_matches(&canadian.search, "FRANCAIS CANADIEN"));
    });
}
