//! The stream sounds (#1527): while this client is in a voice channel, someone else there
//! starting to stream plays `Chime::UserStreamStart` and their stream ending
//! `Chime::UserStreamStop`, under the join and leave sounds' rules (`voice::live`): never for
//! the first snapshot of a channel, for another channel, for a state that merely arrives
//! again, or for this client's own connection (whose share plays the screen share's sounds).
//! Driven through `App::apply` with the scrubbed fixtures in `fixtures/`.

use flaxative_core::shell::notif_prefs::NotificationSound;
use flaxative_core::shell::{NotificationPrefsAction, ShellAction};
use flaxative_core::voice::{AudioCommand, Chime, VoiceConnection, VoiceEvent, VoiceTarget};
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, Effect, LocalSettings, PersistResult, UserAction,
};
use fluxer_proto::{GatewayEvent, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");

// Ids of `fixtures/gateway/ready.json`.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);

// Not in any fixture.
const BOB: Snowflake = Snowflake(1_554_249_000_000_000_002);
const STAGE: Snowflake = Snowflake(1_554_249_000_000_000_001);

/// The connection id of the `VOICE_SERVER_UPDATE` fixture.
const MINE: &str = "amber-kestrel";
const MY_PHONE: &str = "lone-badger";
const ADAS: &str = "quiet-otter";
const BOBS: &str = "plain-marten";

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

fn room(app: &mut App, event: VoiceEvent) -> Vec<Effect> {
    app.apply(CoreEvent::Voice(event))
}

/// A store with its local settings loaded (where the sound switches live), logged in as
/// charlie, after `READY`.
fn logged_in() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned()),
        cached_ready: None,
    }));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "charlie@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    dispatch(&mut app, "READY", payload(READY));
    assert_eq!(app.session.user().map(|user| user.id), Some(CHARLIE));
    app
}

/// `d` of a `VOICE_STATE_UPDATE` for a connection in "Forked", with `overrides`.
fn state(channel: Option<Snowflake>, user: Snowflake, connection: &str, overrides: Value) -> Value {
    let mut state = json!({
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
    });
    let fields = state.as_object_mut().expect("an object");
    for (key, value) in overrides.as_object().expect("an object") {
        fields.insert(key.clone(), value.clone());
    }
    state
}

fn streaming(channel: Option<Snowflake>, user: Snowflake, connection: &str) -> Value {
    state(channel, user, connection, json!({"self_stream": true}))
}

fn idle(channel: Option<Snowflake>, user: Snowflake, connection: &str) -> Value {
    state(channel, user, connection, json!({}))
}

fn state_update(app: &mut App, d: Value) -> Vec<Effect> {
    dispatch(app, "VOICE_STATE_UPDATE", d)
}

/// Joins "Hangout" and goes all the way to `Connected` as connection [`MINE`]; the sounds of
/// joining.
fn connect(app: &mut App) -> Vec<Chime> {
    let mut sounds = chimes(&user(
        app,
        UserAction::JoinVoice {
            guild_id: HANGOUT_TARGET.guild_id,
            channel_id: HANGOUT_TARGET.channel_id,
        },
    ));
    sounds.extend(chimes(&state_update(
        app,
        idle(Some(HANGOUT), CHARLIE, MINE),
    )));
    sounds.extend(chimes(&dispatch(
        app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    )));
    sounds.extend(chimes(&room(app, VoiceEvent::Connected)));
    assert!(
        matches!(&app.voice.connection, VoiceConnection::Connected { target, .. } if *target == HANGOUT_TARGET),
        "{:?}",
        app.voice.connection
    );
    sounds
}

/// Connected to "Hangout", with ada in it, not streaming; the join sounds have played.
fn with_ada() -> App {
    let mut app = logged_in();
    connect(&mut app);
    let effects = state_update(&mut app, idle(Some(HANGOUT), ADA, ADAS));
    assert_eq!(chimes(&effects), [Chime::UserJoin], "{effects:?}");
    app
}

/// The bundled sounds among `effects`, at whatever volume.
fn chimes(effects: &[Effect]) -> Vec<Chime> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Audio(
                AudioCommand::PlayChime(chime) | AudioCommand::PlayChimeAt { chime, .. },
            ) => Some(*chime),
            _ => None,
        })
        .collect()
}

fn set_sound(app: &mut App, sound: NotificationSound, on: bool) {
    user(
        app,
        UserAction::Shell(ShellAction::NotificationPrefs(
            NotificationPrefsAction::SetSoundEnabled(sound, on),
        )),
    );
}

#[test]
fn a_stream_starting_in_my_channel_plays_the_start_sound_once() {
    let mut app = with_ada();
    let effects = state_update(&mut app, streaming(Some(HANGOUT), ADA, ADAS));
    assert_eq!(chimes(&effects), [Chime::UserStreamStart], "{effects:?}");

    // The same state again, and another change while she streams, are not a new stream.
    let effects = state_update(&mut app, streaming(Some(HANGOUT), ADA, ADAS));
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    let effects = state_update(
        &mut app,
        state(
            Some(HANGOUT),
            ADA,
            ADAS,
            json!({"self_stream": true, "self_mute": true}),
        ),
    );
    assert!(chimes(&effects).is_empty(), "{effects:?}");
}

#[test]
fn a_stream_ending_in_my_channel_plays_the_stop_sound_once() {
    let mut app = with_ada();
    state_update(&mut app, streaming(Some(HANGOUT), ADA, ADAS));
    let effects = state_update(&mut app, idle(Some(HANGOUT), ADA, ADAS));
    assert_eq!(chimes(&effects), [Chime::UserStreamStop], "{effects:?}");
    let effects = state_update(&mut app, idle(Some(HANGOUT), ADA, ADAS));
    assert!(chimes(&effects).is_empty(), "{effects:?}");

    // Streaming again is a new stream.
    let effects = state_update(&mut app, streaming(Some(HANGOUT), ADA, ADAS));
    assert_eq!(chimes(&effects), [Chime::UserStreamStart], "{effects:?}");
}

#[test]
fn streams_already_live_when_i_join_are_silent() {
    let mut app = logged_in();
    // ada streams in Hangout before this client is there.
    let effects = state_update(&mut app, streaming(Some(HANGOUT), ADA, ADAS));
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    // Joining plays this client's own join sound only.
    assert_eq!(connect(&mut app), [Chime::UserJoin]);
    // Her stream announced again is not news.
    let effects = state_update(&mut app, streaming(Some(HANGOUT), ADA, ADAS));
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    // It ending is.
    let effects = state_update(&mut app, idle(Some(HANGOUT), ADA, ADAS));
    assert_eq!(chimes(&effects), [Chime::UserStreamStop], "{effects:?}");
}

#[test]
fn moving_to_a_channel_with_a_stream_is_silent() {
    let mut app = with_ada();
    state_update(&mut app, streaming(Some(STAGE), BOB, BOBS));
    // This client is moved to Stage, where bob streams.
    let effects = state_update(&mut app, idle(Some(STAGE), CHARLIE, MINE));
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    let effects = state_update(&mut app, streaming(Some(STAGE), BOB, BOBS));
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    // From now on Stage is "my channel".
    let effects = state_update(&mut app, idle(Some(STAGE), BOB, BOBS));
    assert_eq!(chimes(&effects), [Chime::UserStreamStop], "{effects:?}");
    let effects = state_update(&mut app, streaming(Some(HANGOUT), ADA, ADAS));
    assert!(
        chimes(&effects).is_empty(),
        "Hangout is not mine any more: {effects:?}"
    );
}

#[test]
fn replayed_states_are_silent() {
    let mut app = with_ada();
    state_update(&mut app, streaming(Some(HANGOUT), ADA, ADAS));

    // The gateway resumes and replays what it sent: nothing changed.
    let effects = dispatch(&mut app, "RESUMED", json!({}));
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    let effects = state_update(&mut app, streaming(Some(HANGOUT), ADA, ADAS));
    assert!(chimes(&effects).is_empty(), "{effects:?}");

    // The room reconnects: nothing changed either.
    for event in [VoiceEvent::Reconnecting, VoiceEvent::Reconnected] {
        let effects = room(&mut app, event);
        assert!(chimes(&effects).is_empty(), "{effects:?}");
    }
    let effects = state_update(&mut app, streaming(Some(HANGOUT), ADA, ADAS));
    assert!(chimes(&effects).is_empty(), "{effects:?}");

    // A new gateway session: `READY` is a snapshot, and a stream it shows (bob's, started
    // while the gateway was away) is not announced, then or when his state comes again.
    let mut ready = payload(READY);
    let guild = ready["guilds"]
        .as_array_mut()
        .expect("guilds")
        .iter_mut()
        .find(|guild| guild["id"].as_str().and_then(|id| id.parse().ok()) == Some(FORKED.0))
        .expect("Forked");
    guild["voice_states"] = json!([
        idle(Some(HANGOUT), CHARLIE, MINE),
        streaming(Some(HANGOUT), ADA, ADAS),
        streaming(Some(HANGOUT), BOB, BOBS),
    ]);
    let effects = dispatch(&mut app, "READY", ready);
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    let effects = state_update(&mut app, streaming(Some(HANGOUT), BOB, BOBS));
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    // The control: what changes after the snapshot is announced.
    let effects = state_update(&mut app, idle(Some(HANGOUT), BOB, BOBS));
    assert_eq!(chimes(&effects), [Chime::UserStreamStop], "{effects:?}");
}

#[test]
fn other_channels_are_silent() {
    let mut app = with_ada();
    state_update(&mut app, idle(Some(STAGE), BOB, BOBS));
    let effects = state_update(&mut app, streaming(Some(STAGE), BOB, BOBS));
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    let effects = state_update(&mut app, idle(Some(STAGE), BOB, BOBS));
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    // The control: the same in my channel.
    let effects = state_update(&mut app, streaming(Some(HANGOUT), ADA, ADAS));
    assert_eq!(chimes(&effects), [Chime::UserStreamStart], "{effects:?}");
}

#[test]
fn not_in_a_channel_is_silent() {
    let mut app = logged_in();
    state_update(&mut app, idle(Some(HANGOUT), ADA, ADAS));
    let effects = state_update(&mut app, streaming(Some(HANGOUT), ADA, ADAS));
    assert!(effects.is_empty(), "{effects:?}");
    let effects = state_update(&mut app, idle(Some(HANGOUT), ADA, ADAS));
    assert!(effects.is_empty(), "{effects:?}");
    // The control: once in the channel, the same change is announced.
    connect(&mut app);
    let effects = state_update(&mut app, streaming(Some(HANGOUT), ADA, ADAS));
    assert_eq!(chimes(&effects), [Chime::UserStreamStart], "{effects:?}");
}

#[test]
fn the_camera_is_not_a_stream() {
    let mut app = with_ada();
    let effects = state_update(
        &mut app,
        state(Some(HANGOUT), ADA, ADAS, json!({"self_video": true})),
    );
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    let effects = state_update(&mut app, idle(Some(HANGOUT), ADA, ADAS));
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    // The control: a stream with the camera on is a stream.
    let effects = state_update(
        &mut app,
        state(
            Some(HANGOUT),
            ADA,
            ADAS,
            json!({"self_video": true, "self_stream": true}),
        ),
    );
    assert_eq!(chimes(&effects), [Chime::UserStreamStart], "{effects:?}");
}

/// The mirror rule: this client's own join plays the join sound, the same one as others'
/// joins, and its own share plays the screen share's sounds (`stream-start` / `stream-stop`,
/// the same files) when it is published and stopped (`voice::stream::golive`). The gateway's
/// echo of its own state adds nothing; another device of the same user is someone else, as
/// for the join sound.
#[test]
fn my_own_stream_state_adds_no_sound() {
    let mut app = with_ada();
    let effects = state_update(&mut app, streaming(Some(HANGOUT), CHARLIE, MINE));
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    let effects = state_update(&mut app, idle(Some(HANGOUT), CHARLIE, MINE));
    assert!(chimes(&effects).is_empty(), "{effects:?}");

    let effects = state_update(&mut app, idle(Some(HANGOUT), CHARLIE, MY_PHONE));
    assert_eq!(chimes(&effects), [Chime::UserJoin], "{effects:?}");
    let effects = state_update(&mut app, streaming(Some(HANGOUT), CHARLIE, MY_PHONE));
    assert_eq!(chimes(&effects), [Chime::UserStreamStart], "{effects:?}");
}

/// A streamer who leaves (hangs up, disconnects, moves away) plays the leave sound alone;
/// one who arrives already streaming the join sound alone.
#[test]
fn leaving_or_joining_while_live_plays_the_presence_sound_alone() {
    let mut app = with_ada();
    let effects = state_update(&mut app, streaming(Some(HANGOUT), ADA, ADAS));
    assert_eq!(chimes(&effects), [Chime::UserStreamStart], "{effects:?}");
    let effects = state_update(&mut app, idle(None, ADA, ADAS));
    assert_eq!(chimes(&effects), [Chime::UserLeave], "{effects:?}");

    let effects = state_update(&mut app, streaming(Some(HANGOUT), ADA, ADAS));
    assert_eq!(chimes(&effects), [Chime::UserJoin], "{effects:?}");
    let effects = state_update(&mut app, streaming(Some(STAGE), ADA, ADAS));
    assert_eq!(chimes(&effects), [Chime::UserLeave], "{effects:?}");
}

#[test]
fn each_switch_silences_its_own_sound_only() {
    let mut app = with_ada();
    set_sound(&mut app, NotificationSound::UserStreamStart, false);
    let effects = state_update(&mut app, streaming(Some(HANGOUT), ADA, ADAS));
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    let effects = state_update(&mut app, idle(Some(HANGOUT), ADA, ADAS));
    assert_eq!(chimes(&effects), [Chime::UserStreamStop], "{effects:?}");

    set_sound(&mut app, NotificationSound::UserStreamStart, true);
    set_sound(&mut app, NotificationSound::UserStreamStop, false);
    let effects = state_update(&mut app, streaming(Some(HANGOUT), ADA, ADAS));
    assert_eq!(chimes(&effects), [Chime::UserStreamStart], "{effects:?}");
    let effects = state_update(&mut app, idle(Some(HANGOUT), ADA, ADAS));
    assert!(chimes(&effects).is_empty(), "{effects:?}");

    // The neighbours' switches are theirs: the screen share's do not silence these.
    set_sound(&mut app, NotificationSound::UserStreamStop, true);
    set_sound(&mut app, NotificationSound::ScreenShareStart, false);
    set_sound(&mut app, NotificationSound::ScreenShareStop, false);
    let effects = state_update(&mut app, streaming(Some(HANGOUT), ADA, ADAS));
    assert_eq!(chimes(&effects), [Chime::UserStreamStart], "{effects:?}");
    let effects = state_update(&mut app, idle(Some(HANGOUT), ADA, ADAS));
    assert_eq!(chimes(&effects), [Chime::UserStreamStop], "{effects:?}");

    // "Disable all notification sounds" silences them, as every sound.
    user(
        &mut app,
        UserAction::Shell(ShellAction::NotificationPrefs(
            NotificationPrefsAction::SetAllSoundsDisabled(true),
        )),
    );
    let effects = state_update(&mut app, streaming(Some(HANGOUT), ADA, ADAS));
    assert!(chimes(&effects).is_empty(), "{effects:?}");
}

/// Deafened, the stream sounds play as the join sound does (the original's presence sounds
/// bypass self-deafen).
#[test]
fn deafened_they_play_like_the_join_sound() {
    let mut app = with_ada();
    user(&mut app, UserAction::ToggleSelfDeaf);
    let effects = state_update(&mut app, idle(Some(HANGOUT), BOB, BOBS));
    assert_eq!(
        chimes(&effects),
        [Chime::UserJoin],
        "the control: {effects:?}"
    );
    let effects = state_update(&mut app, streaming(Some(HANGOUT), ADA, ADAS));
    assert_eq!(chimes(&effects), [Chime::UserStreamStart], "{effects:?}");
    let effects = state_update(&mut app, idle(Some(HANGOUT), ADA, ADAS));
    assert_eq!(chimes(&effects), [Chime::UserStreamStop], "{effects:?}");
}

/// The sound plays at the master volume like the others.
#[test]
fn the_master_volume_applies() {
    let mut app = with_ada();
    user(
        &mut app,
        UserAction::Shell(ShellAction::NotificationPrefs(
            NotificationPrefsAction::SetMasterVolume(50),
        )),
    );
    let effects = state_update(&mut app, streaming(Some(HANGOUT), ADA, ADAS));
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Audio(AudioCommand::PlayChimeAt { chime: Chime::UserStreamStart, gain })
                if (*gain - 0.5).abs() < 1e-6
        )),
        "{effects:?}"
    );
}
