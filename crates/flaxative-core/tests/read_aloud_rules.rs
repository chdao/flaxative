//! Who hears what (read aloud plan Task 12, spec §3.3 with Charles's Q1, §3.4): the hearing
//! gates against the `READY` fixture (charlie, owner of "Forked"; ada writes), and the whole
//! path through `App::apply` to `Effect::Speech`.

use flaxative_core::{
    ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, LocalSettings, PersistResult, UserAction,
};
use fluxer_proto::{GatewayEvent, LoginResponse, Message, ReadyPayload, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

use std::sync::Arc;

use flaxative_core::client::{AccountKey, ClientView};
use flaxative_core::read_aloud::machine::SpeechCommand;
use flaxative_core::read_aloud::rules::{Hear, hear};
use flaxative_core::settings::SettingsAction;
use flaxative_core::settings::local::Narration;
use flaxative_core::settings::queue::PrefsChange;

/// The logged-in user of the `READY` fixture ("charlie"), owner of the guild.
const ME: u64 = 1_554_240_000_000_000_001;
/// Another member: username "ada", display name "Ada L.", nickname "ada" in the guild.
const ADA: u64 = 1_554_240_000_000_000_002;
/// Guild text channel "general" of the `READY` fixture.
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// Guild text channel "staff" of the `READY` fixture.
const STAFF: Snowflake = Snowflake(1_554_245_927_860_961_281);
/// DM of the `READY` fixture.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// A channel the client has never heard of.
const UNKNOWN: Snowflake = Snowflake(1_999_999_999_999_999_999);
/// Id for a message newer than anything in the fixtures.
const NEW: u64 = 1_554_260_000_000_000_000;

fn ready() -> ReadyPayload {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

/// A store whose settings are loaded, that is logged in and has received `READY`.
fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned()),
        cached_ready: None,
    }));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))));
    assert_eq!(app.session.user().map(|user| user.id), Some(Snowflake(ME)));
    for channel in [TEXT, STAFF, DM] {
        assert!(app.channels.by_id.contains_key(&channel), "{channel}");
    }
    assert!(app.machine.ui.window_focused);
    assert_eq!(app.ui.selected_channel, None);
    app
}

/// A user object as messages carry it, with the display names of the `READY` fixture.
fn user(id: u64, username: &str) -> Value {
    let global_name = match id {
        ME => Some("Charlie"),
        ADA => Some("Ada L."),
        _ => None,
    };
    json!({
        "id": id.to_string(),
        "username": username,
        "discriminator": "0000",
        "global_name": global_name,
    })
}

/// A message by ada; `extra` overrides or adds fields.
fn message(channel: Snowflake, content: &str, extra: Value) -> Message {
    let mut value = json!({
        "id": NEW.to_string(),
        "channel_id": channel.to_string(),
        "author": user(ADA, "ada"),
        "type": 0,
        "content": content,
        "timestamp": "2026-11-11T14:00:00.000Z",
    });
    if let (Some(fields), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
        fields.extend(extra.clone());
    }
    serde_json::from_value(value).expect("message")
}

fn create(message: Message) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(message)))
}

fn act(app: &mut App, action: UserAction) {
    app.apply(CoreEvent::User(action));
}

fn view(app: &App) -> ClientView<'_> {
    ClientView {
        machine: &app.machine,
        accounts: vec![(AccountKey::FIRST, app)],
        front: Some(AccountKey::FIRST),
    }
}

fn tts(channel: Snowflake) -> Message {
    message(channel, "hello there", json!({"tts": true}))
}

fn mine(channel: Snowflake, tts: bool) -> Message {
    message(
        channel,
        "my words",
        json!({"tts": tts, "author": user(ME, "charlie")}),
    )
}

/// Mutes, as `USER_GUILD_SETTINGS_UPDATE` writes them.
fn guild_settings(app: &mut App, muted: bool, channel_overrides: Value) {
    let frame: Value = serde_json::from_str(include_str!(
        "../../../fixtures/gateway/user_guild_settings_update.json"
    ))
    .expect("settings fixture");
    let mut d = frame["d"].clone();
    d["muted"] = json!(muted);
    d["mute_config"] = Value::Null;
    d["channel_overrides"] = channel_overrides;
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("USER_GUILD_SETTINGS_UPDATE", d).expect("typed dispatch"),
    ));
}

fn tts_switch(app: &mut App, on: bool) {
    act(
        app,
        UserAction::Settings(SettingsAction::WritePrefs(vec![
            PrefsChange::EnableTtsCommand(on),
        ])),
    );
}

const NARRATION_ALL: Hear = Hear::Narration {
    current_channel_only: false,
};

#[test]
fn gate_matrix() {
    let mut app = app();
    act(&mut app, UserAction::SelectChannel(TEXT));
    let h = |app: &App, message: &Message, mode: Narration| {
        hear(&view(app), AccountKey::FIRST, message, mode)
    };

    // `/tts` in the viewed channel and in another one (Q1): both heard.
    assert_eq!(h(&app, &tts(TEXT), Narration::Never), Some(Hear::Tts));
    assert_eq!(h(&app, &tts(STAFF), Narration::Never), Some(Hear::Tts));
    // A DM, not muted.
    assert_eq!(h(&app, &tts(DM), Narration::Never), Some(Hear::Tts));
    // The own `/tts` echo is heard; an own plain message never.
    assert_eq!(
        h(&app, &mine(TEXT, true), Narration::EveryChannel),
        Some(Hear::Tts)
    );
    assert_eq!(h(&app, &mine(TEXT, false), Narration::EveryChannel), None);
    // Unknown channel.
    assert_eq!(h(&app, &tts(UNKNOWN), Narration::Never), None);
    // Narration: Current only in the viewed channel; window focus does not matter.
    let plain = |channel| message(channel, "hi", json!({}));
    assert_eq!(h(&app, &plain(STAFF), Narration::CurrentChannel), None);
    assert_eq!(
        h(&app, &plain(TEXT), Narration::CurrentChannel),
        Some(Hear::Narration {
            current_channel_only: true
        })
    );
    act(&mut app, UserAction::WindowFocus(false));
    assert_eq!(
        h(&app, &plain(TEXT), Narration::CurrentChannel),
        Some(Hear::Narration {
            current_channel_only: true
        })
    );
    assert_eq!(
        h(&app, &plain(STAFF), Narration::EveryChannel),
        Some(NARRATION_ALL)
    );
    assert_eq!(h(&app, &plain(STAFF), Narration::Never), None);

    // Field 49 off: `/tts` goes on to the narration rules.
    tts_switch(&mut app, false);
    assert_eq!(h(&app, &tts(TEXT), Narration::Never), None);
    assert_eq!(
        h(&app, &tts(TEXT), Narration::EveryChannel),
        Some(NARRATION_ALL)
    );
    tts_switch(&mut app, true);

    // A muted channel, then a muted guild: nothing, `/tts` or narration.
    guild_settings(
        &mut app,
        false,
        json!({TEXT.to_string(): {"channel_id": TEXT.to_string(), "muted": true, "message_notifications": 3}}),
    );
    assert_eq!(h(&app, &tts(TEXT), Narration::EveryChannel), None);
    assert_eq!(h(&app, &plain(TEXT), Narration::EveryChannel), None);
    assert_eq!(h(&app, &tts(STAFF), Narration::Never), Some(Hear::Tts));
    guild_settings(&mut app, true, json!({}));
    assert_eq!(h(&app, &tts(STAFF), Narration::EveryChannel), None);
    assert_eq!(
        h(&app, &tts(DM), Narration::Never),
        Some(Hear::Tts),
        "a DM is not in the guild"
    );
    guild_settings(&mut app, false, json!({}));

    // Self-deafened: nothing at all.
    Arc::make_mut(&mut app.machine).voice.local.self_deaf = true;
    assert_eq!(h(&app, &tts(TEXT), Narration::EveryChannel), None);
}

#[test]
fn blocked_author_is_not_heard() {
    let mut app = app();
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch(
            "RELATIONSHIP_ADD",
            json!({"id": ADA.to_string(), "type": 2, "user": user(ADA, "ada")}),
        )
        .expect("typed dispatch"),
    ));
    assert_eq!(
        hear(&view(&app), AccountKey::FIRST, &tts(TEXT), Narration::Never),
        None
    );
}

#[test]
fn each_account_uses_its_own_mutes_and_49() {
    let a = app();
    let mut b = app();
    guild_settings(&mut b, true, json!({}));
    let second = AccountKey::from_stored(2).unwrap();
    let both = ClientView {
        machine: &a.machine,
        accounts: vec![(AccountKey::FIRST, &a), (second, &b)],
        front: Some(AccountKey::FIRST),
    };
    // B's mute does not touch A's message, and the reverse.
    assert_eq!(
        hear(&both, AccountKey::FIRST, &tts(TEXT), Narration::Never),
        Some(Hear::Tts)
    );
    assert_eq!(hear(&both, second, &tts(TEXT), Narration::Never), None);
    // B not in front: its `/tts` heard, its "Current channel" narration never.
    let mut b2 = app();
    act(&mut b2, UserAction::SelectChannel(TEXT));
    let both = ClientView {
        machine: &a.machine,
        accounts: vec![(AccountKey::FIRST, &a), (second, &b2)],
        front: Some(AccountKey::FIRST),
    };
    assert_eq!(
        hear(&both, second, &tts(STAFF), Narration::Never),
        Some(Hear::Tts)
    );
    let plain = message(TEXT, "hi", json!({}));
    assert_eq!(hear(&both, second, &plain, Narration::CurrentChannel), None);
}

#[test]
fn a_heard_tts_message_reaches_the_speaker() {
    let mut app = app();
    let effects = app.apply(create(tts(STAFF)));
    let speech: Vec<&SpeechCommand> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Speech(command) => Some(command),
            _ => None,
        })
        .collect();
    // English and the natural voice on: the model is asked for and waited on.
    assert!(
        matches!(speech[0], SpeechCommand::PrepareNatural { .. }),
        "{speech:?}"
    );
    assert!(
        matches!(speech[1], SpeechCommand::WaitForNatural { .. }),
        "{speech:?}"
    );
    assert!(app.machine.read_aloud.is_busy());
    // A plain message under "Never automatically": nothing more.
    let effects = app.apply(create(message(
        STAFF,
        "x",
        json!({"id": (NEW + 1).to_string()}),
    )));
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Speech(_)))
    );
}

fn speech(effects: &[Effect]) -> Vec<SpeechCommand> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Speech(command) => Some(command.clone()),
            _ => None,
        })
        .collect()
}

fn set_locale(app: &mut App, locale: &str) {
    app.session.user_settings = Some(fluxer_proto::models::settings::UserSettings::from(
        json!({ "locale": locale }),
    ));
}

#[test]
fn sample_uses_rate_cap_and_front_locale() {
    use flaxative_core::read_aloud::machine::{ReadAloudAction, SpeechEngine};
    let mut app = app();
    set_locale(&mut app, "fr");
    act(
        &mut app,
        UserAction::Settings(SettingsAction::WritePrefs(vec![PrefsChange::TtsRate(1.4)])),
    );
    let out = speech(&app.apply(CoreEvent::User(UserAction::ReadAloud(
        ReadAloudAction::PlaySample,
    ))));
    let Some(SpeechCommand::Speak {
        engine,
        rate,
        chunks,
        ..
    }) = out.first()
    else {
        panic!("{out:?}")
    };
    assert_eq!(
        *engine,
        SpeechEngine::System {
            locale: "fr".to_owned()
        }
    );
    assert!((rate - 1.5).abs() < f64::EPSILON, "snapped: {rate}");
    assert!(chunks[0].starts_with("Doc, I'm from the future."));
    assert!(app.machine.read_aloud.sample_playing());
    let out = speech(&app.apply(CoreEvent::User(UserAction::ReadAloud(
        ReadAloudAction::StopSample,
    ))));
    assert!(matches!(out.first(), Some(SpeechCommand::Stop { .. })));
}

#[test]
fn speak_message_uses_front_account_locale() {
    use flaxative_core::read_aloud::machine::{ReadAloudAction, SpeechEngine};
    let mut app = app();
    set_locale(&mut app, "de");
    act(&mut app, UserAction::SelectChannel(TEXT));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: TEXT,
        before: None,
        items: vec![message(
            TEXT,
            "**guten** Tag <@1554240000000000002>",
            json!({}),
        )],
    }));
    let out = speech(&app.apply(CoreEvent::User(UserAction::ReadAloud(
        ReadAloudAction::SpeakMessage {
            channel_id: TEXT,
            message_id: Snowflake(NEW),
        },
    ))));
    let Some(SpeechCommand::Speak { engine, chunks, .. }) = out.first() else {
        panic!("{out:?}")
    };
    assert_eq!(
        *engine,
        SpeechEngine::System {
            locale: "de".to_owned()
        }
    );
    assert_eq!(chunks.join(" "), "guten Tag ada");
    assert!(app.machine.read_aloud.is_busy());
    let out = speech(&app.apply(CoreEvent::User(UserAction::ReadAloud(
        ReadAloudAction::StopSpeaking,
    ))));
    assert!(matches!(out.first(), Some(SpeechCommand::Stop { .. })));
    assert!(!app.machine.read_aloud.is_busy());
}
