//! DM calls (Voice plan, Task 11): ringing, answering, declining, starting and leaving,
//! driven through `App::apply` with the scrubbed fixtures in `fixtures/`.

use std::time::Duration;

use flaxative_core::voice::{
    AudioCommand, Chime, RING_PERIOD, VoiceCommand, VoiceConnection, VoiceEvent, VoiceTarget,
};
use flaxative_core::{
    ApiRequest, ApiResult, App, CoreConfig, CoreError, CoreEvent, Effect, EffectId, TimerId,
    UserAction,
};
use fluxer_proto::{CallEligibility, Envelope, GatewayEvent, Opcode, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const CALL_CREATE: &str = include_str!("../../../fixtures/gateway/voice_call_create.json");
const CALL_UPDATE: &str = include_str!("../../../fixtures/gateway/voice_call_update.json");
const CALL_DELETE: &str = include_str!("../../../fixtures/gateway/voice_call_delete.json");

// Ids of `fixtures/gateway/ready.json`.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// The DM between Charlie and Ada.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);

/// The channel of the `CALL_*` fixtures; not in `READY`.
const FIXTURE_CALL: Snowflake = Snowflake(1_554_250_000_000_000_001);
// Not in any fixture.
const GROUP: Snowflake = Snowflake(1_554_249_000_000_000_010);
const GRACE: Snowflake = Snowflake(1_554_249_000_000_000_011);

const MINE: &str = "amber-kestrel";

const DM_TARGET: VoiceTarget = VoiceTarget {
    guild_id: None,
    channel_id: DM,
};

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

fn ready_app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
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
    dispatch(&mut app, "READY", payload(READY));
    assert_eq!(app.session.user().map(|user| user.id), Some(CHARLIE));
    app
}

fn ids(users: &[Snowflake]) -> Vec<String> {
    users.iter().map(|user| user.0.to_string()).collect()
}

/// `d` of a `CALL_CREATE` or `CALL_UPDATE`.
fn call_json(channel: Snowflake, ringing: &[Snowflake], in_call: &[Snowflake]) -> Value {
    json!({
        "channel_id": channel.0.to_string(),
        "message_id": "1554260000000000001",
        "region": "default",
        "ringing": ids(ringing),
        "voice_states": in_call
            .iter()
            .map(|user| json!({"user_id": user.0.to_string(), "channel_id": channel.0.to_string()}))
            .collect::<Vec<_>>(),
    })
}

/// Ada rings Charlie in their DM.
fn ringing_app() -> (App, TimerId) {
    let mut app = ready_app();
    let effects = dispatch(&mut app, "CALL_CREATE", call_json(DM, &[CHARLIE], &[ADA]));
    assert_eq!(app.voice.calls.incoming, Some(DM));
    let timer = ring_timer(&effects).expect("the ring repeats on a timer");
    (app, timer)
}

/// `d` of the `VOICE_SERVER_UPDATE` answering a join of the DM call.
fn dm_server_update() -> Value {
    json!({
        "token": "livekit-token",
        "endpoint": "wss://fluxer.example/livekit",
        "channel_id": DM.0.to_string(),
        "connection_id": MINE,
    })
}

/// Takes a connection that waits for the server all the way into the DM call's room.
fn connect(app: &mut App) -> Vec<Effect> {
    dispatch(app, "VOICE_SERVER_UPDATE", dm_server_update());
    let effects = app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    assert!(
        matches!(&app.voice.connection, VoiceConnection::Connected { target, .. } if *target == DM_TARGET),
        "{:?}",
        app.voice.connection
    );
    effects
}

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

/// The REST calls among `effects`, without the fetch of the entrance sounds that every
/// connection makes (Voice 10), which is not about calls.
fn api(effects: &[Effect]) -> Vec<(EffectId, &ApiRequest)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req: ApiRequest::FetchEntranceSounds,
                ..
            } => None,
            Effect::Api { id, req } => Some((*id, req)),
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

fn rings(effects: &[Effect]) -> usize {
    chimes(effects)
        .into_iter()
        .filter(|chime| *chime == Chime::IncomingCall)
        .count()
}

fn timers(effects: &[Effect]) -> Vec<(TimerId, Duration)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } => Some((*id, *after)),
            _ => None,
        })
        .collect()
}

/// The timer that repeats the ring, if these effects started one.
fn ring_timer(effects: &[Effect]) -> Option<TimerId> {
    timers(effects)
        .into_iter()
        .find(|(_, after)| *after == RING_PERIOD)
        .map(|(id, _)| id)
}

fn disconnects(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|effect| matches!(effect, Effect::Voice(VoiceCommand::Disconnect)))
        .count()
}

fn eligibility(app: &mut App, channel_id: Snowflake, ringable: bool, silent: bool) -> Vec<Effect> {
    app.apply(CoreEvent::Api(ApiResult::CallEligibility {
        channel_id,
        eligibility: CallEligibility { ringable, silent },
    }))
}

#[test]
fn call_create_with_me_ringing_sets_incoming() {
    let mut app = ready_app();
    assert_eq!(app.voice.calls.incoming, None);

    let effects = dispatch(&mut app, "CALL_CREATE", call_json(DM, &[CHARLIE], &[ADA]));

    assert_eq!(app.voice.calls.incoming, Some(DM));
    let call = app.voice.calls.by_channel.get(&DM).expect("the call");
    assert_eq!(call.ringing, vec![CHARLIE]);
    assert_eq!(call.message_id, Some(Snowflake(1_554_260_000_000_000_001)));
    assert_eq!(call.region.as_deref(), Some("default"));
    assert_eq!(
        call.voice_states
            .iter()
            .map(|state| state.user_id)
            .collect::<Vec<_>>(),
        vec![ADA]
    );

    // The ring starts at once and is repeated for as long as the call rings.
    assert_eq!(rings(&effects), 1, "{effects:?}");
    let timer = ring_timer(&effects).expect("the ring repeats on a timer");
    let again = app.apply(CoreEvent::Timer(timer));
    assert_eq!(rings(&again), 1, "{again:?}");
    let next = ring_timer(&again).expect("and again");
    assert_ne!(next, timer);
    // A timer of an earlier round does not ring a second time.
    assert_eq!(rings(&app.apply(CoreEvent::Timer(timer))), 0);

    // An update that still rings does not start a second ring on top.
    let update = dispatch(&mut app, "CALL_UPDATE", call_json(DM, &[CHARLIE], &[ADA]));
    assert_eq!(rings(&update), 0, "{update:?}");
    assert!(ring_timer(&update).is_none());
}

#[test]
fn the_call_fixtures_are_taken_in() {
    let mut app = ready_app();

    // The fixture rings Charlie in a channel `READY` did not list.
    dispatch(&mut app, "CALL_CREATE", payload(CALL_CREATE));
    assert_eq!(app.voice.calls.incoming, Some(FIXTURE_CALL));

    dispatch(&mut app, "CALL_UPDATE", payload(CALL_UPDATE));
    let update: Value = payload(CALL_UPDATE);
    let call = app.voice.calls.by_channel.get(&FIXTURE_CALL).expect("call");
    assert_eq!(
        call.ringing.len(),
        update["ringing"].as_array().map_or(0, Vec::len)
    );
    assert_eq!(
        call.voice_states.len(),
        update["voice_states"].as_array().map_or(0, Vec::len)
    );

    dispatch(&mut app, "CALL_DELETE", payload(CALL_DELETE));
    assert!(app.voice.calls.by_channel.is_empty());
    assert_eq!(app.voice.calls.incoming, None);
}

#[test]
fn a_call_that_rings_someone_else_is_not_incoming() {
    let mut app = ready_app();

    let effects = dispatch(
        &mut app,
        "CALL_CREATE",
        call_json(GROUP, &[GRACE], &[ADA, CHARLIE]),
    );

    assert!(app.voice.calls.by_channel.contains_key(&GROUP));
    assert_eq!(app.voice.calls.incoming, None);
    assert_eq!(rings(&effects), 0);
    assert!(ring_timer(&effects).is_none());
}

#[test]
fn two_incoming_calls_queue_in_order_of_arrival() {
    let mut app = ready_app();
    dispatch(
        &mut app,
        "CALL_CREATE",
        call_json(GROUP, &[CHARLIE], &[GRACE]),
    );
    let second = dispatch(&mut app, "CALL_CREATE", call_json(DM, &[CHARLIE], &[ADA]));
    assert_eq!(app.voice.calls.incoming, Some(GROUP));
    assert_eq!(rings(&second), 0, "one ring for both: {second:?}");

    // The first one stops ringing: the second is next, and the ring goes on.
    dispatch(&mut app, "CALL_UPDATE", call_json(GROUP, &[], &[GRACE]));
    assert_eq!(app.voice.calls.incoming, Some(DM));
}

#[test]
fn accept_joins_with_null_guild() {
    let (mut app, timer) = ringing_app();

    let effects = user(&mut app, UserAction::AcceptCall(DM));

    assert_eq!(
        op4(&effects),
        vec![json!({
            "guild_id": null,
            "channel_id": DM.0.to_string(),
            "self_mute": false,
            "self_deaf": false,
            "self_video": false,
            "self_stream": false,
            "viewer_stream_keys": [],
            "connection_id": null,
        })]
    );
    assert!(
        api(&effects).is_empty(),
        "answering asks nothing: {effects:?}"
    );
    assert_eq!(app.voice.connection.target(), Some(DM_TARGET));
    assert_eq!(app.voice.calls.incoming, None);
    assert!(app.voice.calls.by_channel[&DM].ringing.is_empty());

    // Answered: the ring is not repeated.
    assert_eq!(rings(&app.apply(CoreEvent::Timer(timer))), 0);

    // Nobody is rung by someone who answers.
    let effects = connect(&mut app);
    assert!(api(&effects).is_empty(), "{effects:?}");
}

#[test]
fn decline_stops_ringing() {
    let (mut app, timer) = ringing_app();

    let effects = user(&mut app, UserAction::DeclineCall(DM));

    let requests = api(&effects);
    assert!(
        matches!(
            requests.as_slice(),
            [(
                _,
                ApiRequest::StopRinging {
                    channel_id: DM,
                    recipients: None
                }
            )]
        ),
        "{effects:?}"
    );
    assert!(op4(&effects).is_empty(), "declining joins nothing");
    assert_eq!(app.voice.calls.incoming, None);
    assert!(matches!(app.voice.connection, VoiceConnection::Idle));
    // The call goes on for the others and can still be joined.
    assert!(app.voice.calls.by_channel.contains_key(&DM));
    assert_eq!(rings(&app.apply(CoreEvent::Timer(timer))), 0);

    // The server's word that the request went through changes nothing.
    assert!(
        app.apply(CoreEvent::Api(ApiResult::StopRingingOk))
            .is_empty()
    );
}

#[test]
fn call_delete_clears() {
    let (mut app, timer) = ringing_app();

    let effects = dispatch(
        &mut app,
        "CALL_DELETE",
        json!({"channel_id": DM.0.to_string()}),
    );

    assert!(app.voice.calls.by_channel.is_empty());
    assert_eq!(app.voice.calls.incoming, None);
    assert_eq!(rings(&effects), 0);
    assert_eq!(rings(&app.apply(CoreEvent::Timer(timer))), 0);

    // Deleting a call the client never heard of is nothing.
    dispatch(
        &mut app,
        "CALL_DELETE",
        json!({"channel_id": GROUP.0.to_string()}),
    );
    assert!(app.voice.calls.by_channel.is_empty());
}

#[test]
fn call_update_without_me_ringing_stops_the_ring() {
    let (mut app, timer) = ringing_app();

    // The server gave up ringing (nobody answered in time).
    dispatch(&mut app, "CALL_UPDATE", call_json(DM, &[], &[ADA]));

    assert_eq!(app.voice.calls.incoming, None);
    assert_eq!(rings(&app.apply(CoreEvent::Timer(timer))), 0);

    // Rung again later: the ring starts over.
    let effects = dispatch(&mut app, "CALL_UPDATE", call_json(DM, &[CHARLIE], &[ADA]));
    assert_eq!(app.voice.calls.incoming, Some(DM));
    assert_eq!(rings(&effects), 1);
}

#[test]
fn no_ring_while_in_voice() {
    let mut app = ready_app();
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
        },
    );

    // As the original: the call shows, but it does not ring over a conversation.
    let effects = dispatch(&mut app, "CALL_CREATE", call_json(DM, &[CHARLIE], &[ADA]));
    assert_eq!(app.voice.calls.incoming, Some(DM));
    assert_eq!(rings(&effects), 0, "{effects:?}");

    // Once out of voice it does.
    let effects = user(&mut app, UserAction::LeaveVoice);
    assert_eq!(rings(&effects), 1, "{effects:?}");
}

#[test]
fn start_call_checks_eligibility_then_joins_and_rings_once_connected() {
    let mut app = ready_app();

    let effects = user(&mut app, UserAction::StartCall(DM));
    assert!(
        matches!(
            api(&effects).as_slice(),
            [(_, ApiRequest::CallEligibility { channel_id: DM })]
        ),
        "{effects:?}"
    );
    assert!(op4(&effects).is_empty(), "not before the server said yes");

    let effects = eligibility(&mut app, DM, true, false);
    assert_eq!(op4(&effects).len(), 1, "{effects:?}");
    assert_eq!(op4(&effects)[0]["guild_id"], Value::Null);
    assert_eq!(op4(&effects)[0]["channel_id"], json!(DM.0.to_string()));
    assert!(api(&effects).is_empty(), "the ring waits for the room");

    // In the room: now the other side is rung, once.
    let effects = connect(&mut app);
    let requests = api(&effects);
    match requests.as_slice() {
        [
            (
                _,
                ApiRequest::Ring {
                    channel_id,
                    recipients,
                },
            ),
        ] => {
            assert_eq!(*channel_id, DM);
            assert_eq!(recipients.as_deref(), Some([ADA].as_slice()));
        }
        other => panic!("expected one ring, got {other:?}"),
    }
    assert!(app.apply(CoreEvent::Api(ApiResult::RingOk)).is_empty());
    let effects = app.apply(CoreEvent::Voice(VoiceEvent::Rtt(Duration::from_millis(20))));
    assert!(api(&effects).is_empty(), "{effects:?}");

    // The server's `CALL_CREATE` lists Ada as ringing; that is not an incoming call.
    let effects = dispatch(&mut app, "CALL_CREATE", call_json(DM, &[ADA], &[CHARLIE]));
    assert_eq!(app.voice.calls.incoming, None);
    assert_eq!(rings(&effects), 0);
}

#[test]
fn a_silent_call_is_joined_without_ringing() {
    let mut app = ready_app();
    user(&mut app, UserAction::StartCall(DM));

    let effects = eligibility(&mut app, DM, true, true);
    assert_eq!(op4(&effects).len(), 1);

    let effects = connect(&mut app);
    assert!(api(&effects).is_empty(), "{effects:?}");
}

#[test]
fn a_call_that_cannot_ring_is_not_started() {
    let mut app = ready_app();
    user(&mut app, UserAction::StartCall(DM));

    let effects = eligibility(&mut app, DM, false, false);

    assert!(op4(&effects).is_empty(), "{effects:?}");
    assert!(matches!(app.voice.connection, VoiceConnection::Idle));
    assert_eq!(app.voice.calls.not_ringable, Some(DM));

    // Trying again asks again.
    let effects = user(&mut app, UserAction::StartCall(DM));
    assert_eq!(app.voice.calls.not_ringable, None);
    assert_eq!(api(&effects).len(), 1);
}

#[test]
fn an_eligibility_answer_nobody_waits_for_is_ignored() {
    let mut app = ready_app();

    // Not asked for at all.
    assert!(op4(&eligibility(&mut app, DM, true, false)).is_empty());

    // Asked for, but the request failed: a late answer starts nothing.
    let effects = user(&mut app, UserAction::StartCall(DM));
    let (id, _) = api(&effects)[0];
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("offline".to_owned()),
    });
    assert!(op4(&eligibility(&mut app, DM, true, false)).is_empty());
    assert!(matches!(app.voice.connection, VoiceConnection::Idle));

    // Asked for one channel, answered for another.
    user(&mut app, UserAction::StartCall(DM));
    assert!(op4(&eligibility(&mut app, GROUP, true, false)).is_empty());
}

#[test]
fn end_call_stops_ringing_those_i_rang_and_leaves() {
    let mut app = ready_app();
    user(&mut app, UserAction::StartCall(DM));
    eligibility(&mut app, DM, true, false);
    dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        json!({
            "channel_id": DM.0.to_string(),
            "user_id": CHARLIE.0.to_string(),
            "connection_id": MINE,
        }),
    );
    connect(&mut app);
    dispatch(&mut app, "CALL_CREATE", call_json(DM, &[ADA], &[CHARLIE]));

    let effects = user(&mut app, UserAction::EndCall(DM));

    // Ada has not answered: she is no longer rung. Then the room, then the gateway.
    let requests = api(&effects);
    match requests.as_slice() {
        [
            (
                _,
                ApiRequest::StopRinging {
                    channel_id,
                    recipients,
                },
            ),
        ] => {
            assert_eq!(*channel_id, DM);
            assert_eq!(recipients.as_deref(), Some([ADA].as_slice()));
        }
        other => panic!("expected one stop-ringing, got {other:?}"),
    }
    assert_eq!(disconnects(&effects), 1, "{effects:?}");
    assert_eq!(
        op4(&effects),
        vec![json!({
            "guild_id": null,
            "channel_id": null,
            "connection_id": MINE,
            "self_mute": true,
            "self_deaf": true,
            "self_video": false,
            "self_stream": false,
            "viewer_stream_keys": [],
        })]
    );
    assert!(matches!(app.voice.connection, VoiceConnection::Idle));
}

#[test]
fn end_call_after_everyone_answered_only_leaves() {
    let (mut app, _) = ringing_app();
    user(&mut app, UserAction::AcceptCall(DM));
    connect(&mut app);

    let effects = user(&mut app, UserAction::EndCall(DM));

    assert!(api(&effects).is_empty(), "{effects:?}");
    assert_eq!(disconnects(&effects), 1);
    assert!(matches!(app.voice.connection, VoiceConnection::Idle));

    // Ending a call the client is not in leaves whatever else it is in alone.
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
        },
    );
    let effects = user(&mut app, UserAction::EndCall(DM));
    assert!(op4(&effects).is_empty(), "{effects:?}");
    assert_eq!(
        app.voice.connection.target().map(|t| t.channel_id),
        Some(HANGOUT)
    );
}

#[test]
fn a_ring_refused_for_new_conversations_leaves_the_call() {
    let mut app = ready_app();
    user(&mut app, UserAction::StartCall(DM));
    eligibility(&mut app, DM, true, false);
    let effects = connect(&mut app);
    let (ring, _) = api(&effects)[0];

    let effects = app.apply(CoreEvent::EffectFailed {
        id: ring,
        error: CoreError::Http {
            status: 403,
            code: Some("NEW_CONVERSATIONS_LIMITED".to_owned()),
            message: "slow down".to_owned(),
        },
    });

    assert_eq!(disconnects(&effects), 1, "{effects:?}");
    assert!(matches!(app.voice.connection, VoiceConnection::Idle));
    assert_eq!(app.voice.calls.not_ringable, Some(DM));
}

#[test]
fn a_ring_that_fails_otherwise_keeps_the_call() {
    let mut app = ready_app();
    user(&mut app, UserAction::StartCall(DM));
    eligibility(&mut app, DM, true, false);
    let effects = connect(&mut app);
    let (ring, _) = api(&effects)[0];

    let effects = app.apply(CoreEvent::EffectFailed {
        id: ring,
        error: CoreError::Network("offline".to_owned()),
    });

    assert_eq!(disconnects(&effects), 0);
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
}

#[test]
fn a_new_gateway_session_starts_from_no_calls() {
    let (mut app, timer) = ringing_app();

    // The server lists the calls that still exist again after `READY`.
    dispatch(&mut app, "READY", payload(READY));

    assert!(app.voice.calls.by_channel.is_empty());
    assert_eq!(app.voice.calls.incoming, None);
    assert_eq!(rings(&app.apply(CoreEvent::Timer(timer))), 0);
}

#[test]
fn logging_out_forgets_the_calls() {
    let (mut app, timer) = ringing_app();

    user(&mut app, UserAction::Logout);
    app.apply(CoreEvent::Api(ApiResult::LoggedOut));

    assert!(app.session.user().is_none());
    assert!(app.voice.calls.by_channel.is_empty());
    assert_eq!(app.voice.calls.incoming, None);
    assert_eq!(rings(&app.apply(CoreEvent::Timer(timer))), 0);
}

#[test]
fn call_actions_for_unknown_channels_do_not_panic() {
    let mut app = ready_app();
    for action in [
        UserAction::AcceptCall(GROUP),
        UserAction::DeclineCall(GROUP),
        UserAction::EndCall(GROUP),
        UserAction::StartCall(GROUP),
    ] {
        user(&mut app, action);
    }
    // A channel the client does not know has nobody to name: everyone is rung.
    eligibility(&mut app, GROUP, true, false);
    dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        json!({
            "token": "livekit-token",
            "endpoint": "wss://fluxer.example/livekit",
            "channel_id": GROUP.0.to_string(),
            "connection_id": MINE,
        }),
    );
    let effects = app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    assert!(
        matches!(
            api(&effects).as_slice(),
            [(
                _,
                ApiRequest::Ring {
                    channel_id: GROUP,
                    recipients: None
                }
            )]
        ),
        "{effects:?}"
    );
}
