//! Voice messages (plan Task 7): the call is muted while a voice message records, on top of
//! the user's own switches, which come back exactly (spec §6.1). Driven through
//! `App::apply` with the voice fixtures; op 4 frames are what the gateway is told.

use flaxative_core::chat::voice_note::{NoteId, VoiceNoteAction, VoiceNoteCommand, VoiceNoteEvent};
use flaxative_core::selectors::voice_note::muted_while_recording;
use flaxative_core::voice::{
    TransmitMode, VoiceCommand, VoiceConnection, VoiceEvent, VoiceSettingChange, VoiceTarget,
};
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, Effect, LocalSettings, PersistOp, PersistResult,
    UserAction,
};
use fluxer_proto::{Envelope, GatewayEvent, Opcode, Snowflake};
use proptest::prelude::*;
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");

const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
const MINE: &str = "amber-kestrel";
const RATE: u64 = 48_000;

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

fn new_app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned()),
        cached_ready: None,
    }));
    app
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
    user(app, UserAction::SelectChannel(TEXT));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: TEXT,
        before: None,
        items: Vec::new(),
    }));
}

fn state_json(channel: Option<Snowflake>, self_mute: bool) -> Value {
    json!({
        "guild_id": FORKED.0.to_string(),
        "channel_id": channel.map(|channel| channel.0.to_string()),
        "user_id": CHARLIE.0.to_string(),
        "connection_id": MINE,
        "mute": false,
        "deaf": false,
        "self_mute": self_mute,
        "self_deaf": false,
        "self_video": false,
        "self_stream": false,
    })
}

/// Joins "Hangout" and goes to `Connected`; returns the join's effects.
fn connect(app: &mut App) -> Vec<Effect> {
    let mut effects = user(
        app,
        UserAction::JoinVoice {
            guild_id: HANGOUT_TARGET.guild_id,
            channel_id: HANGOUT_TARGET.channel_id,
        },
    );
    effects.extend(dispatch(
        app,
        "VOICE_STATE_UPDATE",
        state_json(Some(HANGOUT), false),
    ));
    effects.extend(dispatch(
        app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    ));
    effects.extend(app.apply(CoreEvent::Voice(VoiceEvent::Connected)));
    assert!(matches!(
        &app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
    effects
}

fn in_call() -> App {
    let mut app = new_app();
    log_in(&mut app);
    connect(&mut app);
    app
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

fn last_self_mute(effects: &[Effect]) -> Option<bool> {
    op4(effects)
        .last()
        .map(|d| d["self_mute"].as_bool().expect("self_mute"))
}

fn track_muted(effects: &[Effect]) -> Option<bool> {
    effects.iter().rev().find_map(|effect| match effect {
        Effect::Voice(VoiceCommand::SetMicrophoneMuted(muted)) => Some(*muted),
        _ => None,
    })
}

fn act(app: &mut App, action: VoiceNoteAction) -> Vec<Effect> {
    user(app, UserAction::VoiceNote(action))
}

fn ev(app: &mut App, event: VoiceNoteEvent) -> Vec<Effect> {
    app.apply(CoreEvent::VoiceNote(event))
}

fn session_of(effects: &[Effect]) -> NoteId {
    effects
        .iter()
        .find_map(|effect| match effect {
            Effect::VoiceNote(VoiceNoteCommand::Open { session, .. }) => Some(*session),
            _ => None,
        })
        .expect("an Open")
}

fn meter(app: &mut App, session: NoteId, elapsed: u64) -> Vec<Effect> {
    ev(
        app,
        VoiceNoteEvent::Meter {
            session,
            elapsed,
            amplitude: 0.0,
        },
    )
}

/// Starts a modal recording: the effects of the opening, and the session.
fn open_modal(app: &mut App) -> (Vec<Effect>, NoteId) {
    let effects = act(app, VoiceNoteAction::OpenModal { channel: TEXT });
    let session = session_of(&effects);
    ev(app, VoiceNoteEvent::Opened { session });
    (effects, session)
}

fn effective_mute(app: &App) -> bool {
    flaxative_core::voice::effective_mute(app)
}

/// Every way a recording ends: its name and the steps that start and end it.
type Ending = (&'static str, fn(&mut App) -> Vec<Effect>);

fn endings() -> Vec<Ending> {
    vec![
        ("modal cancel", |app| {
            open_modal(app);
            act(app, VoiceNoteAction::CloseModal)
        }),
        ("open failed", |app| {
            let effects = act(app, VoiceNoteAction::OpenModal { channel: TEXT });
            let session = session_of(&effects);
            ev(app, VoiceNoteEvent::OpenFailed { session })
        }),
        ("stop", |app| {
            let (_, session) = open_modal(app);
            meter(app, session, RATE);
            act(app, VoiceNoteAction::Stop)
        }),
        ("limit", |app| {
            let (_, session) = open_modal(app);
            meter(app, session, 1200 * RATE)
        }),
        ("microphone lost", |app| {
            let (_, session) = open_modal(app);
            meter(app, session, RATE);
            ev(
                app,
                VoiceNoteEvent::Stopped {
                    session,
                    total: RATE,
                    peaks: Vec::new(),
                },
            )
        }),
        ("leave the front", |app| {
            open_modal(app);
            act(app, VoiceNoteAction::LeaveFront)
        }),
    ]
}

#[test]
fn hold_on_and_off_on_every_transition() {
    for (name, end) in endings() {
        let mut app = in_call();
        let local = app.machine.voice.local;
        assert!(!local.self_mute);
        let (effects, session) = open_modal(&mut app);
        assert_eq!(last_self_mute(&effects), Some(true), "{name}: op 4 at Open");
        assert_eq!(track_muted(&effects), Some(true), "{name}: the track");
        assert!(effective_mute(&app), "{name}");
        assert_eq!(app.machine.voice.local, local, "{name}: local untouched");
        act(&mut app, VoiceNoteAction::CloseModal);
        let _ = session;
        let effects = end(&mut app);
        let after = op4(&effects);
        assert_eq!(
            after.last().map(|d| d["self_mute"].as_bool().unwrap()),
            Some(false),
            "{name}: op 4 after"
        );
        assert!(!effective_mute(&app), "{name}");
        assert!(!app.machine.voice.recording_hold, "{name}");
    }
    // Logout.
    let mut app = in_call();
    open_modal(&mut app);
    assert!(app.machine.voice.recording_hold);
    user(&mut app, UserAction::Logout);
    assert!(!app.machine.voice.recording_hold, "logout");
}

#[test]
fn already_muted_stays_muted() {
    for (name, end) in endings() {
        let mut app = in_call();
        user(&mut app, UserAction::ToggleSelfMute);
        let local = app.machine.voice.local;
        assert!(local.self_mute);
        let effects = end(&mut app);
        assert!(
            op4(&effects).iter().all(|d| d["self_mute"] == true),
            "{name}"
        );
        assert!(effective_mute(&app), "{name}");
        assert_eq!(app.machine.voice.local, local, "{name}");
    }
}

#[test]
fn toggle_during_wins() {
    let mut app = in_call();
    open_modal(&mut app);
    user(&mut app, UserAction::ToggleSelfMute);
    assert!(app.machine.voice.local.self_mute, "the user's own choice");
    let effects = act(&mut app, VoiceNoteAction::CloseModal);
    assert!(last_self_mute(&effects).unwrap_or(true));
    assert!(effective_mute(&app), "toggled once: muted after");

    let mut app = in_call();
    open_modal(&mut app);
    user(&mut app, UserAction::ToggleSelfMute);
    user(&mut app, UserAction::ToggleSelfMute);
    let effects = act(&mut app, VoiceNoteAction::CloseModal);
    assert_eq!(last_self_mute(&effects), Some(false));
    assert!(!effective_mute(&app), "toggled twice: as before");
}

#[test]
fn deafen_during_is_immediate() {
    let mut app = in_call();
    open_modal(&mut app);
    user(&mut app, UserAction::ToggleSelfDeaf);
    assert!(flaxative_core::voice::effective_deaf(&app), "at once");
    act(&mut app, VoiceNoteAction::CloseModal);
    assert!(flaxative_core::voice::effective_deaf(&app), "and after");
}

#[test]
fn ptt_held_sends_nothing() {
    let mut app = in_call();
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::PttKey(Some("F8".to_owned()))),
    );
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::TransmitMode(TransmitMode::PushToTalk)),
    );
    open_modal(&mut app);
    user(&mut app, UserAction::PttKey { down: true });
    assert!(effective_mute(&app), "the hold wins over the key");
    // The key goes up; its release delay runs out.
    let effects = user(&mut app, UserAction::PttKey { down: false });
    for effect in effects {
        if let Effect::Schedule { id, .. } = effect {
            app.apply(CoreEvent::Timer(id));
        }
    }
    act(&mut app, VoiceNoteAction::CloseModal);
    assert!(
        effective_mute(&app),
        "push-to-talk without the key: muted as usual"
    );
    user(&mut app, UserAction::PttKey { down: true });
    assert!(!effective_mute(&app), "the normal push-to-talk after");
}

#[test]
fn call_joined_during_starts_muted() {
    let mut app = new_app();
    log_in(&mut app);
    open_modal(&mut app);
    let effects = connect(&mut app);
    assert_eq!(
        op4(&effects).first().map(|d| d["self_mute"].clone()),
        Some(json!(true)),
        "the join's first op 4"
    );
}

#[test]
fn call_left_during_drops_the_hold_from_the_wire() {
    let mut app = in_call();
    open_modal(&mut app);
    let local = app.machine.voice.local;
    user(&mut app, UserAction::LeaveVoice);
    assert_eq!(app.machine.voice.local, local, "local untouched");
    act(&mut app, VoiceNoteAction::CloseModal);
    let effects = connect(&mut app);
    assert!(
        op4(&effects).iter().all(|d| d["self_mute"] == false),
        "a new call is unmuted"
    );
}

#[test]
fn no_call_no_voice_state() {
    let mut app = new_app();
    log_in(&mut app);
    let (effects, session) = open_modal(&mut app);
    assert!(op4(&effects).is_empty());
    meter(&mut app, session, RATE);
    assert!(op4(&act(&mut app, VoiceNoteAction::Stop)).is_empty());
}

#[test]
fn rerecord_holds_again() {
    let mut app = in_call();
    let (_, session) = open_modal(&mut app);
    meter(&mut app, session, RATE);
    act(&mut app, VoiceNoteAction::Stop);
    assert!(!app.machine.voice.recording_hold);
    let effects = act(&mut app, VoiceNoteAction::Rerecord);
    assert_eq!(last_self_mute(&effects), Some(true));
    assert!(app.machine.voice.recording_hold);
}

#[test]
fn review_does_not_hold() {
    let mut app = in_call();
    let (_, session) = open_modal(&mut app);
    meter(&mut app, session, RATE);
    act(&mut app, VoiceNoteAction::Stop);
    ev(
        &mut app,
        VoiceNoteEvent::Stopped {
            session,
            total: RATE,
            peaks: vec![0.5; 600],
        },
    );
    act(&mut app, VoiceNoteAction::TogglePlay);
    assert!(!app.machine.voice.recording_hold);
    assert!(!effective_mute(&app));
}

#[test]
fn soundboard_blocked_while_held() {
    let mut app = in_call();
    assert!(!flaxative_core::voice::effective_mute(&app));
    open_modal(&mut app);
    // What a mute blocks reads `effective_mute`, the soundboard among them.
    assert!(flaxative_core::voice::effective_mute(&app));
}

#[test]
fn hold_is_never_persisted() {
    let mut app = in_call();
    open_modal(&mut app);
    // A settings write during the recording (a mute toggle writes them).
    let effects = user(&mut app, UserAction::ToggleSelfMute);
    let effects2 = user(&mut app, UserAction::ToggleSelfMute);
    for effect in effects.iter().chain(&effects2) {
        if let Effect::Persist(PersistOp::SaveMachineSettings(settings)) = effect {
            let text = format!("{settings:?}");
            assert!(!text.contains("recording_hold"), "{text}");
        }
    }
    assert!(!app.machine.voice.local.self_mute, "the user's own state");
}

#[test]
fn muted_while_recording_label() {
    let mut app = new_app();
    log_in(&mut app);
    open_modal(&mut app);
    assert!(!muted_while_recording(&app), "no call");
    act(&mut app, VoiceNoteAction::CloseModal);
    connect(&mut app);
    assert!(!muted_while_recording(&app));
    open_modal(&mut app);
    assert!(muted_while_recording(&app));
    act(&mut app, VoiceNoteAction::CloseModal);
    assert!(!muted_while_recording(&app));
}

#[derive(Clone, Debug)]
enum Step {
    OpenModal,
    Opened,
    OpenFailed,
    Meter(u64),
    Stop,
    Close,
    Rerecord,
    LeaveFront,
    Mute,
    Deafen,
    Ptt(bool),
    Leave,
    Join,
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        Just(Step::OpenModal),
        Just(Step::Opened),
        Just(Step::OpenFailed),
        (0u64..100_000).prop_map(Step::Meter),
        Just(Step::Stop),
        Just(Step::Close),
        Just(Step::Rerecord),
        Just(Step::LeaveFront),
        Just(Step::Mute),
        Just(Step::Deafen),
        any::<bool>().prop_map(Step::Ptt),
        Just(Step::Leave),
        Just(Step::Join),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]
    #[test]
    fn wire_self_mute_returns_to_local(steps in proptest::collection::vec(step(), 1..30)) {
        let mut app = in_call();
        let mut last: Option<bool> = None;
        for step in steps {
            let current = app.chat.voice_note.session().unwrap_or(NoteId(0));
            let effects = match step {
                Step::OpenModal => act(&mut app, VoiceNoteAction::OpenModal { channel: TEXT }),
                Step::Opened => ev(&mut app, VoiceNoteEvent::Opened { session: current }),
                Step::OpenFailed => ev(&mut app, VoiceNoteEvent::OpenFailed { session: current }),
                Step::Meter(e) => meter(&mut app, current, e),
                Step::Stop => act(&mut app, VoiceNoteAction::Stop),
                Step::Close => act(&mut app, VoiceNoteAction::CloseModal),
                Step::Rerecord => act(&mut app, VoiceNoteAction::Rerecord),
                Step::LeaveFront => act(&mut app, VoiceNoteAction::LeaveFront),
                Step::Mute => user(&mut app, UserAction::ToggleSelfMute),
                Step::Deafen => user(&mut app, UserAction::ToggleSelfDeaf),
                Step::Ptt(down) => user(&mut app, UserAction::PttKey { down }),
                Step::Leave => { last = None; user(&mut app, UserAction::LeaveVoice) }
                Step::Join => {
                    if matches!(app.voice.connection, VoiceConnection::Connected { .. }) {
                        Vec::new()
                    } else {
                        connect(&mut app)
                    }
                }
            };
            if let Some(mute) = last_self_mute(&effects) {
                last = Some(mute);
            }
            let recording = app.chat.voice_note.tap_open();
            if !recording && matches!(app.voice.connection, VoiceConnection::Connected { .. }) {
                let machine = &app.machine.voice;
                let expected = machine.local.self_mute || machine.hold_muted();
                if let Some(last) = last {
                    prop_assert_eq!(last, expected);
                }
            }
        }
    }
}
