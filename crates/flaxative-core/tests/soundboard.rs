//! The soundboard and entrance sounds (Voice plan, Task 10; spec §5.2 "Soundboard" and
//! "Entrance sounds"), driven through `App::apply` with the scrubbed fixtures in `fixtures/`.

use std::time::Duration;

use flaxative_core::AccountLocal;
use flaxative_core::notif_settings::Clock;
use flaxative_core::selectors::{
    PickerSectionKind, SoundboardBlock, active_effects, can_manage_sound, can_upload_sound,
    can_use_soundboard, is_speaking, soundboard_picker,
};
use flaxative_core::voice::{
    AudioCommand, AudioEvent, Chime, ClipRef, ClipTag, DisconnectReason, ENTRANCE_CHIME_DEADLINE,
    EditState, JOIN_CHIME_WINDOW, MAX_FAVOURITE_SOUNDS, MAX_GUILD_SOUNDS, MAX_SOUND_BYTES,
    MAX_SOUND_GAIN, MediaPurpose, PREVIEW_CLIP_TAG, SEND_COOLDOWN_FALLBACK, SOUND_RATE_LIMIT,
    SOUND_RATE_WINDOW, SoundBytes, SoundEmoji, SoundsStatus, TrackSource, UploadError, UploadState,
    VoiceConnection, VoiceEvent, VoiceSettingChange, VoiceTarget, favourite_key, soundboard_gain,
};
use flaxative_core::{
    ApiRequest, ApiResult, App, CoreConfig, CoreError, CoreEvent, Effect, EffectId, LocalSettings,
    PersistOp, PersistResult, TimerId, UserAction,
};
use fluxer_proto::permissions::Permissions;
use fluxer_proto::{
    GatewayEvent, Snowflake, SoundboardSound, Timestamp, UpdateSoundboardSoundRequest,
};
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
const EFFECT_SEND: &str = include_str!("../../../fixtures/gateway/voice_channel_effect_send.json");
const EFFECT_SEND_CUSTOM: &str =
    include_str!("../../../fixtures/gateway/voice_channel_effect_send_custom_emoji.json");
const ENTRANCE_PLAY: &str = include_str!("../../../fixtures/gateway/entrance_sound_play.json");
const SOUND_CREATE: &str =
    include_str!("../../../fixtures/gateway/guild_soundboard_sound_create.json");
const SOUND_UPDATE: &str =
    include_str!("../../../fixtures/gateway/guild_soundboard_sound_update.json");
const SOUND_DELETE: &str =
    include_str!("../../../fixtures/gateway/guild_soundboard_sound_delete.json");
const SOUNDS: &str = include_str!("../../../fixtures/rest/soundboard_sounds.json");
const DEFAULT_SOUNDS: &str = include_str!("../../../fixtures/rest/soundboard_default_sounds.json");
const ENTRANCE_SOUNDS: &str = include_str!("../../../fixtures/rest/entrance_sounds.json");

// Ids of `fixtures/gateway/ready.json`.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
// `fixtures/gateway/guild_create.json`, a guild Ada owns.
const SECOND: Snowflake = Snowflake(1_554_245_914_976_059_393);
// The sounds of `fixtures/rest/soundboard_sounds.json`.
const AIRHORN: Snowflake = Snowflake(1_554_260_000_000_000_101);
const TROMBONE: Snowflake = Snowflake(1_554_260_000_000_000_102);
const AIRHORN_URL: &str = "https://media.fluxer.test/soundboard-sounds/1554245914976059392/9f2c4e6a8b0d1f3a5c7e9b1d3f5a7c9e.mp3";
// `fixtures/rest/entrance_sounds.json` and `fixtures/gateway/entrance_sound_play.json`.
const TA_DA: Snowflake = Snowflake(1_554_261_000_000_000_201);
const TA_DA_HASH: &str = "5d41402abc4b2a76b9719d911017c592";

// Not in any fixture.
const BOB: Snowflake = Snowflake(1_554_249_000_000_000_002);
const ELSEWHERE: Snowflake = Snowflake(1_554_249_000_000_000_009);
const STAGE: Snowflake = Snowflake(1_554_249_000_000_000_001);

/// The connection id of the `VOICE_SERVER_UPDATE` fixture.
const MINE: &str = "amber-kestrel";
const ADAS: &str = "quiet-otter";
const BOBS: &str = "plain-marten";

const HANGOUT_TARGET: VoiceTarget = VoiceTarget {
    guild_id: Some(FORKED),
    channel_id: HANGOUT,
};

/// `d` of a fixture frame.
fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

fn dispatch(app: &mut App, t: &str, d: Value) -> Vec<Effect> {
    let event = GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch");
    assert!(
        !matches!(event, GatewayEvent::Unknown { .. }),
        "{t} is not a typed dispatch"
    );
    app.apply(CoreEvent::Gateway(event))
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

fn set(app: &mut App, change: VoiceSettingChange) -> Vec<Effect> {
    user(app, UserAction::SetVoiceSetting(change))
}

fn room(app: &mut App, event: VoiceEvent) -> Vec<Effect> {
    app.apply(CoreEvent::Voice(event))
}

fn api(app: &mut App, result: ApiResult) -> Vec<Effect> {
    app.apply(CoreEvent::Api(result))
}

fn failed(app: &mut App, id: EffectId, error: CoreError) -> Vec<Effect> {
    app.apply(CoreEvent::EffectFailed { id, error })
}

fn timer(app: &mut App, id: TimerId) -> Vec<Effect> {
    app.apply(CoreEvent::Timer(id))
}

fn finished(app: &mut App, tag: ClipTag) -> Vec<Effect> {
    app.apply(CoreEvent::Audio(AudioEvent::ClipFinished { tag }))
}

fn new_app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

fn fresh_settings() -> LocalSettings {
    LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned())
}

fn load(app: &mut App, settings: LocalSettings) -> Vec<Effect> {
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }))
}

/// Logs in with `ready` as the `d` of `READY`.
fn log_in_with(app: &mut App, ready: Value) {
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charlie@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    dispatch(app, "READY", ready);
    assert_eq!(app.session.user().map(|user| user.id), Some(CHARLIE));
}

fn log_in(app: &mut App) {
    log_in_with(app, payload(READY));
}

/// The `READY` fixture with "Forked" owned by Ada instead of Charlie, Charlie without a
/// role and `@everyone` holding exactly `everyone`.
fn ready_as_plain_member(everyone: Permissions) -> Value {
    let mut ready = payload(READY);
    let forked = ready["guilds"]
        .as_array_mut()
        .expect("guilds")
        .iter_mut()
        .find(|guild| guild["id"] == json!(FORKED.0.to_string()))
        .expect("Forked");
    forked["properties"]["owner_id"] = json!(ADA.0.to_string());
    for role in forked["roles"].as_array_mut().expect("roles") {
        if role["id"] == json!(FORKED.0.to_string()) {
            role["permissions"] = json!(everyone.bits().to_string());
        }
    }
    for member in forked["members"].as_array_mut().expect("members") {
        if member["user"]["id"] == json!(CHARLIE.0.to_string()) {
            member["roles"] = json!([]);
        }
    }
    ready
}

fn voice_permissions() -> Permissions {
    Permissions::VIEW_CHANNEL
        | Permissions::CONNECT
        | Permissions::SPEAK
        | Permissions::USE_SOUNDBOARD
}

/// `d` of a `VOICE_STATE_UPDATE` for a connection in "Forked".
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

fn state_update(app: &mut App, d: Value) -> Vec<Effect> {
    dispatch(app, "VOICE_STATE_UPDATE", d)
}

/// Joins "Hangout" and goes all the way to `Connected` as connection [`MINE`]; the effects
/// of the room reporting that it is joined.
fn connect(app: &mut App) -> Vec<Effect> {
    user(
        app,
        UserAction::JoinVoice {
            guild_id: HANGOUT_TARGET.guild_id,
            channel_id: HANGOUT_TARGET.channel_id,
        },
    );
    state_update(app, state_json(Some(HANGOUT), CHARLIE, MINE));
    dispatch(app, "VOICE_SERVER_UPDATE", payload(VOICE_SERVER_UPDATE));
    let mut effects = room(app, VoiceEvent::Connected);
    assert!(
        matches!(&app.voice.connection, VoiceConnection::Connected { target, .. } if *target == HANGOUT_TARGET),
        "{:?}",
        app.voice.connection
    );
    // Joining asks for the guild's sounds, to fetch their files ahead: answered here as
    // the server would, and left out of what is returned.
    let asked_list = effects.iter().any(|effect| {
        matches!(effect, Effect::Api { req: ApiRequest::FetchGuildSounds { guild_id }, .. } if *guild_id == FORKED)
    });
    effects.retain(|effect| {
        !matches!(
            effect,
            Effect::Api {
                req: ApiRequest::FetchGuildSounds { .. },
                ..
            }
        )
    });
    if asked_list {
        load_forked_sounds(app);
    }
    effects
}

/// [`connect`] without answering the list the join asks for: the effects of the room
/// reporting that it is joined, that request included.
fn connect_unanswered(app: &mut App) -> Vec<Effect> {
    user(
        app,
        UserAction::JoinVoice {
            guild_id: HANGOUT_TARGET.guild_id,
            channel_id: HANGOUT_TARGET.channel_id,
        },
    );
    state_update(app, state_json(Some(HANGOUT), CHARLIE, MINE));
    dispatch(app, "VOICE_SERVER_UPDATE", payload(VOICE_SERVER_UPDATE));
    room(app, VoiceEvent::Connected)
}

/// A logged-in app whose settings were loaded (so that changes are saved), not in voice.
fn logged_in_app() -> App {
    let mut app = new_app();
    load(&mut app, fresh_settings());
    log_in(&mut app);
    app
}

/// [`logged_in_app`], connected to "Hangout", with nobody else in it.
fn connected_app() -> App {
    let mut app = logged_in_app();
    connect(&mut app);
    app
}

/// Ada's connection is announced, joins the room and publishes a microphone.
fn ada_enters(app: &mut App) -> Vec<Effect> {
    let effects = state_update(app, state_json(Some(HANGOUT), ADA, ADAS));
    let identity = format!("user_{}_{ADAS}", ADA.0);
    room(
        app,
        VoiceEvent::ParticipantJoined {
            identity: identity.clone(),
        },
    );
    room(
        app,
        VoiceEvent::TrackPublished {
            identity,
            sid: "TR_mic_ada".to_owned(),
            source: TrackSource::Microphone,
        },
    );
    effects
}

/// The REST calls among the effects, in order.
fn requests(effects: &[Effect]) -> Vec<(EffectId, &ApiRequest)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { id, req } => Some((*id, req)),
            _ => None,
        })
        .collect()
}

/// `(id, url, clip key)` of every `FetchMedia` among the effects, in order.
fn fetches(effects: &[Effect]) -> Vec<(EffectId, String, String)> {
    requests(effects)
        .into_iter()
        .filter_map(|(id, req)| match req {
            ApiRequest::FetchMedia {
                url,
                purpose: MediaPurpose::Clip { key },
            } => Some((id, url.clone(), key.clone())),
            _ => None,
        })
        .collect()
}

/// `(clip, gain, tag)` of every `PlayClip` among the effects, in order.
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

/// The timers the effects start: id and delay.
fn timers(effects: &[Effect]) -> Vec<(TimerId, Duration)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } => Some((*id, *after)),
            _ => None,
        })
        .collect()
}

/// The one timer among the effects that runs for `after`.
fn timer_of(effects: &[Effect], after: Duration) -> TimerId {
    let matching: Vec<TimerId> = timers(effects)
        .into_iter()
        .filter(|(_, delay)| *delay == after)
        .map(|(id, _)| id)
        .collect();
    assert_eq!(matching.len(), 1, "one timer of {after:?} in {effects:?}");
    matching[0]
}

fn saved_settings(effects: &[Effect]) -> Option<&AccountLocal> {
    effects.iter().rev().find_map(|effect| match effect {
        Effect::Persist(PersistOp::SaveAccountLocal(settings)) => Some(settings.as_ref()),
        _ => None,
    })
}

fn media(key: &str) -> ApiResult {
    ApiResult::Media {
        purpose: MediaPurpose::Clip {
            key: key.to_owned(),
        },
    }
}

/// The key the fixture's airhorn is fetched and cached under.
fn airhorn_key() -> String {
    format!("soundboard:{}:{}:{AIRHORN_URL}", FORKED.0, AIRHORN.0)
}

/// Ada plays the airhorn in "Hangout".
fn airhorn(app: &mut App) -> Vec<Effect> {
    dispatch(app, "VOICE_CHANNEL_EFFECT_SEND", payload(EFFECT_SEND))
}

/// [`airhorn`], and the file arrives: the effects of the arrival.
fn airhorn_plays(app: &mut App) -> Vec<Effect> {
    let effects = airhorn(app);
    assert_eq!(fetches(&effects).len(), 1, "{effects:?}");
    api(app, media(&airhorn_key()))
}

fn fixture_sounds() -> Vec<SoundboardSound> {
    let list: Value = serde_json::from_str(SOUNDS).expect("soundboard_sounds fixture");
    serde_json::from_value(list["items"].clone()).expect("sounds")
}

/// A sound of `guild` that is not in any fixture.
fn sound(guild: Snowflake, id: u64, name: &str) -> SoundboardSound {
    serde_json::from_value(json!({
        "sound_id": id.to_string(),
        "guild_id": guild.0.to_string(),
        "name": name,
        "volume": 1.0,
        "available": true,
        "duration_ms": 900,
        "content_type": "audio/ogg",
        "url": format!("https://media.fluxer.test/soundboard-sounds/{}/{id}.ogg", guild.0),
    }))
    .expect("a sound")
}

/// Opens the soundboard and answers every list it asks for: the fixture's two sounds for
/// "Forked", `second` for the second guild, the fixture's defaults.
fn open_and_load(app: &mut App, second: &[SoundboardSound]) {
    let effects = user(app, UserAction::OpenSoundboard);
    for (_, req) in requests(&effects) {
        let result = match req {
            ApiRequest::FetchDefaultSounds => ApiResult::DefaultSounds(
                serde_json::from_str(DEFAULT_SOUNDS).expect("default sounds fixture"),
            ),
            ApiRequest::FetchGuildSounds { guild_id } if *guild_id == FORKED => {
                ApiResult::GuildSounds {
                    guild_id: FORKED,
                    sounds: fixture_sounds(),
                }
            }
            ApiRequest::FetchGuildSounds { guild_id } => ApiResult::GuildSounds {
                guild_id: *guild_id,
                sounds: second.to_vec(),
            },
            other => panic!("unexpected request {other:?}"),
        };
        api(app, result);
    }
}

fn sound_ids(sounds: &[SoundboardSound]) -> Vec<Snowflake> {
    sounds.iter().map(|sound| sound.sound_id).collect()
}

fn approx(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-6
}

#[test]
fn effect_send_plays_with_capped_gain() {
    let mut app = connected_app();
    set(&mut app, VoiceSettingChange::SoundboardVolume(50));
    set(&mut app, VoiceSettingChange::OutputVolume(150));

    // The file is asked for under the key the engine caches it by…
    let effects = airhorn(&mut app);
    let fetched = fetches(&effects);
    assert_eq!(fetched.len(), 1, "{effects:?}");
    assert_eq!(fetched[0].1, AIRHORN_URL);
    assert_eq!(fetched[0].2, airhorn_key());
    assert!(
        clips(&effects).is_empty(),
        "nothing plays before the file is there"
    );

    // …and a second play (by someone else) while it is on its way does not ask again.
    let effects = airhorn_by(&mut app, BOB);
    assert!(fetches(&effects).is_empty(), "{effects:?}");

    // Once it is there both play: sound volume × soundboard volume × output volume.
    let effects = api(&mut app, media(&airhorn_key()));
    let played = clips(&effects);
    assert_eq!(played.len(), 2, "{effects:?}");
    for (clip, gain, _) in &played {
        assert_eq!(clip.key, airhorn_key());
        assert_eq!(clip.content_type.as_deref(), Some("audio/mpeg"));
        assert!(approx(*gain, 0.8 * 0.5 * 1.5), "{gain}");
    }
    assert_ne!(played[0].2, played[1].2, "every playback has its own tag");

    // The gain never exceeds 3, whatever the factors are (Review Focus 5).
    assert!(approx(MAX_SOUND_GAIN, 3.0));
    assert!(approx(soundboard_gain(1.0, 100, 100), 1.0));
    assert!(approx(soundboard_gain(1.0, 100, 200), 2.0));
    assert!(approx(soundboard_gain(1.0, 255, 255), 3.0));
    // The sound's own volume is 0 to 1; one that is not a number counts as 1.
    assert!(approx(soundboard_gain(7.0, 100, 100), 1.0));
    assert!(approx(soundboard_gain(-1.0, 100, 100), 0.0));
    assert!(approx(soundboard_gain(f64::NAN, 100, 100), 1.0));
    assert!(approx(soundboard_gain(f64::INFINITY, 255, 255), 3.0));

    // A missing volume is full volume.
    let mut d = payload(EFFECT_SEND);
    d.as_object_mut().expect("an object").remove("sound_volume");
    dispatch(&mut app, "VOICE_CHANNEL_EFFECT_SEND", d);
    let effects = api(&mut app, media(&airhorn_key()));
    assert!(approx(clips(&effects)[0].1, 0.5 * 1.5), "{effects:?}");

    // A default sound has no file, and this client bundles none: nothing to fetch.
    let mut d = payload(EFFECT_SEND);
    d["url"] = Value::Null;
    d["source_guild_id"] = Value::Null;
    let effects = dispatch(&mut app, "VOICE_CHANNEL_EFFECT_SEND", d);
    assert!(requests(&effects).is_empty(), "{effects:?}");

    // An effect of a channel this client is not in is not played and not shown.
    let mut d = payload(EFFECT_SEND);
    d["channel_id"] = json!(STAGE.0.to_string());
    d["user_id"] = json!(ELSEWHERE.0.to_string());
    let effects = dispatch(&mut app, "VOICE_CHANNEL_EFFECT_SEND", d);
    assert!(effects.is_empty(), "{effects:?}");
    assert!(
        active_effects(&app)
            .iter()
            .all(|effect| effect.user_id != ELSEWHERE)
    );

    // A file that arrives for nothing (the answer to a fetch of a room since left) plays
    // nothing.
    user(&mut app, UserAction::LeaveVoice);
    let effects = api(&mut app, media(&airhorn_key()));
    assert!(clips(&effects).is_empty(), "{effects:?}");

    // Out of voice nothing plays at all.
    let effects = airhorn(&mut app);
    assert!(effects.is_empty(), "{effects:?}");
    assert!(active_effects(&app).is_empty());
}

#[test]
fn effect_skipped_when_disabled_muted_sender_or_deaf() {
    // The soundboard is switched off.
    let mut app = connected_app();
    set(&mut app, VoiceSettingChange::SoundboardSoundsEnabled(false));
    let effects = airhorn(&mut app);
    assert!(requests(&effects).is_empty(), "{effects:?}");
    // What was played is still shown over the sender.
    assert_eq!(active_effects(&app).len(), 1);
    set(&mut app, VoiceSettingChange::SoundboardSoundsEnabled(true));
    assert_eq!(fetches(&airhorn(&mut app)).len(), 1);

    // The sender is muted for the soundboard; only that sender.
    let mut app = connected_app();
    user(
        &mut app,
        UserAction::SetSoundboardMute {
            user_id: ADA,
            muted: true,
        },
    );
    assert!(app.voice.soundboard.listener_mutes.contains(&ADA));
    assert!(requests(&airhorn(&mut app)).is_empty());
    let mut from_bob = payload(EFFECT_SEND);
    from_bob["user_id"] = json!(BOB.0.to_string());
    let effects = dispatch(&mut app, "VOICE_CHANNEL_EFFECT_SEND", from_bob);
    assert_eq!(fetches(&effects).len(), 1, "{effects:?}");
    user(
        &mut app,
        UserAction::SetSoundboardMute {
            user_id: ADA,
            muted: false,
        },
    );
    assert!(app.voice.soundboard.listener_mutes.is_empty());

    // Deafened.
    let mut app = connected_app();
    user(&mut app, UserAction::ToggleSelfDeaf);
    assert!(requests(&airhorn(&mut app)).is_empty());
    user(&mut app, UserAction::ToggleSelfDeaf);

    // The conditions are looked at again when the file arrives.
    let effects = airhorn(&mut app);
    assert_eq!(fetches(&effects).len(), 1, "{effects:?}");
    user(&mut app, UserAction::ToggleSelfDeaf);
    let effects = api(&mut app, media(&airhorn_key()));
    assert!(clips(&effects).is_empty(), "{effects:?}");
    assert!(!is_speaking(&app, ADA));

    // A fetch that fails plays nothing, and the next play asks again.
    let mut app = connected_app();
    let effects = airhorn(&mut app);
    let (id, _, _) = fetches(&effects)[0].clone();
    let effects = failed(
        &mut app,
        id,
        CoreError::Network("connection reset".to_owned()),
    );
    assert!(clips(&effects).is_empty(), "{effects:?}");
    assert_eq!(fetches(&airhorn(&mut app)).len(), 1);
}

#[test]
fn sender_marked_speaking_for_duration_plus_80ms() {
    let mut app = connected_app();
    ada_enters(&mut app);
    assert!(!is_speaking(&app, ADA));

    // The emoji shows from the dispatch on, for the clip and a tail of 400 ms.
    let effects = airhorn(&mut app);
    let effect_timer = timer_of(&effects, Duration::from_millis(1840 + 400));
    let shown = active_effects(&app);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].user_id, ADA);
    assert_eq!(shown[0].channel_id, HANGOUT);
    assert_eq!(shown[0].emoji_name.as_deref(), Some("📯"));
    assert_eq!(shown[0].emoji_id, None);
    // The guild's list was asked for on joining (to fetch its files ahead): the sound
    // has its name.
    assert_eq!(shown[0].sound_name.as_deref(), Some("airhorn"));
    // Fetching alone marks nobody.
    assert!(!is_speaking(&app, ADA));

    // The sender shows as speaking from the moment the clip starts, for its duration and
    // 80 ms.
    let effects = api(&mut app, media(&airhorn_key()));
    let (_, _, tag) = clips(&effects)[0].clone();
    let speaking_timer = timer_of(&effects, Duration::from_millis(1840 + 80));
    assert!(is_speaking(&app, ADA));
    assert!(!is_speaking(&app, CHARLIE));
    timer(&mut app, speaking_timer);
    assert!(!is_speaking(&app, ADA));
    // The engine reporting the end afterwards changes nothing.
    finished(&mut app, tag);
    assert!(!is_speaking(&app, ADA));

    // The emoji goes with its own timer.
    assert_eq!(active_effects(&app).len(), 1);
    timer(&mut app, effect_timer);
    assert!(active_effects(&app).is_empty());

    // The clip ending early (the file is shorter than announced) ends the mark too, and
    // the timer that was running for it then does nothing.
    let effects = airhorn_plays(&mut app);
    let (_, _, tag) = clips(&effects)[0].clone();
    let stale = timer_of(&effects, Duration::from_millis(1920));
    assert!(is_speaking(&app, ADA));
    finished(&mut app, tag);
    assert!(!is_speaking(&app, ADA));
    let effects = airhorn_plays(&mut app);
    timer(&mut app, stale);
    assert!(is_speaking(&app, ADA), "a stale timer ends nothing");

    // Two clips at once: the first one ending leaves the mark for the second.
    let (_, _, first) = clips(&effects)[0].clone();
    let effects = airhorn_plays(&mut app);
    let (_, _, second) = clips(&effects)[0].clone();
    finished(&mut app, first);
    assert!(is_speaking(&app, ADA));
    finished(&mut app, second);
    assert!(!is_speaking(&app, ADA));

    // A sender who shows as muted is not shown speaking, as with their voice.
    let mut muted = state_json(Some(HANGOUT), ADA, ADAS);
    muted["self_mute"] = json!(true);
    state_update(&mut app, muted);
    airhorn_plays(&mut app);
    assert!(!is_speaking(&app, ADA));

    // A short clip is shown for at least 1500 ms; a duration no clip can have is cut down
    // instead of overflowing.
    let mut app = connected_app();
    ada_enters(&mut app);
    let mut d = payload(EFFECT_SEND);
    d["duration_ms"] = json!(300);
    let effects = dispatch(&mut app, "VOICE_CHANNEL_EFFECT_SEND", d);
    timer_of(&effects, Duration::from_millis(1500));
    let effects = api(&mut app, media(&airhorn_key()));
    timer_of(&effects, Duration::from_millis(380));

    let mut d = payload(EFFECT_SEND);
    d["duration_ms"] = json!(u64::MAX);
    let effects = dispatch(&mut app, "VOICE_CHANNEL_EFFECT_SEND", d);
    assert!(
        timers(&effects)
            .iter()
            .all(|(_, after)| *after <= Duration::from_secs(120)),
        "{effects:?}"
    );
    let effects = api(&mut app, media(&airhorn_key()));
    assert!(
        timers(&effects)
            .iter()
            .all(|(_, after)| *after <= Duration::from_secs(120)),
        "{effects:?}"
    );

    // My own sound marks me (the server sends the effect to the sender too).
    let mut app = connected_app();
    let mut d = payload(EFFECT_SEND);
    d["user_id"] = json!(CHARLIE.0.to_string());
    dispatch(&mut app, "VOICE_CHANNEL_EFFECT_SEND", d);
    api(&mut app, media(&airhorn_key()));
    assert!(is_speaking(&app, CHARLIE));

    // Leaving the room ends every mark and every emoji.
    user(&mut app, UserAction::LeaveVoice);
    assert!(!is_speaking(&app, CHARLIE));
    assert!(active_effects(&app).is_empty());
}

/// A sound with a custom emoji, in the server's shape (`emoji_id`, `emoji_name: null`):
/// shown over its sender in this channel until its own timer; playing again restarts it
/// (a new key) and the first play's timer then leaves it alone.
#[test]
fn custom_emoji_effect_is_shown_per_user_and_channel_until_its_timer() {
    let relay = Snowflake(1_554_240_000_000_000_003);
    let mut app = connected_app();
    let effects = dispatch(
        &mut app,
        "VOICE_CHANNEL_EFFECT_SEND",
        payload(EFFECT_SEND_CUSTOM),
    );
    // 300 ms of clip and 400 of tail are under the 1500 ms minimum.
    let first = timer_of(&effects, Duration::from_millis(1500));
    let shown = active_effects(&app);
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert_eq!(shown[0].user_id, relay);
    assert_eq!(shown[0].channel_id, HANGOUT);
    assert_eq!(
        shown[0].emoji_id,
        Some(Snowflake(1_554_250_000_000_000_777))
    );
    assert_eq!(shown[0].emoji_name, None);
    let first_key = shown[0].key;

    // Again before it went: one effect, a new key, a new timer.
    let effects = dispatch(
        &mut app,
        "VOICE_CHANNEL_EFFECT_SEND",
        payload(EFFECT_SEND_CUSTOM),
    );
    let second = timer_of(&effects, Duration::from_millis(1500));
    let shown = active_effects(&app);
    assert_eq!(shown.len(), 1);
    assert_ne!(shown[0].key, first_key);
    timer(&mut app, first);
    assert_eq!(
        active_effects(&app).len(),
        1,
        "the first play's timer is stale"
    );
    timer(&mut app, second);
    assert!(active_effects(&app).is_empty());
}

#[test]
fn send_429_sets_cooldown_from_retry_after_or_2000ms() {
    let mut app = connected_app();
    let play = || UserAction::PlaySound {
        sound_id: AIRHORN,
        source_guild_id: Some(FORKED),
    };

    let effects = user(&mut app, play());
    let sent = requests(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert!(
        matches!(
            sent[0].1,
            ApiRequest::SendSound {
                channel_id: HANGOUT,
                sound_id: AIRHORN,
                source_guild_id: Some(FORKED),
            }
        ),
        "{sent:?}"
    );
    // The server answers 204 and plays it for everyone, this client included.
    assert!(api(&mut app, ApiResult::SoundSent).is_empty());
    assert_eq!(app.voice.soundboard.cooldown_until, None);

    // 429 with a retry-after: nothing is sent until that long has passed.
    let effects = user(&mut app, play());
    let (id, _) = requests(&effects)[0];
    let effects = failed(
        &mut app,
        id,
        CoreError::RateLimited {
            retry_after: Duration::from_millis(3500),
        },
    );
    let cooldown_timer = timer_of(&effects, Duration::from_millis(3500));
    let cooldown = app.voice.soundboard.cooldown_until.expect("a cooldown");
    assert_eq!(cooldown.timer, cooldown_timer);
    assert_eq!(cooldown.duration, Duration::from_millis(3500));
    assert_eq!(
        soundboard_picker(&app).blocked,
        Some(SoundboardBlock::Cooldown)
    );
    assert!(
        user(&mut app, play()).is_empty(),
        "nothing is sent in the cooldown"
    );
    // Some other timer does not end it.
    timer(&mut app, TimerId(u64::MAX));
    assert!(app.voice.soundboard.cooldown_until.is_some());
    timer(&mut app, cooldown_timer);
    assert_eq!(app.voice.soundboard.cooldown_until, None);
    assert_eq!(soundboard_picker(&app).blocked, None);

    // 429 without a usable retry-after: 2000 ms.
    assert_eq!(SEND_COOLDOWN_FALLBACK, Duration::from_millis(2000));
    for error in [
        CoreError::RateLimited {
            retry_after: Duration::ZERO,
        },
        CoreError::Http {
            status: 429,
            code: None,
            message: "Too Many Requests".to_owned(),
        },
    ] {
        let effects = user(&mut app, play());
        let (id, _) = requests(&effects)[0];
        let effects = failed(&mut app, id, error);
        let cooldown_timer = timer_of(&effects, SEND_COOLDOWN_FALLBACK);
        assert_eq!(
            app.voice
                .soundboard
                .cooldown_until
                .map(|cooldown| cooldown.duration),
            Some(SEND_COOLDOWN_FALLBACK)
        );
        timer(&mut app, cooldown_timer);
    }

    // Any other failure is no cooldown; the picker can say that it did not work.
    let effects = user(&mut app, play());
    assert!(!app.voice.soundboard.send_failed);
    let (id, _) = requests(&effects)[0];
    let effects = failed(
        &mut app,
        id,
        CoreError::Http {
            status: 403,
            code: Some("MISSING_PERMISSIONS".to_owned()),
            message: "Missing permissions".to_owned(),
        },
    );
    assert!(timers(&effects).is_empty(), "{effects:?}");
    assert_eq!(app.voice.soundboard.cooldown_until, None);
    assert!(app.voice.soundboard.send_failed);
    // The next attempt clears it.
    assert_eq!(requests(&user(&mut app, play())).len(), 1);
    assert!(!app.voice.soundboard.send_failed);

    // Muted or deafened, the original's picker sends nothing.
    user(&mut app, UserAction::ToggleSelfMute);
    assert_eq!(
        soundboard_picker(&app).blocked,
        Some(SoundboardBlock::Muted)
    );
    assert!(user(&mut app, play()).is_empty());
    user(&mut app, UserAction::ToggleSelfMute);
    user(&mut app, UserAction::ToggleSelfDeaf);
    assert_eq!(
        soundboard_picker(&app).blocked,
        Some(SoundboardBlock::Deafened)
    );
    assert!(user(&mut app, play()).is_empty());
    user(&mut app, UserAction::ToggleSelfDeaf);

    // A cooldown does not outlive the account.
    let effects = user(&mut app, play());
    let (id, _) = requests(&effects)[0];
    failed(
        &mut app,
        id,
        CoreError::RateLimited {
            retry_after: Duration::from_secs(9),
        },
    );
    user(&mut app, UserAction::Logout);
    assert_eq!(app.voice.soundboard.cooldown_until, None);

    // Out of voice there is no channel to play in.
    let mut app = logged_in_app();
    assert!(requests(&user(&mut app, play())).is_empty());
    assert_eq!(
        soundboard_picker(&app).blocked,
        Some(SoundboardBlock::NotConnected)
    );
}

#[test]
fn favourites_capped_at_100_and_persisted() {
    let mut app = logged_in_app();
    let airhorn = favourite_key(Some(FORKED), AIRHORN);
    assert_eq!(airhorn, format!("{}:{}", FORKED.0, AIRHORN.0));
    assert_eq!(favourite_key(None, Snowflake(7)), "default:7");

    // A star is kept in the local settings…
    let effects = user(&mut app, UserAction::ToggleFavouriteSound(airhorn.clone()));
    assert_eq!(
        app.voice.soundboard.favourites,
        std::slice::from_ref(&airhorn)
    );
    let saved = saved_settings(&effects).expect("the settings are saved");
    assert_eq!(saved.soundboard.favourites, std::slice::from_ref(&airhorn));
    user(
        &mut app,
        UserAction::ToggleFavouriteSound("default:7".to_owned()),
    );
    assert_eq!(
        app.voice.soundboard.favourites,
        [airhorn.clone(), "default:7".to_owned()]
    );

    // …and so is its removal.
    let effects = user(&mut app, UserAction::ToggleFavouriteSound(airhorn.clone()));
    assert_eq!(app.voice.soundboard.favourites, ["default:7".to_owned()]);
    let saved = saved_settings(&effects).expect("the settings are saved");
    assert_eq!(saved.soundboard.favourites, ["default:7".to_owned()]);

    // What is not a key is not kept.
    for key in [
        "",
        "nonsense",
        ":5",
        "5:",
        "1:2:3",
        "guild:5",
        "default:",
        "default:x",
        "-1:5",
        "99999999999999999999999:5",
    ] {
        let effects = user(&mut app, UserAction::ToggleFavouriteSound(key.to_owned()));
        assert!(effects.is_empty(), "{key:?}: {effects:?}");
    }
    assert_eq!(app.voice.soundboard.favourites.len(), 1);

    // At most 100: the 101st is ignored, removing one makes room again.
    assert_eq!(MAX_FAVOURITE_SOUNDS, 100);
    for id in 1..=99_u64 {
        user(
            &mut app,
            UserAction::ToggleFavouriteSound(favourite_key(Some(FORKED), Snowflake(id))),
        );
    }
    assert_eq!(app.voice.soundboard.favourites.len(), 100);
    let one_more = favourite_key(Some(FORKED), Snowflake(500));
    let effects = user(&mut app, UserAction::ToggleFavouriteSound(one_more.clone()));
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(app.voice.soundboard.favourites.len(), 100);
    user(
        &mut app,
        UserAction::ToggleFavouriteSound("default:7".to_owned()),
    );
    let effects = user(&mut app, UserAction::ToggleFavouriteSound(one_more.clone()));
    assert_eq!(app.voice.soundboard.favourites.len(), 100);
    assert_eq!(
        saved_settings(&effects)
            .expect("saved")
            .soundboard
            .favourites
            .last(),
        Some(&one_more)
    );

    // Muting someone's soundboard is kept too.
    let effects = user(
        &mut app,
        UserAction::SetSoundboardMute {
            user_id: ADA,
            muted: true,
        },
    );
    let saved = saved_settings(&effects).expect("the settings are saved");
    assert!(saved.soundboard.listener_mutes.contains(&ADA));
    // Saying the same again writes nothing.
    let effects = user(
        &mut app,
        UserAction::SetSoundboardMute {
            user_id: ADA,
            muted: true,
        },
    );
    assert!(effects.is_empty(), "{effects:?}");

    // They survive a logout: they belong to the machine.
    user(&mut app, UserAction::Logout);
    assert_eq!(app.voice.soundboard.favourites.len(), 100);
    assert!(app.voice.soundboard.listener_mutes.contains(&ADA));

    // A settings file can hold anything: what loads is valid, without duplicates and at
    // most 100 long. A file from before the soundboard has neither.
    let mut settings = fresh_settings();
    assert!(settings.soundboard.favourites.is_empty());
    assert!(settings.soundboard.listener_mutes.is_empty());
    settings.soundboard.favourites = (1..=150_u64)
        .map(|id| favourite_key(Some(FORKED), Snowflake(id)))
        .collect();
    settings
        .soundboard
        .favourites
        .insert(1, "nonsense".to_owned());
    settings
        .soundboard
        .favourites
        .insert(2, favourite_key(Some(FORKED), Snowflake(1)));
    settings.soundboard.listener_mutes.insert(BOB);
    let mut app = new_app();
    load(&mut app, settings);
    let favourites = &app.voice.soundboard.favourites;
    assert_eq!(favourites.len(), 100);
    assert_eq!(favourites[0], favourite_key(Some(FORKED), Snowflake(1)));
    assert_eq!(favourites[1], favourite_key(Some(FORKED), Snowflake(2)));
    assert_eq!(favourites[99], favourite_key(Some(FORKED), Snowflake(100)));
    assert!(app.voice.soundboard.listener_mutes.contains(&BOB));
    assert_eq!(
        app.local.as_ref().expect("settings").soundboard.favourites,
        *favourites
    );
}

#[test]
fn picker_order_and_external_sound_permission() {
    // Charlie owns "Forked": every permission, the one for other guilds' sounds included.
    let mut app = logged_in_app();
    dispatch(&mut app, "GUILD_CREATE", payload(GUILD_CREATE));
    connect_unanswered(&mut app);
    assert!(can_use_soundboard(&app));
    for key in [
        favourite_key(Some(SECOND), Snowflake(900)),
        favourite_key(Some(FORKED), TROMBONE),
        // A guild Charlie is not in (any more).
        favourite_key(Some(ELSEWHERE), Snowflake(5)),
        // A sound that no longer exists.
        favourite_key(Some(FORKED), Snowflake(5)),
    ] {
        user(&mut app, UserAction::ToggleFavouriteSound(key));
    }

    // Opening fetches the defaults and the other guilds, once each; the current guild's
    // list is on its way since the join (which asks for it, to fetch its files ahead).
    let effects = user(&mut app, UserAction::OpenSoundboard);
    let asked = requests(&effects);
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert!(matches!(asked[0].1, ApiRequest::FetchDefaultSounds));
    assert!(matches!(
        asked[1].1,
        ApiRequest::FetchGuildSounds { guild_id: SECOND }
    ));
    assert_eq!(
        app.voice.soundboard.by_guild[&FORKED].status,
        SoundsStatus::Loading
    );
    assert!(requests(&user(&mut app, UserAction::OpenSoundboard)).is_empty());

    api(
        &mut app,
        ApiResult::DefaultSounds(serde_json::from_str(DEFAULT_SOUNDS).expect("defaults")),
    );
    // Sorted by id, whatever order the server lists them in.
    let mut reversed = fixture_sounds();
    reversed.reverse();
    api(
        &mut app,
        ApiResult::GuildSounds {
            guild_id: FORKED,
            sounds: reversed,
        },
    );
    api(
        &mut app,
        ApiResult::GuildSounds {
            guild_id: SECOND,
            sounds: vec![sound(SECOND, 900, "rimshot")],
        },
    );
    assert_eq!(
        app.voice.soundboard.by_guild[&FORKED].status,
        SoundsStatus::Loaded
    );
    assert!(requests(&user(&mut app, UserAction::OpenSoundboard)).is_empty());
    // The fixture's default sound has no file and this client bundles none.
    assert!(app.voice.soundboard.defaults.is_empty());

    // Favourites first (in the order they were starred, without what cannot be found),
    // then the current guild, the other guilds, the defaults last.
    let picker = soundboard_picker(&app);
    assert_eq!(picker.blocked, None);
    let kinds: Vec<&PickerSectionKind> = picker
        .sections
        .iter()
        .map(|section| &section.kind)
        .collect();
    assert_eq!(kinds.len(), 4, "{kinds:?}");
    assert_eq!(*kinds[0], PickerSectionKind::Favourites);
    assert!(
        matches!(kinds[1], PickerSectionKind::Guild { guild_id: FORKED, name, current: true, .. } if name == "Forked"),
        "{kinds:?}"
    );
    assert!(
        matches!(kinds[2], PickerSectionKind::Guild { guild_id: SECOND, name, current: false, .. } if name == "Second Guild"),
        "{kinds:?}"
    );
    assert_eq!(*kinds[3], PickerSectionKind::Defaults);
    let ids = |index: usize| -> Vec<Snowflake> {
        picker.sections[index]
            .sounds
            .iter()
            .map(|entry| entry.sound.sound_id)
            .collect()
    };
    assert_eq!(ids(0), [Snowflake(900), TROMBONE]);
    assert_eq!(ids(1), [AIRHORN, TROMBONE]);
    assert_eq!(ids(2), [Snowflake(900)]);
    assert!(ids(3).is_empty());
    // The star is on wherever the sound appears.
    assert!(
        picker.sections[0]
            .sounds
            .iter()
            .all(|entry| entry.favourite)
    );
    let starred: Vec<bool> = picker.sections[1]
        .sounds
        .iter()
        .map(|entry| entry.favourite)
        .collect();
    assert_eq!(starred, [false, true]);
    assert!(picker.sections[2].sounds[0].favourite);

    // Without the permission to use external sounds only the current guild is fetched and
    // shown, and favourites from elsewhere are left out.
    let mut app = new_app();
    load(&mut app, fresh_settings());
    log_in_with(&mut app, ready_as_plain_member(voice_permissions()));
    dispatch(&mut app, "GUILD_CREATE", payload(GUILD_CREATE));
    connect_unanswered(&mut app);
    assert!(can_use_soundboard(&app));
    user(
        &mut app,
        UserAction::ToggleFavouriteSound(favourite_key(Some(SECOND), Snowflake(900))),
    );
    user(
        &mut app,
        UserAction::ToggleFavouriteSound(favourite_key(Some(FORKED), AIRHORN)),
    );
    // The current guild's list was asked for on joining.
    let effects = user(&mut app, UserAction::OpenSoundboard);
    let asked = requests(&effects);
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(matches!(asked[0].1, ApiRequest::FetchDefaultSounds));
    api(
        &mut app,
        ApiResult::GuildSounds {
            guild_id: FORKED,
            sounds: fixture_sounds(),
        },
    );
    let picker = soundboard_picker(&app);
    assert_eq!(picker.sections.len(), 3, "{picker:?}");
    assert_eq!(sound_ids_of(&picker.sections[0]), [AIRHORN]);
    assert!(matches!(
        picker.sections[1].kind,
        PickerSectionKind::Guild {
            guild_id: FORKED,
            ..
        }
    ));
    assert_eq!(picker.sections[2].kind, PickerSectionKind::Defaults);
    assert_eq!(picker.blocked, None);

    // With it, the other guild appears once it has sounds.
    let mut app = new_app();
    log_in_with(
        &mut app,
        ready_as_plain_member(voice_permissions() | Permissions::USE_EXTERNAL_SOUNDS),
    );
    dispatch(&mut app, "GUILD_CREATE", payload(GUILD_CREATE));
    connect(&mut app);
    open_and_load(&mut app, &[]);
    assert_eq!(
        soundboard_picker(&app).sections.len(),
        3,
        "an empty guild is left out"
    );
    dispatch(
        &mut app,
        "GUILD_SOUNDBOARD_SOUND_CREATE",
        serde_json::to_value(sound(SECOND, 900, "rimshot")).expect("json"),
    );
    assert_eq!(soundboard_picker(&app).sections.len(), 4);

    // The soundboard needs CONNECT, SPEAK and USE_SOUNDBOARD in the channel.
    for (missing, block) in [
        (Permissions::USE_SOUNDBOARD, SoundboardBlock::Permission),
        (Permissions::SPEAK, SoundboardBlock::Speak),
        (Permissions::CONNECT, SoundboardBlock::Permission),
    ] {
        let mut app = new_app();
        log_in_with(
            &mut app,
            ready_as_plain_member(voice_permissions() - missing),
        );
        connect(&mut app);
        assert!(!can_use_soundboard(&app), "{missing:?}");
        assert_eq!(soundboard_picker(&app).blocked, Some(block), "{missing:?}");
        let effects = user(
            &mut app,
            UserAction::PlaySound {
                sound_id: AIRHORN,
                source_guild_id: Some(FORKED),
            },
        );
        assert!(requests(&effects).is_empty(), "{missing:?}: {effects:?}");
    }

    // Out of voice there is nothing to use it in.
    let app = logged_in_app();
    assert!(!can_use_soundboard(&app));
}

fn sound_ids_of(section: &flaxative_core::selectors::PickerSection) -> Vec<Snowflake> {
    section
        .sounds
        .iter()
        .map(|entry| entry.sound.sound_id)
        .collect()
}

#[test]
fn gateway_events_update_guild_list() {
    let mut app = logged_in_app();

    // The lists are fetched lazily: an event for a guild that was never loaded is picked
    // up by the fetch.
    dispatch(
        &mut app,
        "GUILD_SOUNDBOARD_SOUND_CREATE",
        payload(SOUND_CREATE),
    );
    assert!(!app.voice.soundboard.by_guild.contains_key(&FORKED));
    connect(&mut app);

    open_and_load(&mut app, &[]);
    let list = |app: &App| sound_ids(&app.voice.soundboard.by_guild[&FORKED].sounds);
    assert_eq!(list(&app), [AIRHORN, TROMBONE]);

    // Create: added, in id order.
    dispatch(
        &mut app,
        "GUILD_SOUNDBOARD_SOUND_CREATE",
        serde_json::to_value(sound(FORKED, 5, "old one")).expect("json"),
    );
    assert_eq!(list(&app), [Snowflake(5), AIRHORN, TROMBONE]);

    // Update: replaced in place.
    dispatch(
        &mut app,
        "GUILD_SOUNDBOARD_SOUND_UPDATE",
        payload(SOUND_UPDATE),
    );
    assert_eq!(list(&app), [Snowflake(5), AIRHORN, TROMBONE]);
    assert_eq!(
        app.voice.soundboard.by_guild[&FORKED].sounds[1].name,
        "air horn"
    );

    // A played sound is named from the list.
    airhorn(&mut app);
    assert_eq!(
        active_effects(&app)[0].sound_name.as_deref(),
        Some("air horn")
    );

    // Delete: removed; deleting what is not there is harmless.
    dispatch(
        &mut app,
        "GUILD_SOUNDBOARD_SOUND_DELETE",
        payload(SOUND_DELETE),
    );
    assert_eq!(list(&app), [Snowflake(5), TROMBONE]);
    dispatch(
        &mut app,
        "GUILD_SOUNDBOARD_SOUND_DELETE",
        payload(SOUND_DELETE),
    );
    assert_eq!(list(&app), [Snowflake(5), TROMBONE]);

    // A sound without a guild is not a guild's sound.
    let mut orphan = payload(SOUND_CREATE);
    orphan["guild_id"] = Value::Null;
    dispatch(&mut app, "GUILD_SOUNDBOARD_SOUND_CREATE", orphan);
    assert_eq!(list(&app), [Snowflake(5), TROMBONE]);

    // Leaving the guild drops its list.
    dispatch(
        &mut app,
        "GUILD_DELETE",
        json!({"id": FORKED.0.to_string()}),
    );
    assert!(!app.voice.soundboard.by_guild.contains_key(&FORKED));

    // A new gateway session starts over: whatever changed meanwhile was not seen.
    let mut app = connected_app();
    open_and_load(&mut app, &[]);
    assert!(!app.voice.soundboard.by_guild.is_empty());
    dispatch(&mut app, "READY", payload(READY));
    assert!(app.voice.soundboard.by_guild.is_empty());

    // A list that could not be fetched is asked for again the next time.
    let mut app = logged_in_app();
    let effects = connect_unanswered(&mut app);
    let (id, _) = requests(&effects)
        .into_iter()
        .find(|(_, req)| matches!(req, ApiRequest::FetchGuildSounds { guild_id: FORKED }))
        .expect("a fetch for Forked");
    failed(&mut app, id, CoreError::Network("timed out".to_owned()));
    assert_eq!(
        app.voice.soundboard.by_guild[&FORKED].status,
        SoundsStatus::Failed
    );
    let effects = user(&mut app, UserAction::OpenSoundboard);
    assert!(
        requests(&effects)
            .iter()
            .any(|(_, req)| matches!(req, ApiRequest::FetchGuildSounds { guild_id: FORKED })),
        "{effects:?}"
    );

    // Nothing of it outlives the account.
    let mut app = connected_app();
    open_and_load(&mut app, &[]);
    user(&mut app, UserAction::Logout);
    assert!(app.voice.soundboard.by_guild.is_empty());
}

/// The first bytes of an MP3 file with an ID3 tag.
fn mp3() -> Vec<u8> {
    let mut bytes = b"ID3\x04\x00\x00\x00\x00\x00\x00".to_vec();
    bytes.extend_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
    bytes
}

fn upload(guild_id: Snowflake, name: &str, bytes: Vec<u8>) -> UserAction {
    UserAction::UploadSound {
        guild_id,
        name: name.to_owned(),
        bytes: SoundBytes::from(bytes),
        volume: 0.5,
        emoji: Some(SoundEmoji::Unicode("📯".to_owned())),
    }
}

#[test]
fn upload_validation() {
    let mut app = connected_app();
    assert_eq!(app.voice.soundboard.upload, UploadState::Idle);

    // The name: 2 to 32 characters, not counting the spaces around it.
    for name in ["", "a", " a ", &"x".repeat(33)] {
        let effects = user(&mut app, upload(FORKED, name, mp3()));
        assert!(requests(&effects).is_empty(), "{name:?}: {effects:?}");
        assert_eq!(
            app.voice.soundboard.upload,
            UploadState::Failed(UploadError::NameLength),
            "{name:?}"
        );
    }

    // The file: at most 20 MiB, and one of the four formats.
    assert_eq!(MAX_SOUND_BYTES, 20 * 1024 * 1024);
    let mut too_large = mp3();
    too_large.resize(MAX_SOUND_BYTES + 1, 0);
    let effects = user(&mut app, upload(FORKED, "airhorn", too_large));
    assert!(requests(&effects).is_empty(), "{effects:?}");
    assert_eq!(
        app.voice.soundboard.upload,
        UploadState::Failed(UploadError::TooLarge)
    );
    for bytes in [Vec::new(), b"not a sound at all".to_vec()] {
        let effects = user(&mut app, upload(FORKED, "airhorn", bytes));
        assert!(requests(&effects).is_empty(), "{effects:?}");
        assert_eq!(
            app.voice.soundboard.upload,
            UploadState::Failed(UploadError::UnsupportedFormat)
        );
    }

    // A valid one goes out with the trimmed name and the type its first bytes say.
    let mut exactly = mp3();
    exactly.resize(MAX_SOUND_BYTES, 0);
    for (bytes, expected) in [
        (exactly, "audio/mpeg"),
        (
            vec![0xff, 0xfb, 0x90, 0x00, 0, 0, 0, 0, 0, 0, 0, 0],
            "audio/mpeg",
        ),
        (
            b"OggS\x00\x02\x00\x00\x00\x00\x00\x00".to_vec(),
            "audio/ogg",
        ),
        (b"RIFF\x24\x00\x00\x00WAVEfmt ".to_vec(), "audio/wav"),
        (
            b"\x00\x00\x00\x20ftypM4A \x00\x00\x00\x00".to_vec(),
            "audio/mp4",
        ),
    ] {
        let size = bytes.len();
        let effects = user(&mut app, upload(FORKED, "  air horn ", bytes));
        let sent = requests(&effects);
        assert_eq!(sent.len(), 1, "{expected}: {effects:?}");
        match sent[0].1 {
            ApiRequest::CreateSound {
                guild_id,
                name,
                content_type,
                bytes,
                volume,
                emoji_id,
                emoji_name,
            } => {
                assert_eq!(*guild_id, FORKED);
                assert_eq!(name, "air horn");
                assert_eq!(content_type, expected);
                assert_eq!(bytes.len(), size);
                assert_eq!(*volume, Some(0.5));
                assert_eq!(*emoji_id, None);
                assert_eq!(emoji_name.as_deref(), Some("📯"));
            }
            other => panic!("expected CreateSound, got {other:?}"),
        }
        // Neither the request nor the action prints the file.
        assert!(format!("{:?}", sent[0].1).len() < 400);
        assert_eq!(
            app.voice.soundboard.upload,
            UploadState::Uploading { guild_id: FORKED }
        );
        // One upload at a time.
        let effects = user(&mut app, upload(FORKED, "another", mp3()));
        assert!(requests(&effects).is_empty(), "{effects:?}");
        let (id, _) = sent[0];
        failed(
            &mut app,
            id,
            CoreError::Http {
                status: 400,
                code: Some("INVALID_FORM_BODY".to_owned()),
                message: "The sound is too short".to_owned(),
            },
        );
        assert!(
            matches!(&app.voice.soundboard.upload, UploadState::Failed(UploadError::Rejected(message)) if message.contains("too short")),
            "{:?}",
            app.voice.soundboard.upload
        );
    }
    assert!(format!("{:?}", upload(FORKED, "x", vec![7; 4096])).len() < 400);

    // The volume is 0 to 1; a custom emoji goes by id.
    let effects = user(
        &mut app,
        UserAction::UploadSound {
            guild_id: FORKED,
            name: "loud".to_owned(),
            bytes: SoundBytes::from(mp3()),
            volume: 7.0,
            emoji: Some(SoundEmoji::Custom(Snowflake(777))),
        },
    );
    let (id, req) = requests(&effects)[0];
    assert!(
        matches!(
            req,
            ApiRequest::CreateSound {
                volume: Some(volume),
                emoji_id: Some(Snowflake(777)),
                emoji_name: None,
                ..
            } if (*volume - 1.0).abs() < f64::EPSILON
        ),
        "{req:?}"
    );

    // The answer ends the upload; the sound joins a loaded list.
    open_and_load(&mut app, &[]);
    let _ = id;
    api(
        &mut app,
        ApiResult::SoundCreated(Box::new(sound(FORKED, 950, "loud"))),
    );
    assert_eq!(app.voice.soundboard.upload, UploadState::Idle);
    assert_eq!(
        sound_ids(&app.voice.soundboard.by_guild[&FORKED].sounds),
        [Snowflake(950), AIRHORN, TROMBONE]
    );

    // At most 200 sounds per guild, as far as the loaded list tells.
    assert_eq!(MAX_GUILD_SOUNDS, 200);
    let many: Vec<SoundboardSound> = (1..=200).map(|id| sound(FORKED, id, "filler")).collect();
    api(
        &mut app,
        ApiResult::GuildSounds {
            guild_id: FORKED,
            sounds: many,
        },
    );
    let effects = user(&mut app, upload(FORKED, "one more", mp3()));
    assert!(requests(&effects).is_empty(), "{effects:?}");
    assert_eq!(
        app.voice.soundboard.upload,
        UploadState::Failed(UploadError::TooManySounds)
    );

    // Renaming follows the same rule for the name.
    let rename = |name: &str| UserAction::RenameSound {
        guild_id: FORKED,
        sound_id: Snowflake(3),
        name: name.to_owned(),
    };
    assert!(requests(&user(&mut app, rename("x"))).is_empty());
    let effects = user(&mut app, rename(" filler three "));
    match requests(&effects).as_slice() {
        [
            (
                _,
                ApiRequest::UpdateSound {
                    guild_id: FORKED,
                    sound_id: Snowflake(3),
                    changes,
                },
            ),
        ] => {
            assert_eq!(changes.name.as_deref(), Some("filler three"));
            assert_eq!(changes.volume, None);
            assert_eq!(changes.emoji_id, None);
            assert_eq!(changes.emoji_name, None);
        }
        other => panic!("expected UpdateSound, got {other:?}"),
    }
    api(
        &mut app,
        ApiResult::SoundUpdated(Box::new(sound(FORKED, 3, "filler three"))),
    );
    assert_eq!(
        app.voice.soundboard.by_guild[&FORKED].sounds[2].name,
        "filler three"
    );

    // Deleting asks the server; the answer (like the dispatch) removes the sound.
    let effects = user(
        &mut app,
        UserAction::DeleteSound {
            guild_id: FORKED,
            sound_id: Snowflake(3),
        },
    );
    assert!(matches!(
        requests(&effects).as_slice(),
        [(
            _,
            ApiRequest::DeleteSound {
                guild_id: FORKED,
                sound_id: Snowflake(3),
            }
        )]
    ));
    api(
        &mut app,
        ApiResult::SoundDeleted {
            guild_id: FORKED,
            sound_id: Snowflake(3),
        },
    );
    assert_eq!(app.voice.soundboard.by_guild[&FORKED].sounds.len(), 199);
    // Room again.
    assert_eq!(
        requests(&user(&mut app, upload(FORKED, "one more", mp3()))).len(),
        1
    );
}

fn entrance_key() -> String {
    format!("entrance:{TA_DA_HASH}")
}

/// `d` of the `ENTRANCE_SOUND_PLAY` fixture, for another user.
fn entrance_of(user: Snowflake) -> Value {
    let mut d = payload(ENTRANCE_PLAY);
    d["user_id"] = json!(user.0.to_string());
    d
}

#[test]
fn entrance_sound_posted_after_connect_and_played_after_join_chime() {
    // Once the room is joined, the user's entrance sounds are looked up…
    let mut app = logged_in_app();
    let effects = connect(&mut app);
    let asked = requests(&effects);
    assert!(
        matches!(asked.as_slice(), [(_, ApiRequest::FetchEntranceSounds)]),
        "{effects:?}"
    );
    // …and the one selected for this guild is posted to the channel.
    let effects = api(
        &mut app,
        ApiResult::EntranceSounds(serde_json::from_str(ENTRANCE_SOUNDS).expect("fixture")),
    );
    assert!(
        matches!(
            requests(&effects).as_slice(),
            [(
                _,
                ApiRequest::PostEntranceSound {
                    channel_id: HANGOUT,
                    sound_id: TA_DA,
                }
            )]
        ),
        "{effects:?}"
    );
    assert!(api(&mut app, ApiResult::EntranceSoundPosted).is_empty());

    // The room coming back is not another entrance.
    assert!(requests(&room(&mut app, VoiceEvent::Reconnecting)).is_empty());
    assert!(requests(&room(&mut app, VoiceEvent::Reconnected)).is_empty());
    // Nor is a fresh token for the same channel.
    dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    );
    assert!(requests(&room(&mut app, VoiceEvent::Connected)).is_empty());

    // Joining again is.
    user(&mut app, UserAction::LeaveVoice);
    let effects = connect(&mut app);
    assert!(
        matches!(
            requests(&effects).as_slice(),
            [(_, ApiRequest::FetchEntranceSounds)]
        ),
        "{effects:?}"
    );

    // The selection falls back from the guild to "guilds" to "global"; a selection of a
    // sound that is not in the library counts for nothing, and without any nothing is
    // posted.
    let library = |selections: Value| {
        let mut library: Value = serde_json::from_str(ENTRANCE_SOUNDS).expect("fixture");
        library["selections"] = selections;
        ApiResult::EntranceSounds(serde_json::from_value(library).expect("a library"))
    };
    let posted = |selections: Value| -> Option<Snowflake> {
        let mut app = logged_in_app();
        connect(&mut app);
        let effects = api(&mut app, library(selections));
        requests(&effects)
            .into_iter()
            .find_map(|(_, req)| match req {
                ApiRequest::PostEntranceSound {
                    channel_id: HANGOUT,
                    sound_id,
                } => Some(*sound_id),
                _ => None,
            })
    };
    let ta_da = TA_DA.0.to_string();
    assert_eq!(
        posted(json!([{"scope_id": "global", "sound_id": ta_da}])),
        Some(TA_DA)
    );
    assert_eq!(
        posted(json!([
            {"scope_id": "global", "sound_id": "5"},
            {"scope_id": "guilds", "sound_id": ta_da},
        ])),
        Some(TA_DA)
    );
    assert_eq!(
        posted(json!([
            {"scope_id": format!("guild:{}", FORKED.0), "sound_id": "5"},
            {"scope_id": "guilds", "sound_id": ta_da},
        ])),
        Some(TA_DA)
    );
    assert_eq!(
        posted(json!([{"scope_id": "dms", "sound_id": ta_da}])),
        None
    );
    assert_eq!(
        posted(json!([{"scope_id": format!("guild:{}", SECOND.0), "sound_id": ta_da}])),
        None
    );
    assert_eq!(posted(json!([])), None);

    // A library that arrives after the room was left posts nothing.
    let mut app = logged_in_app();
    connect(&mut app);
    user(&mut app, UserAction::LeaveVoice);
    let effects = api(
        &mut app,
        ApiResult::EntranceSounds(serde_json::from_str(ENTRANCE_SOUNDS).expect("fixture")),
    );
    assert!(requests(&effects).is_empty(), "{effects:?}");

    // Someone else's entrance sound usually arrives before their voice state: it waits for
    // their join and plays then, in place of the join sound (#781; the original plays
    // both).
    let mut app = connected_app();
    let effects = dispatch(&mut app, "ENTRANCE_SOUND_PLAY", entrance_of(ADA));
    assert!(requests(&effects).is_empty(), "{effects:?}");
    assert_eq!(ENTRANCE_CHIME_DEADLINE, Duration::from_millis(1500));
    timer_of(&effects, ENTRANCE_CHIME_DEADLINE);
    let effects = state_update(&mut app, state_json(Some(HANGOUT), ADA, ADAS));
    assert_eq!(join_chimes(&effects), 0, "{effects:?}");
    let fetched = fetches(&effects);
    assert_eq!(fetched[0].2, entrance_key());
    assert!(fetched[0].1.ends_with(&format!("{TA_DA_HASH}.mp3")));

    // It plays at the output volume and marks the user as speaking for its duration.
    set(&mut app, VoiceSettingChange::OutputVolume(50));
    let effects = api(&mut app, media(&entrance_key()));
    let played = clips(&effects);
    assert_eq!(played.len(), 1, "{effects:?}");
    assert_eq!(played[0].0.key, entrance_key());
    assert_eq!(played[0].0.content_type.as_deref(), Some("audio/mpeg"));
    assert!(approx(played[0].1, 0.5), "{}", played[0].1);
    timer_of(&effects, Duration::from_millis(2400 + 80));
    room(
        &mut app,
        VoiceEvent::ParticipantJoined {
            identity: format!("user_{}_{ADAS}", ADA.0),
        },
    );
    assert!(is_speaking(&app, ADA));
    finished(&mut app, played[0].2);
    assert!(!is_speaking(&app, ADA));

    // One that arrives after the join plays at once.
    let effects = dispatch(&mut app, "ENTRANCE_SOUND_PLAY", entrance_of(ADA));
    assert_eq!(fetches(&effects).len(), 1, "{effects:?}");
    assert!(timers(&effects).is_empty(), "{effects:?}");

    // Without a join within 1500 ms it is dropped.
    let effects = dispatch(&mut app, "ENTRANCE_SOUND_PLAY", entrance_of(BOB));
    let deadline = timer_of(&effects, ENTRANCE_CHIME_DEADLINE);
    timer(&mut app, deadline);
    let effects = state_update(&mut app, state_json(Some(HANGOUT), BOB, BOBS));
    assert!(requests(&effects).is_empty(), "{effects:?}");

    // A join of another channel is not the one it waits for.
    let mut app = connected_app();
    dispatch(&mut app, "ENTRANCE_SOUND_PLAY", entrance_of(BOB));
    let effects = state_update(&mut app, state_json(Some(STAGE), BOB, BOBS));
    assert!(requests(&effects).is_empty(), "{effects:?}");
    let effects = state_update(&mut app, state_json(Some(HANGOUT), BOB, BOBS));
    assert_eq!(fetches(&effects).len(), 1, "{effects:?}");

    // Deafened, nothing is played; nor for another channel, nor out of voice.
    let mut app = connected_app();
    state_update(&mut app, state_json(Some(HANGOUT), ADA, ADAS));
    user(&mut app, UserAction::ToggleSelfDeaf);
    let effects = dispatch(&mut app, "ENTRANCE_SOUND_PLAY", entrance_of(ADA));
    assert!(requests(&effects).is_empty(), "{effects:?}");
    user(&mut app, UserAction::ToggleSelfDeaf);
    let mut elsewhere = entrance_of(ADA);
    elsewhere["channel_id"] = json!(STAGE.0.to_string());
    let effects = dispatch(&mut app, "ENTRANCE_SOUND_PLAY", elsewhere);
    assert!(effects.is_empty(), "{effects:?}");
    user(&mut app, UserAction::LeaveVoice);
    let effects = dispatch(&mut app, "ENTRANCE_SOUND_PLAY", entrance_of(ADA));
    assert!(effects.is_empty(), "{effects:?}");
}

// ---------------------------------------------------------------------------------------
// #781: the join sound gives way to an entrance sound (a deliberate divergence: the
// original plays both, the entrance sound over the join sound).
// ---------------------------------------------------------------------------------------

/// How many `user-join` chimes the effects play.
fn join_chimes(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|effect| {
            matches!(
                effect,
                Effect::Audio(AudioCommand::PlayChime(Chime::UserJoin))
            )
        })
        .count()
}

/// How many `user-join` chimes the effects stop.
fn join_chime_stops(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|effect| {
            matches!(
                effect,
                Effect::Audio(AudioCommand::StopChime(Chime::UserJoin))
            )
        })
        .count()
}

#[test]
fn entrance_sound_known_before_the_join_replaces_the_join_chime() {
    let mut app = connected_app();
    let effects = dispatch(&mut app, "ENTRANCE_SOUND_PLAY", entrance_of(ADA));
    assert_eq!(join_chimes(&effects), 0, "{effects:?}");
    let effects = state_update(&mut app, state_json(Some(HANGOUT), ADA, ADAS));
    assert_eq!(join_chimes(&effects), 0, "no join sound: {effects:?}");
    assert_eq!(join_chime_stops(&effects), 0, "{effects:?}");
    let fetched = fetches(&effects);
    assert_eq!(fetched.len(), 1, "{effects:?}");
    assert_eq!(fetched[0].2, entrance_key());
    let effects = api(&mut app, media(&entrance_key()));
    assert_eq!(
        clips(&effects).len(),
        1,
        "the entrance sound plays: {effects:?}"
    );

    // Leaving still plays the leave sound.
    let effects = state_update(&mut app, state_json(None, ADA, ADAS));
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Audio(AudioCommand::PlayChime(Chime::UserLeave))
        )),
        "{effects:?}"
    );

    // An entrance sound that gave up waiting (no join within the deadline) takes nothing
    // away from a later join.
    let effects = dispatch(&mut app, "ENTRANCE_SOUND_PLAY", entrance_of(BOB));
    let deadline = timer_of(&effects, ENTRANCE_CHIME_DEADLINE);
    timer(&mut app, deadline);
    let effects = state_update(&mut app, state_json(Some(HANGOUT), BOB, BOBS));
    assert_eq!(join_chimes(&effects), 1, "{effects:?}");

    // Nor does one waiting for a join of another channel.
    let mut app = connected_app();
    let mut elsewhere = entrance_of(BOB);
    elsewhere["channel_id"] = json!(STAGE.0.to_string());
    dispatch(&mut app, "ENTRANCE_SOUND_PLAY", elsewhere);
    let effects = state_update(&mut app, state_json(Some(HANGOUT), BOB, BOBS));
    assert_eq!(join_chimes(&effects), 1, "{effects:?}");

    // Nor one without a file to play.
    let mut app = connected_app();
    let mut silent = entrance_of(ADA);
    silent["url"] = json!("");
    dispatch(&mut app, "ENTRANCE_SOUND_PLAY", silent);
    let effects = state_update(&mut app, state_json(Some(HANGOUT), ADA, ADAS));
    assert_eq!(join_chimes(&effects), 1, "{effects:?}");
}

#[test]
fn entrance_sound_after_the_join_stops_the_join_chime() {
    let mut app = connected_app();
    let effects = state_update(&mut app, state_json(Some(HANGOUT), ADA, ADAS));
    assert_eq!(join_chimes(&effects), 1, "{effects:?}");
    let window = timer_of(&effects, JOIN_CHIME_WINDOW);

    let effects = dispatch(&mut app, "ENTRANCE_SOUND_PLAY", entrance_of(ADA));
    assert_eq!(
        join_chime_stops(&effects),
        1,
        "the join sound stops: {effects:?}"
    );
    assert_eq!(join_chimes(&effects), 0, "{effects:?}");
    let fetched = fetches(&effects);
    assert_eq!(fetched.len(), 1, "{effects:?}");
    assert_eq!(fetched[0].2, entrance_key());
    let effects = api(&mut app, media(&entrance_key()));
    assert_eq!(
        clips(&effects).len(),
        1,
        "the entrance sound plays: {effects:?}"
    );

    // Long after the join (its window is over) there is no join sound left to stop: the
    // entrance sound just plays.
    timer(&mut app, window);
    let effects = dispatch(&mut app, "ENTRANCE_SOUND_PLAY", entrance_of(ADA));
    assert_eq!(join_chime_stops(&effects), 0, "{effects:?}");
    assert_eq!(fetches(&effects).len(), 1, "{effects:?}");

    // The entrance sound of someone who joined a while ago does not stop the join sound
    // of somebody else who just joined.
    let mut app = connected_app();
    let effects = state_update(&mut app, state_json(Some(HANGOUT), ADA, ADAS));
    timer(&mut app, timer_of(&effects, JOIN_CHIME_WINDOW));
    let effects = state_update(&mut app, state_json(Some(HANGOUT), BOB, BOBS));
    assert_eq!(join_chimes(&effects), 1);
    let effects = dispatch(&mut app, "ENTRANCE_SOUND_PLAY", entrance_of(ADA));
    assert_eq!(join_chime_stops(&effects), 0, "{effects:?}");
}

#[test]
fn join_without_an_entrance_sound_chimes_at_once_as_before() {
    let mut app = connected_app();
    let effects = state_update(&mut app, state_json(Some(HANGOUT), BOB, BOBS));
    assert_eq!(join_chimes(&effects), 1, "{effects:?}");
    assert_eq!(join_chime_stops(&effects), 0, "{effects:?}");
    // Nothing held back: the only timer is the duplicate window it always had.
    let scheduled = timers(&effects);
    assert_eq!(scheduled.len(), 1, "{effects:?}");
    assert_eq!(scheduled[0].1, JOIN_CHIME_WINDOW);
    // And while someone else's entrance sound waits for them, too.
    let mut app = connected_app();
    dispatch(&mut app, "ENTRANCE_SOUND_PLAY", entrance_of(ADA));
    let effects = state_update(&mut app, state_json(Some(HANGOUT), BOB, BOBS));
    assert_eq!(join_chimes(&effects), 1, "{effects:?}");
    let effects = state_update(&mut app, state_json(Some(HANGOUT), ADA, ADAS));
    assert_eq!(join_chimes(&effects), 0, "{effects:?}");
}

#[test]
fn join_chime_plays_when_the_entrance_sound_is_not_heard() {
    // Muted for this user: their join sounds as for anyone, before or after the event.
    let mut app = connected_app();
    user(
        &mut app,
        UserAction::SetEntranceListenerMute {
            user_id: ADA,
            muted: true,
        },
    );
    dispatch(&mut app, "ENTRANCE_SOUND_PLAY", entrance_of(ADA));
    let effects = state_update(&mut app, state_json(Some(HANGOUT), ADA, ADAS));
    assert_eq!(join_chimes(&effects), 1, "{effects:?}");
    assert!(requests(&effects).is_empty(), "{effects:?}");
    let effects = dispatch(&mut app, "ENTRANCE_SOUND_PLAY", entrance_of(ADA));
    assert_eq!(join_chime_stops(&effects), 0, "{effects:?}");

    let mut app = connected_app();
    user(
        &mut app,
        UserAction::SetEntranceListenerMute {
            user_id: ADA,
            muted: true,
        },
    );
    let effects = state_update(&mut app, state_json(Some(HANGOUT), ADA, ADAS));
    assert_eq!(join_chimes(&effects), 1, "{effects:?}");
    let effects = dispatch(&mut app, "ENTRANCE_SOUND_PLAY", entrance_of(ADA));
    assert_eq!(join_chime_stops(&effects), 0, "{effects:?}");

    // Deafened: the join sound plays (as the original does), the entrance sound does not.
    let mut app = connected_app();
    user(&mut app, UserAction::ToggleSelfDeaf);
    dispatch(&mut app, "ENTRANCE_SOUND_PLAY", entrance_of(ADA));
    let effects = state_update(&mut app, state_json(Some(HANGOUT), ADA, ADAS));
    assert_eq!(join_chimes(&effects), 1, "{effects:?}");
    let effects = dispatch(&mut app, "ENTRANCE_SOUND_PLAY", entrance_of(ADA));
    assert_eq!(join_chime_stops(&effects), 0, "{effects:?}");
}

#[test]
fn own_join_chime_is_unchanged() {
    // The joiner hears their own join sound when the room is joined, as before…
    let mut app = logged_in_app();
    let effects = connect(&mut app);
    assert_eq!(join_chimes(&effects), 1, "{effects:?}");
    // …and an entrance sound announced for them does not stop it.
    let effects = dispatch(&mut app, "ENTRANCE_SOUND_PLAY", entrance_of(CHARLIE));
    assert_eq!(join_chime_stops(&effects), 0, "{effects:?}");
}

// ---------------------------------------------------------------------------------------
// Text chat 56: preview, live cooldown, managing any guild's sounds, editing.
// ---------------------------------------------------------------------------------------

fn trombone_key() -> String {
    let url = fixture_sounds()
        .into_iter()
        .find(|sound| sound.sound_id == TROMBONE)
        .and_then(|sound| sound.url)
        .expect("the trombone's url");
    format!("soundboard:{}:{}:{url}", FORKED.0, TROMBONE.0)
}

fn preview(sound_id: Snowflake, volume: Option<f64>) -> UserAction {
    UserAction::PreviewSound {
        guild_id: Some(FORKED),
        sound_id,
        volume,
    }
}

/// The tags of every `StopClip` among the effects, in order.
fn stops(effects: &[Effect]) -> Vec<ClipTag> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Audio(AudioCommand::StopClip(tag)) => Some(*tag),
            _ => None,
        })
        .collect()
}

/// `(key, bytes, content type, gain, tag)` of every `PlayClipBytes` among the effects.
fn local_clips(effects: &[Effect]) -> Vec<(String, SoundBytes, String, f32, ClipTag)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Audio(AudioCommand::PlayClipBytes {
                key,
                bytes,
                content_type,
                gain,
                tag,
            }) => Some((
                key.clone(),
                bytes.clone(),
                content_type.clone(),
                *gain,
                *tag,
            )),
            _ => None,
        })
        .collect()
}

/// The guild sounds of "Forked" from the fixture, put in without opening the soundboard.
fn load_forked_sounds(app: &mut App) {
    api(
        app,
        ApiResult::GuildSounds {
            guild_id: FORKED,
            sounds: fixture_sounds(),
        },
    );
}

#[test]
fn preview_fetches_then_plays_at_soundboard_gain() {
    let mut app = connected_app();
    open_and_load(&mut app, &[]);
    set(&mut app, VoiceSettingChange::SoundboardVolume(50));
    set(&mut app, VoiceSettingChange::OutputVolume(150));

    let effects = user(&mut app, preview(AIRHORN, None));
    let fetched = fetches(&effects);
    assert_eq!(fetched.len(), 1, "{effects:?}");
    assert_eq!(fetched[0].1, AIRHORN_URL);
    assert_eq!(
        fetched[0].2,
        airhorn_key(),
        "the key playing the sound uses"
    );
    assert!(clips(&effects).is_empty());
    assert!(!app.voice.soundboard.previewing);

    let effects = api(&mut app, media(&airhorn_key()));
    let played = clips(&effects);
    assert_eq!(played.len(), 1, "{effects:?}");
    assert_eq!(played[0].0.key, airhorn_key());
    assert_eq!(played[0].0.content_type.as_deref(), Some("audio/mpeg"));
    assert!(approx(played[0].1, soundboard_gain(0.8, 50, 150)));
    assert_eq!(played[0].2, PREVIEW_CLIP_TAG);
    assert!(app.voice.soundboard.previewing);

    finished(&mut app, PREVIEW_CLIP_TAG);
    assert!(!app.voice.soundboard.previewing);

    // A sound the store does not know is not previewed.
    assert!(user(&mut app, preview(Snowflake(5), None)).is_empty());
}

#[test]
fn preview_plays_with_soundboard_sounds_off_and_outside_a_call() {
    let mut app = logged_in_app();
    load_forked_sounds(&mut app);
    set(&mut app, VoiceSettingChange::SoundboardSoundsEnabled(false));
    // The airhorn's creator is muted for this listener: auditioning ignores that too.
    user(
        &mut app,
        UserAction::SetSoundboardMute {
            user_id: ADA,
            muted: true,
        },
    );

    let effects = user(&mut app, preview(AIRHORN, None));
    assert_eq!(fetches(&effects).len(), 1, "{effects:?}");
    let effects = api(&mut app, media(&airhorn_key()));
    let played = clips(&effects);
    assert_eq!(played.len(), 1, "{effects:?}");
    assert_eq!(played[0].2, PREVIEW_CLIP_TAG);
    assert!(app.voice.soundboard.previewing);
}

#[test]
fn preview_uses_the_given_volume() {
    let mut app = connected_app();
    open_and_load(&mut app, &[]);
    user(&mut app, preview(AIRHORN, Some(0.25)));
    let effects = api(&mut app, media(&airhorn_key()));
    let played = clips(&effects);
    assert_eq!(played.len(), 1, "{effects:?}");
    let settings = &app.machine.voice.settings;
    assert!(approx(
        played[0].1,
        soundboard_gain(0.25, settings.soundboard_volume, settings.output_volume)
    ));
}

#[test]
fn preview_marks_nobody_speaking_and_shows_no_effect() {
    let mut app = connected_app();
    open_and_load(&mut app, &[]);
    user(&mut app, preview(AIRHORN, None));
    let effects = api(&mut app, media(&airhorn_key()));
    assert_eq!(clips(&effects).len(), 1);
    assert!(timers(&effects).is_empty(), "no speaking mark: {effects:?}");
    assert!(!app.voice.soundboard.is_sounding(CHARLIE));
    assert!(!app.voice.soundboard.is_sounding(ADA));
    assert!(!is_speaking(&app, CHARLIE));
    assert!(active_effects(&app).is_empty());
}

#[test]
fn new_preview_replaces_the_old_one() {
    let mut app = connected_app();
    open_and_load(&mut app, &[]);

    // A preview whose file has not arrived yet is dropped by the next one.
    user(&mut app, preview(AIRHORN, None));
    let effects = user(&mut app, preview(TROMBONE, None));
    assert_eq!(fetches(&effects).len(), 1, "{effects:?}");
    assert!(clips(&api(&mut app, media(&airhorn_key()))).is_empty());
    let effects = api(&mut app, media(&trombone_key()));
    assert_eq!(clips(&effects).len(), 1, "{effects:?}");
    assert!(app.voice.soundboard.previewing);

    // One that plays is stopped before the next one starts.
    user(&mut app, preview(AIRHORN, None));
    let effects = api(&mut app, media(&airhorn_key()));
    let stop_at = effects
        .iter()
        .position(|effect| matches!(effect, Effect::Audio(AudioCommand::StopClip(_))))
        .expect("the old preview is stopped");
    let play_at = effects
        .iter()
        .position(|effect| matches!(effect, Effect::Audio(AudioCommand::PlayClip { .. })))
        .expect("the new preview plays");
    assert!(stop_at < play_at, "{effects:?}");
    assert_eq!(stops(&effects), [PREVIEW_CLIP_TAG]);
    // The end of the stopped one does not end the new one.
    finished(&mut app, PREVIEW_CLIP_TAG);
    assert!(app.voice.soundboard.previewing);
    finished(&mut app, PREVIEW_CLIP_TAG);
    assert!(!app.voice.soundboard.previewing);
}

#[test]
fn local_preview_plays_bytes_under_a_fresh_key() {
    let mut app = logged_in_app();
    set(&mut app, VoiceSettingChange::SoundboardVolume(80));
    let local = || UserAction::PreviewLocalSound {
        bytes: SoundBytes::from(mp3()),
        content_type: "audio/mpeg".to_owned(),
        volume: 0.5,
    };

    let effects = user(&mut app, local());
    let played = local_clips(&effects);
    assert_eq!(played.len(), 1, "{effects:?}");
    let (first_key, bytes, content_type, gain, tag) = played[0].clone();
    assert!(first_key.starts_with("local:"), "{first_key}");
    assert_eq!(bytes.as_slice(), mp3().as_slice());
    assert_eq!(content_type, "audio/mpeg");
    let output = app.machine.voice.settings.output_volume;
    assert!(approx(gain, soundboard_gain(0.5, 80, output)));
    assert_eq!(tag, PREVIEW_CLIP_TAG);
    assert!(requests(&effects).is_empty(), "nothing is fetched");
    assert!(app.voice.soundboard.previewing);

    let effects = user(&mut app, local());
    let played = local_clips(&effects);
    assert_eq!(played.len(), 1, "{effects:?}");
    assert_ne!(played[0].0, first_key, "a fresh key each time");
    assert_eq!(stops(&effects), [PREVIEW_CLIP_TAG], "the old preview stops");
}

#[test]
fn stop_preview_stops_the_preview_tag_only() {
    let mut app = connected_app();
    open_and_load(&mut app, &[]);
    let effects = airhorn_plays(&mut app);
    let ada_tag = clips(&effects)[0].2;
    assert_ne!(ada_tag, PREVIEW_CLIP_TAG);
    user(
        &mut app,
        UserAction::PreviewLocalSound {
            bytes: SoundBytes::from(mp3()),
            content_type: "audio/mpeg".to_owned(),
            volume: 1.0,
        },
    );
    assert!(app.voice.soundboard.previewing);

    let effects = user(&mut app, UserAction::StopPreview);
    assert!(
        matches!(
            effects.as_slice(),
            [Effect::Audio(AudioCommand::StopClip(PREVIEW_CLIP_TAG))]
        ),
        "{effects:?}"
    );
    assert!(!app.voice.soundboard.previewing);
    assert!(
        app.voice.soundboard.is_sounding(ADA),
        "Ada's sound plays on"
    );

    // A preview still being fetched is dropped by a stop.
    user(&mut app, preview(TROMBONE, None));
    user(&mut app, UserAction::StopPreview);
    assert!(clips(&api(&mut app, media(&trombone_key()))).is_empty());
    assert!(!app.voice.soundboard.previewing);
}

/// `Math.ceil(cooldownMs / 1000)`, as the picker shows it.
fn ceil_seconds(app: &App) -> Option<u128> {
    soundboard_picker(app)
        .cooldown
        .map(|left| left.as_millis().div_ceil(1000))
}

/// Plays the airhorn and has the send fail with `error`; the effects of the failure.
fn rate_limited(app: &mut App, error: CoreError) -> Vec<Effect> {
    let effects = user(
        app,
        UserAction::PlaySound {
            sound_id: AIRHORN,
            source_guild_id: Some(FORKED),
        },
    );
    let (id, _) = requests(&effects)[0];
    failed(app, id, error)
}

#[test]
fn cooldown_counts_down_in_whole_seconds() {
    let mut app = connected_app();
    let effects = rate_limited(
        &mut app,
        CoreError::RateLimited {
            retry_after: Duration::from_millis(2400),
        },
    );
    let end = timer_of(&effects, Duration::from_millis(2400));
    let tick = timer_of(&effects, Duration::from_millis(400));
    let cooldown = app.voice.soundboard.cooldown_until.expect("a cooldown");
    assert_eq!(cooldown.timer, end);
    assert_eq!(cooldown.tick, tick);
    assert_eq!(cooldown.duration, Duration::from_millis(2400));
    assert_eq!(cooldown.remaining, Duration::from_millis(2400));
    assert_eq!(
        soundboard_picker(&app).cooldown,
        Some(Duration::from_millis(2400))
    );
    assert_eq!(ceil_seconds(&app), Some(3));

    let effects = timer(&mut app, tick);
    let tick = timer_of(&effects, Duration::from_secs(1));
    assert_eq!(
        soundboard_picker(&app).cooldown,
        Some(Duration::from_millis(2000))
    );
    assert_eq!(ceil_seconds(&app), Some(2));

    let effects = timer(&mut app, tick);
    assert_eq!(
        soundboard_picker(&app).cooldown,
        Some(Duration::from_millis(1000))
    );
    assert_eq!(ceil_seconds(&app), Some(1));
    // The last second ends with the cooldown itself.
    assert!(timers(&effects).is_empty(), "{effects:?}");
    assert_eq!(
        soundboard_picker(&app).blocked,
        Some(SoundboardBlock::Cooldown)
    );

    timer(&mut app, end);
    assert_eq!(soundboard_picker(&app).cooldown, None);
    assert_eq!(soundboard_picker(&app).blocked, None);
}

#[test]
fn cooldown_fallback_counts_down_from_two_seconds() {
    let mut app = connected_app();
    let effects = rate_limited(
        &mut app,
        CoreError::Http {
            status: 429,
            code: None,
            message: "Too Many Requests".to_owned(),
        },
    );
    let end = timer_of(&effects, SEND_COOLDOWN_FALLBACK);
    let tick = timer_of(&effects, Duration::from_secs(1));
    assert_eq!(
        soundboard_picker(&app).cooldown,
        Some(SEND_COOLDOWN_FALLBACK)
    );
    assert_eq!(ceil_seconds(&app), Some(2));
    let effects = timer(&mut app, tick);
    assert!(timers(&effects).is_empty(), "{effects:?}");
    assert_eq!(ceil_seconds(&app), Some(1));
    timer(&mut app, end);
    assert_eq!(app.voice.soundboard.cooldown_until, None);
}

#[test]
fn cooldown_end_unblocks_and_stops_ticking() {
    let mut app = connected_app();
    let effects = rate_limited(
        &mut app,
        CoreError::RateLimited {
            retry_after: Duration::from_millis(3500),
        },
    );
    let end = timer_of(&effects, Duration::from_millis(3500));
    let tick = timer_of(&effects, Duration::from_millis(500));
    timer(&mut app, end);
    assert_eq!(app.voice.soundboard.cooldown_until, None);
    assert_eq!(soundboard_picker(&app).blocked, None);
    // A tick that was already on its way changes nothing and schedules no other.
    let effects = timer(&mut app, tick);
    assert!(timers(&effects).is_empty(), "{effects:?}");
    assert_eq!(soundboard_picker(&app).cooldown, None);
    assert_eq!(
        requests(&user(
            &mut app,
            UserAction::PlaySound {
                sound_id: AIRHORN,
                source_guild_id: Some(FORKED),
            },
        ))
        .len(),
        1
    );
}

/// The `READY` fixture with "Forked" owned by Ada and Charlie holding exactly the role
/// `role` (by id) besides `@everyone`, whose permissions are `everyone`; the role
/// "Moderators" gets `moderators`.
fn ready_with_roles(everyone: Permissions, moderators: Permissions) -> Value {
    const MODERATORS: &str = "1554245932155928576";
    let mut ready = ready_as_plain_member(everyone);
    let forked = ready["guilds"]
        .as_array_mut()
        .expect("guilds")
        .iter_mut()
        .find(|guild| guild["id"] == json!(FORKED.0.to_string()))
        .expect("Forked");
    for role in forked["roles"].as_array_mut().expect("roles") {
        if role["id"] == json!(MODERATORS) {
            role["permissions"] = json!(moderators.bits().to_string());
        }
    }
    for member in forked["members"].as_array_mut().expect("members") {
        if member["user"]["id"] == json!(CHARLIE.0.to_string()) {
            member["roles"] = json!([MODERATORS]);
        }
    }
    ready
}

/// The second guild ("guild_create.json", Ada's) with `@everyone` holding `everyone`.
fn second_guild_with(everyone: Permissions) -> Value {
    let mut guild = payload(GUILD_CREATE);
    for role in guild["roles"].as_array_mut().expect("roles") {
        if role["id"] == json!(SECOND.0.to_string()) {
            role["permissions"] = json!(everyone.bits().to_string());
        }
    }
    guild
}

/// An app logged in with `ready` (settings loaded).
fn app_with(ready: Value) -> App {
    let mut app = new_app();
    load(&mut app, fresh_settings());
    log_in_with(&mut app, ready);
    app
}

#[test]
fn guild_permissions_owner_admin_roles_and_unknown() {
    // The owner has everything.
    let app = logged_in_app();
    assert_eq!(
        app.guilds.guild_permissions(CHARLIE, FORKED),
        Permissions::all()
    );
    // `@everyone` and the member's roles together; no channel overwrites.
    let app = app_with(ready_with_roles(
        Permissions::VIEW_CHANNEL,
        Permissions::CREATE_EXPRESSIONS,
    ));
    assert_eq!(
        app.guilds.guild_permissions(CHARLIE, FORKED),
        Permissions::VIEW_CHANNEL | Permissions::CREATE_EXPRESSIONS
    );
    // Ada owns it now.
    assert_eq!(
        app.guilds.guild_permissions(ADA, FORKED),
        Permissions::all()
    );
    // Someone without a member record gets `@everyone`.
    assert_eq!(
        app.guilds.guild_permissions(BOB, FORKED),
        Permissions::VIEW_CHANNEL
    );
    // An administrator role gives everything.
    let app = app_with(ready_with_roles(
        Permissions::VIEW_CHANNEL,
        Permissions::ADMINISTRATOR,
    ));
    assert_eq!(
        app.guilds.guild_permissions(CHARLIE, FORKED),
        Permissions::all()
    );
    // A guild the client does not know: nothing.
    assert_eq!(
        app.guilds.guild_permissions(CHARLIE, ELSEWHERE),
        Permissions::empty()
    );
}

#[test]
fn manager_can_edit_sounds_of_another_guild() {
    let mut app = logged_in_app();
    dispatch(
        &mut app,
        "GUILD_CREATE",
        second_guild_with(Permissions::VIEW_CHANNEL | Permissions::MANAGE_EXPRESSIONS),
    );
    // In a call of "Forked", not of the second guild.
    connect(&mut app);
    let theirs = sound(SECOND, 900, "bell");
    api(
        &mut app,
        ApiResult::GuildSounds {
            guild_id: SECOND,
            sounds: vec![theirs.clone()],
        },
    );
    assert!(can_manage_sound(&app, SECOND, theirs.sound_id));

    let effects = user(
        &mut app,
        UserAction::EditSound {
            guild_id: SECOND,
            sound_id: theirs.sound_id,
            name: "big bell".to_owned(),
            volume: theirs.volume,
            emoji: None,
        },
    );
    match requests(&effects).as_slice() {
        [
            (
                _,
                ApiRequest::UpdateSound {
                    guild_id,
                    sound_id,
                    changes,
                },
            ),
        ] => {
            assert_eq!(*guild_id, SECOND);
            assert_eq!(*sound_id, theirs.sound_id);
            assert_eq!(changes.name.as_deref(), Some("big bell"));
        }
        other => panic!("{other:?}"),
    }

    // Without the permission there, no.
    let mut app = logged_in_app();
    dispatch(&mut app, "GUILD_CREATE", payload(GUILD_CREATE));
    api(
        &mut app,
        ApiResult::GuildSounds {
            guild_id: SECOND,
            sounds: vec![theirs.clone()],
        },
    );
    assert!(!can_manage_sound(&app, SECOND, theirs.sound_id));
}

#[test]
fn creator_can_edit_only_own_sounds_with_create_expressions() {
    // Charlie created the trombone, Ada the airhorn.
    let mut app = app_with(ready_as_plain_member(
        Permissions::VIEW_CHANNEL | Permissions::CREATE_EXPRESSIONS,
    ));
    load_forked_sounds(&mut app);
    assert!(can_manage_sound(&app, FORKED, TROMBONE));
    assert!(!can_manage_sound(&app, FORKED, AIRHORN));

    let mut app = app_with(ready_as_plain_member(Permissions::VIEW_CHANNEL));
    load_forked_sounds(&mut app);
    assert!(!can_manage_sound(&app, FORKED, TROMBONE));
    assert!(!can_manage_sound(&app, FORKED, AIRHORN));

    let mut app = app_with(ready_as_plain_member(
        Permissions::VIEW_CHANNEL | Permissions::MANAGE_EXPRESSIONS,
    ));
    load_forked_sounds(&mut app);
    assert!(can_manage_sound(&app, FORKED, TROMBONE));
    assert!(can_manage_sound(&app, FORKED, AIRHORN));
    // A sound the store does not know cannot be managed.
    assert!(!can_manage_sound(&app, FORKED, Snowflake(5)));
}

#[test]
fn nobody_manages_default_sounds() {
    let mut app = logged_in_app();
    load_forked_sounds(&mut app);
    let quack: SoundboardSound = serde_json::from_value(json!({
        "sound_id": "1",
        "guild_id": null,
        "name": "quack",
        "volume": 1.0,
        "user_id": null,
        "available": true,
        "duration_ms": 620,
        "content_type": "audio/ogg",
        "url": "https://media.fluxer.test/default-sounds/1.ogg",
    }))
    .expect("a default sound");
    api(&mut app, ApiResult::DefaultSounds(vec![quack]));
    assert_eq!(app.voice.soundboard.defaults.len(), 1);
    // Even the owner of the guild, with every permission.
    assert!(!can_manage_sound(&app, FORKED, Snowflake(1)));
}

#[test]
fn can_upload_needs_create_or_manage_expressions() {
    let app = logged_in_app();
    assert!(can_upload_sound(&app, FORKED), "the owner");
    assert!(
        !can_upload_sound(&app, ELSEWHERE),
        "a guild Charlie is not in"
    );

    let app = app_with(ready_as_plain_member(Permissions::VIEW_CHANNEL));
    assert!(!can_upload_sound(&app, FORKED));
    let app = app_with(ready_as_plain_member(
        Permissions::VIEW_CHANNEL | Permissions::CREATE_EXPRESSIONS,
    ));
    assert!(can_upload_sound(&app, FORKED));
    let app = app_with(ready_as_plain_member(
        Permissions::VIEW_CHANNEL | Permissions::MANAGE_EXPRESSIONS,
    ));
    assert!(can_upload_sound(&app, FORKED));
}

fn edit(sound_id: Snowflake, name: &str, volume: f64, emoji: Option<SoundEmoji>) -> UserAction {
    UserAction::EditSound {
        guild_id: FORKED,
        sound_id,
        name: name.to_owned(),
        volume,
        emoji,
    }
}

/// The changes of the one `UpdateSound` among the effects.
fn update_of(effects: &[Effect]) -> UpdateSoundboardSoundRequest {
    match requests(effects).as_slice() {
        [(_, ApiRequest::UpdateSound { changes, .. })] => changes.clone(),
        other => panic!("one UpdateSound expected: {other:?}"),
    }
}

#[test]
fn edit_sends_only_changed_fields() {
    let mut app = logged_in_app();
    load_forked_sounds(&mut app);

    // The airhorn: "airhorn", 0.8, 📯. Only the volume changes.
    let unicode = || Some(SoundEmoji::Unicode("📯".to_owned()));
    let effects = user(&mut app, edit(AIRHORN, " airhorn ", 0.5, unicode()));
    assert_eq!(
        update_of(&effects),
        UpdateSoundboardSoundRequest {
            volume: Some(0.5),
            ..UpdateSoundboardSoundRequest::default()
        }
    );
    assert_eq!(
        app.voice.soundboard.edit,
        EditState::Saving { sound_id: AIRHORN }
    );

    // The name and the emoji, from Unicode to custom: both emoji fields are written.
    let custom = Snowflake(1_554_250_000_000_000_778);
    let effects = user(
        &mut app,
        edit(AIRHORN, "fog horn", 0.8, Some(SoundEmoji::Custom(custom))),
    );
    assert_eq!(
        update_of(&effects),
        UpdateSoundboardSoundRequest {
            name: Some("fog horn".to_owned()),
            emoji_id: Some(Some(custom)),
            emoji_name: Some(None),
            ..UpdateSoundboardSoundRequest::default()
        }
    );
}

#[test]
fn edit_clearing_the_emoji_sends_nulls() {
    let mut app = logged_in_app();
    load_forked_sounds(&mut app);
    // The trombone has a custom emoji.
    let effects = user(&mut app, edit(TROMBONE, "sad trombone", 1.0, None));
    let changes = update_of(&effects);
    assert_eq!(
        changes,
        UpdateSoundboardSoundRequest {
            emoji_id: Some(None),
            emoji_name: Some(None),
            ..UpdateSoundboardSoundRequest::default()
        }
    );
    let body = serde_json::to_value(&changes).expect("a body");
    assert_eq!(body, json!({"emoji_id": null, "emoji_name": null}));
}

#[test]
fn edit_with_invalid_name_sends_nothing() {
    let mut app = logged_in_app();
    load_forked_sounds(&mut app);
    for name in ["", "x", "  y  ", &"z".repeat(33)] {
        let effects = user(&mut app, edit(AIRHORN, name, 0.3, None));
        assert!(requests(&effects).is_empty(), "{name:?}: {effects:?}");
        assert_eq!(
            app.voice.soundboard.edit,
            EditState::Failed {
                sound_id: AIRHORN,
                error: UploadError::NameLength,
            },
            "{name:?}"
        );
    }
}

#[test]
fn edit_without_changes_sends_nothing() {
    let mut app = logged_in_app();
    load_forked_sounds(&mut app);
    let effects = user(
        &mut app,
        edit(
            AIRHORN,
            "airhorn",
            0.8,
            Some(SoundEmoji::Unicode("📯".to_owned())),
        ),
    );
    assert!(requests(&effects).is_empty(), "{effects:?}");
    assert_eq!(app.voice.soundboard.edit, EditState::Idle);
}

#[test]
fn edit_state_cleared_by_sound_updated() {
    let mut app = logged_in_app();
    load_forked_sounds(&mut app);
    let effects = user(&mut app, edit(AIRHORN, "fog horn", 0.8, None));
    assert_eq!(requests(&effects).len(), 1);
    assert_eq!(
        app.voice.soundboard.edit,
        EditState::Saving { sound_id: AIRHORN }
    );
    let mut updated = fixture_sounds()
        .into_iter()
        .find(|sound| sound.sound_id == AIRHORN)
        .expect("the airhorn");
    updated.name = "fog horn".to_owned();
    updated.emoji_name = None;
    api(&mut app, ApiResult::SoundUpdated(Box::new(updated)));
    assert_eq!(app.voice.soundboard.edit, EditState::Idle);
    assert_eq!(
        app.voice
            .soundboard
            .sound(Some(FORKED), AIRHORN)
            .map(|sound| sound.name.as_str()),
        Some("fog horn")
    );

    // A refusal keeps the dialog open with the server's words.
    let effects = user(&mut app, edit(AIRHORN, "air horn", 0.8, None));
    let (id, _) = requests(&effects)[0];
    failed(
        &mut app,
        id,
        CoreError::Http {
            status: 400,
            code: Some("INVALID_FORM_BODY".to_owned()),
            message: "Invalid form body".to_owned(),
        },
    );
    assert!(matches!(
        &app.voice.soundboard.edit,
        EditState::Failed {
            sound_id: AIRHORN,
            error: UploadError::Rejected(_),
        }
    ));
}

// One sound per user and the rate limit (#869), a deliberate divergence from the original.

/// Sets the store's clock to `millis` after an arbitrary start.
fn clock_at(app: &mut App, millis: i64) {
    let at = Timestamp::from_unix_millis(1_800_000_000_000 + millis).expect("a time");
    app.notif_settings.set_clock(Clock::Fixed(at));
}

/// `user` plays the airhorn in "Hangout".
fn airhorn_by(app: &mut App, user: Snowflake) -> Vec<Effect> {
    let mut d = payload(EFFECT_SEND);
    d["user_id"] = json!(user.0.to_string());
    dispatch(app, "VOICE_CHANNEL_EFFECT_SEND", d)
}

/// `user` plays the trombone in "Hangout".
fn trombone_by(app: &mut App, user: Snowflake) -> Vec<Effect> {
    let url = fixture_sounds()
        .into_iter()
        .find(|sound| sound.sound_id == TROMBONE)
        .and_then(|sound| sound.url)
        .expect("the trombone's url");
    let mut d = payload(EFFECT_SEND);
    d["user_id"] = json!(user.0.to_string());
    d["sound_id"] = json!(TROMBONE.0.to_string());
    d["url"] = json!(url);
    dispatch(app, "VOICE_CHANNEL_EFFECT_SEND", d)
}

/// `user`'s airhorn, its file arriving: the tag it plays under.
fn airhorn_tag(app: &mut App, user: Snowflake) -> ClipTag {
    airhorn_by(app, user);
    let effects = api(app, media(&airhorn_key()));
    let played = clips(&effects);
    assert_eq!(played.len(), 1, "{effects:?}");
    played[0].2
}

fn play_sound(app: &mut App) -> Vec<Effect> {
    user(
        app,
        UserAction::PlaySound {
            sound_id: AIRHORN,
            source_guild_id: Some(FORKED),
        },
    )
}

fn sends(effects: &[Effect]) -> usize {
    requests(effects)
        .iter()
        .filter(|(_, req)| matches!(req, ApiRequest::SendSound { .. }))
        .count()
}

#[test]
fn a_new_sound_stops_the_one_its_sender_still_plays() {
    let mut app = connected_app();
    clock_at(&mut app, 0);
    ada_enters(&mut app);
    let first = airhorn_tag(&mut app, ADA);

    // Ada's next sound stops her first at once, before its own file is there…
    let effects = trombone_by(&mut app, ADA);
    assert_eq!(stops(&effects), vec![first], "{effects:?}");
    let effects = api(&mut app, media(&trombone_key()));
    let second = clips(&effects)[0].2;
    assert!(stops(&effects).is_empty(), "{effects:?}");
    // …and she still shows as speaking for the second when the first reports its end.
    finished(&mut app, first);
    assert!(is_speaking(&app, ADA));

    // Someone else's sound mixes with hers: nothing stops.
    let effects = airhorn_by(&mut app, BOB);
    assert!(stops(&effects).is_empty(), "{effects:?}");
    let effects = api(&mut app, media(&airhorn_key()));
    let bobs = clips(&effects)[0].2;
    assert!(stops(&effects).is_empty(), "{effects:?}");

    // The same sound again stops the one playing too.
    let effects = airhorn_by(&mut app, ADA);
    assert_eq!(stops(&effects), vec![second], "{effects:?}");
    api(&mut app, media(&airhorn_key()));

    // My own sound (the server relays it to me too) stops my own, not theirs.
    let mine = airhorn_tag(&mut app, CHARLIE);
    let effects = trombone_by(&mut app, CHARLIE);
    assert_eq!(stops(&effects), vec![mine], "{effects:?}");
    assert!(!stops(&effects).contains(&bobs));

    // A clip that ended stops nothing later.
    let mut app = connected_app();
    clock_at(&mut app, 0);
    let done = airhorn_tag(&mut app, ADA);
    finished(&mut app, done);
    let effects = airhorn_by(&mut app, ADA);
    assert!(stops(&effects).is_empty(), "{effects:?}");
}

#[test]
fn a_clip_longer_than_announced_is_still_stopped_by_the_next() {
    let mut app = connected_app();
    clock_at(&mut app, 0);
    let effects = airhorn_by(&mut app, ADA);
    drop(effects);
    let effects = api(&mut app, media(&airhorn_key()));
    let first = clips(&effects)[0].2;
    // The speaking mark ends with the announced duration; the engine plays on.
    timer(
        &mut app,
        timer_of(&effects, Duration::from_millis(1840 + 80)),
    );
    assert!(!is_speaking(&app, ADA));
    let effects = trombone_by(&mut app, ADA);
    assert_eq!(stops(&effects), vec![first], "{effects:?}");
}

#[test]
fn a_sound_still_waiting_for_its_file_never_plays_after_a_newer_one() {
    let mut app = connected_app();
    clock_at(&mut app, 0);
    // Ada's airhorn and Bob's are fetched together; Ada's trombone comes before the file.
    airhorn_by(&mut app, ADA);
    airhorn_by(&mut app, BOB);
    trombone_by(&mut app, ADA);
    // The airhorn's file plays for Bob only.
    let effects = api(&mut app, media(&airhorn_key()));
    assert_eq!(clips(&effects).len(), 1, "{effects:?}");
    assert!(is_speaking(&app, BOB));
    assert!(!is_speaking(&app, ADA));
    let effects = api(&mut app, media(&trombone_key()));
    assert_eq!(clips(&effects).len(), 1, "{effects:?}");
    assert!(is_speaking(&app, ADA));
}

#[test]
fn incoming_sounds_beyond_five_in_two_seconds_are_dropped() {
    let mut app = connected_app();
    ada_enters(&mut app);
    for at in 0..i64::try_from(SOUND_RATE_LIMIT).expect("small") {
        clock_at(&mut app, at * 100);
        let effects = airhorn_by(&mut app, ADA);
        assert_eq!(fetches(&effects).len(), 1, "sound {at} plays: {effects:?}");
        api(&mut app, media(&airhorn_key()));
    }
    let shown = active_effects(&app);
    assert_eq!(shown.len(), 1);
    let key = shown[0].key;

    // The sixth within 2 s is dropped: not fetched, not played, not shown, and it stops
    // nothing.
    clock_at(&mut app, 1999);
    let effects = airhorn_by(&mut app, ADA);
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(active_effects(&app)[0].key, key);

    // Bob is counted apart.
    let effects = airhorn_by(&mut app, BOB);
    assert_eq!(fetches(&effects).len(), 1, "{effects:?}");
    api(&mut app, media(&airhorn_key()));

    // The window slides: 2 s after Ada's first, one more is heard, and only one.
    clock_at(&mut app, 2000);
    let effects = airhorn_by(&mut app, ADA);
    assert_eq!(fetches(&effects).len(), 1, "{effects:?}");
    clock_at(&mut app, 2050);
    assert!(airhorn_by(&mut app, ADA).is_empty());
    clock_at(&mut app, 2100);
    assert!(!airhorn_by(&mut app, ADA).is_empty());
    assert_eq!(SOUND_RATE_WINDOW, Duration::from_secs(2));
}

#[test]
fn own_sends_beyond_five_in_two_seconds_are_not_sent_and_count_down() {
    let mut app = connected_app();
    clock_at(&mut app, 0);
    for _ in 0..SOUND_RATE_LIMIT {
        assert_eq!(sends(&play_sound(&mut app)), 1);
    }
    assert_eq!(soundboard_picker(&app).blocked, None);

    // The sixth is not sent: the picker says to slow down until the first leaves the
    // window.
    clock_at(&mut app, 600);
    let effects = play_sound(&mut app);
    assert_eq!(sends(&effects), 0, "{effects:?}");
    let end = timer_of(&effects, Duration::from_millis(1400));
    let picker = soundboard_picker(&app);
    assert_eq!(picker.blocked, Some(SoundboardBlock::Cooldown));
    assert_eq!(picker.cooldown, Some(Duration::from_millis(1400)));
    assert_eq!(sends(&play_sound(&mut app)), 0, "blocked meanwhile");

    // When it is over, one more goes out.
    clock_at(&mut app, 2000);
    timer(&mut app, end);
    assert_eq!(soundboard_picker(&app).blocked, None);
    assert_eq!(sends(&play_sound(&mut app)), 1);

    // My own sounds as the server relays them back are not dropped for the limit: they
    // were held to it when sent.
    for at in 0..6 {
        clock_at(&mut app, 2000 + at);
        assert!(!airhorn_by(&mut app, CHARLIE).is_empty(), "{at}");
    }

    // The server's own limit still applies as before.
    let mut app = connected_app();
    clock_at(&mut app, 0);
    let effects = rate_limited(
        &mut app,
        CoreError::RateLimited {
            retry_after: Duration::from_millis(5000),
        },
    );
    timer_of(&effects, Duration::from_millis(5000));
    assert_eq!(
        soundboard_picker(&app).blocked,
        Some(SoundboardBlock::Cooldown)
    );
}

#[test]
fn entrance_sounds_are_not_counted_but_stop_the_users_sound() {
    let mut app = connected_app();
    clock_at(&mut app, 0);
    state_update(&mut app, state_json(Some(HANGOUT), ADA, ADAS));
    for _ in 0..SOUND_RATE_LIMIT - 1 {
        airhorn_by(&mut app, ADA);
    }
    let playing = airhorn_tag(&mut app, ADA);

    // Her entrance sound stops the airhorn, though she is at the limit…
    let effects = dispatch(&mut app, "ENTRANCE_SOUND_PLAY", entrance_of(ADA));
    assert_eq!(stops(&effects), vec![playing], "{effects:?}");
    assert_eq!(fetches(&effects).len(), 1, "{effects:?}");
    let effects = api(&mut app, media(&entrance_key()));
    let entrance = clips(&effects)[0].2;

    // …and it is not counted: the window still holds five, so the next airhorn is
    // dropped, and 2 s later one plays and stops the entrance sound.
    assert!(airhorn_by(&mut app, ADA).is_empty());
    clock_at(&mut app, 2000);
    let effects = airhorn_by(&mut app, ADA);
    assert_eq!(stops(&effects), vec![entrance], "{effects:?}");

    // An entrance sound alone leaves the whole window to the soundboard.
    let mut app = connected_app();
    clock_at(&mut app, 0);
    state_update(&mut app, state_json(Some(HANGOUT), ADA, ADAS));
    dispatch(&mut app, "ENTRANCE_SOUND_PLAY", entrance_of(ADA));
    for _ in 0..SOUND_RATE_LIMIT {
        assert!(!airhorn_by(&mut app, ADA).is_empty());
    }
    assert!(airhorn_by(&mut app, ADA).is_empty());
}

#[test]
fn listener_mute_and_volume_still_apply_under_the_new_rules() {
    let mut app = connected_app();
    clock_at(&mut app, 0);
    ada_enters(&mut app);
    let playing = airhorn_tag(&mut app, ADA);
    // A muted sender's new sound is not heard, so it stops nothing of hers either.
    user(
        &mut app,
        UserAction::SetSoundboardMute {
            user_id: ADA,
            muted: true,
        },
    );
    let effects = airhorn_by(&mut app, ADA);
    assert!(fetches(&effects).is_empty(), "{effects:?}");
    assert!(stops(&effects).is_empty(), "{effects:?}");
    user(
        &mut app,
        UserAction::SetSoundboardMute {
            user_id: ADA,
            muted: false,
        },
    );
    // Unmuted, her next one plays at the sound's own volume (0.8), stopping the first.
    let effects = airhorn_by(&mut app, ADA);
    assert_eq!(stops(&effects), vec![playing]);
    let effects = api(&mut app, media(&airhorn_key()));
    let (_, gain, _) = clips(&effects)[0].clone();
    assert!(approx(gain, soundboard_gain(0.8, 100, 100)), "{gain}");
}

// ---------------------------------------------------------------------------------------
// #1161: leaving the call stops its clips.
// ---------------------------------------------------------------------------------------

/// Another voice channel of "Forked", for the moves.
const OTHER_VOICE: Snowflake = Snowflake(1_554_249_000_000_000_010);

/// In "Hangout" with two clips playing, Ada's airhorn and Bob's entrance sound, and a
/// preview: returns the two clips' tags, in order.
fn two_clips_and_a_preview(app: &mut App) -> Vec<ClipTag> {
    ada_enters(app);
    let mut tags: Vec<ClipTag> = clips(&airhorn_plays(app))
        .into_iter()
        .map(|(_, _, tag)| tag)
        .collect();
    let mut entrance = entrance_of(BOB);
    entrance["url"] = json!(format!(
        "https://media.fluxer.test/entrance-sounds/{}/{TA_DA_HASH}.mp3",
        BOB.0
    ));
    dispatch(app, "ENTRANCE_SOUND_PLAY", entrance);
    let effects = state_update(app, state_json(Some(HANGOUT), BOB, BOBS));
    assert_eq!(fetches(&effects).len(), 1, "{effects:?}");
    tags.extend(
        clips(&api(app, media(&entrance_key())))
            .into_iter()
            .map(|(_, _, tag)| tag),
    );
    assert_eq!(tags.len(), 2, "two clips play: {tags:?}");
    assert_ne!(tags[0], tags[1]);
    load_forked_sounds(app);
    user(app, preview(TROMBONE, None));
    let played = clips(&api(app, media(&trombone_key())));
    assert_eq!(played.len(), 1, "the preview plays: {played:?}");
    assert_eq!(played[0].2, PREVIEW_CLIP_TAG);
    tags.sort_unstable();
    tags
}

#[test]
fn leaving_the_call_stops_its_clips() {
    type Leave = fn(&mut App) -> Vec<Effect>;
    let ways: [(&str, Leave); 5] = [
        ("hang up", |app| user(app, UserAction::LeaveVoice)),
        ("disconnected by a moderator", |app| {
            state_update(app, state_json(None, CHARLIE, MINE))
        }),
        ("the room ended", |app| {
            room(
                app,
                VoiceEvent::Disconnected {
                    reason: DisconnectReason::RoomDeleted,
                },
            )
        }),
        ("moved by a moderator", |app| {
            let mut effects = state_update(app, state_json(Some(OTHER_VOICE), CHARLIE, MINE));
            effects.extend(dispatch(
                app,
                "VOICE_SERVER_UPDATE",
                payload(VOICE_SERVER_UPDATE),
            ));
            effects.extend(room(app, VoiceEvent::Connected));
            effects
        }),
        ("moved on to another channel", |app| {
            let mut effects = user(
                app,
                UserAction::JoinVoice {
                    guild_id: Some(FORKED),
                    channel_id: OTHER_VOICE,
                },
            );
            effects.extend(state_update(
                app,
                state_json(Some(OTHER_VOICE), CHARLIE, MINE),
            ));
            effects.extend(dispatch(
                app,
                "VOICE_SERVER_UPDATE",
                payload(VOICE_SERVER_UPDATE),
            ));
            effects.extend(room(app, VoiceEvent::Connected));
            effects
        }),
    ];
    for (how, leave) in ways {
        let mut app = connected_app();
        let tags = two_clips_and_a_preview(&mut app);
        let effects = leave(&mut app);
        let mut stopped = stops(&effects);
        stopped.sort_unstable();
        // Every clip of the call, once; not the preview, which belongs to no call.
        assert_eq!(stopped, tags, "{how}: {effects:?}");
        // What the engine then reports ended is no news.
        for tag in tags {
            assert!(stops(&finished(&mut app, tag)).is_empty(), "{how}");
        }
    }
    // The chime of hanging up is no clip and plays.
    let mut app = connected_app();
    two_clips_and_a_preview(&mut app);
    let effects = user(&mut app, UserAction::LeaveVoice);
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Audio(AudioCommand::PlayChime(Chime::VoiceDisconnect))
        )),
        "{effects:?}"
    );
    // Out of a call, a preview plays and nothing stops it.
    let mut app = logged_in_app();
    load_forked_sounds(&mut app);
    user(&mut app, preview(TROMBONE, None));
    let effects = api(&mut app, media(&trombone_key()));
    assert_eq!(clips(&effects).len(), 1, "{effects:?}");
    let effects = state_update(&mut app, state_json(Some(HANGOUT), ADA, ADAS));
    assert!(stops(&effects).is_empty(), "{effects:?}");
}

/// Community settings → Soundboard (#1573): the tab of the Expressions group, with
/// `CREATE_EXPRESSIONS` or `MANAGE_EXPRESSIONS` (`GuildSettingsConstants.ts`), only on an
/// instance with the soundboard.
#[test]
fn the_soundboard_tab_follows_the_expression_permissions() {
    use flaxative_core::admin::guild::GuildTab;
    use flaxative_core::admin::perms::settings_tabs;
    // The owner: every tab, Soundboard among them, in the Expressions group.
    let app = logged_in_app();
    assert!(app.session.soundboard.is_supported());
    assert!(settings_tabs(&app, FORKED).contains(&GuildTab::Soundboard));
    assert_eq!(GuildTab::Soundboard.label(), "Soundboard");
    assert_eq!(GuildTab::Soundboard.group(), Some("Expressions"));
    for (everyone, shown) in [
        (Permissions::VIEW_CHANNEL, false),
        (
            Permissions::VIEW_CHANNEL | Permissions::CREATE_EXPRESSIONS,
            true,
        ),
        (
            Permissions::VIEW_CHANNEL | Permissions::MANAGE_EXPRESSIONS,
            true,
        ),
    ] {
        let mut app = new_app();
        load(&mut app, fresh_settings());
        log_in_with(&mut app, ready_as_plain_member(everyone));
        assert_eq!(
            settings_tabs(&app, FORKED).contains(&GuildTab::Soundboard),
            shown,
            "{everyone:?}"
        );
        assert_eq!(
            flaxative_core::selectors::guild_soundboard_tab(&app, FORKED, "").is_some(),
            shown
        );
    }
}

/// Opening the tab fetches the guild's sounds again (`loadGuild(guildId, true)`), once
/// while a fetch is on its way; the sounds already known stay shown meanwhile, a failed
/// fetch says so and "Try again" asks again.
#[test]
fn the_soundboard_tab_fetches_the_list_again() {
    let mut app = logged_in_app();
    let fetches = |effects: &[Effect]| -> Vec<EffectId> {
        requests(effects)
            .into_iter()
            .filter(|(_, request)| {
                matches!(request, ApiRequest::FetchGuildSounds { guild_id } if *guild_id == FORKED)
            })
            .map(|(id, _)| id)
            .collect()
    };
    let effects = user(&mut app, UserAction::LoadGuildSounds(FORKED));
    let [first] = fetches(&effects)[..] else {
        panic!("one fetch: {effects:?}");
    };
    let tab = flaxative_core::selectors::guild_soundboard_tab(&app, FORKED, "").expect("the tab");
    assert_eq!(tab.status, Some(SoundsStatus::Loading));
    assert!(tab.rows.is_empty());
    // A second opening while it is on its way asks nothing.
    assert!(fetches(&user(&mut app, UserAction::LoadGuildSounds(FORKED))).is_empty());
    let _ = first;
    api(
        &mut app,
        ApiResult::GuildSounds {
            guild_id: FORKED,
            sounds: fixture_sounds(),
        },
    );
    let tab = flaxative_core::selectors::guild_soundboard_tab(&app, FORKED, "").expect("the tab");
    assert_eq!(tab.status, Some(SoundsStatus::Loaded));
    assert_eq!((tab.count, tab.limit), (2, MAX_GUILD_SOUNDS));
    // Opened again: fetched again, the list kept meanwhile.
    let effects = user(&mut app, UserAction::LoadGuildSounds(FORKED));
    let [again] = fetches(&effects)[..] else {
        panic!("fetched again");
    };
    let tab = flaxative_core::selectors::guild_soundboard_tab(&app, FORKED, "").expect("the tab");
    assert_eq!(tab.rows.len(), 2);
    // A failure with nothing loaded yet: Failed, and "Try again" asks again.
    failed(&mut app, again, CoreError::Network("offline".to_owned()));
    let tab = flaxative_core::selectors::guild_soundboard_tab(&app, SECOND, "");
    assert!(tab.is_none(), "Ada's guild: not Charlie's to manage");
    let effects = user(&mut app, UserAction::LoadGuildSounds(FORKED));
    assert_eq!(fetches(&effects).len(), 1);
}

/// The rows: the search (`match-sorter`'s main ranks), the uploader as the guild names
/// them, and who may edit and delete.
#[test]
fn the_soundboard_tab_searches_and_names_the_uploader() {
    use flaxative_core::selectors::{guild_soundboard_tab, search_rank};
    let mut app = logged_in_app();
    api(
        &mut app,
        ApiResult::GuildSounds {
            guild_id: FORKED,
            sounds: vec![
                fixture_sounds()[0].clone(),
                fixture_sounds()[1].clone(),
                sound(FORKED, 1_554_260_000_000_000_103, "Bombastic horn"),
                sound(FORKED, 1_554_260_000_000_000_104, "horn"),
            ],
        },
    );
    let names = |query: &str| -> Vec<String> {
        guild_soundboard_tab(&app, FORKED, query)
            .expect("the tab")
            .rows
            .iter()
            .map(|row| row.sound.name.clone())
            .collect()
    };
    assert_eq!(
        names(""),
        ["airhorn", "sad trombone", "Bombastic horn", "horn"]
    );
    // The whole name, then a word's start, then anywhere.
    assert_eq!(names("HORN"), ["horn", "Bombastic horn", "airhorn"]);
    assert_eq!(names("bone"), ["sad trombone"]);
    assert!(names("kazoo").is_empty());
    assert_eq!(search_rank("airhorn", "air"), Some(1));
    assert_eq!(search_rank("sad trombone", "trom"), Some(2));
    // The owner may edit every sound; Ada uploaded the airhorn, Charlie the trombone.
    let tab = guild_soundboard_tab(&app, FORKED, "").expect("the tab");
    assert!(tab.rows.iter().all(|row| row.can_modify));
    assert!(tab.can_upload);
    // Named as the guild names her (her nickname in "Forked").
    assert_eq!(tab.rows[0].uploader.as_deref(), Some("ada"));
    assert!(tab.rows[1].uploader.is_some());
    // A sound of nobody this client knows names no uploader.
    assert_eq!(tab.rows[2].uploader, None);
}

/// A deletion the server refuses is counted, for the tab's "Couldn't delete this sound".
#[test]
fn a_refused_deletion_is_counted() {
    let mut app = logged_in_app();
    api(
        &mut app,
        ApiResult::GuildSounds {
            guild_id: FORKED,
            sounds: fixture_sounds(),
        },
    );
    assert_eq!(app.voice.soundboard.delete_failures, 0);
    let effects = user(
        &mut app,
        UserAction::DeleteSound {
            guild_id: FORKED,
            sound_id: AIRHORN,
        },
    );
    let [(id, ApiRequest::DeleteSound { .. })] = requests(&effects)[..] else {
        panic!("one delete: {effects:?}");
    };
    failed(&mut app, id, CoreError::Network("offline".to_owned()));
    assert_eq!(app.voice.soundboard.delete_failures, 1);
}

/// Review of #1573: a list read before a change that completed while it was on its way does
/// not undo the change: a deleted sound does not come back, an upload is not lost.
#[test]
fn a_list_on_its_way_does_not_undo_what_changed_meanwhile() {
    let mut app = logged_in_app();
    api(
        &mut app,
        ApiResult::GuildSounds {
            guild_id: FORKED,
            sounds: fixture_sounds(),
        },
    );
    // The tab opens again: a fetch goes out.
    let effects = user(&mut app, UserAction::LoadGuildSounds(FORKED));
    assert_eq!(requests(&effects).len(), 1);
    // Meanwhile the airhorn is deleted and a new sound uploaded.
    let effects = user(
        &mut app,
        UserAction::DeleteSound {
            guild_id: FORKED,
            sound_id: AIRHORN,
        },
    );
    let [(delete, _)] = requests(&effects)[..] else {
        panic!("one delete");
    };
    api(
        &mut app,
        ApiResult::SoundDeleted {
            guild_id: FORKED,
            sound_id: AIRHORN,
        },
    );
    let new = sound(FORKED, 1_554_260_000_000_000_105, "kazoo");
    dispatch(
        &mut app,
        "GUILD_SOUNDBOARD_SOUND_CREATE",
        serde_json::to_value(&new).expect("a sound"),
    );
    // The answer read before both.
    api(
        &mut app,
        ApiResult::GuildSounds {
            guild_id: FORKED,
            sounds: fixture_sounds(),
        },
    );
    let ids = sound_ids(&app.voice.soundboard.by_guild[&FORKED].sounds);
    assert_eq!(ids, [TROMBONE, new.sound_id]);
    // The delete's request was let go: a late failure of it is not counted.
    failed(&mut app, delete, CoreError::Network("late".to_owned()));
    assert_eq!(app.voice.soundboard.delete_failures, 0);
    // The next list is taken as it is.
    user(&mut app, UserAction::LoadGuildSounds(FORKED));
    api(
        &mut app,
        ApiResult::GuildSounds {
            guild_id: FORKED,
            sounds: fixture_sounds(),
        },
    );
    assert_eq!(
        sound_ids(&app.voice.soundboard.by_guild[&FORKED].sounds),
        [AIRHORN, TROMBONE]
    );
}

// ---------------------------------------------------------------------------------------
// Sound files fetched ahead: a first play no longer waits for the download.
// ---------------------------------------------------------------------------------------

/// `(key, url)` of every file among the effects' `PrefetchSounds`, in order.
fn prefetched(effects: &[Effect]) -> Vec<(String, String)> {
    requests(effects)
        .into_iter()
        .filter_map(|(_, req)| match req {
            ApiRequest::PrefetchSounds { files } => Some(files.clone()),
            _ => None,
        })
        .flatten()
        .map(|file| (file.key, file.url))
        .collect()
}

#[test]
fn joining_fetches_the_guilds_sound_files_ahead_under_the_keys_they_play_with() {
    let mut app = logged_in_app();
    let effects = connect_unanswered(&mut app);
    let asked: Vec<Snowflake> = requests(&effects)
        .into_iter()
        .filter_map(|(_, req)| match req {
            ApiRequest::FetchGuildSounds { guild_id } => Some(*guild_id),
            _ => None,
        })
        .collect();
    assert_eq!(
        asked,
        [FORKED],
        "the channel's guild's list is asked for on joining"
    );

    let effects = load_forked_sounds_effects(&mut app);
    let files = prefetched(&effects);
    let keys: Vec<&str> = files.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(keys, [airhorn_key(), trombone_key()]);
    assert_eq!(files[0].1, AIRHORN_URL);

    // The play asks for the file under the same key, which the runtime then has.
    let effects = airhorn(&mut app);
    let fetched = fetches(&effects);
    assert_eq!(fetched.len(), 1);
    assert_eq!(fetched[0].2, airhorn_key());

    // Asked once per stay in the channel: the list arriving again asks for nothing.
    assert!(prefetched(&load_forked_sounds_effects(&mut app)).is_empty());
}

#[test]
fn a_list_already_loaded_is_fetched_ahead_at_once_and_once_per_channel() {
    let mut app = logged_in_app();
    load_forked_sounds(&mut app);
    let effects = connect_unanswered(&mut app);
    assert_eq!(prefetched(&effects).len(), 2, "{effects:?}");
    assert!(
        !requests(&effects)
            .iter()
            .any(|(_, req)| matches!(req, ApiRequest::FetchGuildSounds { .. })),
        "a loaded list is not asked for again"
    );

    // The room reconnecting, or leaving and joining the same channel again, asks for
    // nothing more: the runtime keeps the files.
    room(&mut app, VoiceEvent::Reconnecting);
    assert!(prefetched(&room(&mut app, VoiceEvent::Reconnected)).is_empty());
    user(&mut app, UserAction::LeaveVoice);
    let effects = connect_unanswered(&mut app);
    assert!(prefetched(&effects).is_empty(), "{effects:?}");
}

#[test]
fn not_in_voice_nothing_is_fetched_ahead() {
    let mut app = logged_in_app();
    assert!(prefetched(&load_forked_sounds_effects(&mut app)).is_empty());
}

#[test]
fn a_sound_added_while_in_the_channel_is_fetched_ahead() {
    let mut app = connected_app();
    let new = sound(FORKED, 1_554_260_000_000_000_903, "kazoo");
    let effects = dispatch(
        &mut app,
        "GUILD_SOUNDBOARD_SOUND_CREATE",
        serde_json::to_value(&new).expect("a sound"),
    );
    let files = prefetched(&effects);
    assert_eq!(files.len(), 1, "{effects:?}");
    assert_eq!(Some(files[0].1.clone()), new.url);
}

#[test]
fn a_pressed_sound_of_another_guild_is_fetched_while_its_send_goes_up() {
    let mut app = connected_app();
    let other = sound(SECOND, 1_554_260_000_000_000_901, "boing");
    api(
        &mut app,
        ApiResult::GuildSounds {
            guild_id: SECOND,
            sounds: vec![other.clone()],
        },
    );
    let effects = user(
        &mut app,
        UserAction::PlaySound {
            sound_id: other.sound_id,
            source_guild_id: Some(SECOND),
        },
    );
    assert!(
        requests(&effects)
            .iter()
            .any(|(_, req)| matches!(req, ApiRequest::SendSound { .. }))
    );
    let files = prefetched(&effects);
    assert_eq!(files.len(), 1, "{effects:?}");
    assert_eq!(Some(files[0].1.clone()), other.url);

    // A sound already fetched ahead is not asked for again.
    let effects = user(
        &mut app,
        UserAction::PlaySound {
            sound_id: AIRHORN,
            source_guild_id: Some(FORKED),
        },
    );
    assert!(prefetched(&effects).is_empty(), "{effects:?}");
}

fn load_forked_sounds_effects(app: &mut App) -> Vec<Effect> {
    api(
        app,
        ApiResult::GuildSounds {
            guild_id: FORKED,
            sounds: fixture_sounds(),
        },
    )
}
