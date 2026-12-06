//! Watching screen shares (Screen share plan, Task 9; spec §3.5 and §6.3 "Watch",
//! "Subscriptions" and "Remote stream state"): the watch list and the op 4 that carries it,
//! what the room receives, the stream volume, the viewer chimes and the playback state of
//! a watched stream, driven through `App::apply` with the scrubbed fixtures in `fixtures/`.

use std::collections::BTreeMap;
use std::time::Duration;

use flaxative_core::voice::stream::{
    BUFFERING_AFTER, REPUBLISH_GRACE, RemoteStreamState, STREAM_AUDIO_PREFS_PRUNE_INTERVAL,
    STREAM_AUDIO_PREFS_TTL, StreamAudioPref, StreamAudioPrefs, VIEWER_CHIME_COOLDOWN,
    VIEWER_CHIME_DEBOUNCE, stream_gain,
};
use flaxative_core::voice::{
    AudioCommand, Chime, PlaybackSource, TrackSource, VoiceCommand, VoiceConnection, VoiceEvent,
    VoiceSettingChange, volume_gain,
};
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, Effect, LocalSettings, PersistOp, PersistResult,
    TimerId, UserAction,
};
use fluxer_proto::gateway::Opcode;
use fluxer_proto::stream::StreamKey;
use fluxer_proto::{Envelope, GatewayEvent, Snowflake};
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
/// The DM between Charlie and Ada.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);

// Not in any fixture.
const BOB: Snowflake = Snowflake(1_554_249_000_000_000_002);
/// Another voice channel of "Forked".
const STAGE: Snowflake = Snowflake(1_554_245_927_860_961_299);

/// The connection id of the `VOICE_SERVER_UPDATE` fixture.
const MINE: &str = "amber-kestrel";
const ADAS: &str = "quiet-otter";
const BOBS: &str = "plain-marten";

const ADA_VIDEO: &str = "TR_ada_video";
const ADA_AUDIO: &str = "TR_ada_audio";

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

fn room(app: &mut App, event: VoiceEvent) -> Vec<Effect> {
    app.apply(CoreEvent::Voice(event))
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

fn new_app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

fn log_in(app: &mut App) {
    user(
        app,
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
    dispatch(app, "READY", payload(READY));
    assert_eq!(app.session.user().map(|user| user.id), Some(CHARLIE));
}

/// `d` of a `VOICE_STATE_UPDATE` for a connection in "Forked", with some fields replaced.
fn state_with(
    channel: Option<Snowflake>,
    user: Snowflake,
    connection: &str,
    overrides: Value,
) -> Value {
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

fn state_update(app: &mut App, d: Value) -> Vec<Effect> {
    dispatch(app, "VOICE_STATE_UPDATE", d)
}

/// Joins "Hangout" as connection [`MINE`] and connects the room.
fn connect(app: &mut App) {
    user(
        app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
        },
    );
    state_update(app, state_with(Some(HANGOUT), CHARLIE, MINE, json!({})));
    dispatch(app, "VOICE_SERVER_UPDATE", payload(VOICE_SERVER_UPDATE));
    room(app, VoiceEvent::Connected);
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
}

/// A logged-in app, connected to "Hangout", with Ada and Bob sharing there.
fn connected_app() -> App {
    let mut app = new_app();
    log_in(&mut app);
    connect(&mut app);
    shares(&mut app, ADA, ADAS);
    shares(&mut app, BOB, BOBS);
    app
}

fn shares(app: &mut App, user: Snowflake, connection: &str) -> Vec<Effect> {
    state_update(
        app,
        state_with(
            Some(HANGOUT),
            user,
            connection,
            json!({ "self_stream": true }),
        ),
    )
}

fn hangout_key(connection: &str) -> StreamKey {
    StreamKey::new(Some(FORKED), Some(HANGOUT), connection)
}

fn identity(user: Snowflake, connection: &str) -> String {
    format!("user_{}_{connection}", user.0)
}

/// The room announces Ada with her screen share's video and audio.
fn ada_publishes(app: &mut App) -> Vec<Effect> {
    let mut effects = room(
        app,
        VoiceEvent::ParticipantJoined {
            identity: identity(ADA, ADAS),
        },
    );
    for (sid, source) in [
        (ADA_VIDEO, TrackSource::ScreenShare),
        (ADA_AUDIO, TrackSource::ScreenShareAudio),
    ] {
        effects.extend(room(
            app,
            VoiceEvent::TrackPublished {
                identity: identity(ADA, ADAS),
                sid: sid.to_owned(),
                source,
            },
        ));
    }
    effects
}

/// The op 4 payloads among the effects, in order.
fn op4(effects: &[Effect]) -> Vec<Value> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SendGateway(Envelope {
                op: Opcode::VoiceStateUpdate,
                d,
                ..
            }) => Some(d.clone().expect("op 4 has a payload")),
            _ => None,
        })
        .collect()
}

fn keys_of(op4: &Value) -> Vec<String> {
    op4["viewer_stream_keys"]
        .as_array()
        .expect("op 4 always carries the list")
        .iter()
        .map(|key| key.as_str().expect("a key is text").to_owned())
        .collect()
}

/// The one op 4 among the effects.
fn only_op4(effects: &[Effect]) -> Value {
    let sent = op4(effects);
    assert_eq!(sent.len(), 1, "{effects:#?}");
    sent[0].clone()
}

/// What the room was told to receive, as `(identity, source, subscribed)`.
fn subscriptions(effects: &[Effect]) -> Vec<(String, TrackSource, bool)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Voice(VoiceCommand::SetSubscribed {
                identity,
                source,
                subscribed,
            }) => Some((identity.clone(), *source, *subscribed)),
            _ => None,
        })
        .collect()
}

fn stream_gains(effects: &[Effect]) -> Vec<(String, f32)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Audio(AudioCommand::SetGain {
                source: PlaybackSource::Stream(identity),
                gain,
            }) => Some((identity.clone(), *gain)),
            _ => None,
        })
        .collect()
}

fn chimes(effects: &[Effect]) -> Vec<Chime> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Audio(AudioCommand::PlayChime(chime)) => Some(*chime),
            _ => None,
        })
        .collect()
}

/// The timers among the effects that wait `after`.
fn timers(effects: &[Effect], after: Duration) -> Vec<TimerId> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after: wait } if *wait == after => Some(*id),
            _ => None,
        })
        .collect()
}

fn only_timer(effects: &[Effect], after: Duration) -> TimerId {
    let found = timers(effects, after);
    assert_eq!(found.len(), 1, "one timer of {after:?} in {effects:#?}");
    found[0]
}

fn fire(app: &mut App, timer: TimerId) -> Vec<Effect> {
    app.apply(CoreEvent::Timer(timer))
}

#[test]
fn watch_replaces_add_appends_stop_removes() {
    let mut app = connected_app();
    let (ada, bob) = (hangout_key(ADAS), hangout_key(BOBS));

    user(&mut app, UserAction::WatchStream(ada.clone()));
    assert_eq!(app.voice.streams.watching, vec![ada.clone()]);
    user(&mut app, UserAction::AddStream(bob.clone()));
    assert_eq!(app.voice.streams.watching, vec![ada.clone(), bob.clone()]);
    // Adding what is watched changes nothing.
    assert!(op4(&user(&mut app, UserAction::AddStream(bob.clone()))).is_empty());
    assert_eq!(app.voice.streams.watching, vec![ada.clone(), bob.clone()]);
    // Watching replaces the list.
    user(&mut app, UserAction::WatchStream(bob.clone()));
    assert_eq!(app.voice.streams.watching, vec![bob.clone()]);
    user(&mut app, UserAction::StopWatching(bob.clone()));
    assert!(app.voice.streams.watching.is_empty());

    user(&mut app, UserAction::AddStream(ada.clone()));
    user(&mut app, UserAction::AddStream(bob.clone()));
    assert_eq!(app.voice.streams.watching, vec![ada.clone(), bob]);
    user(&mut app, UserAction::StopWatchingAll);
    assert!(app.voice.streams.watching.is_empty());

    // The own key is never among the watched streams.
    shares(&mut app, CHARLIE, MINE);
    let effects = user(&mut app, UserAction::WatchStream(hangout_key(MINE)));
    assert!(app.voice.streams.watching.is_empty());
    assert!(op4(&effects).is_empty());

    // Leaving voice forgets what was watched.
    user(&mut app, UserAction::WatchStream(ada));
    user(&mut app, UserAction::LeaveVoice);
    assert!(app.voice.streams.watching.is_empty());
}

#[test]
fn each_change_sends_op4_with_current_flags() {
    let mut app = connected_app();
    let (ada, bob) = (hangout_key(ADAS), hangout_key(BOBS));
    user(&mut app, UserAction::ToggleSelfMute);

    let sent = only_op4(&user(&mut app, UserAction::WatchStream(ada.clone())));
    assert_eq!(sent["connection_id"], MINE);
    assert_eq!(sent["guild_id"], FORKED.0.to_string());
    assert_eq!(sent["channel_id"], HANGOUT.0.to_string());
    assert_eq!(
        sent["self_mute"], true,
        "the current flags go with the keys"
    );
    assert_eq!(sent["self_deaf"], false);
    assert_eq!(keys_of(&sent), vec![ada.to_string()]);

    let sent = only_op4(&user(&mut app, UserAction::AddStream(bob.clone())));
    assert_eq!(keys_of(&sent), vec![ada.to_string(), bob.to_string()]);

    // A flag change keeps the keys: an empty list would stop the watching.
    let sent = only_op4(&user(&mut app, UserAction::ToggleSelfDeaf));
    assert_eq!(sent["self_deaf"], true);
    assert_eq!(keys_of(&sent), vec![ada.to_string(), bob.to_string()]);

    let sent = only_op4(&user(&mut app, UserAction::StopWatching(ada.clone())));
    assert_eq!(sent["self_deaf"], true);
    assert_eq!(keys_of(&sent), vec![bob.to_string()]);
    // Not watched: nothing changes, nothing is sent.
    assert!(op4(&user(&mut app, UserAction::StopWatching(ada))).is_empty());

    let sent = only_op4(&user(&mut app, UserAction::StopWatchingAll));
    assert!(keys_of(&sent).is_empty());
    assert!(op4(&user(&mut app, UserAction::StopWatchingAll)).is_empty());

    // The gateway connection was replaced: the op 4 sent again carries the keys too.
    user(&mut app, UserAction::WatchStream(bob.clone()));
    let sent = only_op4(&dispatch(&mut app, "RESUMED", json!(null)));
    assert_eq!(keys_of(&sent), vec![bob.to_string()]);
}

#[test]
fn keys_sent_in_join_op4_when_not_connected() {
    let mut app = new_app();
    log_in(&mut app);
    shares(&mut app, ADA, ADAS);
    let ada = hangout_key(ADAS);

    let effects = user(&mut app, UserAction::WatchStream(ada.clone()));
    let sent = only_op4(&effects);
    assert_eq!(sent["channel_id"], HANGOUT.0.to_string());
    assert_eq!(sent["connection_id"], Value::Null, "a fresh join");
    assert_eq!(keys_of(&sent), vec![ada.to_string()]);
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::AwaitingServer { channel_id, .. } if channel_id == HANGOUT
    ));
    assert_eq!(app.voice.streams.watching, vec![ada.clone()]);

    // The server answers: the keys were said already.
    let effects = dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    );
    assert!(op4(&effects).is_empty(), "{effects:#?}");
    room(&mut app, VoiceEvent::Connected);
    assert_eq!(app.voice.streams.watching, vec![ada]);

    // "Add stream" while not in voice watches, and joins, as the original does.
    let mut app = new_app();
    log_in(&mut app);
    shares(&mut app, BOB, BOBS);
    let sent = only_op4(&user(&mut app, UserAction::AddStream(hangout_key(BOBS))));
    assert_eq!(keys_of(&sent), vec![hangout_key(BOBS).to_string()]);
}

#[test]
fn streamer_leaving_prunes_key() {
    let mut app = connected_app();
    let (ada, bob) = (hangout_key(ADAS), hangout_key(BOBS));
    user(&mut app, UserAction::WatchStream(ada.clone()));
    user(&mut app, UserAction::AddStream(bob.clone()));

    let effects = state_update(&mut app, state_with(None, ADA, ADAS, json!({})));
    assert_eq!(app.voice.streams.watching, vec![bob.clone()]);
    assert_eq!(keys_of(&only_op4(&effects)), vec![bob.to_string()]);

    // Moving to another channel is leaving this one, too.
    let effects = state_update(&mut app, state_with(Some(STAGE), BOB, BOBS, json!({})));
    assert!(app.voice.streams.watching.is_empty());
    assert!(keys_of(&only_op4(&effects)).is_empty());

    // A key whose connection is not there is not watched at all.
    let effects = user(&mut app, UserAction::WatchStream(ada));
    assert!(app.voice.streams.watching.is_empty());
    assert!(op4(&effects).is_empty());
}

#[test]
fn streamer_connection_change_rewrites_key() {
    let mut app = connected_app();
    let ada = hangout_key(ADAS);
    user(&mut app, UserAction::WatchStream(ada.clone()));

    // Ada's client gets a new connection while sharing; the old one is still listed.
    let effects = shares(&mut app, ADA, "fresh-lark");
    assert_eq!(app.voice.streams.watching, vec![hangout_key("fresh-lark")]);
    assert_eq!(
        keys_of(&only_op4(&effects)),
        vec![hangout_key("fresh-lark").to_string()]
    );
    // The old connection leaving afterwards changes nothing more.
    let effects = state_update(&mut app, state_with(None, ADA, ADAS, json!({})));
    assert!(op4(&effects).is_empty(), "{effects:#?}");
    assert_eq!(app.voice.streams.watching, vec![hangout_key("fresh-lark")]);

    // The same gateway session reconnects under a new connection id: the server's state
    // replaces the old connection at once.
    state_update(
        &mut app,
        state_with(
            Some(HANGOUT),
            BOB,
            BOBS,
            json!({ "self_stream": true, "session_id": "bob-session" }),
        ),
    );
    user(&mut app, UserAction::WatchStream(hangout_key(BOBS)));
    let effects = state_update(
        &mut app,
        state_with(
            Some(HANGOUT),
            BOB,
            "late-wren",
            json!({ "self_stream": true, "session_id": "bob-session" }),
        ),
    );
    assert_eq!(app.voice.streams.watching, vec![hangout_key("late-wren")]);
    assert_eq!(
        keys_of(&only_op4(&effects)),
        vec![hangout_key("late-wren").to_string()]
    );

    // Someone else's new connection is not Bob's.
    let effects = shares(&mut app, ADA, "third-ibis");
    assert!(op4(&effects).is_empty());
    assert_eq!(app.voice.streams.watching, vec![hangout_key("late-wren")]);
}

#[test]
fn key_of_other_channel_never_sent() {
    let mut app = connected_app();
    let ada = hangout_key(ADAS);
    user(&mut app, UserAction::WatchStream(ada.clone()));
    let mut sent = Vec::new();

    // Keys that cannot be in this channel are refused outright.
    let dm = StreamKey::new(None, Some(DM), ADAS);
    let orphan = StreamKey::new(None, None, ADAS);
    let other_guild = StreamKey::new(Some(Snowflake(7)), Some(HANGOUT), ADAS);
    for key in [orphan, other_guild] {
        sent.extend(op4(&user(&mut app, UserAction::AddStream(key))));
    }
    assert_eq!(app.voice.streams.watching, vec![ada.clone()]);
    // A DM key while in a guild channel: nobody shares in that call.
    sent.extend(op4(&user(&mut app, UserAction::AddStream(dm))));
    assert_eq!(app.voice.streams.watching, vec![ada.clone()]);

    // Bob shares in another channel of the guild. Watching him moves there; the move's
    // op 4 carries his key only.
    sent.extend(op4(&state_update(
        &mut app,
        state_with(Some(STAGE), BOB, BOBS, json!({ "self_stream": true })),
    )));
    let stage_key = StreamKey::new(Some(FORKED), Some(STAGE), BOBS);
    let effects = user(&mut app, UserAction::AddStream(stage_key.clone()));
    let move_op4 = only_op4(&effects);
    assert_eq!(move_op4["channel_id"], STAGE.0.to_string());
    assert_eq!(move_op4["connection_id"], MINE);
    assert_eq!(app.voice.streams.watching, vec![stage_key.clone()]);
    sent.push(move_op4);
    // Whatever happens in the old channel meanwhile does not put its keys back.
    sent.extend(op4(&shares(&mut app, ADA, "fresh-lark")));
    sent.extend(op4(&user(&mut app, UserAction::ToggleSelfMute)));

    for op4 in &sent {
        let channel = op4["channel_id"].as_str().expect("a channel");
        for key in keys_of(op4) {
            let key: StreamKey = key.parse().expect("a key");
            assert!(key.is_sendable(), "{key}");
            assert_eq!(
                key.channel_id.map(|id| id.0.to_string()).as_deref(),
                Some(channel)
            );
            assert_eq!(key.guild_id(), Some(FORKED));
        }
    }
    assert!(sent.iter().any(|op4| !keys_of(op4).is_empty()));
}

#[test]
fn video_subscribed_iff_watched() {
    let mut app = connected_app();
    let ada = hangout_key(ADAS);
    let ada_identity = identity(ADA, ADAS);
    let effects = ada_publishes(&mut app);
    assert!(subscriptions(&effects).contains(&(
        ada_identity.clone(),
        TrackSource::ScreenShare,
        false
    )));

    let effects = user(&mut app, UserAction::WatchStream(ada.clone()));
    assert!(subscriptions(&effects).contains(&(
        ada_identity.clone(),
        TrackSource::ScreenShare,
        true
    )));
    // Told once.
    assert!(subscriptions(&user(&mut app, UserAction::ToggleSelfMute)).is_empty());

    // Watching Bob instead stops Ada's video.
    let effects = user(&mut app, UserAction::WatchStream(hangout_key(BOBS)));
    assert!(subscriptions(&effects).contains(&(
        ada_identity.clone(),
        TrackSource::ScreenShare,
        false
    )));
    let effects = user(&mut app, UserAction::AddStream(ada.clone()));
    assert!(subscriptions(&effects).contains(&(
        ada_identity.clone(),
        TrackSource::ScreenShare,
        true
    )));
    // A restored room is asked again for what it receives.
    room(&mut app, VoiceEvent::Reconnecting);
    let effects = room(&mut app, VoiceEvent::Reconnected);
    assert_eq!(
        subscriptions(&effects)
            .into_iter()
            .filter(|(_, source, _)| *source == TrackSource::ScreenShare)
            .collect::<Vec<_>>(),
        vec![(ada_identity.clone(), TrackSource::ScreenShare, true)]
    );
    let effects = user(&mut app, UserAction::StopWatching(ada));
    assert!(subscriptions(&effects).contains(&(ada_identity, TrackSource::ScreenShare, false)));

    // This client's own share is never received, watched or not.
    shares(&mut app, CHARLIE, MINE);
    let effects = room(
        &mut app,
        VoiceEvent::TrackPublished {
            identity: identity(CHARLIE, MINE),
            sid: "TR_mine".to_owned(),
            source: TrackSource::ScreenShare,
        },
    );
    assert!(subscriptions(&effects).is_empty());
}

#[test]
fn stream_audio_subscribed_iff_watched_and_not_deaf() {
    let mut app = connected_app();
    let ada_identity = identity(ADA, ADAS);
    let effects = ada_publishes(&mut app);
    assert!(subscriptions(&effects).contains(&(
        ada_identity.clone(),
        TrackSource::ScreenShareAudio,
        false
    )));

    let effects = user(&mut app, UserAction::WatchStream(hangout_key(ADAS)));
    assert!(subscriptions(&effects).contains(&(
        ada_identity.clone(),
        TrackSource::ScreenShareAudio,
        true
    )));

    // Deafened: the sound goes, the picture stays.
    let effects = user(&mut app, UserAction::ToggleSelfDeaf);
    let told = subscriptions(&effects);
    assert!(told.contains(&(ada_identity.clone(), TrackSource::ScreenShareAudio, false)));
    assert!(
        !told
            .iter()
            .any(|(_, source, _)| *source == TrackSource::ScreenShare),
        "{told:?}"
    );
    let effects = user(&mut app, UserAction::ToggleSelfDeaf);
    assert!(subscriptions(&effects).contains(&(
        ada_identity.clone(),
        TrackSource::ScreenShareAudio,
        true
    )));

    // A new publication of the audio is told again.
    let effects = room(
        &mut app,
        VoiceEvent::TrackPublished {
            identity: ada_identity.clone(),
            sid: "TR_ada_audio_2".to_owned(),
            source: TrackSource::ScreenShareAudio,
        },
    );
    assert!(subscriptions(&effects).contains(&(ada_identity, TrackSource::ScreenShareAudio, true)));
}

#[test]
fn stream_gain_is_curve_times_output_and_zero_when_muted() {
    let close = |a: f32, b: f32| (a - b).abs() < 1e-6;
    assert!(close(stream_gain(100, false, 100), 1.0));
    assert!(close(
        stream_gain(50, false, 150),
        volume_gain(50) * volume_gain(150)
    ));
    assert!(close(stream_gain(200, true, 200), 0.0));

    let mut app = connected_app();
    let ada = hangout_key(ADAS);
    let ada_identity = identity(ADA, ADAS);
    ada_publishes(&mut app);
    let effects = user(&mut app, UserAction::WatchStream(ada.clone()));
    assert_eq!(stream_gains(&effects), vec![(ada_identity.clone(), 1.0)]);

    let effects = user(
        &mut app,
        UserAction::SetStreamVolume {
            key: ada.clone(),
            percent: 50,
        },
    );
    assert_eq!(app.voice.streams.audio_prefs.volume(&ada), 50);
    assert_eq!(
        stream_gains(&effects),
        vec![(ada_identity.clone(), volume_gain(50))]
    );
    let effects = user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::OutputVolume(150)),
    );
    assert_eq!(
        stream_gains(&effects),
        vec![(ada_identity.clone(), volume_gain(50) * volume_gain(150))]
    );

    let effects = user(
        &mut app,
        UserAction::SetStreamMuted {
            key: ada.clone(),
            muted: true,
        },
    );
    assert!(app.voice.streams.audio_prefs.is_muted(&ada));
    assert_eq!(stream_gains(&effects), vec![(ada_identity.clone(), 0.0)]);
    // Muting the stream is not unsubscribing: the sound comes back at once when unmuted.
    assert!(subscriptions(&effects).is_empty());
    // The microphone of the same participant is a separate source.
    let effects = user(
        &mut app,
        UserAction::SetUserVolume {
            user_id: ADA,
            percent: 30,
        },
    );
    assert!(stream_gains(&effects).is_empty());

    // The volume is not reset by more than 200 %.
    user(
        &mut app,
        UserAction::SetStreamVolume {
            key: ada.clone(),
            percent: 250,
        },
    );
    assert_eq!(app.voice.streams.audio_prefs.volume(&ada), 200);
}

#[test]
fn viewer_chimes_debounced_and_cooled_down() {
    let mut app = connected_app();
    let (ada, bob) = (hangout_key(ADAS), hangout_key(BOBS));

    // Not at once: after the debounce.
    let effects = user(&mut app, UserAction::WatchStream(ada.clone()));
    assert!(chimes(&effects).is_empty());
    let debounce = only_timer(&effects, VIEWER_CHIME_DEBOUNCE);
    let effects = fire(&mut app, debounce);
    assert_eq!(chimes(&effects), vec![Chime::ViewerJoin]);
    let cooldown = only_timer(&effects, VIEWER_CHIME_COOLDOWN);

    // A stop within the cooldown waits for it.
    let effects = user(&mut app, UserAction::StopWatching(ada.clone()));
    let debounce = only_timer(&effects, VIEWER_CHIME_DEBOUNCE);
    assert!(chimes(&fire(&mut app, debounce)).is_empty());
    let effects = fire(&mut app, cooldown);
    assert_eq!(chimes(&effects), vec![Chime::ViewerLeave]);
    let cooldown = only_timer(&effects, VIEWER_CHIME_COOLDOWN);
    assert!(chimes(&fire(&mut app, cooldown)).is_empty());

    // Changes in quick succession make one sound, the last one's.
    let first = user(&mut app, UserAction::WatchStream(ada.clone()));
    let second = user(&mut app, UserAction::AddStream(bob));
    let third = user(&mut app, UserAction::StopWatchingAll);
    let stale = only_timer(&first, VIEWER_CHIME_DEBOUNCE);
    only_timer(&second, VIEWER_CHIME_DEBOUNCE);
    let last = only_timer(&third, VIEWER_CHIME_DEBOUNCE);
    assert!(chimes(&fire(&mut app, stale)).is_empty(), "debounced again");
    let effects = fire(&mut app, last);
    assert_eq!(chimes(&effects), vec![Chime::ViewerLeave]);
    let cooldown = only_timer(&effects, VIEWER_CHIME_COOLDOWN);
    fire(&mut app, cooldown);

    // What changes nothing makes no sound; switching streams is a join.
    assert!(
        timers(
            &user(&mut app, UserAction::StopWatchingAll),
            VIEWER_CHIME_DEBOUNCE
        )
        .is_empty()
    );
    let effects = user(&mut app, UserAction::WatchStream(ada.clone()));
    let effects = fire(&mut app, only_timer(&effects, VIEWER_CHIME_DEBOUNCE));
    assert_eq!(chimes(&effects), vec![Chime::ViewerJoin]);
    let cooldown = only_timer(&effects, VIEWER_CHIME_COOLDOWN);
    let effects = user(&mut app, UserAction::WatchStream(hangout_key(BOBS)));
    let effects = fire(&mut app, only_timer(&effects, VIEWER_CHIME_DEBOUNCE));
    assert!(chimes(&effects).is_empty(), "cooling down");
    assert_eq!(chimes(&fire(&mut app, cooldown)), vec![Chime::ViewerJoin]);

    // The sharer hears nothing when others start watching.
    let effects = state_update(
        &mut app,
        state_with(
            Some(HANGOUT),
            ADA,
            ADAS,
            json!({ "self_stream": true, "viewer_stream_keys": [hangout_key(BOBS).to_string()] }),
        ),
    );
    assert!(timers(&effects, VIEWER_CHIME_DEBOUNCE).is_empty());
}

#[test]
fn ended_and_buffering_states() {
    let mut app = connected_app();
    let ada = hangout_key(ADAS);
    let ada_identity = identity(ADA, ADAS);
    ada_publishes(&mut app);
    assert!(app.voice.streams.remote_for(&ada).is_none(), "not watched");

    let effects = user(&mut app, UserAction::WatchStream(ada.clone()));
    let remote = app.voice.streams.remote_for(&ada).expect("watched");
    assert_eq!(remote.sid, ADA_VIDEO);
    assert_eq!(remote.state, RemoteStreamState::Waiting);
    let buffering = only_timer(&effects, BUFFERING_AFTER);
    fire(&mut app, buffering);
    assert_eq!(
        app.voice
            .streams
            .remote_for(&ada)
            .map(|remote| &remote.state),
        Some(&RemoteStreamState::Buffering)
    );

    let frame = |width, height| VoiceEvent::VideoFrameInfo {
        identity: ada_identity.clone(),
        sid: ADA_VIDEO.to_owned(),
        width,
        height,
    };
    room(&mut app, frame(1920, 1080));
    assert_eq!(
        app.voice
            .streams
            .remote_for(&ada)
            .map(|remote| &remote.state),
        Some(&RemoteStreamState::Playing {
            width: 1920,
            height: 1080
        })
    );
    room(&mut app, frame(1280, 720));
    assert_eq!(
        app.voice
            .streams
            .remote_for(&ada)
            .map(|remote| &remote.state),
        Some(&RemoteStreamState::Playing {
            width: 1280,
            height: 720
        })
    );

    // The share ends while watched: "Stream ended", until the user stops watching.
    room(
        &mut app,
        VoiceEvent::TrackUnpublished {
            identity: ada_identity.clone(),
            sid: ADA_VIDEO.to_owned(),
        },
    );
    assert_eq!(
        app.voice
            .streams
            .remote_for(&ada)
            .map(|remote| &remote.state),
        Some(&RemoteStreamState::Ended)
    );
    assert_eq!(app.voice.streams.watching, vec![ada.clone()]);

    // She shares again: a new publication, waiting for its first frame, and a frame in
    // time keeps it from buffering.
    let effects = room(
        &mut app,
        VoiceEvent::TrackPublished {
            identity: ada_identity.clone(),
            sid: "TR_ada_video_2".to_owned(),
            source: TrackSource::ScreenShare,
        },
    );
    let remote = app.voice.streams.remote_for(&ada).expect("watched");
    assert_eq!(remote.sid, "TR_ada_video_2");
    assert_eq!(remote.state, RemoteStreamState::Waiting);
    let buffering = only_timer(&effects, BUFFERING_AFTER);
    room(
        &mut app,
        VoiceEvent::VideoFrameInfo {
            identity: ada_identity.clone(),
            sid: "TR_ada_video_2".to_owned(),
            width: 640,
            height: 360,
        },
    );
    fire(&mut app, buffering);
    assert_eq!(
        app.voice
            .streams
            .remote_for(&ada)
            .map(|remote| &remote.state),
        Some(&RemoteStreamState::Playing {
            width: 640,
            height: 360
        })
    );

    // The room cannot receive it.
    room(
        &mut app,
        VoiceEvent::SubscriptionFailed {
            identity: ada_identity,
            sid: "TR_ada_video_2".to_owned(),
            error: "track not found".to_owned(),
        },
    );
    assert_eq!(
        app.voice
            .streams
            .remote_for(&ada)
            .map(|remote| &remote.state),
        Some(&RemoteStreamState::Failed {
            code: "track not found".to_owned()
        })
    );

    user(&mut app, UserAction::StopWatching(ada.clone()));
    assert!(app.voice.streams.remote_for(&ada).is_none());
}

#[test]
fn audio_prefs_expire_after_6h() {
    assert_eq!(STREAM_AUDIO_PREFS_TTL, Duration::from_secs(6 * 60 * 60));
    assert_eq!(
        STREAM_AUDIO_PREFS_PRUNE_INTERVAL,
        Duration::from_secs(10 * 60)
    );
    let (ada, bob) = (hangout_key(ADAS), hangout_key(BOBS));

    // What the settings file holds: Bob's entry was last used 6 h ago in store time.
    let mut settings = LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned());
    let clock = Duration::from_secs(7 * 60 * 60);
    *settings.stream_audio = StreamAudioPrefs {
        entries: BTreeMap::from([(
            bob.clone(),
            StreamAudioPref {
                volume: 30,
                muted: true,
                last_used: clock - STREAM_AUDIO_PREFS_TTL,
            },
        )]),
        clock,
    };
    let mut app = new_app();
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
    // Pruned on load.
    assert!(app.voice.streams.audio_prefs.entries.is_empty());
    assert_eq!(app.voice.streams.audio_prefs.volume(&bob), 100);
    assert!(!app.voice.streams.audio_prefs.is_muted(&bob));

    log_in(&mut app);
    connect(&mut app);
    shares(&mut app, ADA, ADAS);
    let mut effects = user(
        &mut app,
        UserAction::SetStreamVolume {
            key: ada.clone(),
            percent: 40,
        },
    );
    // Kept in the local settings.
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Persist(PersistOp::SaveAccountLocal(saved))
            if saved.stream_audio.volume(&ada) == 40
    )));

    // Every 10 min of store time the old entries go; a watched stream's entry stays in use.
    user(&mut app, UserAction::WatchStream(ada.clone()));
    for _ in 0..40 {
        let timer = only_timer(&effects, STREAM_AUDIO_PREFS_PRUNE_INTERVAL);
        effects = fire(&mut app, timer);
    }
    assert_eq!(app.voice.streams.audio_prefs.volume(&ada), 40);

    user(&mut app, UserAction::StopWatching(ada.clone()));
    let mut saved = None;
    for _ in 0..35 {
        let timer = only_timer(&effects, STREAM_AUDIO_PREFS_PRUNE_INTERVAL);
        effects = fire(&mut app, timer);
    }
    assert_eq!(
        app.voice.streams.audio_prefs.volume(&ada),
        40,
        "not yet 6 h"
    );
    let timer = only_timer(&effects, STREAM_AUDIO_PREFS_PRUNE_INTERVAL);
    effects = fire(&mut app, timer);
    for effect in &effects {
        if let Effect::Persist(PersistOp::SaveAccountLocal(settings)) = effect {
            saved = Some(settings.stream_audio.clone());
        }
    }
    assert!(
        app.voice.streams.audio_prefs.entries.is_empty(),
        "6 h unused"
    );
    assert_eq!(app.voice.streams.audio_prefs.volume(&ada), 100);
    assert!(saved.is_some_and(|prefs| prefs.entries.is_empty()));
    // Nothing left to expire: no more timers.
    assert!(timers(&effects, STREAM_AUDIO_PREFS_PRUNE_INTERVAL).is_empty());
}

// A watched stream that ends stops being watched by itself (#867), as in the original.

/// The room announces `user` with a screen share published as `sid`.
fn publishes(app: &mut App, user: Snowflake, connection: &str, sid: &str) -> Vec<Effect> {
    let mut effects = room(
        app,
        VoiceEvent::ParticipantJoined {
            identity: identity(user, connection),
        },
    );
    effects.extend(room(
        app,
        VoiceEvent::TrackPublished {
            identity: identity(user, connection),
            sid: sid.to_owned(),
            source: TrackSource::ScreenShare,
        },
    ));
    effects
}

fn unpublishes(app: &mut App, user: Snowflake, connection: &str, sid: &str) -> Vec<Effect> {
    room(
        app,
        VoiceEvent::TrackUnpublished {
            identity: identity(user, connection),
            sid: sid.to_owned(),
        },
    )
}

/// The voice state of `user` saying they stopped sharing, still in "Hangout".
fn stops_sharing(app: &mut App, user: Snowflake, connection: &str) -> Vec<Effect> {
    state_update(app, state_with(Some(HANGOUT), user, connection, json!({})))
}

fn no_chime_requested(effects: &[Effect]) -> bool {
    timers(effects, VIEWER_CHIME_DEBOUNCE).is_empty()
}

#[test]
fn sharer_stopping_ends_the_watch() {
    // The voice state says it first, the publication goes after: watched until both say
    // so, then dropped at once, and the gateway is told in the same event.
    let mut app = connected_app();
    let ada = hangout_key(ADAS);
    ada_publishes(&mut app);
    user(&mut app, UserAction::WatchStream(ada.clone()));
    let effects = stops_sharing(&mut app, ADA, ADAS);
    assert!(op4(&effects).is_empty(), "{effects:#?}");
    assert_eq!(app.voice.streams.watching, vec![ada.clone()]);
    let effects = unpublishes(&mut app, ADA, ADAS, ADA_VIDEO);
    assert!(app.voice.streams.watching.is_empty());
    assert!(app.voice.streams.remote_for(&ada).is_none());
    assert!(keys_of(&only_op4(&effects)).is_empty());
    assert!(no_chime_requested(&effects), "the user did nothing");

    // The publication goes first: "Stream ended" while the voice state still shares, and
    // the voice state then ends it at once, without waiting out the grace.
    let mut app = connected_app();
    ada_publishes(&mut app);
    user(&mut app, UserAction::WatchStream(ada.clone()));
    let effects = unpublishes(&mut app, ADA, ADAS, ADA_VIDEO);
    let grace = only_timer(&effects, REPUBLISH_GRACE);
    assert_eq!(
        app.voice
            .streams
            .remote_for(&ada)
            .map(|remote| &remote.state),
        Some(&RemoteStreamState::Ended)
    );
    let effects = stops_sharing(&mut app, ADA, ADAS);
    assert!(app.voice.streams.watching.is_empty());
    assert!(keys_of(&only_op4(&effects)).is_empty());
    // The grace firing later changes nothing.
    assert!(op4(&fire(&mut app, grace)).is_empty());

    // A new share of the same connection afterwards is not watched by itself.
    shares(&mut app, ADA, ADAS);
    room(
        &mut app,
        VoiceEvent::TrackPublished {
            identity: identity(ADA, ADAS),
            sid: "TR_ada_video_2".to_owned(),
            source: TrackSource::ScreenShare,
        },
    );
    assert!(app.voice.streams.watching.is_empty());
    assert!(app.voice.streams.remote_for(&ada).is_none());
}

#[test]
fn sharer_leaving_ends_the_watch() {
    let mut app = connected_app();
    let ada = hangout_key(ADAS);
    ada_publishes(&mut app);
    user(&mut app, UserAction::WatchStream(ada.clone()));
    // Her voice state leaves before the room says anything.
    let effects = state_update(&mut app, state_with(None, ADA, ADAS, json!({})));
    assert!(app.voice.streams.watching.is_empty());
    assert!(keys_of(&only_op4(&effects)).is_empty());
    let effects = room(
        &mut app,
        VoiceEvent::ParticipantLeft {
            identity: identity(ADA, ADAS),
        },
    );
    assert!(op4(&effects).is_empty());

    // The room says it first (her participant goes, the voice state is still there): the
    // publication is gone while she still shares, so the grace runs; her voice state
    // leaving ends it.
    let mut app = connected_app();
    ada_publishes(&mut app);
    user(&mut app, UserAction::WatchStream(ada.clone()));
    let effects = room(
        &mut app,
        VoiceEvent::ParticipantLeft {
            identity: identity(ADA, ADAS),
        },
    );
    only_timer(&effects, REPUBLISH_GRACE);
    assert_eq!(app.voice.streams.watching, vec![ada.clone()]);
    state_update(&mut app, state_with(None, ADA, ADAS, json!({})));
    assert!(app.voice.streams.watching.is_empty());
}

#[test]
fn a_brief_interruption_keeps_the_watch_a_longer_one_ends_it() {
    let mut app = connected_app();
    let ada = hangout_key(ADAS);
    ada_publishes(&mut app);
    user(&mut app, UserAction::WatchStream(ada.clone()));

    // Unpublished and published again within the grace: still watched, the new
    // publication received, and the old grace does nothing.
    let effects = unpublishes(&mut app, ADA, ADAS, ADA_VIDEO);
    let grace = only_timer(&effects, REPUBLISH_GRACE);
    let effects = room(
        &mut app,
        VoiceEvent::TrackPublished {
            identity: identity(ADA, ADAS),
            sid: "TR_ada_video_2".to_owned(),
            source: TrackSource::ScreenShare,
        },
    );
    assert!(
        subscriptions(&effects).contains(&(identity(ADA, ADAS), TrackSource::ScreenShare, true)),
        "{effects:#?}"
    );
    let effects = fire(&mut app, grace);
    assert_eq!(app.voice.streams.watching, vec![ada.clone()]);
    assert!(op4(&effects).is_empty());
    assert_eq!(
        app.voice
            .streams
            .remote_for(&ada)
            .map(|remote| &remote.state),
        Some(&RemoteStreamState::Waiting)
    );

    // Unpublished and not back within REPUBLISH_GRACE (4 s, the original's
    // `PUBLISHER_REPUBLISH_GRACE_MS`): no longer watched, and the gateway is told.
    assert_eq!(REPUBLISH_GRACE, Duration::from_secs(4));
    let effects = unpublishes(&mut app, ADA, ADAS, "TR_ada_video_2");
    let grace = only_timer(&effects, REPUBLISH_GRACE);
    // Other events meanwhile do not restart it.
    let effects = room(&mut app, VoiceEvent::ActiveSpeakers(Vec::new()));
    assert!(timers(&effects, REPUBLISH_GRACE).is_empty());
    let effects = fire(&mut app, grace);
    assert!(app.voice.streams.watching.is_empty());
    assert!(app.voice.streams.remote_for(&ada).is_none());
    assert!(keys_of(&only_op4(&effects)).is_empty());
    assert!(no_chime_requested(&effects));
}

#[test]
fn ending_one_of_two_watched_streams_keeps_the_other() {
    let mut app = connected_app();
    let (ada, bob) = (hangout_key(ADAS), hangout_key(BOBS));
    ada_publishes(&mut app);
    publishes(&mut app, BOB, BOBS, "TR_bob_video");
    user(&mut app, UserAction::WatchStream(ada.clone()));
    user(&mut app, UserAction::AddStream(bob.clone()));

    unpublishes(&mut app, BOB, BOBS, "TR_bob_video");
    let effects = stops_sharing(&mut app, BOB, BOBS);
    assert_eq!(app.voice.streams.watching, vec![ada.clone()]);
    assert_eq!(keys_of(&only_op4(&effects)), vec![ada.to_string()]);
    assert!(app.voice.streams.remote_for(&ada).is_some());

    // The other by the grace.
    let mut app = connected_app();
    ada_publishes(&mut app);
    publishes(&mut app, BOB, BOBS, "TR_bob_video");
    user(&mut app, UserAction::WatchStream(ada.clone()));
    user(&mut app, UserAction::AddStream(bob.clone()));
    let effects = unpublishes(&mut app, ADA, ADAS, ADA_VIDEO);
    fire(&mut app, only_timer(&effects, REPUBLISH_GRACE));
    assert_eq!(app.voice.streams.watching, vec![bob]);
}

#[test]
fn own_room_being_replaced_ends_no_watch() {
    let mut app = connected_app();
    let ada = hangout_key(ADAS);
    ada_publishes(&mut app);
    user(&mut app, UserAction::WatchStream(ada.clone()));

    // A new voice server: the room is replaced and announces everyone again. Meanwhile
    // nothing is published, but no grace runs.
    let effects = dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    );
    assert!(timers(&effects, REPUBLISH_GRACE).is_empty(), "{effects:#?}");
    assert_eq!(app.voice.streams.watching, vec![ada.clone()]);
    // The room is back and announces the share: watched as before.
    room(&mut app, VoiceEvent::Connected);
    let effects = ada_publishes(&mut app);
    assert!(timers(&effects, REPUBLISH_GRACE).is_empty(), "{effects:#?}");
    assert_eq!(app.voice.streams.watching, vec![ada.clone()]);
    assert_eq!(
        app.voice
            .streams
            .remote_for(&ada)
            .map(|remote| &remote.state),
        Some(&RemoteStreamState::Waiting)
    );

    // The room is back without it: the grace starts then.
    let mut app = connected_app();
    ada_publishes(&mut app);
    user(&mut app, UserAction::WatchStream(ada.clone()));
    dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    );
    let effects = room(&mut app, VoiceEvent::Connected);
    let grace = only_timer(&effects, REPUBLISH_GRACE);
    fire(&mut app, grace);
    assert!(app.voice.streams.watching.is_empty());
}
