//! Stream previews (Screen share plan, Task 13; spec §3.6 and §6.3 "Previews (sharer)" and
//! "Previews (viewer)"): the sharer's upload schedule (bootstrap, steady with jitter only
//! while someone watches, the idle poll, the privacy switch), and the viewer's fetches (the
//! streams of the selected channel every 60 s, the 404 retries, hovered streams), driven
//! through `App::apply` with the scrubbed fixtures in `fixtures/`.

use flaxative_core::voice::LocalPublication;
use std::collections::BTreeSet;
use std::time::Duration;

use flaxative_core::voice::stream::{
    PREVIEW_BOOTSTRAP_ATTEMPTS, PREVIEW_BOOTSTRAP_INTERVAL, PREVIEW_IDLE_POLL,
    PREVIEW_REFRESH_INTERVAL, PREVIEW_UPLOAD_INTERVAL, PREVIEW_UPLOAD_JITTER, PreviewState, jitter,
    preview_state,
};
use flaxative_core::voice::{
    CaptureCapabilities, CaptureEvent, CaptureSourceInfo, CaptureSources, SourceChoice, SourceKind,
    TrackSource, VoiceConnection, VoiceEvent, VoiceSettingChange,
};
use flaxative_core::{
    ApiRequest, ApiResult, App, CoreConfig, CoreError, CoreEvent, Effect, EffectId, TimerId,
    UserAction,
};
use fluxer_proto::stream::StreamKey;
use fluxer_proto::{GatewayEvent, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");

// Ids of `fixtures/gateway/ready.json`. Charlie owns "Forked", so he may stream.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);

/// The connection id of the `VOICE_SERVER_UPDATE` fixture.
const MINE: &str = "amber-kestrel";
const ADAS: &str = "quiet-otter";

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

fn fire(app: &mut App, timer: TimerId) -> Vec<Effect> {
    app.apply(CoreEvent::Timer(timer))
}

fn new_app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

fn logged_in_app() -> App {
    let mut app = new_app();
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

/// `d` of a `VOICE_STATE_UPDATE` for a connection in "Hangout", with some fields replaced.
fn state_with(user: Snowflake, connection: &str, overrides: &Value) -> Value {
    let mut state = json!({
        "guild_id": FORKED.0.to_string(),
        "channel_id": HANGOUT.0.to_string(),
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

/// A logged-in app connected to "Hangout" as [`MINE`], with Ada there.
fn connected_app() -> App {
    let mut app = logged_in_app();
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
        },
    );
    state_update(&mut app, state_with(CHARLIE, MINE, &json!({})));
    dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    );
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
    state_update(&mut app, state_with(ADA, ADAS, &json!({})));
    app
}

fn own_key() -> StreamKey {
    StreamKey::new(Some(FORKED), Some(HANGOUT), MINE)
}

fn adas_key() -> StreamKey {
    StreamKey::new(Some(FORKED), Some(HANGOUT), ADAS)
}

/// Takes `app` to a published share the server confirmed; returns every effect on the way.
fn go_live(app: &mut App) -> Vec<Effect> {
    let mut effects = app.apply(CoreEvent::Capture(CaptureEvent::Sources(CaptureSources {
        sources: vec![CaptureSourceInfo {
            id: "screen-1".to_owned(),
            kind: SourceKind::Screen,
            title: "Screen 1".to_owned(),
            app_name: None,
            pid: None,
            hints: Default::default(),
        }],
        capabilities: CaptureCapabilities {
            in_app_picker: true,
            window_audio: true,
        },
    })));
    effects.extend(user(
        app,
        UserAction::OpenScreenSharePicker { switch: false },
    ));
    effects.extend(user(
        app,
        UserAction::StartScreenShare(SourceChoice::Source("screen-1".to_owned())),
    ));
    effects.extend(app.apply(CoreEvent::Capture(CaptureEvent::Started {
        width: 1920,
        height: 1080,
    })));
    let share = app
        .voice
        .streams
        .own_share()
        .expect("the share is publishing");
    effects.extend(app.apply(CoreEvent::Voice(VoiceEvent::LocalTrackPublished {
        sid: "TR_my_video".to_owned(),
        source: TrackSource::ScreenShare,
        publication: LocalPublication::Share(share),
    })));
    effects.extend(state_update(
        app,
        state_with(
            CHARLIE,
            MINE,
            &json!({ "self_stream": true, "viewer_stream_keys": [own_key().to_string()] }),
        ),
    ));
    effects
}

/// Ada starts sharing in "Hangout".
fn ada_streams(app: &mut App) -> Vec<Effect> {
    state_update(app, state_with(ADA, ADAS, &json!({ "self_stream": true })))
}

/// Ada watches this client's share, or stops doing so.
fn ada_watches(app: &mut App, watching: bool) -> Vec<Effect> {
    let keys: Vec<String> = if watching {
        vec![own_key().to_string()]
    } else {
        Vec::new()
    };
    state_update(
        app,
        state_with(ADA, ADAS, &json!({ "viewer_stream_keys": keys })),
    )
}

fn select_hangout(app: &mut App) -> Vec<Effect> {
    let mut effects = user(app, UserAction::SelectGuild(Some(FORKED)));
    effects.extend(user(app, UserAction::SelectChannel(HANGOUT)));
    effects
}

/// The preview uploads among the effects.
fn uploads(effects: &[Effect]) -> Vec<(StreamKey, Snowflake)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req: ApiRequest::UploadStreamPreview { key, channel_id },
                ..
            } => Some((key.clone(), *channel_id)),
            _ => None,
        })
        .collect()
}

/// The preview fetches among the effects.
fn fetches(effects: &[Effect]) -> Vec<(EffectId, StreamKey)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::FetchStreamPreview { key },
            } => Some((*id, key.clone())),
            _ => None,
        })
        .collect()
}

fn timers(effects: &[Effect], after: Duration) -> Vec<TimerId> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after: wait } if *wait == after => Some(*id),
            _ => None,
        })
        .collect()
}

/// The one timer of `after` among the effects.
fn timer(effects: &[Effect], after: Duration) -> TimerId {
    match timers(effects, after).as_slice() {
        [id] => *id,
        other => panic!("expected one {after:?} timer, got {other:?} in {effects:#?}"),
    }
}

/// The steady upload timers (4 min ± 60 s) among the effects, with their delays.
fn steady_timers(effects: &[Effect]) -> Vec<(TimerId, Duration)> {
    let low = PREVIEW_UPLOAD_INTERVAL - PREVIEW_UPLOAD_JITTER;
    let high = PREVIEW_UPLOAD_INTERVAL + PREVIEW_UPLOAD_JITTER;
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } if (low..=high).contains(after) => Some((*id, *after)),
            _ => None,
        })
        .collect()
}

fn answer(app: &mut App, key: &StreamKey, found: bool) -> Vec<Effect> {
    app.apply(CoreEvent::Api(ApiResult::StreamPreview {
        key: key.clone(),
        found,
    }))
}

/// A live share whose bootstrap ended with a successful upload; returns the pending
/// bootstrap timer.
fn live_and_uploaded(app: &mut App) -> TimerId {
    let effects = go_live(app);
    assert_eq!(uploads(&effects).len(), 1, "{effects:#?}");
    let pending = timer(&effects, PREVIEW_BOOTSTRAP_INTERVAL);
    app.apply(CoreEvent::Api(ApiResult::StreamPreviewUploaded));
    pending
}

#[test]
fn bootstrap_10_attempts_1s_apart() {
    let mut app = connected_app();
    let effects = go_live(&mut app);
    // The first upload goes out as soon as the share is published, for its own key.
    assert_eq!(uploads(&effects), vec![(own_key(), HANGOUT)]);
    let mut pending = timer(&effects, PREVIEW_BOOTSTRAP_INTERVAL);

    // No upload succeeds: the bootstrap tries 1 s apart, ten times in all.
    for attempt in 2..=PREVIEW_BOOTSTRAP_ATTEMPTS {
        let effects = fire(&mut app, pending);
        assert_eq!(
            uploads(&effects),
            vec![(own_key(), HANGOUT)],
            "attempt {attempt}"
        );
        pending = timer(&effects, PREVIEW_BOOTSTRAP_INTERVAL);
    }

    // Then, with nobody watching, it waits.
    let effects = fire(&mut app, pending);
    assert!(uploads(&effects).is_empty(), "{effects:#?}");
    timer(&effects, PREVIEW_IDLE_POLL);

    // A successful upload ends the bootstrap early.
    let mut app = connected_app();
    let pending = live_and_uploaded(&mut app);
    let effects = fire(&mut app, pending);
    assert!(uploads(&effects).is_empty(), "{effects:#?}");
    timer(&effects, PREVIEW_IDLE_POLL);
}

#[test]
fn then_every_4min_with_bounded_jitter_only_with_viewers() {
    let mut app = connected_app();
    let pending = live_and_uploaded(&mut app);
    let effects = fire(&mut app, pending);
    let idle = timer(&effects, PREVIEW_IDLE_POLL);

    // Someone starts watching: an upload goes out at once, the next one about 4 min later.
    let effects = ada_watches(&mut app, true);
    assert_eq!(uploads(&effects), vec![(own_key(), HANGOUT)]);
    let mut steady = steady_timers(&effects);
    assert_eq!(steady.len(), 1, "{effects:#?}");
    // The idle poll that was pending no longer uploads.
    assert!(uploads(&fire(&mut app, idle)).is_empty());

    let mut delays = BTreeSet::new();
    for _ in 0..5 {
        let (id, delay) = steady[0];
        delays.insert(delay);
        let effects = fire(&mut app, id);
        assert_eq!(uploads(&effects), vec![(own_key(), HANGOUT)]);
        steady = steady_timers(&effects);
        assert_eq!(steady.len(), 1, "{effects:#?}");
    }
    // The jitter moves the uploads apart (it is derived from the key and the upload count).
    assert!(delays.len() > 1, "{delays:?}");

    // Nobody watches any more: the next turn only polls.
    ada_watches(&mut app, false);
    let effects = fire(&mut app, steady[0].0);
    assert!(uploads(&effects).is_empty(), "{effects:#?}");
    timer(&effects, PREVIEW_IDLE_POLL);

    // The jitter is deterministic and within ±60 s of 4 min.
    let key = own_key();
    let mut seen = BTreeSet::new();
    for n in 0..1000 {
        let offset = jitter(&key, n);
        assert_eq!(offset, jitter(&key, n));
        assert!(offset <= PREVIEW_UPLOAD_JITTER * 2, "{offset:?}");
        seen.insert(offset);
    }
    assert!(seen.len() > 100, "the jitter barely varies: {}", seen.len());
    assert_ne!(jitter(&key, 0), jitter(&adas_key(), 0));
}

#[test]
fn no_viewers_polls_every_5s() {
    let mut app = connected_app();
    let mut pending = live_and_uploaded(&mut app);
    for _ in 0..3 {
        let effects = fire(&mut app, pending);
        assert!(uploads(&effects).is_empty(), "{effects:#?}");
        assert!(steady_timers(&effects).is_empty());
        pending = timer(&effects, PREVIEW_IDLE_POLL);
    }
    // Ada's own watching of someone else's stream is no demand for this one.
    let effects = state_update(
        &mut app,
        state_with(
            ADA,
            ADAS,
            &json!({ "viewer_stream_keys": [adas_key().to_string()] }),
        ),
    );
    assert!(uploads(&effects).is_empty());
    let effects = fire(&mut app, pending);
    assert!(uploads(&effects).is_empty());
    timer(&effects, PREVIEW_IDLE_POLL);
}

#[test]
fn privacy_switch_stops_uploads_at_once() {
    let mut app = connected_app();
    let effects = go_live(&mut app);
    let pending = timer(&effects, PREVIEW_BOOTSTRAP_INTERVAL);
    ada_watches(&mut app, true);

    let effects = user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::DisableStreamPreviews(true)),
    );
    assert!(app.machine.voice.settings.disable_stream_previews);
    assert!(uploads(&effects).is_empty());
    // The pending turn does nothing and arms nothing.
    let effects = fire(&mut app, pending);
    assert!(uploads(&effects).is_empty(), "{effects:#?}");
    assert!(timers(&effects, PREVIEW_BOOTSTRAP_INTERVAL).is_empty());
    assert!(timers(&effects, PREVIEW_IDLE_POLL).is_empty());
    assert!(steady_timers(&effects).is_empty());
    // Nothing else (a watcher arriving) brings them back.
    assert!(uploads(&ada_watches(&mut app, false)).is_empty());
    assert!(uploads(&ada_watches(&mut app, true)).is_empty());

    // Switched off again, the share uploads again.
    let effects = user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::DisableStreamPreviews(false)),
    );
    assert_eq!(uploads(&effects), vec![(own_key(), HANGOUT)]);

    // A share started with the switch on never uploads.
    let mut app = connected_app();
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::DisableStreamPreviews(true)),
    );
    let effects = go_live(&mut app);
    assert!(uploads(&effects).is_empty(), "{effects:#?}");
    assert!(timers(&effects, PREVIEW_BOOTSTRAP_INTERVAL).is_empty());

    // The switch is kept in the local settings.
    let stored = app.machine.voice.settings.stored();
    assert!(
        stored
            .iter()
            .any(|(name, value)| *name == "disable_stream_previews"
                && *value == flaxative_core::voice::StoredValue::Bool(true)),
        "{stored:?}"
    );
    let loaded = flaxative_core::voice::VoiceSettings::from_stored(
        stored.iter().map(|(name, value)| (*name, value.clone())),
    );
    assert!(loaded.disable_stream_previews);
    assert!(!flaxative_core::voice::VoiceSettings::default().disable_stream_previews);
}

#[test]
fn stopping_share_stops_uploads() {
    let mut app = connected_app();
    let effects = go_live(&mut app);
    let pending = timer(&effects, PREVIEW_BOOTSTRAP_INTERVAL);
    ada_watches(&mut app, true);

    let effects = user(&mut app, UserAction::StopScreenShare);
    assert!(uploads(&effects).is_empty());
    let effects = fire(&mut app, pending);
    assert!(uploads(&effects).is_empty(), "{effects:#?}");
    assert!(timers(&effects, PREVIEW_BOOTSTRAP_INTERVAL).is_empty());
    assert!(timers(&effects, PREVIEW_IDLE_POLL).is_empty());
    // A late answer to an upload changes nothing.
    let effects = app.apply(CoreEvent::Api(ApiResult::StreamPreviewUploaded));
    assert!(uploads(&effects).is_empty());

    // Leaving voice ends the share and its uploads as well.
    let mut app = connected_app();
    let effects = go_live(&mut app);
    let pending = timer(&effects, PREVIEW_BOOTSTRAP_INTERVAL);
    user(&mut app, UserAction::LeaveVoice);
    assert!(uploads(&fire(&mut app, pending)).is_empty());
}

#[test]
fn viewer_fetch_every_60s_for_channel_streams() {
    let mut app = connected_app();
    ada_streams(&mut app);
    assert_eq!(preview_state(&app, &adas_key()), PreviewState::default());

    // Showing the channel fetches the preview of each of its streams, not of the own share.
    let effects = select_hangout(&mut app);
    let fetched = fetches(&effects);
    assert_eq!(
        fetched
            .iter()
            .map(|(_, key)| key.clone())
            .collect::<Vec<_>>(),
        vec![adas_key()]
    );
    // While it is on its way, nothing else asks for it.
    assert!(fetches(&ada_streams(&mut app)).is_empty());

    let effects = answer(&mut app, &adas_key(), true);
    assert_eq!(
        preview_state(&app, &adas_key()),
        PreviewState {
            version: 1,
            missing: false
        }
    );
    let refresh = timer(&effects, PREVIEW_REFRESH_INTERVAL);

    // Every 60 s it is fetched again, and each image is a new version.
    let effects = fire(&mut app, refresh);
    assert_eq!(fetches(&effects).len(), 1, "{effects:#?}");
    let effects = answer(&mut app, &adas_key(), true);
    assert_eq!(preview_state(&app, &adas_key()).version, 2);
    let refresh = timer(&effects, PREVIEW_REFRESH_INTERVAL);

    // A failure other than "none yet" tries again 60 s later.
    let effects = fire(&mut app, refresh);
    let (id, _) = fetches(&effects)[0].clone();
    let effects = app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("offline".to_owned()),
    });
    let refresh = timer(&effects, PREVIEW_REFRESH_INTERVAL);
    assert_eq!(preview_state(&app, &adas_key()).version, 2);

    // Another channel shown: the refresh stops.
    user(&mut app, UserAction::SelectGuild(None));
    let effects = fire(&mut app, refresh);
    assert!(fetches(&effects).is_empty(), "{effects:#?}");

    // The stream ends: what was known of its preview goes.
    select_hangout(&mut app);
    state_update(&mut app, state_with(ADA, ADAS, &json!({})));
    assert_eq!(preview_state(&app, &adas_key()), PreviewState::default());
}

#[test]
fn not_found_retries_every_1s_for_10_attempts() {
    let mut app = connected_app();
    ada_streams(&mut app);
    let effects = select_hangout(&mut app);
    assert_eq!(fetches(&effects).len(), 1);

    // "None yet" is asked again 1 s later, until ten answers said so.
    for miss in 1..PREVIEW_BOOTSTRAP_ATTEMPTS {
        let effects = answer(&mut app, &adas_key(), false);
        assert!(preview_state(&app, &adas_key()).missing);
        let retry = timer(&effects, PREVIEW_BOOTSTRAP_INTERVAL);
        let effects = fire(&mut app, retry);
        assert_eq!(fetches(&effects).len(), 1, "miss {miss}: {effects:#?}");
    }
    let effects = answer(&mut app, &adas_key(), false);
    assert!(timers(&effects, PREVIEW_BOOTSTRAP_INTERVAL).is_empty());
    let refresh = timer(&effects, PREVIEW_REFRESH_INTERVAL);
    assert_eq!(
        preview_state(&app, &adas_key()),
        PreviewState {
            version: 0,
            missing: true
        }
    );

    // An image at last: no longer missing; a later "none" starts the fast retries again.
    fire(&mut app, refresh);
    let effects = answer(&mut app, &adas_key(), true);
    assert_eq!(
        preview_state(&app, &adas_key()),
        PreviewState {
            version: 1,
            missing: false
        }
    );
    let effects = fire(&mut app, timer(&effects, PREVIEW_REFRESH_INTERVAL));
    assert_eq!(fetches(&effects).len(), 1);
    let effects = answer(&mut app, &adas_key(), false);
    assert!(preview_state(&app, &adas_key()).missing);
    timer(&effects, PREVIEW_BOOTSTRAP_INTERVAL);
}

#[test]
fn hover_request_fetches_once_then_refreshes() {
    let mut app = connected_app();
    ada_streams(&mut app);
    // The channel is not shown: nothing is fetched by itself.
    user(&mut app, UserAction::SelectGuild(None));

    // Hovering asks once.
    let effects = user(&mut app, UserAction::RequestStreamPreview(adas_key()));
    assert_eq!(fetches(&effects).len(), 1);
    let effects = user(&mut app, UserAction::RequestStreamPreview(adas_key()));
    assert!(fetches(&effects).is_empty(), "already on its way");
    let effects = answer(&mut app, &adas_key(), true);
    assert_eq!(preview_state(&app, &adas_key()).version, 1);
    let refresh = timer(&effects, PREVIEW_REFRESH_INTERVAL);

    // Hovered again within the minute: the image is fresh, nothing is fetched now, and it is
    // refreshed when the minute is over.
    let effects = user(&mut app, UserAction::RequestStreamPreview(adas_key()));
    assert!(fetches(&effects).is_empty(), "{effects:#?}");
    let effects = fire(&mut app, refresh);
    assert_eq!(fetches(&effects).len(), 1, "{effects:#?}");
    let effects = answer(&mut app, &adas_key(), true);
    assert_eq!(preview_state(&app, &adas_key()).version, 2);

    // Not hovered since: the next minute passes without a fetch, and a new hover fetches.
    let effects = fire(&mut app, timer(&effects, PREVIEW_REFRESH_INTERVAL));
    assert!(fetches(&effects).is_empty(), "{effects:#?}");
    let effects = user(&mut app, UserAction::RequestStreamPreview(adas_key()));
    assert_eq!(fetches(&effects).len(), 1);

    // A key nobody shares under is not asked for.
    let ghost = StreamKey::new(Some(FORKED), Some(HANGOUT), "nobody");
    let effects = user(&mut app, UserAction::RequestStreamPreview(ghost.clone()));
    assert!(fetches(&effects).is_empty());
    assert_eq!(preview_state(&app, &ghost), PreviewState::default());
}
