//! Op 12 gateway errors and the client's own presence across reconnects, on the pure
//! `GatewayMachine` (Daily use spec §5; the original's `GatewaySocket.ts:573-601,1010,1114`).

use std::path::PathBuf;

use fluxer_gateway::{GatewayMachine, GatewayState, Input, Output};
use fluxer_proto::gateway::{ClientProperties, GatewayError, GatewayErrorCode, PresenceUpdate};
use fluxer_proto::{Envelope, Opcode, UserStatus};
use secrecy::SecretString;
use serde_json::{Value, json};

const TOKEN: &str = "flx_test_token_not_a_real_one";
const SESSION_ID: &str = "c0ffee5e55104d1e8a2b1f0e9d8c7b6a";

fn machine() -> GatewayMachine {
    GatewayMachine::new(SecretString::from(TOKEN), ClientProperties::default()).with_seed(7)
}

fn fixture(name: &str) -> Envelope {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/gateway")
        .join(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path:?}: {e}"))
}

fn ready(seq: u64) -> Envelope {
    let mut frame = fixture("ready.json");
    frame.s = Some(seq);
    frame.t = Some("READY".to_owned());
    frame
}

fn resumed(seq: u64) -> Envelope {
    Envelope {
        op: Opcode::Dispatch,
        d: Some(json!({})),
        s: Some(seq),
        t: Some("RESUMED".to_owned()),
    }
}

fn presence(status: UserStatus, afk: bool) -> PresenceUpdate {
    PresenceUpdate {
        status,
        afk,
        mobile: false,
        custom_status: None,
        activities: None,
    }
}

fn op3(presence: &PresenceUpdate) -> Envelope {
    Envelope::presence_update(presence)
}

/// A machine that opened a socket, got HELLO and READY (seq 1).
fn ready_machine() -> GatewayMachine {
    let mut m = machine();
    m.handle(Input::SocketOpen);
    m.handle(Input::Frame(fixture("hello.json")));
    m.handle(Input::Frame(ready(1)));
    assert_eq!(
        *m.state(),
        GatewayState::Ready {
            session_id: SESSION_ID.to_owned()
        }
    );
    m
}

/// Drops the ready machine's socket (an ordinary close: the session is kept).
fn drop_socket(m: &mut GatewayMachine) {
    m.handle(Input::SocketClosed(Some(4000)));
    assert_eq!(*m.state(), GatewayState::Reconnecting);
}

fn sent(outputs: &[Output]) -> Vec<&Envelope> {
    outputs
        .iter()
        .filter_map(|o| match o {
            Output::Send(frame) => Some(frame),
            _ => None,
        })
        .collect()
}

fn presence_frames(outputs: &[Output]) -> Vec<Option<Value>> {
    sent(outputs)
        .into_iter()
        .filter(|frame| frame.op == Opcode::PresenceUpdate)
        .map(|frame| frame.d.clone())
        .collect()
}

fn errors(outputs: &[Output]) -> Vec<&GatewayError> {
    outputs
        .iter()
        .filter_map(|o| match o {
            Output::Error(error) => Some(error),
            _ => None,
        })
        .collect()
}

#[test]
fn op12_becomes_gateway_error_event() {
    let mut m = ready_machine();
    let out = m.handle(Input::Frame(fixture("voice_channel_full_error.json")));
    assert_eq!(
        out,
        vec![Output::Error(GatewayError {
            code: GatewayErrorCode::VoiceChannelFull,
            message: "Voice channel is full".to_owned(),
        })]
    );
    // The connection stays up.
    assert!(matches!(m.state(), GatewayState::Ready { .. }));

    // The other recorded refusal arrives the same way.
    let out = m.handle(Input::Frame(fixture("voice_gateway_error.json")));
    assert_eq!(errors(&out).len(), 1);
    assert_eq!(errors(&out)[0].code, GatewayErrorCode::VoiceE2eeRequired);
}

#[test]
fn op12_unknown_code_kept() {
    let mut m = ready_machine();
    let frame = Envelope::new(
        Opcode::GatewayError,
        Some(json!({"code": "SOMETHING_NEW", "message": "A newer server"})),
    );
    let out = m.handle(Input::Frame(frame));
    assert_eq!(
        out,
        vec![Output::Error(GatewayError {
            code: GatewayErrorCode::Unknown("SOMETHING_NEW".to_owned()),
            message: "A newer server".to_owned(),
        })]
    );
}

#[test]
fn op12_garbage_is_dropped() {
    let mut m = ready_machine();
    for d in [
        None,
        Some(Value::Null),
        Some(json!("VOICE_CHANNEL_FULL")),
        Some(json!({"message": "no code"})),
        Some(json!({"code": {"nested": true}})),
        Some(json!([1, 2, 3])),
    ] {
        let out = m.handle(Input::Frame(Envelope::new(Opcode::GatewayError, d.clone())));
        assert!(out.is_empty(), "{d:?} gave {out:?}");
    }
    assert!(matches!(m.state(), GatewayState::Ready { .. }));
}

#[test]
fn op3_while_ready_is_sent_and_remembered() {
    let mut m = ready_machine();
    let idle = presence(UserStatus::Idle, true);
    let out = m.handle(Input::Send(op3(&idle)));
    assert_eq!(presence_frames(&out), vec![op3(&idle).d]);
    assert_eq!(m.presence(), op3(&idle).d.as_ref());
}

#[test]
fn presence_resent_after_resume() {
    let mut m = ready_machine();
    let dnd = presence(UserStatus::Dnd, false);
    m.handle(Input::Send(op3(&dnd)));
    drop_socket(&mut m);

    m.handle(Input::SocketOpen);
    let out = m.handle(Input::Frame(fixture("hello.json")));
    assert_eq!(sent(&out)[0].op, Opcode::Resume);
    assert!(presence_frames(&out).is_empty(), "not before RESUMED");

    let out = m.handle(Input::Frame(resumed(2)));
    assert_eq!(presence_frames(&out), vec![op3(&dnd).d], "re-sent once");
    // After the session is back, never again on its own.
    let out = m.handle(Input::Frame(fixture("voice_channel_full_error.json")));
    assert!(presence_frames(&out).is_empty());
}

#[test]
fn identify_carries_last_presence() {
    let mut m = ready_machine();
    let invisible = presence(UserStatus::Invisible, false);
    m.handle(Input::Send(op3(&invisible)));
    // A session the server will not resume: the next handshake identifies afresh.
    m.handle(Input::Frame(Envelope::new(
        Opcode::InvalidSession,
        Some(json!(false)),
    )));
    m.handle(Input::SocketOpen);
    let out = m.handle(Input::Frame(fixture("hello.json")));
    let frames = sent(&out);
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].op, Opcode::Identify);
    let d = frames[0].d.as_ref().expect("identify payload");
    assert_eq!(d["presence"], serde_json::to_value(&invisible).unwrap());

    // READY of an identified session does not re-send it: IDENTIFY carried it.
    let out = m.handle(Input::Frame(ready(1)));
    assert!(presence_frames(&out).is_empty());
}

#[test]
fn no_presence_before_first_op3() {
    let mut m = machine();
    m.handle(Input::SocketOpen);
    let out = m.handle(Input::Frame(fixture("hello.json")));
    let d = sent(&out)[0].d.as_ref().expect("identify payload");
    assert!(d.get("presence").is_none(), "{d}");
    m.handle(Input::Frame(ready(1)));
    assert_eq!(m.presence(), None);

    // Nothing is re-sent after a resume either.
    drop_socket(&mut m);
    m.handle(Input::SocketOpen);
    m.handle(Input::Frame(fixture("hello.json")));
    let out = m.handle(Input::Frame(resumed(2)));
    assert!(presence_frames(&out).is_empty());
}

#[test]
fn op3_while_disconnected_is_remembered_not_queued() {
    let mut m = ready_machine();
    drop_socket(&mut m);
    let online = presence(UserStatus::Online, false);
    let idle = presence(UserStatus::Idle, true);

    // No socket: only remembered, the newest wins.
    assert!(m.handle(Input::Send(op3(&online))).is_empty());
    assert!(m.handle(Input::Send(op3(&idle))).is_empty());
    assert_eq!(m.presence(), op3(&idle).d.as_ref());

    // A socket but no session yet (before RESUMED): still only remembered.
    m.handle(Input::SocketOpen);
    assert!(m.handle(Input::Send(op3(&online))).is_empty());
    m.handle(Input::Frame(fixture("hello.json")));
    assert_eq!(*m.state(), GatewayState::Resuming);
    assert!(m.handle(Input::Send(op3(&idle))).is_empty());

    // RESUMED sends the last one, once; nothing that was "queued" follows.
    let out = m.handle(Input::Frame(resumed(2)));
    assert_eq!(presence_frames(&out), vec![op3(&idle).d]);
    assert_eq!(sent(&out).len(), 1);
}

#[test]
fn other_frames_while_not_ready_are_dropped() {
    let mut m = machine();
    m.handle(Input::SocketOpen);
    m.handle(Input::Frame(fixture("hello.json")));
    let lazy = Envelope::new(Opcode::LazyRequest, Some(json!({"early": true})));
    assert!(m.handle(Input::Send(lazy.clone())).is_empty());
    m.handle(Input::Frame(ready(1)));
    assert_eq!(
        m.handle(Input::Send(lazy.clone())),
        vec![Output::Send(lazy)]
    );
}

#[test]
fn unreadable_op3_is_forwarded_but_not_remembered() {
    let mut m = ready_machine();
    let dnd = presence(UserStatus::Dnd, false);
    m.handle(Input::Send(op3(&dnd)));
    let odd = Envelope::new(Opcode::PresenceUpdate, Some(json!({"status": 42})));
    assert_eq!(m.handle(Input::Send(odd.clone())), vec![Output::Send(odd)]);
    assert_eq!(m.presence(), op3(&dnd).d.as_ref());
}

#[test]
fn op3_after_auth_failed_is_ignored() {
    let mut m = ready_machine();
    m.handle(Input::SocketClosed(Some(4004)));
    assert_eq!(*m.state(), GatewayState::AuthFailed);
    assert!(
        m.handle(Input::Send(op3(&presence(UserStatus::Online, false))))
            .is_empty()
    );
}

// ---- game icons: the Steam app id across reconnects (whole-branch review, item 1) --------

/// An op 3 showing a Steam game with its app id, as the store sends it on a server with game
/// icons.
fn steam_op3() -> Envelope {
    let activity = fluxer_proto::models::Activity::playing("Example Quest", None)
        .expect("a name")
        .with_steam_app_id(std::num::NonZeroU32::new(1_000_001).expect("not zero"));
    op3(&PresenceUpdate {
        activities: Some(vec![activity]),
        ..presence(UserStatus::Online, false)
    })
}

#[test]
fn remembered_presence_is_the_frame_as_sent() {
    // Not read back through the lenient reader, which never reads `steam_app_id`.
    let mut m = ready_machine();
    let frame = steam_op3();
    m.handle(Input::Send(frame.clone()));
    assert_eq!(m.presence(), frame.d.as_ref());
    assert_eq!(
        m.presence().expect("remembered")["activities"][0]["steam_app_id"],
        json!(1_000_001)
    );
}

#[test]
fn resumed_resends_the_app_id() {
    // A resumed session is the one whose READY granted the capability: the frame goes back as
    // it was sent, id included.
    let mut m = ready_machine();
    let frame = steam_op3();
    m.handle(Input::Send(frame.clone()));
    drop_socket(&mut m);
    m.handle(Input::SocketOpen);
    m.handle(Input::Frame(fixture("hello.json")));
    let out = m.handle(Input::Frame(resumed(2)));
    assert_eq!(presence_frames(&out), vec![frame.d]);
}

#[test]
fn identify_never_carries_the_app_id() {
    // IDENTIFY goes before READY says whether this connection has game icons: its presence
    // has the game without the id; the store re-sends the id once READY confirms it.
    let mut m = ready_machine();
    m.handle(Input::Send(steam_op3()));
    m.handle(Input::Frame(Envelope::new(
        Opcode::InvalidSession,
        Some(json!(false)),
    )));
    m.handle(Input::SocketOpen);
    let out = m.handle(Input::Frame(fixture("hello.json")));
    let identify = sent(&out)[0];
    assert_eq!(identify.op, Opcode::Identify);
    let d = identify.d.as_ref().expect("identify payload");
    let presence = &d["presence"];
    assert_eq!(presence["activities"][0]["name"], "Example Quest");
    assert!(!presence.to_string().contains("steam_app_id"), "{presence}");
    let mut expected = steam_op3().d.expect("d");
    expected["activities"][0]
        .as_object_mut()
        .expect("an entry")
        .remove("steam_app_id");
    assert_eq!(presence, &expected, "otherwise as sent");
    // The machine still remembers the frame as sent, for a later RESUMED.
    assert_eq!(m.presence(), steam_op3().d.as_ref());
}
