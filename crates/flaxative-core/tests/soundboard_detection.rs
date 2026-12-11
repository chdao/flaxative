//! Whether the instance has the soundboard (#1407). The soundboard is the fork server's
//! feature: an upstream Fluxer server has none of its routes and does not know its
//! permission bits. The session learns it from the discovery document's
//! `features.soundboard` when the key is there, else from one `GET /soundboard-default-sounds`
//! once the session is live; while it is not known to be there, the client shows and sends
//! nothing of the soundboard.

use flaxative_core::admin::perm_spec;
use flaxative_core::selectors::{can_use_soundboard, soundboard_picker};
use flaxative_core::voice::{
    AudioCommand, Chime, SoundBytes, SoundsStatus, VoiceConnection, VoiceEvent, VoiceTarget,
};
use flaxative_core::{
    ApiRequest, ApiResult, App, CoreConfig, CoreError, CoreEvent, Effect, EffectId, LocalSettings,
    PersistResult, SoundboardSupport, UserAction,
};
use fluxer_proto::permissions::Permissions;
use fluxer_proto::{GatewayEvent, Snowflake, SoundboardSound, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");
const DEFAULT_SOUNDS: &str = include_str!("../../../fixtures/rest/soundboard_default_sounds.json");
const ENTRANCE_SOUNDS: &str = include_str!("../../../fixtures/rest/entrance_sounds.json");

// Ids of `fixtures/gateway/ready.json`: Charlie owns "Forked", so he holds every bit.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
const MINE: &str = "amber-kestrel";
const HANGOUT_TARGET: VoiceTarget = VoiceTarget {
    guild_id: Some(FORKED),
    channel_id: HANGOUT,
};

/// What the discovery document says about the soundboard.
#[derive(Clone, Copy)]
enum Advertised {
    /// No `features.soundboard` (the fork server today, and every upstream server).
    Absent,
    Says(bool),
}

fn discovery(advertised: Advertised) -> WellKnown {
    let mut doc: Value = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let features = doc["features"].as_object_mut().expect("features");
    match advertised {
        Advertised::Absent => {
            features.remove("soundboard");
        }
        Advertised::Says(value) => {
            features.insert("soundboard".to_owned(), json!(value));
        }
    }
    serde_json::from_value(doc).expect("well_known")
}

fn new_app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("http://127.0.0.1:9/").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned()),
        cached_ready: None,
    }));
    app
}

fn ready() -> GatewayEvent {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    GatewayEvent::from_dispatch("READY", frame["d"].clone()).expect("READY")
}

fn requests(effects: &[Effect]) -> Vec<(EffectId, ApiRequest)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { id, req } => Some((*id, req.clone())),
            _ => None,
        })
        .collect()
}

/// Every request the soundboard (or its probe) can send.
fn is_soundboard_request(request: &ApiRequest) -> bool {
    matches!(
        request,
        ApiRequest::FetchDefaultSounds
            | ApiRequest::ProbeSoundboard { .. }
            | ApiRequest::FetchGuildSounds { .. }
            | ApiRequest::SendSound { .. }
            | ApiRequest::CreateSound { .. }
            | ApiRequest::UpdateSound { .. }
            | ApiRequest::DeleteSound { .. }
    )
}

/// A probe `GET /soundboard-default-sounds` that went out: its effect id (failures come back
/// with it) and its serial (its answer carries it).
#[derive(Clone, Copy, Debug)]
struct Probe {
    id: EffectId,
    serial: u64,
}

fn probes(effects: &[Effect]) -> Vec<Probe> {
    requests(effects)
        .into_iter()
        .filter_map(|(id, request)| match request {
            ApiRequest::ProbeSoundboard { probe } => Some(Probe { id, serial: probe }),
            _ => None,
        })
        .collect()
}

/// The probe answered 200 with the fixture's default sounds.
fn answer(app: &mut App, probe: Probe) -> Vec<Effect> {
    app.apply(CoreEvent::Api(ApiResult::SoundboardProbe {
        probe: probe.serial,
        sounds: default_sounds(),
    }))
}

fn fail(app: &mut App, probe: Probe, error: CoreError) -> Vec<Effect> {
    app.apply(CoreEvent::EffectFailed {
        id: probe.id,
        error,
    })
}

fn server_error() -> CoreError {
    CoreError::Http {
        status: 502,
        code: None,
        message: "Bad Gateway".to_owned(),
    }
}

/// The only probe of `effects`.
fn one_probe(effects: &[Effect]) -> Probe {
    let found = probes(effects);
    let [probe] = found[..] else {
        panic!("one probe: {effects:?}");
    };
    probe
}

/// Logs in on an instance whose discovery document says `advertised`; the effects of
/// everything up to and including `READY`.
fn log_in(app: &mut App, advertised: Advertised) -> Vec<Effect> {
    let mut effects = app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charlie@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    effects.extend(app.apply(CoreEvent::Api(ApiResult::Discover(discovery(advertised)))));
    effects.extend(app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    ))));
    effects.extend(app.apply(CoreEvent::Gateway(ready())));
    assert_eq!(app.session.user().map(|user| user.id), Some(CHARLIE));
    effects
}

/// The fixture's default sounds, each with a file (the store keeps only those it can play).
fn default_sounds() -> Vec<SoundboardSound> {
    let mut sounds: Vec<SoundboardSound> =
        serde_json::from_str(DEFAULT_SOUNDS).expect("default sounds fixture");
    for sound in &mut sounds {
        sound.url = Some(format!(
            "http://127.0.0.1:9/media/default/{}.ogg",
            sound.sound_id.0
        ));
    }
    sounds
}

fn not_found() -> CoreError {
    // What an upstream server answers for a route it does not have (`AppNotFoundHandler`).
    CoreError::Http {
        status: 404,
        code: Some("NOT_FOUND".to_owned()),
        message: "Not Found".to_owned(),
    }
}

/// Joins "Hangout" and goes all the way to `Connected`; the effects of the whole way.
fn connect(app: &mut App) -> Vec<Effect> {
    let mut effects = app.apply(CoreEvent::User(UserAction::JoinVoice {
        guild_id: HANGOUT_TARGET.guild_id,
        channel_id: HANGOUT_TARGET.channel_id,
    }));
    let state = json!({
        "guild_id": FORKED.0.to_string(),
        "channel_id": HANGOUT.0.to_string(),
        "user_id": CHARLIE.0.to_string(),
        "connection_id": MINE,
        "mute": false, "deaf": false, "self_mute": false, "self_deaf": false,
        "self_video": false, "self_stream": false,
    });
    effects.extend(app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("VOICE_STATE_UPDATE", state).expect("voice state"),
    )));
    let server: Value = serde_json::from_str(VOICE_SERVER_UPDATE).expect("fixture");
    effects.extend(
        app.apply(CoreEvent::Gateway(
            GatewayEvent::from_dispatch("VOICE_SERVER_UPDATE", server["d"].clone())
                .expect("voice server update"),
        )),
    );
    effects.extend(app.apply(CoreEvent::Voice(VoiceEvent::Connected)));
    assert!(
        matches!(&app.voice.connection, VoiceConnection::Connected { target, .. } if *target == HANGOUT_TARGET),
        "{:?}",
        app.voice.connection
    );
    effects
}

/// A logged-in app, in "Hangout", on an instance where the probe answered `outcome`.
fn probed_app(outcome: Result<(), CoreError>) -> App {
    let mut app = new_app();
    let effects = log_in(&mut app, Advertised::Absent);
    let probe = one_probe(&effects);
    match outcome {
        Ok(()) => answer(&mut app, probe),
        Err(error) => fail(&mut app, probe, error),
    };
    connect(&mut app);
    app
}

#[test]
fn a_fresh_session_does_not_know() {
    let app = new_app();
    assert_eq!(app.session.soundboard, SoundboardSupport::Unknown);
}

#[test]
fn advertised_true_decides_without_a_probe() {
    let mut app = new_app();
    let effects = log_in(&mut app, Advertised::Says(true));
    assert_eq!(app.session.soundboard, SoundboardSupport::Supported);
    assert!(probes(&effects).is_empty(), "{effects:?}");
    // A reconnect asks nothing either.
    let effects = app.apply(CoreEvent::Gateway(ready()));
    assert!(probes(&effects).is_empty(), "{effects:?}");
    assert_eq!(app.session.soundboard, SoundboardSupport::Supported);
}

#[test]
fn advertised_false_decides_without_a_probe() {
    let mut app = new_app();
    let effects = log_in(&mut app, Advertised::Says(false));
    assert_eq!(app.session.soundboard, SoundboardSupport::Unsupported);
    assert!(
        requests(&effects)
            .iter()
            .all(|(_, request)| !is_soundboard_request(request)),
        "{effects:?}"
    );
    let effects = app.apply(CoreEvent::Gateway(ready()));
    assert!(probes(&effects).is_empty(), "{effects:?}");
}

#[test]
fn without_the_key_one_probe_goes_out_once_the_session_is_live() {
    let mut app = new_app();
    let mut before_ready = app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charlie@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    before_ready.extend(app.apply(CoreEvent::Api(ApiResult::Discover(discovery(
        Advertised::Absent,
    )))));
    before_ready.extend(app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    ))));
    assert!(probes(&before_ready).is_empty(), "not before READY");
    assert_eq!(app.session.soundboard, SoundboardSupport::Unknown);

    let effects = app.apply(CoreEvent::Gateway(ready()));
    assert_eq!(probes(&effects).len(), 1, "{effects:?}");
    assert_eq!(app.session.soundboard, SoundboardSupport::Unknown);

    // Another READY while it is on its way does not send a second one.
    let effects = app.apply(CoreEvent::Gateway(ready()));
    assert!(probes(&effects).is_empty(), "{effects:?}");
}

#[test]
fn a_200_means_supported_and_its_answer_is_the_pickers_default_list() {
    let mut app = new_app();
    let effects = log_in(&mut app, Advertised::Absent);
    answer(&mut app, one_probe(&effects));
    assert_eq!(app.session.soundboard, SoundboardSupport::Supported);
    // Not asked again at the next READY.
    let effects = app.apply(CoreEvent::Gateway(ready()));
    assert!(probes(&effects).is_empty(), "{effects:?}");

    // Opening the picker does not fetch the default sounds a second time.
    let joined = connect(&mut app);
    let effects = app.apply(CoreEvent::User(UserAction::OpenSoundboard));
    assert!(probes(&effects).is_empty(), "{effects:?}");
    assert!(
        !requests(&effects)
            .iter()
            .any(|(_, request)| matches!(request, ApiRequest::FetchDefaultSounds)),
        "{effects:?}"
    );
    assert_eq!(
        app.voice.soundboard.defaults,
        default_sounds(),
        "the probe's answer"
    );
    // On joining, to fetch its files ahead.
    assert!(
        requests(&joined)
            .iter()
            .any(|(_, request)| matches!(request, ApiRequest::FetchGuildSounds { .. })),
        "the guild's list is fetched: {joined:?}"
    );
    assert!(can_use_soundboard(&app));
}

/// Upstream's `AppNotFoundHandler` (and the devserver) answer an unknown route 404 with
/// `{"code": "NOT_FOUND"}`: unsupported. It is asked again at each new `READY` (one 404 per
/// `READY` on an upstream server), staying hidden meanwhile.
#[test]
fn a_not_found_404_means_unsupported_and_each_ready_asks_again() {
    let mut app = new_app();
    let effects = log_in(&mut app, Advertised::Absent);
    fail(&mut app, one_probe(&effects), not_found());
    assert_eq!(app.session.soundboard, SoundboardSupport::Unsupported);
    let effects = app.apply(CoreEvent::Gateway(ready()));
    let probe = one_probe(&effects);
    assert_eq!(app.session.soundboard, SoundboardSupport::Unsupported);
    // A failure of that one changes nothing; a 200 shows the soundboard.
    fail(&mut app, probe, server_error());
    assert_eq!(app.session.soundboard, SoundboardSupport::Unsupported);
    let effects = app.apply(CoreEvent::Gateway(ready()));
    answer(&mut app, one_probe(&effects));
    assert_eq!(app.session.soundboard, SoundboardSupport::Supported);
}

/// A 404 that is not the API's own (a proxy's plain-text page while a service restarts, a
/// misrouted request) says nothing about the soundboard.
#[test]
fn any_other_404_is_unknown() {
    for error in [
        CoreError::Http {
            status: 404,
            code: None,
            message: "404 page not found".to_owned(),
        },
        CoreError::Http {
            status: 404,
            code: Some("UNKNOWN_ENDPOINT".to_owned()),
            message: String::new(),
        },
    ] {
        let app = probed_app(Err(error.clone()));
        assert_eq!(
            app.session.soundboard,
            SoundboardSupport::Unknown,
            "{error:?}"
        );
    }
}

#[test]
fn any_other_failure_leaves_it_unknown_and_the_next_ready_asks_again() {
    for error in [
        CoreError::Http {
            status: 500,
            code: None,
            message: "Internal Server Error".to_owned(),
        },
        CoreError::Http {
            status: 429,
            code: None,
            message: "Too Many Requests".to_owned(),
        },
        CoreError::RateLimited {
            retry_after: std::time::Duration::from_secs(3),
        },
        CoreError::Network("connection refused".to_owned()),
        CoreError::Decode("expected a list".to_owned()),
    ] {
        let mut app = new_app();
        let effects = log_in(&mut app, Advertised::Absent);
        let effects = fail(&mut app, one_probe(&effects), error.clone());
        assert_eq!(
            app.session.soundboard,
            SoundboardSupport::Unknown,
            "{error:?}"
        );
        // No retry loop: nothing is scheduled or sent until the next READY.
        assert!(probes(&effects).is_empty(), "{error:?}: {effects:?}");
        assert!(
            !effects
                .iter()
                .any(|effect| matches!(effect, Effect::Schedule { .. })),
            "{error:?}: {effects:?}"
        );
        let effects = app.apply(CoreEvent::Gateway(ready()));
        assert_eq!(probes(&effects).len(), 1, "{error:?}: {effects:?}");
    }
}

/// A logout hides it until the next session's `READY`, which starts from the last answer of
/// the same instance (kept for the app run): a soundboard known to exist is not asked
/// about again, so a failing probe can never hide it.
#[test]
fn a_new_session_on_the_same_instance_starts_from_the_last_answer() {
    let mut app = probed_app(Ok(()));
    assert_eq!(app.session.soundboard, SoundboardSupport::Supported);
    app.apply(CoreEvent::User(UserAction::Logout));
    assert_eq!(app.session.soundboard, SoundboardSupport::Unknown);
    let effects = log_in(&mut app, Advertised::Absent);
    assert_eq!(app.session.soundboard, SoundboardSupport::Supported);
    assert!(probes(&effects).is_empty(), "{effects:?}");
    // Nor at a reconnect.
    let effects = app.apply(CoreEvent::Gateway(ready()));
    assert!(probes(&effects).is_empty(), "{effects:?}");
    assert_eq!(app.session.soundboard, SoundboardSupport::Supported);
}

/// An unsupported answer is kept the same way, and asked again (point 2 of the review).
#[test]
fn a_new_session_starts_unsupported_and_asks_again() {
    let mut app = probed_app(Err(not_found()));
    app.apply(CoreEvent::User(UserAction::Logout));
    assert_eq!(app.session.soundboard, SoundboardSupport::Unknown);
    let effects = log_in(&mut app, Advertised::Absent);
    assert_eq!(app.session.soundboard, SoundboardSupport::Unsupported);
    let probe = one_probe(&effects);
    fail(&mut app, probe, server_error());
    assert_eq!(app.session.soundboard, SoundboardSupport::Unsupported);
}

#[test]
fn an_answer_after_logout_is_dropped() {
    let mut app = new_app();
    let effects = log_in(&mut app, Advertised::Absent);
    let probe = one_probe(&effects);
    app.apply(CoreEvent::User(UserAction::Logout));
    fail(&mut app, probe, not_found());
    assert_eq!(app.session.soundboard, SoundboardSupport::Unknown);
    answer(&mut app, probe);
    assert_eq!(app.session.soundboard, SoundboardSupport::Unknown);
}

/// A probe's answer belongs to its request: one sent before a logout, to another instance,
/// arriving while the new session's probe is out, is ignored, and the new probe's answer
/// still counts.
#[test]
fn an_answer_to_an_earlier_probe_is_ignored() {
    let mut app = new_app();
    let old = one_probe(&log_in(&mut app, Advertised::Absent));
    app.apply(CoreEvent::User(UserAction::Logout));
    app.apply(CoreEvent::User(UserAction::SetInstance(
        Url::parse("http://127.0.0.1:10/").expect("instance URL"),
    )));
    let new = one_probe(&log_in(&mut app, Advertised::Absent));
    assert_ne!(old.serial, new.serial);
    answer(&mut app, old);
    assert_eq!(app.session.soundboard, SoundboardSupport::Unknown);
    assert!(
        app.voice.soundboard.defaults.is_empty(),
        "not the old instance's sounds"
    );
    fail(&mut app, new, not_found());
    assert_eq!(app.session.soundboard, SoundboardSupport::Unsupported);
}

/// Unknown lasts at most until the user joins voice: joining asks again (once per join,
/// only while unknown and no probe is out; no timer).
#[test]
fn joining_voice_asks_again_while_unknown() {
    let mut app = new_app();
    let effects = log_in(&mut app, Advertised::Absent);
    fail(&mut app, one_probe(&effects), server_error());
    assert_eq!(app.session.soundboard, SoundboardSupport::Unknown);

    let effects = connect(&mut app);
    let probe = one_probe(&effects);
    // Another join while it is out asks nothing.
    app.apply(CoreEvent::User(UserAction::LeaveVoice));
    let effects = connect(&mut app);
    assert!(probes(&effects).is_empty(), "{effects:?}");
    // It fails: the next join asks again.
    fail(&mut app, probe, server_error());
    app.apply(CoreEvent::User(UserAction::LeaveVoice));
    let effects = connect(&mut app);
    let probe = one_probe(&effects);
    answer(&mut app, probe);
    assert_eq!(app.session.soundboard, SoundboardSupport::Supported);
    assert!(can_use_soundboard(&app));
    // Known: joining again asks nothing.
    app.apply(CoreEvent::User(UserAction::LeaveVoice));
    let effects = connect(&mut app);
    assert!(probes(&effects).is_empty(), "{effects:?}");
}

/// Joining voice does not probe an instance known to be unsupported, nor one that said so.
#[test]
fn joining_voice_asks_nothing_once_it_is_known() {
    for advertised in [Advertised::Absent, Advertised::Says(false)] {
        let mut app = new_app();
        let effects = log_in(&mut app, advertised);
        if let Some(probe) = probes(&effects).first() {
            fail(&mut app, *probe, not_found());
        }
        assert_eq!(app.session.soundboard, SoundboardSupport::Unsupported);
        let effects = connect(&mut app);
        assert!(probes(&effects).is_empty(), "{effects:?}");
    }
}

#[test]
fn another_instance_forgets_what_the_last_one_advertised() {
    let mut app = new_app();
    log_in(&mut app, Advertised::Says(false));
    app.apply(CoreEvent::User(UserAction::Logout));
    app.apply(CoreEvent::User(UserAction::SetInstance(
        Url::parse("http://127.0.0.1:10/").expect("instance URL"),
    )));
    let effects = log_in(&mut app, Advertised::Absent);
    assert_eq!(probes(&effects).len(), 1, "{effects:?}");
}

/// Today's bug: the owner holds every permission bit, so the permission check alone gave
/// them a soundboard on a server that has none.
#[test]
fn an_administrator_on_an_unsupported_server_has_no_soundboard() {
    let app = probed_app(Err(not_found()));
    let me = app.session.user().expect("logged in").id;
    let channel = app.channels.by_id.get(&HANGOUT).expect("Hangout");
    assert!(
        app.guilds
            .permissions_in(me, channel)
            .contains(Permissions::USE_SOUNDBOARD),
        "the owner holds the bit"
    );
    assert!(!can_use_soundboard(&app));
    assert!(soundboard_picker(&app).sections.is_empty());
}

#[test]
fn while_unknown_there_is_no_soundboard_either() {
    let app = probed_app(Err(CoreError::Network("down".to_owned())));
    assert_eq!(app.session.soundboard, SoundboardSupport::Unknown);
    assert!(!can_use_soundboard(&app));
}

/// With the fact unsupported (or unknown) not one soundboard request goes out, whatever
/// the user does.
#[test]
fn an_unsupported_server_gets_no_soundboard_request() {
    for outcome in [
        Err(not_found()),
        Err(CoreError::Http {
            status: 503,
            code: None,
            message: String::new(),
        }),
    ] {
        let mut app = probed_app(outcome.clone());
        let sound = Snowflake(1_554_260_000_000_000_101);
        let actions = [
            UserAction::OpenSoundboard,
            UserAction::PlaySound {
                sound_id: sound,
                source_guild_id: Some(FORKED),
            },
            UserAction::PlaySound {
                sound_id: sound,
                source_guild_id: None,
            },
            UserAction::UploadSound {
                guild_id: FORKED,
                name: "Airhorn".to_owned(),
                bytes: SoundBytes::from(b"ID3\x04\x00\x00\x00\x00\x00\x00rest".to_vec()),
                volume: 1.0,
                emoji: None,
            },
            UserAction::RenameSound {
                guild_id: FORKED,
                sound_id: sound,
                name: "Horn".to_owned(),
            },
            UserAction::EditSound {
                guild_id: FORKED,
                sound_id: sound,
                name: "Horn".to_owned(),
                volume: 0.5,
                emoji: None,
            },
            UserAction::DeleteSound {
                guild_id: FORKED,
                sound_id: sound,
            },
            UserAction::PreviewSound {
                guild_id: Some(FORKED),
                sound_id: sound,
                volume: None,
            },
        ];
        for action in actions {
            let effects = app.apply(CoreEvent::User(action.clone()));
            let sent: Vec<_> = requests(&effects)
                .into_iter()
                .filter(|(_, request)| {
                    is_soundboard_request(request)
                        || matches!(request, ApiRequest::FetchMedia { .. })
                })
                .collect();
            assert!(sent.is_empty(), "{outcome:?} {action:?}: {sent:?}");
        }
        assert_eq!(app.voice.soundboard.by_guild.len(), 0);
        assert_ne!(
            app.voice.soundboard.upload,
            flaxative_core::voice::UploadState::Uploading { guild_id: FORKED }
        );
    }
}

#[test]
fn a_supported_server_still_gets_them() {
    let mut app = new_app();
    let effects = log_in(&mut app, Advertised::Absent);
    answer(&mut app, one_probe(&effects));
    // Joining asks for the guild's list, to fetch its files ahead.
    let effects = connect(&mut app);
    assert!(
        requests(&effects)
            .iter()
            .any(|(_, request)| matches!(request, ApiRequest::FetchGuildSounds { guild_id } if *guild_id == FORKED)),
        "{effects:?}"
    );
    assert_eq!(
        app.voice
            .soundboard
            .by_guild
            .get(&FORKED)
            .map(|list| list.status),
        Some(SoundsStatus::Loading)
    );
}

fn rows(groups: &[perm_spec::PermissionGroup]) -> Vec<Permissions> {
    groups
        .iter()
        .flat_map(|group| group.permissions.iter().map(|row| row.permission))
        .collect()
}

/// The server does not know the soundboard bits: the role and channel permission editors
/// leave them out.
#[test]
fn the_permission_editors_hide_the_soundboard_bits_on_an_unsupported_server() {
    let soundboard_bits = [
        Permissions::USE_SOUNDBOARD,
        Permissions::USE_EXTERNAL_SOUNDS,
    ];
    for (outcome, shown) in [(Ok(()), true), (Err(not_found()), false)] {
        let app = probed_app(outcome.clone());
        let guild = rows(&perm_spec::guild(&app, FORKED));
        let channel = rows(&perm_spec::channel(&app, HANGOUT));
        assert!(guild.contains(&Permissions::CONNECT), "{outcome:?}");
        assert!(channel.contains(&Permissions::CONNECT), "{outcome:?}");
        for bit in soundboard_bits {
            assert_eq!(guild.contains(&bit), shown, "{outcome:?} guild {bit:?}");
            assert_eq!(channel.contains(&bit), shown, "{outcome:?} channel {bit:?}");
        }
    }
}

/// Entrance sounds are not the soundboard: upstream Fluxer has them
/// (`EntranceSoundController.ts`, `ENTRANCE_SOUND_PLAY`), so a server without the
/// soundboard still announces the user's entrance sound.
#[test]
fn entrance_sounds_do_not_follow_the_soundboard() {
    let mut app = new_app();
    let effects = log_in(&mut app, Advertised::Says(false));
    assert!(probes(&effects).is_empty());
    let effects = connect(&mut app);
    assert!(
        requests(&effects)
            .iter()
            .any(|(_, request)| matches!(request, ApiRequest::FetchEntranceSounds)),
        "the library is asked for on join: {effects:?}"
    );
    let effects = app.apply(CoreEvent::Api(ApiResult::EntranceSounds(
        serde_json::from_str(ENTRANCE_SOUNDS).expect("entrance sounds fixture"),
    )));
    assert!(
        requests(&effects)
            .iter()
            .any(|(_, request)| matches!(request, ApiRequest::PostEntranceSound { .. })),
        "{effects:?}"
    );
}

/// A server without entrance sounds either (an older build): the library request fails,
/// nothing is posted, and the join sounds as for a user without one (#781).
#[test]
fn without_entrance_sounds_the_join_chime_plays_and_nothing_is_posted() {
    let mut app = new_app();
    log_in(&mut app, Advertised::Absent);
    let mut effects = app.apply(CoreEvent::User(UserAction::JoinVoice {
        guild_id: HANGOUT_TARGET.guild_id,
        channel_id: HANGOUT_TARGET.channel_id,
    }));
    let state = json!({
        "guild_id": FORKED.0.to_string(),
        "channel_id": HANGOUT.0.to_string(),
        "user_id": CHARLIE.0.to_string(),
        "connection_id": MINE,
        "mute": false, "deaf": false, "self_mute": false, "self_deaf": false,
        "self_video": false, "self_stream": false,
    });
    effects.extend(app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("VOICE_STATE_UPDATE", state).expect("voice state"),
    )));
    let server: Value = serde_json::from_str(VOICE_SERVER_UPDATE).expect("fixture");
    effects.extend(
        app.apply(CoreEvent::Gateway(
            GatewayEvent::from_dispatch("VOICE_SERVER_UPDATE", server["d"].clone())
                .expect("voice server update"),
        )),
    );
    effects.extend(app.apply(CoreEvent::Voice(VoiceEvent::Connected)));
    let chimes = |effects: &[Effect]| {
        effects
            .iter()
            .filter(|effect| {
                matches!(
                    effect,
                    Effect::Audio(AudioCommand::PlayChime(Chime::UserJoin))
                )
            })
            .count()
    };
    assert_eq!(chimes(&effects), 1, "the own join chime: {effects:?}");
    let library = requests(&effects)
        .into_iter()
        .find(|(_, request)| matches!(request, ApiRequest::FetchEntranceSounds))
        .map(|(id, _)| id)
        .expect("the library is asked for on join");
    let effects = app.apply(CoreEvent::EffectFailed {
        id: library,
        error: not_found(),
    });
    assert!(
        !requests(&effects)
            .iter()
            .any(|(_, request)| matches!(request, ApiRequest::PostEntranceSound { .. })),
        "{effects:?}"
    );
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Audio(AudioCommand::StopChime(_)))),
        "{effects:?}"
    );
}
