//! Streaming privacy's state and rules (Settings plan Task 21, spec §11): `active`, the four
//! masks, the detector asked for only while "auto enable" is on, and what each mask does in
//! the store (the overlay, the game activity, the sounds, the notifications and the badge;
//! the local status API untouched). Driven through `App::apply` with the fixtures in
//! `fixtures/`; no process is looked at (the detector's answers are events).

use flaxative_core::games::rules::{self, Broadcast, Why};
use flaxative_core::games::{
    GameKey, GamesAction, GamesEvent, GamesSettingChange, Reason, SeenGame, Source,
};
use flaxative_core::notif_settings::Clock;
use flaxative_core::overlay::{
    CaptureExclusion, HiddenBecause, OverlayAction, OverlayAvailability, OverlayBackend,
    OverlayEvent, OverlaySettingChange, Verdict, wanted,
};
use flaxative_core::presence::PACE;
use flaxative_core::selectors::voice_status::voice_status;
use flaxative_core::settings::streamer::{
    self, Masks, StreamerAction, StreamerCommand, StreamerEvent, is_active, masks_of,
};
use flaxative_core::settings::{LocalChange, SettingsAction, StreamerKey, StreamerLocal};
use flaxative_core::shell::{BadgeState, ShellCommand};
use flaxative_core::voice::{AudioCommand, Chime, PlaybackSource, VoiceConnection, VoiceEvent};
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, Effect, LocalSettings, PersistOp, PersistResult,
    UserAction,
};
use fluxer_proto::gateway::{Opcode, PresenceUpdate};
use fluxer_proto::{GatewayEvent, Message, Snowflake, Timestamp};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const WELL_KNOWN_ACTIVITIES: &str =
    include_str!("../../../fixtures/gateway/well_known_presence_activities.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const READY_ACTIVITIES: &str =
    include_str!("../../../fixtures/gateway/ready_presences_activities.json");
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");
const EFFECT_SEND: &str = include_str!("../../../fixtures/gateway/voice_channel_effect_send.json");
const RELATIONSHIP_ADD: &str = include_str!("../../../fixtures/gateway/relationship_add.json");

const NAME: &str = "Example Quest";
const APP_ID: u32 = 4_242_420;
/// 2026-11-21T19:00:00Z.
const T0: u64 = 1_795_287_600_000;
const SCAN: u64 = 15_000;

// Ids of `fixtures/gateway/ready.json`.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// The DM with Ada.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
const MINE: &str = "amber-kestrel";
const AIRHORN: Snowflake = Snowflake(1_554_260_000_000_000_101);
const AIRHORN_URL: &str = "https://media.fluxer.test/soundboard-sounds/1554245914976059392/9f2c4e6a8b0d1f3a5c7e9b1d3f5a7c9e.mp3";
/// Newer than any message of the fixtures.
const NEW: u64 = 1_554_260_000_000_000_000;

// ---------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------

fn ts(ms: u64) -> Timestamp {
    Timestamp::from_unix_millis(i64::try_from(ms).expect("in range")).expect("timestamp")
}

fn now_ms(app: &App) -> u64 {
    u64::try_from(app.notif_settings.now().unix_millis()).expect("after 1970")
}

fn advance(app: &mut App, ms: u64) {
    let next = now_ms(app) + ms;
    app.notif_settings.set_clock(Clock::Fixed(ts(next)));
}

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

/// Flips one `[streamer]` switch.
fn switch(app: &mut App, key: StreamerKey, on: bool) -> Vec<Effect> {
    user(
        app,
        UserAction::Settings(SettingsAction::Local(LocalChange::Streamer(key, on))),
    )
}

fn detected(app: &mut App, running: bool) -> Vec<Effect> {
    app.apply(CoreEvent::Streamer(StreamerEvent::Detected(running)))
}

fn watches(effects: &[Effect]) -> Vec<bool> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Streamer(StreamerCommand::Watch(on)) => Some(*on),
            _ => None,
        })
        .collect()
}

fn settings_with(edit: impl FnOnce(&mut StreamerLocal)) -> LocalSettings {
    let mut settings = LocalSettings::new(Uuid::nil(), "status-token-fixture".to_owned());
    edit(&mut settings.streamer);
    settings
}

fn load(app: &mut App, settings: LocalSettings) -> Vec<Effect> {
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }))
}

fn new_app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

/// Settings loaded, logged in, after `READY`; the server has the activity capability when
/// `supported`. The clock reads [`T0`].
fn logged_in(supported: bool) -> App {
    let mut app = new_app();
    load(&mut app, settings_with(|_| {}));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "charlie@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        },
    );
    let well_known = if supported {
        WELL_KNOWN_ACTIVITIES
    } else {
        WELL_KNOWN
    };
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(well_known).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.notif_settings.set_clock(Clock::Fixed(ts(T0)));
    let ready = if supported { READY_ACTIVITIES } else { READY };
    dispatch(&mut app, "READY", payload(ready));
    assert_eq!(app.session.user().map(|user| user.id), Some(CHARLIE));
    app
}

/// Joins "Hangout" up to the room's `Connected`.
fn join(app: &mut App) {
    user(
        app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
        },
    );
    dispatch(
        app,
        "VOICE_STATE_UPDATE",
        json!({
            "guild_id": FORKED.0.to_string(),
            "channel_id": HANGOUT.0.to_string(),
            "user_id": CHARLIE.0.to_string(),
            "connection_id": MINE,
            "mute": false,
            "deaf": false,
            "self_mute": false,
            "self_deaf": false,
            "self_video": false,
            "self_stream": false,
        }),
    );
    dispatch(app, "VOICE_SERVER_UPDATE", payload(VOICE_SERVER_UPDATE));
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
}

fn quest() -> SeenGame {
    SeenGame {
        key: GameKey::Steam(APP_ID),
        name: NAME.to_owned(),
        source: Source::Steam,
        pids: vec![7],
        started_ms: None,
    }
}

fn scan(app: &mut App, games: Vec<SeenGame>) -> Vec<Effect> {
    let at_ms = now_ms(app);
    app.apply(CoreEvent::Games(GamesEvent::Scan { at_ms, games }))
}

/// The names each op 3 among `effects` carries in `activities`.
fn sent_names(effects: &[Effect]) -> Vec<Vec<String>> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SendGateway(envelope) if envelope.op == Opcode::PresenceUpdate => {
                envelope.d.clone()
            }
            _ => None,
        })
        .map(|d| {
            let frame: PresenceUpdate = serde_json::from_value(d).expect("op 3");
            frame
                .activities
                .expect("the key is sent")
                .into_iter()
                .map(|activity| activity.name)
                .collect()
        })
        .collect()
}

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

fn notifies(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|effect| matches!(effect, Effect::Notify(_)))
        .count()
}

fn badges(effects: &[Effect]) -> Vec<BadgeState> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Shell(ShellCommand::SetBadge(badge)) => Some(*badge),
            _ => None,
        })
        .collect()
}

/// A message by Ada in the DM, newer than anything in the fixtures.
fn ada_writes(app: &mut App, id: u64) -> Vec<Effect> {
    let message: Message = serde_json::from_value(json!({
        "id": id.to_string(),
        "channel_id": DM.0.to_string(),
        "author": {
            "id": ADA.0.to_string(),
            "username": "ada",
            "discriminator": "0000",
            "global_name": "Ada L.",
        },
        "type": 0,
        "content": "hello",
        "timestamp": "2026-11-17T14:00:00.000Z",
    }))
    .expect("message");
    app.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(
        message,
    ))))
}

// ---------------------------------------------------------------------------------------
// State and rules
// ---------------------------------------------------------------------------------------

#[test]
fn active_is_manual_or_auto_and_detected() {
    // `enabled || (auto_enable && detected)`, as `StreamerMode.ts:82-84`.
    for enabled in [false, true] {
        for auto_enable in [false, true] {
            for found in [false, true] {
                let local = StreamerLocal {
                    enabled,
                    auto_enable,
                    ..StreamerLocal::default()
                };
                assert_eq!(
                    is_active(&local, found),
                    enabled || (auto_enable && found),
                    "enabled {enabled}, auto {auto_enable}, detected {found}"
                );
            }
        }
    }

    // In the store: off before the settings load, then as the switches and the detector say.
    let mut app = new_app();
    assert!(!streamer::active(&app));
    load(&mut app, settings_with(|_| {}));
    assert!(!streamer::active(&app));
    switch(&mut app, StreamerKey::Enabled, true);
    assert!(streamer::active(&app));
    switch(&mut app, StreamerKey::Enabled, false);
    assert!(!streamer::active(&app));
    switch(&mut app, StreamerKey::AutoEnable, true);
    assert!(!streamer::active(&app), "nothing detected yet");
    detected(&mut app, true);
    assert!(streamer::active(&app));
    detected(&mut app, false);
    assert!(!streamer::active(&app));

    // "Turn off" (the bar's) turns both off, as `disable()` (`StreamerMode.ts:142-148`).
    detected(&mut app, true);
    switch(&mut app, StreamerKey::Enabled, true);
    let effects = user(
        &mut app,
        UserAction::Settings(SettingsAction::Streamer(StreamerAction::TurnOff)),
    );
    assert!(!streamer::active(&app));
    let local = &app.machine.settings.as_ref().expect("loaded").streamer;
    assert!(!local.enabled && !local.auto_enable);
    assert_eq!(watches(&effects), vec![false]);
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Persist(PersistOp::SaveMachineSettings(_) | PersistOp::SaveAccountLocal(_))
        )),
        "{effects:?}"
    );
}

#[test]
fn each_mask_needs_active_and_its_switch() {
    let masks = |enabled: bool, edit: &dyn Fn(&mut StreamerLocal)| {
        let mut local = StreamerLocal {
            enabled,
            ..StreamerLocal::default()
        };
        edit(&mut local);
        masks_of(&local, false)
    };
    // Not active: nothing is masked, whatever the switches.
    assert_eq!(masks(false, &|_| {}), Masks::default());
    // Active with the defaults: everything.
    assert_eq!(
        masks(true, &|_| {}),
        Masks {
            personal_information: true,
            invite_links: true,
            sounds: true,
            notifications: true,
        }
    );
    // Each switch drops its own mask and no other.
    let all = masks(true, &|_| {});
    let off = masks(true, &|local| local.hide_personal_information = false);
    assert_eq!(
        off,
        Masks {
            personal_information: false,
            ..all
        }
    );
    let off = masks(true, &|local| local.hide_invite_links = false);
    assert_eq!(
        off,
        Masks {
            invite_links: false,
            ..all
        }
    );
    let off = masks(true, &|local| local.disable_sounds = false);
    assert_eq!(
        off,
        Masks {
            sounds: false,
            ..all
        }
    );
    let off = masks(true, &|local| local.disable_notifications = false);
    assert_eq!(
        off,
        Masks {
            notifications: false,
            ..all
        }
    );

    // In the store.
    let mut app = new_app();
    load(&mut app, settings_with(|_| {}));
    assert_eq!(streamer::masks(&app), Masks::default());
    switch(&mut app, StreamerKey::Enabled, true);
    assert_eq!(streamer::masks(&app), all);
    switch(&mut app, StreamerKey::HideInviteLinks, false);
    assert!(!streamer::masks(&app).invite_links);
    assert!(streamer::masks(&app).personal_information);
}

#[test]
fn auto_enable_is_off_by_default() {
    let local = StreamerLocal::default();
    assert!(!local.enabled);
    assert!(
        !local.auto_enable,
        "off here, on in the original (spec §15 D6, §18 Q4)"
    );
    assert!(local.hide_personal_information);
    assert!(local.hide_invite_links);
    assert!(local.disable_sounds);
    assert!(local.disable_notifications);
    let settings = LocalSettings::new(Uuid::nil(), String::new());
    assert_eq!(*settings.streamer, StreamerLocal::default());
}

#[test]
fn detector_reads_nothing_while_auto_enable_is_off() {
    // The startup load with "auto enable" off asks for no detector, nor does any other switch.
    let mut app = new_app();
    let effects = load(&mut app, settings_with(|_| {}));
    assert!(watches(&effects).is_empty(), "{effects:?}");
    for key in StreamerKey::ALL {
        if key == StreamerKey::AutoEnable {
            continue;
        }
        assert!(watches(&switch(&mut app, key, true)).is_empty());
        assert!(watches(&switch(&mut app, key, false)).is_empty());
    }
    // A late answer while off is not taken.
    detected(&mut app, true);
    assert!(!app.machine.streamer.detected);

    // On: the detector is asked for once; off: let go, and what it saw is forgotten.
    let effects = switch(&mut app, StreamerKey::AutoEnable, true);
    assert_eq!(watches(&effects), vec![true]);
    assert!(watches(&switch(&mut app, StreamerKey::AutoEnable, true)).is_empty());
    detected(&mut app, true);
    assert!(app.machine.streamer.detected);
    let effects = switch(&mut app, StreamerKey::AutoEnable, false);
    assert_eq!(watches(&effects), vec![false]);
    assert!(!app.machine.streamer.detected);

    // A load with it on asks at once.
    let mut app = new_app();
    let effects = load(&mut app, settings_with(|local| local.auto_enable = true));
    assert_eq!(watches(&effects), vec![true]);

    // A detector that cannot be made says why; detection counts as nothing.
    app.apply(CoreEvent::Streamer(StreamerEvent::Unavailable(
        Reason::Forbidden,
    )));
    assert_eq!(app.machine.streamer.unavailable, Some(Reason::Forbidden));
    assert!(!streamer::active(&app));
}

// ---------------------------------------------------------------------------------------
// Flaxative's own
// ---------------------------------------------------------------------------------------

#[test]
fn overlay_hidden_while_active() {
    let mut app = logged_in(false);
    user(
        &mut app,
        UserAction::Overlay(OverlayAction::Set(OverlaySettingChange::Enabled(true))),
    );
    app.apply(CoreEvent::Overlay(OverlayEvent::Availability(
        OverlayAvailability::Ready {
            backend: OverlayBackend::LayerShell,
            experimental: false,
            exclusion: CaptureExclusion::NotSupported,
        },
    )));
    join(&mut app);
    user(&mut app, UserAction::WindowFocus(false));
    assert_eq!(wanted(&app), Verdict::Shown);

    switch(&mut app, StreamerKey::Enabled, true);
    assert_eq!(wanted(&app), Verdict::Hidden(HiddenBecause::Streaming));
    // Whatever the masks: the overlay follows `active` itself.
    for key in [
        StreamerKey::HidePersonalInformation,
        StreamerKey::HideInviteLinks,
        StreamerKey::DisableSounds,
        StreamerKey::DisableNotifications,
    ] {
        switch(&mut app, key, false);
    }
    assert_eq!(wanted(&app), Verdict::Hidden(HiddenBecause::Streaming));
    switch(&mut app, StreamerKey::Enabled, false);
    assert_eq!(wanted(&app), Verdict::Shown);

    // Detected counts as on.
    switch(&mut app, StreamerKey::AutoEnable, true);
    detected(&mut app, true);
    assert_eq!(wanted(&app), Verdict::Hidden(HiddenBecause::Streaming));
}

#[test]
fn no_activity_sent_while_active_and_it_returns_after() {
    let mut app = logged_in(true);
    user(
        &mut app,
        UserAction::Games(GamesAction::Set(GamesSettingChange::Detect(true))),
    );
    advance(&mut app, SCAN);
    let effects = scan(&mut app, vec![quest()]);
    assert_eq!(sent_names(&effects), vec![vec![NAME.to_owned()]]);

    // On: the activity goes at once.
    advance(&mut app, 1_000);
    let effects = switch(&mut app, StreamerKey::Enabled, true);
    assert_eq!(sent_names(&effects), vec![Vec::<String>::new()]);
    assert_eq!(
        rules::broadcast(&app, app.notif_settings.now()),
        Broadcast::Not(Why::Streaming)
    );
    // Nothing goes while it stays on.
    advance(&mut app, SCAN);
    assert!(sent_names(&scan(&mut app, vec![quest()])).is_empty());

    // Off: the game comes back (paced as any show).
    advance(&mut app, u64::try_from(PACE.as_millis()).expect("small"));
    let effects = switch(&mut app, StreamerKey::Enabled, false);
    assert_eq!(sent_names(&effects), vec![vec![NAME.to_owned()]]);
    assert!(matches!(
        rules::broadcast(&app, app.notif_settings.now()),
        Broadcast::Show(_)
    ));
}

#[test]
fn status_api_unaffected() {
    let mut app = logged_in(false);
    join(&mut app);
    let before = voice_status(&app);
    assert!(before.is_some());
    switch(&mut app, StreamerKey::Enabled, true);
    assert!(streamer::masks(&app).personal_information);
    assert_eq!(
        voice_status(&app),
        before,
        "companion hardware keeps working"
    );
}

// ---------------------------------------------------------------------------------------
// Sounds and notifications
// ---------------------------------------------------------------------------------------

fn ring() -> Value {
    json!({
        "channel_id": DM.0.to_string(),
        "message_id": "1554260000000000001",
        "region": "default",
        "ringing": [CHARLIE.0.to_string()],
        "voice_states": [{"user_id": ADA.0.to_string(), "channel_id": DM.0.to_string()}],
    })
}

/// The gain of each `PlayClip` among `effects`.
fn clip_gains(effects: &[Effect]) -> Vec<f32> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Audio(AudioCommand::PlayClip { gain, .. }) => Some(*gain),
            _ => None,
        })
        .collect()
}

/// Ada (in "Hangout" with the user) plays the airhorn and its file arrives: the effects of
/// the arrival.
fn airhorn_plays(app: &mut App) -> Vec<Effect> {
    dispatch(app, "VOICE_CHANNEL_EFFECT_SEND", payload(EFFECT_SEND));
    let key = format!("soundboard:{}:{}:{AIRHORN_URL}", FORKED.0, AIRHORN.0);
    app.apply(CoreEvent::Api(ApiResult::Media {
        purpose: flaxative_core::voice::MediaPurpose::Clip { key },
    }))
}

fn ada_joins_hangout(app: &mut App) {
    dispatch(
        app,
        "VOICE_STATE_UPDATE",
        json!({
            "guild_id": FORKED.0.to_string(),
            "channel_id": HANGOUT.0.to_string(),
            "user_id": ADA.0.to_string(),
            "connection_id": "quiet-otter",
            "mute": false,
            "deaf": false,
            "self_mute": false,
            "self_deaf": false,
            "self_video": false,
            "self_stream": false,
        }),
    );
}

#[test]
fn sounds_silent_voices_not() {
    // Without streaming privacy: the ring and the soundboard play.
    let mut app = logged_in(false);
    assert_eq!(
        chimes(&dispatch(&mut app, "CALL_CREATE", ring())),
        vec![Chime::IncomingCall]
    );
    let mut app = logged_in(false);
    join(&mut app);
    ada_joins_hangout(&mut app);
    let gains = clip_gains(&airhorn_plays(&mut app));
    assert_eq!(gains.len(), 1);
    assert!(gains[0] > 0.0);

    // With it: silent.
    let mut app = logged_in(false);
    switch(&mut app, StreamerKey::Enabled, true);
    let effects = dispatch(&mut app, "CALL_CREATE", ring());
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    assert_eq!(
        app.voice.calls.incoming,
        Some(DM),
        "the call itself still rings"
    );
    let mut app = logged_in(false);
    join(&mut app);
    ada_joins_hangout(&mut app);
    switch(&mut app, StreamerKey::Enabled, true);
    let effects = airhorn_plays(&mut app);
    // The clip still runs (its end and the speaking mark are kept), at no volume.
    assert_eq!(clip_gains(&effects), vec![0.0]);
    // The chimes of the call too.
    let effects = user(&mut app, UserAction::ToggleSelfMute);
    assert!(chimes(&effects).is_empty(), "{effects:?}");

    // People's voices are not sounds: a user's volume still reaches the engine.
    let identity = format!("user_{}_quiet-otter", ADA.0);
    app.apply(CoreEvent::Voice(VoiceEvent::ParticipantJoined {
        identity: identity.clone(),
    }));
    app.apply(CoreEvent::Voice(VoiceEvent::TrackPublished {
        identity,
        sid: "TR_mic_ada".to_owned(),
        source: flaxative_core::voice::TrackSource::Microphone,
    }));
    let effects = user(
        &mut app,
        UserAction::SetUserVolume {
            user_id: ADA,
            percent: 50,
        },
    );
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Audio(AudioCommand::SetGain {
                source: PlaybackSource::Participant(_),
                ..
            })
        )),
        "{effects:?}"
    );

    // The sounds switch alone decides: off, they play again while still active.
    switch(&mut app, StreamerKey::DisableSounds, false);
    assert!(streamer::active(&app));
    let effects = user(&mut app, UserAction::ToggleSelfMute);
    assert!(!chimes(&effects).is_empty(), "{effects:?}");
}

#[test]
fn no_notification_and_no_badge_change() {
    let mut app = logged_in(false);
    user(&mut app, UserAction::WindowFocus(false));
    assert_eq!(notifies(&ada_writes(&mut app, NEW)), 1);

    switch(&mut app, StreamerKey::Enabled, true);
    let effects = ada_writes(&mut app, NEW + 1);
    assert_eq!(notifies(&effects), 0, "{effects:?}");
    assert!(
        !effects.iter().any(|effect| matches!(
            effect,
            Effect::Window(flaxative_core::WindowCommand::Attention)
        )),
        "no attention request either"
    );
    // A friend request would raise the badge: it stays as it was.
    let held = app.machine.shell.badge;
    let effects = dispatch(&mut app, "RELATIONSHIP_ADD", payload(RELATIONSHIP_ADD));
    assert!(badges(&effects).is_empty(), "{effects:?}");
    assert_eq!(app.machine.shell.badge, held);

    // Off: the badge catches up at once, and notifications come back.
    let effects = switch(&mut app, StreamerKey::Enabled, false);
    assert_eq!(badges(&effects).len(), 1, "{effects:?}");
    assert_ne!(app.machine.shell.badge, held);
    assert_eq!(notifies(&ada_writes(&mut app, NEW + 2)), 1);

    // The notifications switch alone decides.
    switch(&mut app, StreamerKey::Enabled, true);
    switch(&mut app, StreamerKey::DisableNotifications, false);
    assert_eq!(notifies(&ada_writes(&mut app, NEW + 3)), 1);
}

#[test]
fn appended_reasons_keep_their_place() {
    assert_eq!(Why::ALL.last(), Some(&Why::Streaming));
    assert_eq!(HiddenBecause::Streaming.reason(), "streaming privacy");
}
