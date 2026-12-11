//! The entrance-sound library, its scopes and the per-user entrance preferences (Text chat
//! plan, Task 57; Voice spec §5.2 "Entrance sounds"), driven through `App::apply` with the
//! scrubbed fixtures in `fixtures/`.

use std::time::Duration;

use flaxative_core::AccountLocal;
use flaxative_core::selectors::{EntranceSettingsModel, entrance_settings};
use flaxative_core::voice::{
    AudioCommand, ClipRef, ClipTag, EntranceError, EntranceListenerPrefs, EntranceOp,
    LibraryStatus, MAX_SOUND_GAIN, MediaPurpose, PREVIEW_CLIP_TAG, SoundBytes, VoiceConnection,
    VoiceEvent, VoiceSettingChange, VoiceTarget, entrance_gain,
};
use flaxative_core::{
    ApiRequest, ApiResult, App, CoreConfig, CoreError, CoreEvent, Effect, EffectId, LocalSettings,
    PersistOp, PersistResult, UserAction,
};
use fluxer_proto::models::soundboard::{ENTRANCE_SOUND_MAX_BYTES, ENTRANCE_SOUND_MAX_PER_USER};
use fluxer_proto::{EntranceSound, EntranceSoundScope, GatewayEvent, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const GUILD_CREATE: &str = include_str!("../../../fixtures/gateway/guild_create.json");
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");
const ENTRANCE_PLAY: &str = include_str!("../../../fixtures/gateway/entrance_sound_play.json");
const ENTRANCE_SOUNDS: &str = include_str!("../../../fixtures/rest/entrance_sounds.json");
const ENTRANCE_CREATED: &str = include_str!("../../../fixtures/rest/entrance_sound_created.json");

// Ids of `fixtures/gateway/ready.json`.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
// `fixtures/gateway/guild_create.json`.
const SECOND: Snowflake = Snowflake(1_554_245_914_976_059_393);
// `fixtures/rest/entrance_sounds.json` (older) and `entrance_sound_created.json` (newer).
const TA_DA: Snowflake = Snowflake(1_554_261_000_000_000_201);
const TA_DA_HASH: &str = "5d41402abc4b2a76b9719d911017c592";
const DOOR: Snowflake = Snowflake(1_554_261_000_000_000_202);

const MINE: &str = "amber-kestrel";
const ADAS: &str = "quiet-otter";

const HANGOUT_TARGET: VoiceTarget = VoiceTarget {
    guild_id: Some(FORKED),
    channel_id: HANGOUT,
};

fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

fn dispatch(app: &mut App, t: &str, d: Value) -> Vec<Effect> {
    let event = GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch");
    app.apply(CoreEvent::Gateway(event))
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

fn api(app: &mut App, result: ApiResult) -> Vec<Effect> {
    app.apply(CoreEvent::Api(result))
}

fn failed(app: &mut App, id: EffectId, error: CoreError) -> Vec<Effect> {
    app.apply(CoreEvent::EffectFailed { id, error })
}

fn set(app: &mut App, change: VoiceSettingChange) -> Vec<Effect> {
    user(app, UserAction::SetVoiceSetting(change))
}

fn fresh_settings() -> LocalSettings {
    LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned())
}

/// The instance's well-known document, with custom entrance sounds on or off.
fn well_known(entrance_sounds: bool) -> Value {
    let mut doc: Value = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    if entrance_sounds {
        doc["limits"]["rules"]
            .as_array_mut()
            .expect("rules")
            .push(json!({"id": "entrance", "overrides": {"feature_voice_entrance_sounds": 1}}));
    }
    doc
}

/// A logged-in app whose settings were loaded, not in voice.
fn app_with(entrance_sounds: bool) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: fresh_settings(),
        cached_ready: None,
    }));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "charlie@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        },
    );
    api(
        &mut app,
        ApiResult::Discover(serde_json::from_value(well_known(entrance_sounds)).expect("doc")),
    );
    api(
        &mut app,
        ApiResult::Login(serde_json::from_str(LOGIN_OK).expect("login_ok fixture")),
    );
    dispatch(&mut app, "READY", payload(READY));
    assert_eq!(app.session.user().map(|user| user.id), Some(CHARLIE));
    app
}

fn logged_in_app() -> App {
    app_with(true)
}

fn library_result() -> ApiResult {
    ApiResult::EntranceSounds(serde_json::from_str(ENTRANCE_SOUNDS).expect("fixture"))
}

fn door() -> EntranceSound {
    serde_json::from_str(ENTRANCE_CREATED).expect("fixture")
}

/// A library holding `count` sounds (ta-da and copies of the door with other ids).
fn library_of(count: usize) -> ApiResult {
    let mut library: Value = serde_json::from_str(ENTRANCE_SOUNDS).expect("fixture");
    let base: Value = serde_json::from_str(ENTRANCE_CREATED).expect("fixture");
    let sounds = library["sounds"].as_array_mut().expect("sounds");
    for n in 1..count {
        let mut sound = base.clone();
        sound["id"] = json!((DOOR.0 + n as u64).to_string());
        sounds.push(sound);
    }
    ApiResult::EntranceSounds(serde_json::from_value(library).expect("a library"))
}

/// An app whose library is loaded from `fixtures/rest/entrance_sounds.json`.
fn loaded_app() -> App {
    let mut app = logged_in_app();
    user(&mut app, UserAction::LoadEntranceSounds);
    api(&mut app, library_result());
    assert_eq!(app.voice.entrance_library.status, LibraryStatus::Loaded);
    app
}

fn requests(effects: &[Effect]) -> Vec<(EffectId, &ApiRequest)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { id, req } => Some((*id, req)),
            _ => None,
        })
        .collect()
}

fn only_request(effects: &[Effect]) -> (EffectId, ApiRequest) {
    let asked = requests(effects);
    assert_eq!(asked.len(), 1, "{effects:?}");
    (asked[0].0, asked[0].1.clone())
}

fn fetches(effects: &[Effect]) -> Vec<(String, String)> {
    requests(effects)
        .into_iter()
        .filter_map(|(_, req)| match req {
            ApiRequest::FetchMedia {
                url,
                purpose: MediaPurpose::Clip { key },
            } => Some((url.clone(), key.clone())),
            _ => None,
        })
        .collect()
}

fn clips(effects: &[Effect]) -> Vec<(ClipRef, f32, ClipTag)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Audio(AudioCommand::PlayClip { clip, gain, tag }) => {
                Some((clip.clone(), *gain, *tag))
            }
            _ => None,
        })
        .collect()
}

fn media(key: &str) -> ApiResult {
    ApiResult::Media {
        purpose: MediaPurpose::Clip {
            key: key.to_owned(),
        },
    }
}

fn saved_settings(effects: &[Effect]) -> Option<&AccountLocal> {
    effects.iter().rev().find_map(|effect| match effect {
        Effect::Persist(PersistOp::SaveAccountLocal(settings)) => Some(settings.as_ref()),
        _ => None,
    })
}

fn approx(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-6
}

fn entrance_key() -> String {
    format!("entrance:{TA_DA_HASH}")
}

fn state_json(channel: Option<Snowflake>, user: Snowflake, connection: &str) -> Value {
    json!({
        "guild_id": FORKED.0.to_string(),
        "channel_id": channel.map(|channel| channel.0.to_string()),
        "user_id": user.0.to_string(),
        "connection_id": connection,
        "mute": false,
        "deaf": false,
        "self_mute": false,
        "self_deaf": false,
        "self_video": false,
        "self_stream": false,
    })
}

/// Joins "Hangout" and goes all the way to `Connected`.
fn connect(app: &mut App) -> Vec<Effect> {
    user(
        app,
        UserAction::JoinVoice {
            guild_id: HANGOUT_TARGET.guild_id,
            channel_id: HANGOUT_TARGET.channel_id,
        },
    );
    dispatch(
        app,
        "VOICE_STATE_UPDATE",
        state_json(Some(HANGOUT), CHARLIE, MINE),
    );
    dispatch(app, "VOICE_SERVER_UPDATE", payload(VOICE_SERVER_UPDATE));
    let effects = app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    assert!(
        matches!(&app.voice.connection, VoiceConnection::Connected { target, .. } if *target == HANGOUT_TARGET)
    );
    effects
}

/// Connected to "Hangout" with Ada already in it; the join's library fetch is answered.
fn connected_with_ada(app: &mut App) {
    connect(app);
    api(app, library_result());
    dispatch(
        app,
        "VOICE_STATE_UPDATE",
        state_json(Some(HANGOUT), ADA, ADAS),
    );
}

fn entrance_of(user: Snowflake) -> Value {
    let mut d = payload(ENTRANCE_PLAY);
    d["user_id"] = json!(user.0.to_string());
    d
}

fn mp3() -> Vec<u8> {
    let mut bytes = b"ID3\x04\x00\x00\x00\x00\x00\x00".to_vec();
    bytes.extend_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
    bytes
}

fn upload(name: &str, bytes: Vec<u8>, select_for: EntranceSoundScope) -> UserAction {
    UserAction::UploadEntranceSound {
        name: name.to_owned(),
        bytes: SoundBytes::from(bytes),
        select_for,
    }
}

fn validation(code: &str) -> CoreError {
    CoreError::Http {
        status: 400,
        code: Some(code.to_owned()),
        message: "Input Validation Error".to_owned(),
    }
}

#[test]
fn library_loads_once_and_sorts_newest_first() {
    let mut app = logged_in_app();
    assert_eq!(app.voice.entrance_library.status, LibraryStatus::NotLoaded);
    let (_, req) = only_request(&user(&mut app, UserAction::LoadEntranceSounds));
    assert!(matches!(req, ApiRequest::FetchEntranceSounds), "{req:?}");
    assert_eq!(app.voice.entrance_library.status, LibraryStatus::Loading);
    // On its way: not asked for twice.
    assert!(requests(&user(&mut app, UserAction::LoadEntranceSounds)).is_empty());

    let mut library: Value = serde_json::from_str(ENTRANCE_SOUNDS).expect("fixture");
    library["sounds"]
        .as_array_mut()
        .expect("sounds")
        .push(serde_json::from_str(ENTRANCE_CREATED).expect("fixture"));
    api(
        &mut app,
        ApiResult::EntranceSounds(serde_json::from_value(library).expect("a library")),
    );
    let library = &app.voice.entrance_library;
    assert_eq!(library.status, LibraryStatus::Loaded);
    let ids: Vec<Snowflake> = library.sounds.iter().map(|sound| sound.id).collect();
    assert_eq!(ids, vec![DOOR, TA_DA], "newest first");
    assert_eq!(library.selections.get("global"), Some(&TA_DA));
    assert_eq!(
        library.selections.get(&format!("guild:{}", FORKED.0)),
        Some(&TA_DA)
    );
    // Loaded: once per session.
    assert!(requests(&user(&mut app, UserAction::LoadEntranceSounds)).is_empty());
}

#[test]
fn failed_load_can_be_retried() {
    let mut app = logged_in_app();
    let (id, _) = only_request(&user(&mut app, UserAction::LoadEntranceSounds));
    failed(&mut app, id, CoreError::Network("offline".to_owned()));
    assert_eq!(app.voice.entrance_library.status, LibraryStatus::Failed);
    let (_, req) = only_request(&user(&mut app, UserAction::LoadEntranceSounds));
    assert!(matches!(req, ApiRequest::FetchEntranceSounds));
    api(&mut app, library_result());
    assert_eq!(app.voice.entrance_library.status, LibraryStatus::Loaded);
}

#[test]
fn join_fetch_fills_the_library() {
    let mut app = logged_in_app();
    let effects = connect(&mut app);
    // Besides the guild's soundboard sounds, whose files are fetched ahead.
    let asked: Vec<_> = requests(&effects)
        .into_iter()
        .filter(|(_, req)| !matches!(req, ApiRequest::FetchGuildSounds { .. }))
        .collect();
    assert!(matches!(
        asked.as_slice(),
        [(_, ApiRequest::FetchEntranceSounds)]
    ));
    assert_eq!(app.voice.entrance_library.status, LibraryStatus::Loading);
    // The settings page opening meanwhile does not ask again.
    assert!(requests(&user(&mut app, UserAction::LoadEntranceSounds)).is_empty());
    let effects = api(&mut app, library_result());
    assert!(
        requests(&effects)
            .iter()
            .any(|(_, req)| matches!(req, ApiRequest::PostEntranceSound { .. }))
    );
    let library = &app.voice.entrance_library;
    assert_eq!(library.status, LibraryStatus::Loaded);
    assert_eq!(library.sounds.len(), 1);
    assert_eq!(library.sounds[0].id, TA_DA);
}

#[test]
fn selected_sound_follows_scope_fallbacks() {
    let mut app = logged_in_app();
    user(&mut app, UserAction::LoadEntranceSounds);
    let mut library: Value = serde_json::from_str(ENTRANCE_SOUNDS).expect("fixture");
    library["sounds"]
        .as_array_mut()
        .expect("sounds")
        .push(serde_json::from_str(ENTRANCE_CREATED).expect("fixture"));
    library["selections"] = json!([
        {"scope_id": "global", "sound_id": TA_DA.0.to_string()},
        {"scope_id": "guilds", "sound_id": DOOR.0.to_string()},
        {"scope_id": format!("guild:{}", SECOND.0), "sound_id": "77"},
    ]);
    api(
        &mut app,
        ApiResult::EntranceSounds(serde_json::from_value(library).expect("a library")),
    );
    let library = &app.voice.entrance_library;
    let resolved = |scope: EntranceSoundScope| {
        library
            .resolve(&scope)
            .map(|(sound, from)| (sound.id, from))
    };
    assert_eq!(
        resolved(EntranceSoundScope::Guild(FORKED)),
        Some((DOOR, EntranceSoundScope::Guilds))
    );
    // A selection of a sound that is gone falls through.
    assert_eq!(
        resolved(EntranceSoundScope::Guild(SECOND)),
        Some((DOOR, EntranceSoundScope::Guilds))
    );
    assert_eq!(
        resolved(EntranceSoundScope::Dms),
        Some((TA_DA, EntranceSoundScope::Global))
    );
    assert_eq!(
        resolved(EntranceSoundScope::Global),
        Some((TA_DA, EntranceSoundScope::Global))
    );
    assert_eq!(library.selection(&EntranceSoundScope::Guild(SECOND)), None);
    assert_eq!(library.selection(&EntranceSoundScope::Guilds), Some(DOOR));
}

#[test]
fn set_selection_puts_then_applies() {
    let mut app = loaded_app();
    let effects = user(
        &mut app,
        UserAction::SetEntranceSound {
            scope: EntranceSoundScope::Dms,
            sound_id: Some(TA_DA),
        },
    );
    let (_, req) = only_request(&effects);
    assert_eq!(
        format!("{req:?}"),
        format!(
            "{:?}",
            ApiRequest::PutEntranceSoundSelection {
                scope_id: "dms".to_owned(),
                sound_id: Some(TA_DA),
            }
        )
    );
    let library = &app.voice.entrance_library;
    assert_eq!(
        library.pending,
        Some(EntranceOp::Selecting("dms".to_owned()))
    );
    assert_eq!(library.selections.get("dms"), None, "not before the answer");

    api(
        &mut app,
        ApiResult::EntranceSelectionSet {
            scope_id: "dms".to_owned(),
            sound_id: Some(TA_DA),
        },
    );
    let library = &app.voice.entrance_library;
    assert_eq!(library.selections.get("dms"), Some(&TA_DA));
    assert_eq!(library.pending, None);
    assert_eq!(library.error, None);
}

#[test]
fn clear_selection_sends_null() {
    let mut app = loaded_app();
    let effects = user(
        &mut app,
        UserAction::SetEntranceSound {
            scope: EntranceSoundScope::Global,
            sound_id: None,
        },
    );
    let (_, req) = only_request(&effects);
    assert_eq!(
        format!("{req:?}"),
        format!(
            "{:?}",
            ApiRequest::PutEntranceSoundSelection {
                scope_id: "global".to_owned(),
                sound_id: None,
            }
        )
    );
    api(
        &mut app,
        ApiResult::EntranceSelectionSet {
            scope_id: "global".to_owned(),
            sound_id: None,
        },
    );
    assert_eq!(app.voice.entrance_library.selections.get("global"), None);
    assert_eq!(app.voice.entrance_library.pending, None);
}

#[test]
fn upload_checks_feature_limit_quota_size_format_and_name() {
    let global = EntranceSoundScope::Global;
    // Not enabled on the instance.
    let mut app = app_with(false);
    user(&mut app, UserAction::LoadEntranceSounds);
    api(&mut app, library_result());
    let effects = user(&mut app, upload("door", mp3(), global));
    assert!(requests(&effects).is_empty(), "{effects:?}");
    assert_eq!(
        app.voice.entrance_library.error,
        Some(EntranceError::NotEnabled)
    );

    // A full library.
    let mut app = logged_in_app();
    user(&mut app, UserAction::LoadEntranceSounds);
    api(&mut app, library_of(ENTRANCE_SOUND_MAX_PER_USER));
    assert!(requests(&user(&mut app, upload("door", mp3(), global))).is_empty());
    assert_eq!(
        app.voice.entrance_library.error,
        Some(EntranceError::LibraryFull)
    );

    let mut app = loaded_app();
    // Over 1 MiB.
    let mut big = mp3();
    big.resize(ENTRANCE_SOUND_MAX_BYTES + 1, 0);
    assert!(requests(&user(&mut app, upload("door", big, global))).is_empty());
    assert_eq!(
        app.voice.entrance_library.error,
        Some(EntranceError::TooLarge)
    );
    // Not audio.
    let effects = user(&mut app, upload("door", b"%PDF-1.7".to_vec(), global));
    assert!(requests(&effects).is_empty());
    assert_eq!(
        app.voice.entrance_library.error,
        Some(EntranceError::InvalidFormat)
    );
    // A name over 32 characters.
    let long = "é".repeat(33);
    assert!(requests(&user(&mut app, upload(&long, mp3(), global))).is_empty());
    assert_eq!(app.voice.entrance_library.error, Some(EntranceError::Name));

    // Exactly at the limits it goes out, and the error is cleared.
    let mut fits = mp3();
    fits.resize(ENTRANCE_SOUND_MAX_BYTES, 0);
    let name = "é".repeat(32);
    let (_, req) = only_request(&user(&mut app, upload(&format!(" {name} "), fits, global)));
    match req {
        ApiRequest::UploadEntranceSound { name: sent, bytes } => {
            assert_eq!(sent, name);
            assert_eq!(bytes.len(), ENTRANCE_SOUND_MAX_BYTES);
        }
        other => panic!("{other:?}"),
    }
    let library = &app.voice.entrance_library;
    assert_eq!(library.pending, Some(EntranceOp::Uploading));
    assert_eq!(library.error, None);
    // One operation at a time.
    assert!(requests(&user(&mut app, upload("again", mp3(), global))).is_empty());
}

#[test]
fn upload_then_selects_for_the_scope() {
    let mut app = loaded_app();
    let scope = EntranceSoundScope::Guild(SECOND);
    only_request(&user(&mut app, upload("Door", mp3(), scope)));
    let effects = api(&mut app, ApiResult::EntranceSoundUploaded(door()));
    let (_, req) = only_request(&effects);
    assert_eq!(
        format!("{req:?}"),
        format!(
            "{:?}",
            ApiRequest::PutEntranceSoundSelection {
                scope_id: format!("guild:{}", SECOND.0),
                sound_id: Some(DOOR),
            }
        )
    );
    let library = &app.voice.entrance_library;
    assert_eq!(library.sounds[0].id, DOOR, "the new sound is first");
    assert_eq!(
        library.pending,
        Some(EntranceOp::Selecting(format!("guild:{}", SECOND.0)))
    );
    api(
        &mut app,
        ApiResult::EntranceSelectionSet {
            scope_id: format!("guild:{}", SECOND.0),
            sound_id: Some(DOOR),
        },
    );
    assert_eq!(app.voice.entrance_library.selection(&scope), Some(DOOR));
    assert_eq!(app.voice.entrance_library.pending, None);
}

#[test]
fn empty_name_becomes_entrance_sound() {
    let mut app = loaded_app();
    let (_, req) = only_request(&user(
        &mut app,
        upload("   ", mp3(), EntranceSoundScope::Global),
    ));
    assert!(
        matches!(&req, ApiRequest::UploadEntranceSound { name, .. } if name == "Entrance sound"),
        "{req:?}"
    );
}

#[test]
fn rename_replaces_the_row() {
    let mut app = loaded_app();
    let (_, req) = only_request(&user(
        &mut app,
        UserAction::RenameEntranceSound {
            sound_id: TA_DA,
            name: "  fanfare ".to_owned(),
        },
    ));
    assert_eq!(
        format!("{req:?}"),
        format!(
            "{:?}",
            ApiRequest::RenameEntranceSound {
                sound_id: TA_DA,
                name: "fanfare".to_owned(),
            }
        )
    );
    assert_eq!(
        app.voice.entrance_library.pending,
        Some(EntranceOp::Renaming(TA_DA))
    );
    let mut renamed: EntranceSound = serde_json::from_value(
        serde_json::from_str::<Value>(ENTRANCE_SOUNDS).expect("fixture")["sounds"][0].clone(),
    )
    .expect("a sound");
    renamed.name = "fanfare".to_owned();
    api(&mut app, ApiResult::EntranceSoundRenamed(renamed));
    let library = &app.voice.entrance_library;
    assert_eq!(library.sounds.len(), 1);
    assert_eq!(library.sounds[0].name, "fanfare");
    assert_eq!(library.pending, None);

    // An empty name is not sent.
    let effects = user(
        &mut app,
        UserAction::RenameEntranceSound {
            sound_id: TA_DA,
            name: "  ".to_owned(),
        },
    );
    assert!(requests(&effects).is_empty());
    assert_eq!(app.voice.entrance_library.error, Some(EntranceError::Name));
}

#[test]
fn delete_drops_sound_and_its_selections() {
    let mut app = loaded_app();
    let (_, req) = only_request(&user(&mut app, UserAction::DeleteEntranceSound(TA_DA)));
    assert!(
        matches!(req, ApiRequest::DeleteEntranceSound { sound_id: TA_DA }),
        "{req:?}"
    );
    assert_eq!(
        app.voice.entrance_library.pending,
        Some(EntranceOp::Deleting(TA_DA))
    );
    api(&mut app, ApiResult::EntranceSoundDeleted(TA_DA));
    let library = &app.voice.entrance_library;
    assert!(library.sounds.is_empty());
    assert!(library.selections.is_empty(), "{:?}", library.selections);
    assert_eq!(library.pending, None);
}

#[test]
fn server_validation_codes_map_to_errors() {
    let cases = [
        ("ENTRANCE_SOUND_QUOTA_REACHED", EntranceError::LibraryFull),
        ("ENTRANCE_SOUND_SIZE_EXCEEDS_LIMIT", EntranceError::TooLarge),
        (
            "ENTRANCE_SOUND_DURATION_EXCEEDS_LIMIT",
            EntranceError::TooLong,
        ),
        (
            "ENTRANCE_SOUND_INVALID_FORMAT",
            EntranceError::InvalidFormat,
        ),
    ];
    for (code, expected) in cases {
        let mut app = loaded_app();
        let (id, _) = only_request(&user(
            &mut app,
            upload("door", mp3(), EntranceSoundScope::Global),
        ));
        failed(&mut app, id, validation(code));
        let library = &app.voice.entrance_library;
        assert_eq!(library.error, Some(expected), "{code}");
        assert_eq!(library.pending, None, "{code}");
    }

    // Anything else is the server's message.
    let mut app = loaded_app();
    let (id, _) = only_request(&user(
        &mut app,
        UserAction::SetEntranceSound {
            scope: EntranceSoundScope::Global,
            sound_id: None,
        },
    ));
    let error = CoreError::Http {
        status: 500,
        code: None,
        message: "Internal Server Error".to_owned(),
    };
    let message = error.to_string();
    failed(&mut app, id, error);
    let library = &app.voice.entrance_library;
    assert_eq!(library.error, Some(EntranceError::Server(message)));
    assert_eq!(library.pending, None);
    assert_eq!(library.selections.get("global"), Some(&TA_DA), "unchanged");
}

#[test]
fn preview_plays_at_output_volume_under_entrance_key() {
    let mut app = loaded_app();
    set(&mut app, VoiceSettingChange::OutputVolume(50));
    set(&mut app, VoiceSettingChange::SoundboardVolume(10));
    // Out of a call: it still plays.
    let effects = user(&mut app, UserAction::PreviewEntranceSound(TA_DA));
    let fetched = fetches(&effects);
    assert_eq!(fetched.len(), 1, "{effects:?}");
    assert_eq!(fetched[0].1, entrance_key());
    assert!(fetched[0].0.ends_with(&format!("{TA_DA_HASH}.mp3")));
    let effects = api(&mut app, media(&entrance_key()));
    let played = clips(&effects);
    assert_eq!(played.len(), 1, "{effects:?}");
    assert_eq!(played[0].0.key, entrance_key());
    assert_eq!(played[0].2, PREVIEW_CLIP_TAG);
    assert!(approx(played[0].1, 0.5), "{}", played[0].1);
    assert!(app.voice.soundboard.previewing);

    // A sound that is not in the library is not previewed.
    assert!(requests(&user(&mut app, UserAction::PreviewEntranceSound(DOOR))).is_empty());
}

#[test]
fn muted_user_entrance_is_not_fetched() {
    let mut app = logged_in_app();
    connected_with_ada(&mut app);
    let effects = user(
        &mut app,
        UserAction::SetEntranceListenerMute {
            user_id: ADA,
            muted: true,
        },
    );
    let saved = saved_settings(&effects).expect("the mute is saved");
    assert!(saved.entrance.is_muted(ADA));
    assert!(app.voice.entrance_listeners.is_muted(ADA));

    let effects = dispatch(&mut app, "ENTRANCE_SOUND_PLAY", entrance_of(ADA));
    assert!(fetches(&effects).is_empty(), "{effects:?}");

    // Unmuted, it plays again.
    user(
        &mut app,
        UserAction::SetEntranceListenerMute {
            user_id: ADA,
            muted: false,
        },
    );
    let effects = dispatch(&mut app, "ENTRANCE_SOUND_PLAY", entrance_of(ADA));
    assert_eq!(fetches(&effects).len(), 1, "{effects:?}");
}

#[test]
fn entrance_plays_at_listener_volume() {
    let mut app = logged_in_app();
    connected_with_ada(&mut app);
    set(&mut app, VoiceSettingChange::OutputVolume(50));
    let effects = user(
        &mut app,
        UserAction::SetEntranceListenerVolume {
            user_id: ADA,
            percent: 150,
        },
    );
    let saved = saved_settings(&effects).expect("the volume is saved");
    assert_eq!(saved.entrance.volume(ADA), 150);

    let effects = dispatch(&mut app, "ENTRANCE_SOUND_PLAY", entrance_of(ADA));
    assert_eq!(fetches(&effects).len(), 1, "{effects:?}");
    let effects = api(&mut app, media(&entrance_key()));
    let played = clips(&effects);
    assert_eq!(played.len(), 1, "{effects:?}");
    assert!(approx(played[0].1, 0.75), "{}", played[0].1);

    // The settings file's prefs come back at startup.
    let mut settings = fresh_settings();
    settings.entrance = Box::new(app.voice.entrance_listeners.clone());
    let mut again = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    again.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
    assert_eq!(again.voice.entrance_listeners.volume(ADA), 150);
}

#[test]
fn listener_volume_clamped_to_200() {
    let mut app = logged_in_app();
    user(
        &mut app,
        UserAction::SetEntranceListenerVolume {
            user_id: ADA,
            percent: 250,
        },
    );
    assert_eq!(app.voice.entrance_listeners.volume(ADA), 200);
    assert_eq!(app.voice.entrance_listeners.volume(CHARLIE), 100);
    let mut prefs = EntranceListenerPrefs::default();
    prefs.volumes.insert(ADA, 255);
    assert_eq!(prefs.volume(ADA), 200);
    assert!(approx(entrance_gain(200, 200), MAX_SOUND_GAIN));
    assert!(approx(entrance_gain(100, 100), 1.0));
    assert!(approx(entrance_gain(50, 80), 0.4));
    assert!(approx(entrance_gain(0, 100), 0.0));
}

fn model(
    app: &App,
    scope: EntranceSoundScope,
    current: Option<Snowflake>,
) -> EntranceSettingsModel {
    entrance_settings(app, &scope, current)
}

#[test]
fn settings_model_resolved_and_inherited() {
    let app = loaded_app();
    // The guild has its own selection: set here.
    let here = model(&app, EntranceSoundScope::Guild(FORKED), Some(FORKED));
    assert!(here.enabled);
    assert_eq!(here.status, LibraryStatus::Loaded);
    assert_eq!(here.count, 1);
    assert_eq!(here.max, ENTRANCE_SOUND_MAX_PER_USER);
    assert!(!here.library_full);
    assert_eq!(here.selected, Some(TA_DA));
    let resolved = here.resolved.expect("a sound");
    assert_eq!(resolved.sound_id, TA_DA);
    assert_eq!(resolved.name, "ta-da");
    assert_eq!(resolved.duration, Duration::from_millis(2400));
    assert_eq!(resolved.scope, EntranceSoundScope::Guild(FORKED));
    assert_eq!(here.inherited_from, None);
    assert!(here.library[0].active_here);
    assert_eq!(here.library[0].duration, Duration::from_millis(2400));

    // Another guild inherits it from the global selection.
    let there = model(&app, EntranceSoundScope::Guild(SECOND), Some(FORKED));
    assert_eq!(there.selected, None);
    assert_eq!(
        there.resolved.as_ref().map(|resolved| resolved.scope),
        Some(EntranceSoundScope::Global)
    );
    assert_eq!(there.inherited_from, Some(EntranceSoundScope::Global));
    assert!(!there.library[0].active_here);

    // Nothing anywhere: neither.
    let mut app = logged_in_app();
    user(&mut app, UserAction::LoadEntranceSounds);
    let mut library: Value = serde_json::from_str(ENTRANCE_SOUNDS).expect("fixture");
    library["selections"] = json!([]);
    api(
        &mut app,
        ApiResult::EntranceSounds(serde_json::from_value(library).expect("a library")),
    );
    let empty = model(&app, EntranceSoundScope::Dms, None);
    assert_eq!(empty.resolved, None);
    assert_eq!(empty.inherited_from, None);
}

#[test]
fn settings_model_tiles_and_community_overrides_in_guild_order() {
    let mut app = loaded_app();
    dispatch(&mut app, "GUILD_CREATE", payload(GUILD_CREATE));
    let order = flaxative_core::selectors::guild_order(&app);
    assert!(
        order.contains(&FORKED) && order.contains(&SECOND),
        "{order:?}"
    );

    let current = model(&app, EntranceSoundScope::Global, Some(FORKED));
    let scopes: Vec<EntranceSoundScope> = current.tiles.iter().map(|tile| tile.scope).collect();
    assert_eq!(
        scopes,
        vec![
            EntranceSoundScope::Global,
            EntranceSoundScope::Guilds,
            EntranceSoundScope::Dms,
            EntranceSoundScope::Guild(FORKED),
        ]
    );
    let forked = &app.guilds.by_id[&FORKED].guild;
    assert_eq!(
        current.tiles[3].guild_name.as_deref(),
        Some(forked.name.as_str())
    );
    assert_eq!(current.tiles[3].guild_icon, forked.icon);
    assert_eq!(current.tiles[0].guild_name, None);
    let overrides: Vec<EntranceSoundScope> = current
        .community_overrides
        .iter()
        .map(|tile| tile.scope)
        .collect();
    assert_eq!(overrides, vec![EntranceSoundScope::Guild(SECOND)]);

    // Without a current guild: three tiles, every guild an override, in guild-list order.
    let none = model(&app, EntranceSoundScope::Global, None);
    assert_eq!(none.tiles.len(), 3);
    let overrides: Vec<EntranceSoundScope> = none
        .community_overrides
        .iter()
        .map(|tile| tile.scope)
        .collect();
    let expected: Vec<EntranceSoundScope> =
        order.into_iter().map(EntranceSoundScope::Guild).collect();
    assert_eq!(overrides, expected);
}

#[test]
fn settings_model_disabled_without_feature_limit() {
    let mut app = app_with(false);
    user(&mut app, UserAction::LoadEntranceSounds);
    api(&mut app, library_result());
    let model = model(&app, EntranceSoundScope::Global, None);
    assert!(!model.enabled);
    // The library still shows what the account has.
    assert_eq!(model.count, 1);

    let mut full = logged_in_app();
    user(&mut full, UserAction::LoadEntranceSounds);
    api(&mut full, library_of(ENTRANCE_SOUND_MAX_PER_USER));
    let full = entrance_settings(&full, &EntranceSoundScope::Global, None);
    assert!(full.enabled);
    assert!(full.library_full);
    assert_eq!(full.count, ENTRANCE_SOUND_MAX_PER_USER);
}
