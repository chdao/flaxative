//! The move to the server's AFK channel (#1554), as the original's `startAfkTracking`
//! (`MediaEngineFacade.ts`) and `shouldMoveToAfkOnTick` (`VoiceAfkTracking.ts`): every
//! 10 s in a guild voice channel, a client inactive for the guild's `afk_timeout` moves its
//! call to the guild's AFK channel.
//!
//! In these tests the user never touches an input: each [`CoreEvent::Idle`] reports the time
//! since the start, on a store clock that advances with it.

use std::time::Duration;

use flaxative_core::notif_settings::Clock;
use flaxative_core::voice::{
    AFK_CHECK_INTERVAL, AudioEvent, VoiceConnection, VoiceEvent, VoiceTarget,
};
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, Effect, IdleState, TimerId, UserAction,
};
use fluxer_proto::gateway::{GatewayError, GatewayErrorCode, Opcode};
use fluxer_proto::{GatewayEvent, Snowflake, Timestamp};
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
/// A voice channel these tests add to "Forked".
const AFK: Snowflake = Snowflake(1_554_245_927_860_961_290);
/// The connection id of the `VOICE_SERVER_UPDATE` fixture.
const MINE: &str = "amber-kestrel";
/// A level well above any speaking threshold.
const LOUD: f32 = 0.05;
/// The guild's AFK timeout in these tests, in seconds; the user's own is 600.
const TIMEOUT: u64 = 120;

/// The store's clock at the start of every test.
fn start() -> Timestamp {
    "2026-12-04T18:00:00.000Z".parse().expect("timestamp")
}

fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

/// The app and the AFK check's timer, as last scheduled.
struct Harness {
    app: App,
    timer: Option<TimerId>,
}

impl Harness {
    fn apply(&mut self, event: CoreEvent) -> Vec<Effect> {
        let effects = self.app.apply(event);
        for effect in &effects {
            if let Effect::Schedule { id, after } = effect
                && *after == AFK_CHECK_INTERVAL
            {
                self.timer = Some(*id);
            }
        }
        effects
    }

    fn dispatch(&mut self, t: &str, d: Value) -> Vec<Effect> {
        let event = GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch");
        self.apply(CoreEvent::Gateway(event))
    }

    fn user(&mut self, action: UserAction) -> Vec<Effect> {
        self.apply(CoreEvent::User(action))
    }

    /// Moves the store's clock to `seconds` after [`start`].
    fn clock(&mut self, seconds: u64) {
        let millis = start().unix_millis() + i64::try_from(seconds * 1000).expect("small");
        let at = Timestamp::from_unix_millis(millis).expect("in range");
        self.app.notif_settings.set_clock(Clock::Fixed(at));
    }

    /// At `seconds` after the start: the runtime's idle report (`idle_for` without input),
    /// then the AFK check's timer. Returns the check's effects.
    fn check_at(&mut self, seconds: u64, idle_for: u64) -> Vec<Effect> {
        self.clock(seconds);
        self.apply(CoreEvent::Idle(IdleState {
            idle_for: Duration::from_secs(idle_for),
        }));
        let timer = self.timer.take().expect("the AFK check is scheduled");
        self.apply(CoreEvent::Timer(timer))
    }

    /// [`check_at`](Self::check_at) without any input since the start.
    fn check(&mut self, seconds: u64) -> Vec<Effect> {
        self.check_at(seconds, seconds)
    }

    /// At `seconds` after the start, a short burst of speech sent into the call.
    fn speak(&mut self, seconds: u64) {
        self.clock(seconds);
        for rms in [LOUD, LOUD, LOUD, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0] {
            self.apply(CoreEvent::Audio(AudioEvent::LocalLevel {
                rms,
                gate_open: true,
                gate: None,
            }));
        }
    }

    fn target(&self) -> Option<VoiceTarget> {
        match &self.app.voice.connection {
            VoiceConnection::Connected { target, .. } => Some(*target),
            _ => None,
        }
    }
}

/// Logged in, `READY` received with "Forked"'s AFK channel and timeout as given (the channel
/// added as a voice channel), the user's own `afk_timeout` 600 s.
fn ready(afk_channel: Option<Snowflake>, timeout: u64) -> Harness {
    let mut h = Harness {
        app: App::new(CoreConfig::new(
            Url::parse("https://fluxer.forked.io").expect("instance URL"),
        )),
        timer: None,
    };
    h.user(UserAction::SubmitLogin {
        login: "charlie@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    });
    h.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    h.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    h.app.notif_settings.set_clock(Clock::Fixed(start()));
    let mut ready = payload(READY);
    ready["user_settings"]["afk_timeout"] = json!(600);
    let guild = &mut ready["guilds"][0];
    assert_eq!(guild["id"], json!(FORKED.0.to_string()));
    guild["properties"]["afk_channel_id"] =
        afk_channel.map_or(Value::Null, |id| json!(id.0.to_string()));
    guild["properties"]["afk_timeout"] = json!(timeout);
    let mut afk = guild["channels"][3].clone();
    assert_eq!(afk["id"], json!(HANGOUT.0.to_string()));
    afk["id"] = json!(AFK.0.to_string());
    afk["name"] = json!("AFK");
    afk["position"] = json!(9);
    guild["channels"]
        .as_array_mut()
        .expect("channels")
        .push(afk);
    h.dispatch("READY", ready);
    assert_eq!(h.app.session.user().map(|user| user.id), Some(CHARLIE));
    h
}

/// [`ready`], then connected in `channel`.
fn connected_in(afk_channel: Option<Snowflake>, timeout: u64, channel: Snowflake) -> Harness {
    let mut h = ready(afk_channel, timeout);
    h.user(UserAction::JoinVoice {
        guild_id: Some(FORKED),
        channel_id: channel,
    });
    h.dispatch("VOICE_STATE_UPDATE", own_state(channel));
    let mut server = payload(VOICE_SERVER_UPDATE);
    server["channel_id"] = json!(channel.0.to_string());
    h.dispatch("VOICE_SERVER_UPDATE", server);
    h.apply(CoreEvent::Voice(VoiceEvent::Connected));
    assert_eq!(
        h.target(),
        Some(VoiceTarget {
            guild_id: Some(FORKED),
            channel_id: channel,
        })
    );
    assert!(h.timer.is_some(), "the check starts with the call");
    h
}

/// Connected in "Hangout"; the guild's AFK channel is [`AFK`] after [`TIMEOUT`].
fn connected() -> Harness {
    connected_in(Some(AFK), TIMEOUT, HANGOUT)
}

fn own_state(channel: Snowflake) -> Value {
    json!({
        "guild_id": FORKED.0.to_string(),
        "channel_id": channel.0.to_string(),
        "user_id": CHARLIE.0.to_string(),
        "connection_id": MINE,
    })
}

/// The `d` of every op 4 among `effects`.
fn op4(effects: &[Effect]) -> Vec<Value> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SendGateway(envelope) if envelope.op == Opcode::VoiceStateUpdate => {
                Some(envelope.d.clone().expect("op 4 has a d"))
            }
            _ => None,
        })
        .collect()
}

/// Asserts that `effects` move the call to [`AFK`]: one op 4 for the channel, with the
/// connection's id, as a click on it would send.
fn assert_moved(effects: &[Effect]) {
    let frames = op4(effects);
    assert_eq!(frames.len(), 1, "{effects:?}");
    assert_eq!(frames[0]["guild_id"], json!(FORKED.0.to_string()));
    assert_eq!(frames[0]["channel_id"], json!(AFK.0.to_string()));
    assert_eq!(frames[0]["connection_id"], json!(MINE));
}

#[test]
fn idle_enough_moves_to_the_afk_channel_once() {
    let mut h = connected();
    // The guild's 120 s, not the user's 600 s.
    for seconds in (10..TIMEOUT).step_by(10) {
        assert!(op4(&h.check(seconds)).is_empty(), "moved at {seconds} s");
    }
    let effects = h.check(TIMEOUT);
    assert_moved(&effects);
    assert!(matches!(
        h.app.voice.connection,
        VoiceConnection::AwaitingServer {
            moving: Some(_),
            ..
        }
    ));

    // The server moves the connection; the client joins the AFK channel's room.
    h.dispatch("VOICE_STATE_UPDATE", own_state(AFK));
    let mut server = payload(VOICE_SERVER_UPDATE);
    server["channel_id"] = json!(AFK.0.to_string());
    h.dispatch("VOICE_SERVER_UPDATE", server);
    h.apply(CoreEvent::Voice(VoiceEvent::Connected));
    assert_eq!(
        h.target(),
        Some(VoiceTarget {
            guild_id: Some(FORKED),
            channel_id: AFK,
        })
    );
    // In the AFK channel now: no further move, however long the user stays away.
    for seconds in (TIMEOUT + 30..TIMEOUT + 600).step_by(10) {
        assert!(
            op4(&h.check(seconds)).is_empty(),
            "moved again at {seconds} s"
        );
    }
}

#[test]
fn not_idle_enough_stays() {
    let mut h = connected();
    // An hour in the call, with input every 100 s.
    for seconds in (10..3600).step_by(10) {
        let effects = h.check_at(seconds, seconds % 100);
        assert!(op4(&effects).is_empty(), "moved at {seconds} s");
    }
    assert_eq!(h.target().map(|target| target.channel_id), Some(HANGOUT));
}

#[test]
fn recent_voice_stays() {
    let mut h = connected();
    // No input at all, but a few words at 100 s: inactive from then on.
    h.speak(100);
    assert!(op4(&h.check(110)).is_empty());
    assert!(op4(&h.check(TIMEOUT)).is_empty(), "the words were 20 s ago");
    assert!(op4(&h.check(100 + TIMEOUT - 10)).is_empty());
    assert_moved(&h.check(100 + TIMEOUT));
}

#[test]
fn no_afk_channel_stays() {
    let mut h = connected_in(None, TIMEOUT, HANGOUT);
    for seconds in (10..=3600).step_by(10) {
        assert!(op4(&h.check(seconds)).is_empty(), "moved at {seconds} s");
    }
}

#[test]
fn timeout_zero_stays() {
    let mut h = connected_in(Some(AFK), 0, HANGOUT);
    for seconds in (10..=3600).step_by(10) {
        assert!(op4(&h.check(seconds)).is_empty(), "moved at {seconds} s");
    }
}

#[test]
fn already_in_the_afk_channel_stays() {
    let mut h = connected_in(Some(AFK), TIMEOUT, AFK);
    for seconds in (10..=3600).step_by(10) {
        assert!(op4(&h.check(seconds)).is_empty(), "moved at {seconds} s");
    }
}

#[test]
fn refused_move_stays_and_waits_for_activity() {
    let mut h = connected();
    assert_moved(&h.check(TIMEOUT));
    // The AFK channel's permissions say no: the call stays where it is.
    let effects = h.apply(CoreEvent::GatewayError(GatewayError {
        code: GatewayErrorCode::VoicePermissionDenied,
        message: String::new(),
    }));
    assert!(op4(&effects).is_empty(), "{effects:?}");
    assert_eq!(h.target().map(|target| target.channel_id), Some(HANGOUT));
    // Not asked again every 10 s while the user stays away.
    for seconds in (TIMEOUT + 10..TIMEOUT + 600).step_by(10) {
        assert!(
            op4(&h.check(seconds)).is_empty(),
            "moved again at {seconds} s"
        );
    }
    // Back at the keyboard, then away again for the timeout: one more try.
    let back = TIMEOUT + 600;
    assert!(op4(&h.check_at(back, 0)).is_empty());
    assert!(op4(&h.check_at(back + TIMEOUT - 10, TIMEOUT - 10)).is_empty());
    assert_moved(&h.check_at(back + TIMEOUT, TIMEOUT));
}

#[test]
fn the_check_ends_with_the_call() {
    let mut h = connected();
    let timer = h.timer.take().expect("scheduled");
    let effects = h.user(UserAction::LeaveVoice);
    assert!(h.timer.is_none(), "no check after the call: {effects:?}");
    h.clock(3600);
    h.apply(CoreEvent::Idle(IdleState {
        idle_for: Duration::from_secs(3600),
    }));
    let effects = h.apply(CoreEvent::Timer(timer));
    assert!(op4(&effects).is_empty(), "{effects:?}");
    assert!(h.timer.is_none());
}

#[test]
fn should_move_conditions() {
    use flaxative_core::voice::afk::should_move;
    let long = Duration::from_secs(TIMEOUT);
    let short = Duration::from_secs(TIMEOUT - 1);
    let t = u32::try_from(TIMEOUT).expect("small");
    assert!(should_move(HANGOUT, Some(AFK), t, false, long));
    assert!(
        !should_move(HANGOUT, None, t, false, long),
        "no AFK channel"
    );
    assert!(
        !should_move(AFK, Some(AFK), t, false, long),
        "already there"
    );
    assert!(
        !should_move(HANGOUT, Some(AFK), 0, false, long),
        "timeout 0"
    );
    assert!(
        !should_move(HANGOUT, Some(AFK), t, true, long),
        "voice sent now"
    );
    assert!(
        !should_move(HANGOUT, Some(AFK), t, false, short),
        "not idle enough"
    );
}
