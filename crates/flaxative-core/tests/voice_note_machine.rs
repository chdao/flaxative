//! Voice messages (plan Task 6; no mic button on desktop): the recorder's state machine, with fake runtime events
//! (spec §3.2, §3.3, §5.1–§5.4, §5.7, §9.1). Samples are the clock: 48 000 a second.

use std::path::PathBuf;

use flaxative_core::chat::voice_note::{
    Failure, MIN_SEND, NoteId, RATE, REVIEW_PEAKS, ReviewError, VoiceNote, VoiceNoteAction,
    VoiceNoteCommand, VoiceNoteEvent,
};
use flaxative_core::chat::{FileRef, FileSource, UploadCommand};
use flaxative_core::selectors::voice_note::{VoiceModalModel, voice_failure, voice_modal};
use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, UserAction};
use fluxer_proto::{GatewayEvent, LoginResponse, Permissions, ReadyPayload, Snowflake, WellKnown};
use proptest::prelude::*;
use secrecy::SecretString;
use serde_json::json;
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
const MS: u64 = RATE / 1000;

fn ready_value() -> serde_json::Value {
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    frame["d"].clone()
}

fn app_with(well_known: WellKnown, ready: ReadyPayload) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(user(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app.apply(user(UserAction::SelectChannel(TEXT)));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: TEXT,
        before: None,
        items: Vec::new(),
    }));
    app
}

fn well_known() -> WellKnown {
    serde_json::from_str(WELL_KNOWN).expect("well_known fixture")
}

fn logged_in() -> App {
    app_with(well_known(), serde_json::from_value(ready_value()).unwrap())
}

/// The user a plain member whose `@everyone` has `permissions`.
fn member(permissions: Permissions) -> App {
    let mut d = ready_value();
    let guild = &mut d["guilds"][0];
    guild["properties"]["owner_id"] = json!("1554240000000000999");
    // Only `@everyone`: the user's Moderators role goes.
    for member in guild["members"].as_array_mut().unwrap() {
        member["roles"] = json!([]);
    }
    let guild_id = guild["id"].clone();
    for role in guild["roles"].as_array_mut().unwrap() {
        if role["id"] == guild_id {
            role["permissions"] = json!(permissions.bits().to_string());
        }
    }
    app_with(well_known(), serde_json::from_value(d).unwrap())
}

fn everything() -> Permissions {
    Permissions::VIEW_CHANNEL
        | Permissions::SEND_MESSAGES
        | Permissions::ATTACH_FILES
        | Permissions::READ_MESSAGE_HISTORY
}

fn with_limit(seconds: u32) -> App {
    let mut instance = well_known();
    instance.limits = Some(Box::new(
        serde_json::from_value(json!({
            "version": 2,
            "traitDefinitions": [],
            "defaultsHash": "x",
            "rules": [{"id": "default", "overrides": {"max_voice_message_duration": seconds}}],
        }))
        .unwrap(),
    ));
    app_with(instance, serde_json::from_value(ready_value()).unwrap())
}

fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

fn act(app: &mut App, action: VoiceNoteAction) -> Vec<Effect> {
    app.apply(user(UserAction::VoiceNote(action)))
}

fn ev(app: &mut App, event: VoiceNoteEvent) -> Vec<Effect> {
    app.apply(CoreEvent::VoiceNote(event))
}

fn commands(effects: &[Effect]) -> Vec<VoiceNoteCommand> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::VoiceNote(command) => Some(command.clone()),
            _ => None,
        })
        .collect()
}

fn opened_session(effects: &[Effect]) -> NoteId {
    commands(effects)
        .into_iter()
        .find_map(|command| match command {
            VoiceNoteCommand::Open { session, .. } => Some(session),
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
            amplitude: 0.25,
        },
    )
}

/// Open the modal and let the tap open: the session.
fn open_modal(app: &mut App) -> NoteId {
    let session = opened_session(&act(app, VoiceNoteAction::OpenModal { channel: TEXT }));
    ev(app, VoiceNoteEvent::Opened { session });
    session
}

/// Open the modal, record `ms`, stop, and answer the stop and the outline: reviewing.
fn reviewing(app: &mut App, ms: u64) -> NoteId {
    let session = open_modal(app);
    meter(app, session, ms * MS);
    act(app, VoiceNoteAction::Stop);
    ev(
        app,
        VoiceNoteEvent::Stopped {
            session,
            total: ms * MS,
            peaks: Vec::new(),
        },
    );
    ev(
        app,
        VoiceNoteEvent::Stopped {
            session,
            total: ms * MS,
            peaks: vec![0.5; REVIEW_PEAKS],
        },
    );
    session
}

fn m4a() -> FileRef {
    FileRef {
        id: 99,
        source: FileSource::Path(PathBuf::from("/cache/voice-messages/voice-message-1.m4a")),
        name: "voice-message-1.m4a".to_owned(),
        size: 1000,
        content_type: "audio/mp4".to_owned(),
    }
}

fn encoded(app: &mut App, session: NoteId) -> Vec<Effect> {
    ev(
        app,
        VoiceNoteEvent::Encoded {
            session,
            file: m4a(),
            duration_s: 3.0,
            waveform: "AAAA".to_owned(),
        },
    )
}

fn upload_starts(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|effect| matches!(effect, Effect::Upload(UploadCommand::Start(_))))
        .count()
}

fn discards(effects: &[Effect], session: NoteId) -> usize {
    commands(effects)
        .iter()
        .filter(
            |command| matches!(command, VoiceNoteCommand::Discard { session: s } if *s == session),
        )
        .count()
}

fn slowmode(app: &mut App, seconds: u32) {
    app.chat.composer.slowmode.insert(TEXT, seconds);
}

// ---- The modal ---------------------------------------------------------------------------

#[test]
fn open_modal_records_at_once() {
    let mut app = logged_in();
    let effects = act(&mut app, VoiceNoteAction::OpenModal { channel: TEXT });
    let session = opened_session(&effects);
    assert_eq!(voice_modal(&app), Some(VoiceModalModel::Starting));
    ev(&mut app, VoiceNoteEvent::Opened { session });
    meter(&mut app, session, 1234 * MS);
    match voice_modal(&app) {
        Some(VoiceModalModel::Recording {
            elapsed_ms,
            amplitudes,
        }) => {
            assert_eq!(elapsed_ms, 1234);
            assert_eq!(amplitudes, [0.25]);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn stop_goes_to_review() {
    let mut app = logged_in();
    let session = open_modal(&mut app);
    meter(&mut app, session, 4 * RATE);
    let effects = act(&mut app, VoiceNoteAction::Stop);
    assert_eq!(
        commands(&effects),
        [
            VoiceNoteCommand::Close {
                session,
                keep: true
            },
            VoiceNoteCommand::Outline { session, bins: 600 },
        ]
    );
    ev(
        &mut app,
        VoiceNoteEvent::Stopped {
            session,
            total: 4 * RATE + 480,
            peaks: Vec::new(),
        },
    );
    ev(
        &mut app,
        VoiceNoteEvent::Stopped {
            session,
            total: 4 * RATE + 480,
            peaks: vec![0.5; 600],
        },
    );
    match &app.chat.voice_note.note {
        VoiceNote::Reviewing {
            total,
            peaks,
            selection,
            playing,
            error,
            ..
        } => {
            assert_eq!(*total, 4 * RATE + 480);
            assert_eq!(peaks.len(), 600);
            assert_eq!(*selection, (0, 4 * RATE + 480), "the full selection");
            assert!(!playing);
            assert_eq!(*error, None);
        }
        other => panic!("{other:?}"),
    }
}

fn selection(app: &App) -> (u64, u64, Option<ReviewError>) {
    match &app.chat.voice_note.note {
        VoiceNote::Reviewing {
            selection, error, ..
        } => (selection.0, selection.1, *error),
        other => panic!("{other:?}"),
    }
}

#[test]
fn selection_clamps() {
    let mut app = logged_in();
    let session = reviewing(&mut app, 4000);
    act(
        &mut app,
        VoiceNoteAction::SetSelection {
            start: RATE,
            end: 9 * RATE,
        },
    );
    assert_eq!(selection(&app), (RATE, 4 * RATE, None), "end ≤ total");
    act(
        &mut app,
        VoiceNoteAction::SetSelection {
            start: 3 * RATE,
            end: 2 * RATE,
        },
    );
    let (start, end, error) = selection(&app);
    assert!(start < end);
    assert_eq!(error, Some(ReviewError::TooShort));
    act(
        &mut app,
        VoiceNoteAction::SetSelection {
            start: RATE,
            end: RATE + MIN_SEND - 1,
        },
    );
    assert_eq!(selection(&app).2, Some(ReviewError::TooShort));
    let effects = act(&mut app, VoiceNoteAction::Send);
    assert!(commands(&effects).is_empty(), "Send refused");
    assert!(matches!(
        app.chat.voice_note.note,
        VoiceNote::Reviewing { .. }
    ));
    act(
        &mut app,
        VoiceNoteAction::SetSelection {
            start: RATE,
            end: RATE + MIN_SEND,
        },
    );
    assert_eq!(selection(&app).2, None);
    let _ = session;
}

#[test]
fn toggle_play_previews_the_selection() {
    let mut app = logged_in();
    let session = reviewing(&mut app, 4000);
    act(
        &mut app,
        VoiceNoteAction::SetSelection {
            start: RATE,
            end: 3 * RATE,
        },
    );
    let effects = act(&mut app, VoiceNoteAction::TogglePlay);
    assert_eq!(
        commands(&effects),
        [VoiceNoteCommand::Preview {
            session,
            range: RATE..3 * RATE
        }]
    );
    assert!(matches!(
        app.chat.voice_note.note,
        VoiceNote::Reviewing { playing: true, .. }
    ));
    ev(&mut app, VoiceNoteEvent::PreviewEnded { session });
    assert!(matches!(
        app.chat.voice_note.note,
        VoiceNote::Reviewing { playing: false, .. }
    ));
    act(&mut app, VoiceNoteAction::TogglePlay);
    let effects = act(&mut app, VoiceNoteAction::TogglePlay);
    assert_eq!(
        commands(&effects),
        [VoiceNoteCommand::StopPreview { session }]
    );
}

#[test]
fn rerecord_discards_and_opens_again() {
    let mut app = logged_in();
    let session = reviewing(&mut app, 2000);
    let effects = act(&mut app, VoiceNoteAction::Rerecord);
    assert_eq!(discards(&effects, session), 1);
    let next = opened_session(&effects);
    assert_ne!(next, session);
    assert!(matches!(
        app.chat.voice_note.note,
        VoiceNote::Opening { .. }
    ));
}

#[test]
fn close_modal_discards() {
    let mut app = logged_in();
    let session = reviewing(&mut app, 2000);
    act(&mut app, VoiceNoteAction::TogglePlay);
    let effects = act(&mut app, VoiceNoteAction::CloseModal);
    assert_eq!(
        commands(&effects),
        [
            VoiceNoteCommand::StopPreview { session },
            VoiceNoteCommand::Discard { session }
        ]
    );
    assert_eq!(app.chat.voice_note.note, VoiceNote::Idle);
    assert_eq!(voice_modal(&app), None);
}

#[test]
fn modal_limit_stops_into_review() {
    let mut app = with_limit(2);
    let session = open_modal(&mut app);
    let effects = meter(&mut app, session, 2 * RATE);
    assert_eq!(
        commands(&effects),
        [
            VoiceNoteCommand::Close {
                session,
                keep: true
            },
            VoiceNoteCommand::Outline { session, bins: 600 },
        ]
    );
    assert!(matches!(
        app.chat.voice_note.note,
        VoiceNote::Reviewing { .. }
    ));
}

#[test]
fn send_closes_the_modal_and_encodes_the_selection() {
    let mut app = logged_in();
    let session = reviewing(&mut app, 4000);
    act(
        &mut app,
        VoiceNoteAction::SetSelection {
            start: RATE,
            end: 3 * RATE,
        },
    );
    let effects = act(&mut app, VoiceNoteAction::Send);
    assert_eq!(
        commands(&effects),
        [VoiceNoteCommand::Encode {
            session,
            range: RATE..3 * RATE
        }]
    );
    assert_eq!(voice_modal(&app), None, "the modal closes at once");
    let effects = encoded(&mut app, session);
    assert_eq!(upload_starts(&effects), 1);
}

#[test]
fn open_failed_shows_the_permission_error() {
    let mut app = logged_in();
    let session = opened_session(&act(&mut app, VoiceNoteAction::OpenModal { channel: TEXT }));
    let effects = ev(&mut app, VoiceNoteEvent::OpenFailed { session });
    assert_eq!(discards(&effects, session), 1);
    assert_eq!(voice_modal(&app), Some(VoiceModalModel::PermissionError));
    // "Start recording".
    let effects = act(&mut app, VoiceNoteAction::RetryOpen);
    let again = opened_session(&effects);
    assert_ne!(again, session);
    assert_eq!(voice_modal(&app), Some(VoiceModalModel::Starting));
}

#[test]
fn nothing_captured() {
    let mut app = logged_in();
    let session = open_modal(&mut app);
    act(&mut app, VoiceNoteAction::Stop);
    let effects = ev(
        &mut app,
        VoiceNoteEvent::Stopped {
            session,
            total: 0,
            peaks: Vec::new(),
        },
    );
    assert_eq!(discards(&effects, session), 1);
    assert_eq!(voice_failure(&app), Some(Failure::NothingCaptured));
    assert_eq!(app.chat.voice_note.note, VoiceNote::Idle);
    act(&mut app, VoiceNoteAction::DismissFailure);
    assert_eq!(voice_failure(&app), None);
}

#[test]
fn encode_failed() {
    let mut app = logged_in();
    let session = reviewing(&mut app, 2000);
    act(&mut app, VoiceNoteAction::Send);
    ev(&mut app, VoiceNoteEvent::EncodeFailed { session });
    assert_eq!(voice_failure(&app), Some(Failure::SendFailed));
    assert_eq!(app.chat.voice_note.note, VoiceNote::Idle);
}

// ---- Slowmode (spec §5.7) ----------------------------------------------------------------

fn slow_member() -> App {
    let mut app = member(everything());
    if let Some(channel) = app.channels.by_id.get_mut(&TEXT) {
        channel.rate_limit_per_user = Some(60);
    }
    app
}

#[test]
fn send_refused_while_slowmode() {
    let mut app = slow_member();
    let session = reviewing(&mut app, 2000);
    slowmode(&mut app, 42);
    assert!(commands(&act(&mut app, VoiceNoteAction::Send)).is_empty());
    match voice_modal(&app) {
        Some(VoiceModalModel::Reviewing {
            can_send,
            send_blocked,
            ..
        }) => {
            assert!(!can_send);
            assert_eq!(send_blocked, Some(42));
        }
        other => panic!("{other:?}"),
    }
    app.chat.composer.slowmode.clear();
    let effects = act(&mut app, VoiceNoteAction::Send);
    assert!(commands(&effects).contains(&VoiceNoteCommand::Encode {
        session,
        range: 0..2 * RATE
    }));
}

#[test]
fn nothing_queued_while_blocked() {
    let mut app = slow_member();
    reviewing(&mut app, 2000);
    slowmode(&mut app, 30);
    act(&mut app, VoiceNoteAction::Send);
    assert!(app.chat.uploads.jobs.is_empty());
    assert!(matches!(
        app.chat.voice_note.note,
        VoiceNote::Reviewing { .. }
    ));
}

// ---- Lifetime (spec §5.7) ----------------------------------------------------------------

#[test]
fn channel_switch_keeps_the_modal() {
    let mut app = logged_in();
    let session = open_modal(&mut app);
    let effects = app.apply(user(UserAction::SelectChannel(DM)));
    assert_eq!(discards(&effects, session), 0);
    assert!(matches!(
        app.chat.voice_note.note,
        VoiceNote::Recording { channel: TEXT, .. }
    ));
}

fn lose_permissions(app: &mut App) {
    let guild = app.channels.by_id[&TEXT].guild_id.unwrap();
    let record = app.guilds.by_id.get_mut(&guild).unwrap();
    if let Some(everyone) = record.roles.get_mut(&guild) {
        everyone.permissions = Permissions::VIEW_CHANNEL | Permissions::READ_MESSAGE_HISTORY;
    }
}

#[test]
fn permission_lost_modal_send_refused() {
    let mut app = member(everything());
    let session = reviewing(&mut app, 2000);
    lose_permissions(&mut app);
    let effects = act(&mut app, VoiceNoteAction::Send);
    assert_eq!(discards(&effects, session), 1);
    assert_eq!(voice_failure(&app), Some(Failure::SendFailed));
}

#[test]
fn logout_discards_the_recording_and_the_review() {
    let mut app = logged_in();
    let session = open_modal(&mut app);
    let effects = app.apply(user(UserAction::Logout));
    assert_eq!(discards(&effects, session), 1);
    assert_eq!(app.chat.voice_note.note, VoiceNote::Idle);
    let mut app = logged_in();
    let session = reviewing(&mut app, 1000);
    let effects = app.apply(user(UserAction::Logout));
    assert_eq!(discards(&effects, session), 1);
    assert_eq!(voice_modal(&app), None);
}

// ---- Review Focus 5 ----------------------------------------------------------------------

#[test]
fn second_entry_point_does_nothing() {
    let mut app = logged_in();
    open_modal(&mut app);
    assert!(commands(&act(&mut app, VoiceNoteAction::OpenModal { channel: TEXT })).is_empty());
    let mut app = logged_in();
    std::sync::Arc::make_mut(&mut app.machine)
        .voice
        .voice_note_busy = true;
    assert!(commands(&act(&mut app, VoiceNoteAction::OpenModal { channel: TEXT })).is_empty());
}

#[test]
fn events_of_another_session_are_ignored() {
    // After Re-record.
    let mut app = logged_in();
    let old = reviewing(&mut app, 2000);
    let effects = act(&mut app, VoiceNoteAction::Rerecord);
    let new = opened_session(&effects);
    ev(&mut app, VoiceNoteEvent::Opened { session: new });
    meter(&mut app, new, 500 * MS);
    let before = app.chat.voice_note.clone();
    for event in [
        VoiceNoteEvent::Meter {
            session: old,
            elapsed: 9 * RATE,
            amplitude: 1.0,
        },
        VoiceNoteEvent::Stopped {
            session: old,
            total: 0,
            peaks: Vec::new(),
        },
        VoiceNoteEvent::PreviewEnded { session: old },
        VoiceNoteEvent::EncodeFailed { session: old },
        VoiceNoteEvent::OpenFailed { session: old },
    ] {
        let effects = ev(&mut app, event);
        assert!(commands(&effects).is_empty());
        assert_eq!(app.chat.voice_note, before);
    }
    let effects = encoded(&mut app, old);
    assert_eq!(upload_starts(&effects), 0);
    assert_eq!(app.chat.voice_note, before);
    // After Cancel.
    let mut app = logged_in();
    let old = open_modal(&mut app);
    act(&mut app, VoiceNoteAction::CloseModal);
    let before = app.chat.voice_note.clone();
    meter(&mut app, old, RATE);
    ev(
        &mut app,
        VoiceNoteEvent::Stopped {
            session: old,
            total: 0,
            peaks: Vec::new(),
        },
    );
    assert_eq!(app.chat.voice_note, before);
}

#[test]
fn new_recording_while_a_voice_job_failed() {
    let mut app = logged_in();
    let session = reviewing(&mut app, 1000);
    act(&mut app, VoiceNoteAction::Send);
    let effects = encoded(&mut app, session);
    assert_eq!(upload_starts(&effects), 1);
    let nonce = app.chat.uploads.jobs.keys().next().unwrap().clone();
    app.apply(CoreEvent::Upload(
        flaxative_core::chat::UploadEvent::Failed {
            nonce,
            error: flaxative_core::CoreError::Network("x".to_owned()),
        },
    ));
    let effects = act(&mut app, VoiceNoteAction::OpenModal { channel: TEXT });
    opened_session(&effects);
}

/// Every way out of a recording or a review without an encode discards the session exactly
/// once (Review Focus 2).
#[test]
fn spool_discarded_on_every_exit() {
    type Exit = fn(&mut App, NoteId) -> Vec<Effect>;
    let recording_exits: &[(&str, Exit)] = &[
        ("close while recording", |app, _| {
            act(app, VoiceNoteAction::CloseModal)
        }),
        ("re-record while recording", |app, _| {
            act(app, VoiceNoteAction::Rerecord)
        }),
        ("leave the front", |app, _| {
            act(app, VoiceNoteAction::LeaveFront)
        }),
        ("logout", |app, _| app.apply(user(UserAction::Logout))),
    ];
    for (name, exit) in recording_exits {
        let mut app = logged_in();
        let session = open_modal(&mut app);
        meter(&mut app, session, 100 * MS);
        assert_eq!(discards(&exit(&mut app, session), session), 1, "{name}");
    }
    let review_exits: &[(&str, Exit)] = &[
        ("close", |app, _| act(app, VoiceNoteAction::CloseModal)),
        ("re-record", |app, _| act(app, VoiceNoteAction::Rerecord)),
        ("leave the front", |app, _| {
            act(app, VoiceNoteAction::LeaveFront)
        }),
        ("logout", |app, _| app.apply(user(UserAction::Logout))),
    ];
    for (name, exit) in review_exits {
        let mut app = logged_in();
        let session = reviewing(&mut app, 2000);
        assert_eq!(discards(&exit(&mut app, session), session), 1, "{name}");
    }
}

#[test]
fn voice_note_busy_mirrors_the_recorder() {
    let mut app = logged_in();
    assert!(!app.machine.voice.voice_note_busy);
    let session = opened_session(&act(&mut app, VoiceNoteAction::OpenModal { channel: TEXT }));
    assert!(app.machine.voice.voice_note_busy, "from Opening");
    ev(&mut app, VoiceNoteEvent::Opened { session });
    meter(&mut app, session, RATE);
    act(&mut app, VoiceNoteAction::Stop);
    assert!(app.machine.voice.voice_note_busy, "while reviewing");
    act(&mut app, VoiceNoteAction::Send);
    assert!(app.machine.voice.voice_note_busy, "while encoding");
    encoded(&mut app, session);
    assert!(!app.machine.voice.voice_note_busy, "handed over");
    open_modal(&mut app);
    act(&mut app, VoiceNoteAction::CloseModal);
    assert!(!app.machine.voice.voice_note_busy, "discarded");
}

// ---- Property: every opened session ends once, and sends at most once ---------------------

#[derive(Clone, Debug)]
enum Step {
    Action(VoiceNoteAction),
    Opened,
    OpenFailed,
    Meter(u64),
    Stopped(u64),
    Encoded,
    EncodeFailed,
    PreviewEnded,
    SwitchChannel,
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        Just(Step::Action(VoiceNoteAction::OpenModal { channel: TEXT })),
        Just(Step::Action(VoiceNoteAction::Stop)),
        (0u64..200_000, 0u64..200_000)
            .prop_map(|(start, end)| Step::Action(VoiceNoteAction::SetSelection { start, end })),
        Just(Step::Action(VoiceNoteAction::TogglePlay)),
        Just(Step::Action(VoiceNoteAction::Send)),
        Just(Step::Action(VoiceNoteAction::Rerecord)),
        Just(Step::Action(VoiceNoteAction::CloseModal)),
        Just(Step::Action(VoiceNoteAction::RetryOpen)),
        Just(Step::Action(VoiceNoteAction::DismissFailure)),
        Just(Step::Action(VoiceNoteAction::LeaveFront)),
        Just(Step::Opened),
        Just(Step::OpenFailed),
        (0u64..200_000).prop_map(Step::Meter),
        (0u64..200_000).prop_map(Step::Stopped),
        Just(Step::Encoded),
        Just(Step::EncodeFailed),
        Just(Step::PreviewEnded),
        Just(Step::SwitchChannel),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]
    #[test]
    fn every_opened_session_is_closed_once(steps in proptest::collection::vec(step(), 1..40)) {
        let mut app = logged_in();
        let mut opened: Vec<NoteId> = Vec::new();
        let mut ends: std::collections::HashMap<NoteId, usize> = Default::default();
        let mut sends: std::collections::HashMap<NoteId, usize> = Default::default();
        // A session discarded after its Encode: the send abandoned (a logout or another
        // account in front while it encodes, spec §5.7), not a second end.
        let mut abandoned: std::collections::HashMap<NoteId, usize> = Default::default();
        for step in steps {
            let current = app.chat.voice_note.session().unwrap_or(NoteId(0));
            let effects = match step {
                Step::Action(action) => act(&mut app, action),
                Step::Opened => ev(&mut app, VoiceNoteEvent::Opened { session: current }),
                Step::OpenFailed => ev(&mut app, VoiceNoteEvent::OpenFailed { session: current }),
                Step::Meter(elapsed) => meter(&mut app, current, elapsed),
                Step::Stopped(total) => ev(&mut app, VoiceNoteEvent::Stopped { session: current, total, peaks: vec![0.1; 600] }),
                Step::Encoded => encoded(&mut app, current),
                Step::EncodeFailed => ev(&mut app, VoiceNoteEvent::EncodeFailed { session: current }),
                Step::PreviewEnded => ev(&mut app, VoiceNoteEvent::PreviewEnded { session: current }),
                Step::SwitchChannel => {
                    let mut effects = app.apply(user(UserAction::SelectChannel(DM)));
                    effects.extend(app.apply(user(UserAction::SelectChannel(TEXT))));
                    effects
                }
            };
            for command in commands(&effects) {
                match command {
                    VoiceNoteCommand::Open { session, .. } => opened.push(session),
                    VoiceNoteCommand::Discard { session } if sends.contains_key(&session) => {
                        *abandoned.entry(session).or_default() += 1;
                    }
                    VoiceNoteCommand::Discard { session } => *ends.entry(session).or_default() += 1,
                    VoiceNoteCommand::Encode { session, .. } => {
                        *ends.entry(session).or_default() += 1;
                        *sends.entry(session).or_default() += 1;
                    }
                    _ => {}
                }
            }
        }
        // Whatever still records ends now. A session being encoded is abandoned too (its
        // output deleted by the runtime): a Discard after its Encode.
        for session in &opened {
            prop_assert!(ends.get(session).copied().unwrap_or(0) <= 1, "session {:?} ended twice", session);
            prop_assert!(sends.get(session).copied().unwrap_or(0) <= 1);
            prop_assert!(abandoned.get(session).copied().unwrap_or(0) <= 1, "session {:?} abandoned twice", session);
        }
        let effects = app.apply(user(UserAction::Logout));
        for command in commands(&effects) {
            if let VoiceNoteCommand::Discard { session } = command {
                if sends.contains_key(&session) {
                    let times = abandoned.entry(session).or_default();
                    *times += 1;
                    prop_assert!(*times <= 1, "session {:?} abandoned twice", session);
                } else {
                    *ends.entry(session).or_default() += 1;
                }
            }
        }
        for session in opened {
            prop_assert_eq!(ends.get(&session).copied().unwrap_or(0), 1, "session {:?}", session);
        }
    }
}

// ---- Review findings -----------------------------------------------------------------------

/// Finding 9: slowmode began while it encoded: the file waits, and goes by itself once
/// slowmode ends (the modal is closed); a logout deletes it.
#[test]
fn encoded_under_slowmode_waits() {
    let mut app = slow_member();
    let session = reviewing(&mut app, 2000);
    act(&mut app, VoiceNoteAction::Send);
    slowmode(&mut app, 20);
    assert_eq!(
        upload_starts(&encoded(&mut app, session)),
        0,
        "nothing sent into a refusal"
    );
    assert!(matches!(
        app.chat.voice_note.note,
        VoiceNote::Waiting { .. }
    ));
    app.chat.composer.slowmode.clear();
    let effects = app.apply(user(UserAction::SelectChannel(TEXT)));
    assert_eq!(upload_starts(&effects), 1);
    assert_eq!(app.chat.voice_note.note, VoiceNote::Idle);
    // A logout deletes a waiting file.
    let mut app = slow_member();
    let session = reviewing(&mut app, 2000);
    act(&mut app, VoiceNoteAction::Send);
    slowmode(&mut app, 20);
    encoded(&mut app, session);
    let effects = app.apply(user(UserAction::Logout));
    assert!(
        commands(&effects)
            .iter()
            .any(|c| matches!(c, VoiceNoteCommand::DeleteFile(_)))
    );
}

/// Finding 6: the microphone went while it recorded: what was captured is kept for review.
#[test]
fn lost_microphone_keeps_what_was_captured() {
    let stop = |app: &mut App, session, total| {
        ev(
            app,
            VoiceNoteEvent::Stopped {
                session,
                total,
                peaks: Vec::new(),
            },
        )
    };
    let mut app = logged_in();
    let session = open_modal(&mut app);
    meter(&mut app, session, RATE);
    let effects = stop(&mut app, session, RATE);
    assert!(commands(&effects).contains(&VoiceNoteCommand::Outline { session, bins: 600 }));
    assert!(
        matches!(app.chat.voice_note.note, VoiceNote::Reviewing { total, .. } if total == RATE)
    );
    assert!(!app.chat.voice_note.tap_open(), "the call's hold goes");
    // Nothing at all: "Recording failed".
    let mut app = logged_in();
    let session = open_modal(&mut app);
    let effects = stop(&mut app, session, 0);
    assert_eq!(discards(&effects, session), 1);
    assert_eq!(voice_failure(&app), Some(Failure::NothingCaptured));
}

/// Finding 5: a logout while it encodes abandons the session: the runtime deletes its output.
#[test]
fn logout_while_encoding_abandons_the_file() {
    let mut app = logged_in();
    let session = reviewing(&mut app, 1000);
    act(&mut app, VoiceNoteAction::Send);
    let effects = app.apply(user(UserAction::Logout));
    assert_eq!(discards(&effects, session), 1);
}
