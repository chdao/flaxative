//! Speaking in a call is activity (#1008): while connected to voice, the user's own voice
//! that is actually sent (voice activity behind an open gate, or push-to-talk held, and not
//! muted or deafened) restarts the idle clock of both `idle` and `afk`. Sitting in a call
//! silent, muted or deafened is not activity, and outside a call nothing changes.
//!
//! A deliberate deviation from the original (`features/ui/state/Idle.ts`, input only).
//!
//! In these tests the user never touches an input: each [`CoreEvent::Idle`] reports the time
//! since the start, on a store clock that advances with it.

use std::time::Duration;

use flaxative_core::notif_settings::Clock;
use flaxative_core::presence::IDLE_AFTER;
use flaxative_core::voice::{AudioEvent, TransmitMode, VoiceEvent, VoiceSettingChange};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, Effect, IdleState, UserAction};
use fluxer_proto::gateway::{Opcode, PresenceUpdate};
use fluxer_proto::{GatewayEvent, Snowflake, Timestamp, UserStatus};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");

// Ids of `fixtures/gateway/ready.json`.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// The connection id of the `VOICE_SERVER_UPDATE` fixture.
const MINE: &str = "amber-kestrel";
/// A level well above any speaking threshold.
const LOUD: f32 = 0.05;

/// The store's clock at the start of every test.
fn start() -> Timestamp {
    "2026-11-20T18:00:00.000Z".parse().expect("timestamp")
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

/// Logged in, `READY` received with `settings` merged into the fixture's user settings, the
/// clock at [`start`].
fn ready_app(settings: Value) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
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
    app.notif_settings.set_clock(Clock::Fixed(start()));
    let mut ready = payload(READY);
    if let (Some(own), Some(extra)) = (ready["user_settings"].as_object_mut(), settings.as_object())
    {
        own.extend(extra.clone());
    }
    dispatch(&mut app, "READY", ready);
    assert_eq!(app.session.user().map(|user| user.id), Some(CHARLIE));
    app
}

/// Charlie connected in "Hangout", with `settings` on top of the fixture's.
fn connected_with(settings: Value) -> App {
    let mut app = ready_app(settings);
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
        },
    );
    dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        json!({
            "guild_id": FORKED.0.to_string(),
            "channel_id": HANGOUT.0.to_string(),
            "user_id": CHARLIE.0.to_string(),
            "connection_id": MINE,
        }),
    );
    dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    );
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    assert!(app.voice.connection.is_live());
    app
}

fn connected() -> App {
    connected_with(json!({}))
}

/// Moves the store's clock to `seconds` after [`start`].
fn clock(app: &mut App, seconds: u64) {
    let millis = start().unix_millis() + i64::try_from(seconds * 1000).expect("small");
    let at = Timestamp::from_unix_millis(millis).expect("in range");
    app.notif_settings.set_clock(Clock::Fixed(at));
}

/// At `seconds` after the start, the runtime's idle report: no input since the start.
fn tick(app: &mut App, seconds: u64) -> Vec<Effect> {
    clock(app, seconds);
    app.apply(CoreEvent::Idle(IdleState {
        idle_for: Duration::from_secs(seconds),
    }))
}

/// At `seconds` after the start, a short burst of speech into the microphone with the
/// gate as given, then silence long enough for the detector to call the speech over.
fn speak(app: &mut App, seconds: u64, gate_open: bool) -> Vec<Effect> {
    clock(app, seconds);
    let mut effects = Vec::new();
    for rms in [LOUD, LOUD, LOUD, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0] {
        effects.extend(app.apply(CoreEvent::Audio(AudioEvent::LocalLevel {
            rms,
            gate_open,
            gate: None,
        })));
    }
    assert!(
        !app.voice.self_speaking(&app.machine.voice),
        "the burst is over"
    );
    effects
}

/// The `d` of every op 3 among `effects`.
fn op3s(effects: &[Effect]) -> Vec<PresenceUpdate> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SendGateway(envelope) if envelope.op == Opcode::PresenceUpdate => Some(
                serde_json::from_value(envelope.d.clone().expect("op 3 has a d")).expect("op 3"),
            ),
            _ => None,
        })
        .collect()
}

fn statuses(effects: &[Effect]) -> Vec<UserStatus> {
    op3s(effects).into_iter().map(|op3| op3.status).collect()
}

#[test]
fn silent_in_voice_goes_idle() {
    let mut app = connected();
    assert!(statuses(&tick(&mut app, IDLE_AFTER.as_secs() - 1)).is_empty());
    assert!(!app.presence.me.idle);
    let sent = statuses(&tick(&mut app, IDLE_AFTER.as_secs()));
    assert_eq!(sent, vec![UserStatus::Idle]);
    assert!(app.presence.me.idle);
    assert!(app.presence.me.afk, "afk follows the default 600 s");
}

#[test]
fn speaking_every_few_minutes_is_never_idle() {
    let mut app = connected();
    let mut sent = Vec::new();
    // An hour in 15 s reports, a few words every four minutes.
    for step in 1..=240_u64 {
        let seconds = step * 15;
        if seconds % 240 == 0 {
            sent.extend(speak(&mut app, seconds, true));
        }
        sent.extend(tick(&mut app, seconds));
        assert!(!app.presence.me.idle, "idle at {seconds} s");
        assert!(!app.presence.me.afk, "afk at {seconds} s");
    }
    assert!(op3s(&sent).is_empty(), "no update per burst: {sent:?}");
    // Then ten minutes of silence: idle.
    assert!(statuses(&tick(&mut app, 3600 + 599)).is_empty());
    assert_eq!(
        statuses(&tick(&mut app, 3600 + 600)),
        vec![UserStatus::Idle]
    );
}

#[test]
fn muted_or_deafened_speech_is_not_activity() {
    // Self muted: the gate opens, nothing is sent.
    let mut app = connected();
    user(&mut app, UserAction::ToggleSelfMute);
    speak(&mut app, 300, true);
    assert_eq!(statuses(&tick(&mut app, 600)), vec![UserStatus::Idle]);

    // Deafened (and so muted).
    let mut app = connected();
    user(&mut app, UserAction::ToggleSelfDeaf);
    speak(&mut app, 300, true);
    assert_eq!(statuses(&tick(&mut app, 600)), vec![UserStatus::Idle]);

    // Noise behind a closed gate is silence.
    let mut app = connected();
    speak(&mut app, 300, false);
    assert_eq!(statuses(&tick(&mut app, 600)), vec![UserStatus::Idle]);
}

#[test]
fn push_to_talk_held_is_activity() {
    let mut app = connected();
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::PttKey(Some("F8".to_owned()))),
    );
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::TransmitMode(TransmitMode::PushToTalk)),
    );
    // Without the key held, speech is not sent.
    speak(&mut app, 100, true);
    assert!(!app.voice.transmitting_voice(&app.machine.voice));

    clock(&mut app, 300);
    user(&mut app, UserAction::PttKey { down: true });
    assert!(app.voice.transmitting_voice(&app.machine.voice));
    let effects = user(&mut app, UserAction::PttKey { down: false });
    // The release delay ends the hold.
    for effect in &effects {
        if let Effect::Schedule { id, .. } = effect {
            clock(&mut app, 301);
            app.apply(CoreEvent::Timer(*id));
        }
    }
    assert!(!app.voice.transmitting_voice(&app.machine.voice));
    // 10 minutes without input, 5 since the key was let go: not idle.
    assert!(statuses(&tick(&mut app, 600)).is_empty());
    assert!(!app.presence.me.idle);
    assert_eq!(statuses(&tick(&mut app, 901)), vec![UserStatus::Idle]);
}

#[test]
fn idle_then_speaking_is_online_with_one_update() {
    let mut app = connected();
    assert_eq!(statuses(&tick(&mut app, 700)), vec![UserStatus::Idle]);
    // The first words: back online at once, one op 3 for the whole burst.
    let sent = op3s(&speak(&mut app, 710, true));
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].status, UserStatus::Online);
    assert!(!sent[0].afk);
    assert!(!app.presence.me.idle);
    // The next report still says no input for a long time: no update.
    assert!(op3s(&tick(&mut app, 715)).is_empty());
    assert!(op3s(&speak(&mut app, 800, true)).is_empty());
    // Ten minutes after the last words: idle again.
    assert!(op3s(&tick(&mut app, 1399)).is_empty());
    assert_eq!(statuses(&tick(&mut app, 1400)), vec![UserStatus::Idle]);
}

#[test]
fn afk_follows_the_same_clock() {
    let mut app = connected_with(json!({ "afk_timeout": 300 }));
    speak(&mut app, 200, true);
    let sent = op3s(&tick(&mut app, 499));
    assert!(sent.is_empty(), "{sent:?}");
    assert!(!app.presence.me.afk);
    let sent = op3s(&tick(&mut app, 500));
    assert_eq!(
        sent,
        vec![PresenceUpdate {
            status: UserStatus::Online,
            afk: true,
            mobile: false,
            custom_status: None,
            activities: None,
        }]
    );
    // Speaking clears `afk` too.
    let sent = op3s(&speak(&mut app, 510, true));
    assert_eq!(sent.len(), 1);
    assert!(!sent[0].afk);
}

#[test]
fn outside_a_call_speech_changes_nothing() {
    // The microphone reports levels (a mic test) without a connection.
    let mut app = ready_app(json!({}));
    speak(&mut app, 300, true);
    assert!(!app.voice.transmitting_voice(&app.machine.voice));
    assert!(statuses(&tick(&mut app, 599)).is_empty());
    assert_eq!(statuses(&tick(&mut app, 600)), vec![UserStatus::Idle]);

    // Input still brings the user back as before.
    assert_eq!(
        statuses(&app.apply(CoreEvent::Idle(IdleState {
            idle_for: Duration::ZERO,
        }))),
        vec![UserStatus::Online]
    );
}
