//! Voice messages (plan Task 5): the limit, who may record, the slowmode the recorder reads,
//! and a voice message's upload job: the exact request on both paths, retry, cancel,
//! dismissal, the echo and logout (spec §5.4, §5.6, §9.2).

use std::path::PathBuf;

use flaxative_core::chat::voice_note::{
    NoteId, RATE, VoiceNote, VoiceNoteCommand, VoiceNoteEvent, VoiceNoteFile,
};
use flaxative_core::chat::{
    FileRef, FileSource, UploadCommand, UploadEvent, UploadJobSpec, UploadPath,
};
use flaxative_core::machine::{Scope, effect_scope, scope};
use flaxative_core::selectors::voice_note::{
    max_voice_samples, voice_message_allowed, voice_send_blocked,
};
use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, UserAction};
use fluxer_proto::models::AttachmentPayloadId;
use fluxer_proto::{
    ChannelType, GatewayEvent, LoginResponse, Message, Permissions, ReadyPayload, Snowflake,
    WellKnown,
};
use secrecy::SecretString;
use serde_json::json;
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const MESSAGE_ATTACHMENTS: &str = include_str!("../../../fixtures/rest/message_attachments.json");

/// Guild text channel of the `READY` fixture (the user owns the guild).
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// The DM of the `READY` fixture.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
const VOICE_FLAG: u64 = 1 << 13;

fn ready() -> ReadyPayload {
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

fn well_known() -> WellKnown {
    serde_json::from_str(WELL_KNOWN).expect("well_known fixture")
}

fn presigned() -> WellKnown {
    let mut instance = well_known();
    instance.features["presigned_attachment_uploads"] = json!(true);
    instance
}

fn app_with(well_known: WellKnown) -> App {
    app_with_ready(well_known, ready())
}

fn app_with_ready(well_known: WellKnown, ready: ReadyPayload) -> App {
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

fn logged_in() -> App {
    app_with(well_known())
}

fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

fn limits_with(overrides: serde_json::Value) -> WellKnown {
    let mut instance = well_known();
    instance.limits = Some(Box::new(
        serde_json::from_value(json!({
            "version": 2,
            "traitDefinitions": ["premium"],
            "defaultsHash": "fixture-defaults-hash",
            "rules": [{"id": "default", "overrides": overrides}],
        }))
        .expect("limits"),
    ));
    instance
}

fn m4a(id: u64) -> FileRef {
    FileRef {
        id,
        source: FileSource::Path(PathBuf::from(format!(
            "/home/someone/.cache/flaxative/voice-messages/voice-message-{id}.m4a"
        ))),
        name: format!("voice-message-{id}.m4a"),
        size: 48_213,
        content_type: "audio/mp4".to_owned(),
    }
}

/// Puts the recorder in `Encoding` for `channel` and answers with the encoded file: the
/// hand-over to the uploads reducer.
fn encoded(app: &mut App, channel: Snowflake, file: FileRef, duration_s: f64) -> Vec<Effect> {
    let session = NoteId(41);
    app.chat.voice_note.note = VoiceNote::Encoding {
        channel,
        session,
        range: (0, (duration_s * RATE as f64) as u64),
    };
    app.apply(CoreEvent::VoiceNote(VoiceNoteEvent::Encoded {
        session,
        file,
        duration_s,
        waveform: "AAECAw==".to_owned(),
    }))
}

fn starts(effects: &[Effect]) -> Vec<UploadJobSpec> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Upload(UploadCommand::Start(spec)) => Some(spec.clone()),
            _ => None,
        })
        .collect()
}

fn deletes(effects: &[Effect]) -> Vec<FileRef> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::VoiceNote(VoiceNoteCommand::DeleteFile(file)) => Some(file.clone()),
            _ => None,
        })
        .collect()
}

fn send_one(app: &mut App, channel: Snowflake, file: FileRef, duration_s: f64) -> UploadJobSpec {
    let effects = encoded(app, channel, file, duration_s);
    let mut jobs = starts(&effects);
    assert_eq!(jobs.len(), 1, "one upload job: {effects:?}");
    jobs.remove(0)
}

fn failed(app: &mut App, nonce: &str) -> Vec<Effect> {
    app.apply(CoreEvent::Upload(UploadEvent::Failed {
        nonce: nonce.to_owned(),
        error: CoreError::Network("refused".to_owned()),
    }))
}

fn created(app: &App, spec: &UploadJobSpec, id: u64) -> Message {
    let mut message: Message =
        serde_json::from_str(MESSAGE_ATTACHMENTS).expect("message_attachments fixture");
    message.id = Snowflake(id);
    message.channel_id = spec.channel_id;
    message.author.id = app.session.user().unwrap().id;
    message.nonce = Some(spec.nonce.clone());
    message
}

#[test]
fn limit_resolves_with_fallback() {
    let app = logged_in();
    assert_eq!(
        flaxative_core::chat::limits(&app).max_voice_message_duration,
        1200
    );
    assert_eq!(max_voice_samples(&app, TEXT), 1200 * RATE);
    let app = app_with(limits_with(json!({"max_voice_message_duration": 60})));
    assert_eq!(
        flaxative_core::chat::limits(&app).max_voice_message_duration,
        60
    );
    assert_eq!(max_voice_samples(&app, TEXT), 60 * RATE);
    let app = app_with(limits_with(json!({"max_voice_message_duration": -1})));
    assert_eq!(
        flaxative_core::chat::limits(&app).max_voice_message_duration,
        1200
    );
    let app = app_with(limits_with(json!({"max_voice_message_duration": "NaN"})));
    assert_eq!(
        flaxative_core::chat::limits(&app).max_voice_message_duration,
        1200
    );
}

/// `READY` with the user a plain member of the guild (not its owner), whose `@everyone`
/// role has `permissions`.
fn ready_with_everyone(permissions: Permissions) -> ReadyPayload {
    let mut frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    let d = &mut frame["d"];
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
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

#[test]
fn allowed_follows_the_gates() {
    let mut app = logged_in();
    assert!(voice_message_allowed(&app, TEXT), "the owner may");
    assert!(voice_message_allowed(&app, DM), "a DM passes");

    let everything = Permissions::VIEW_CHANNEL
        | Permissions::SEND_MESSAGES
        | Permissions::ATTACH_FILES
        | Permissions::READ_MESSAGE_HISTORY;
    let app2 = app_with_ready(well_known(), ready_with_everyone(everything));
    assert!(voice_message_allowed(&app2, TEXT));
    let app2 = app_with_ready(
        well_known(),
        ready_with_everyone(everything - Permissions::SEND_MESSAGES),
    );
    assert!(!voice_message_allowed(&app2, TEXT), "no SEND_MESSAGES");
    let app2 = app_with_ready(
        well_known(),
        ready_with_everyone(everything - Permissions::ATTACH_FILES),
    );
    assert!(!voice_message_allowed(&app2, TEXT), "no ATTACH_FILES");
    assert!(voice_message_allowed(&app2, DM), "a DM still passes");

    // A forum channel: its composer is a post draft.
    if let Some(channel) = app.channels.by_id.get_mut(&TEXT) {
        channel.r#type = ChannelType::GuildForum;
    }
    assert!(!voice_message_allowed(&app, TEXT), "a forum");
    if let Some(channel) = app.channels.by_id.get_mut(&TEXT) {
        channel.r#type = ChannelType::GuildText;
    }

    // Another account records.
    std::sync::Arc::make_mut(&mut app.machine)
        .voice
        .voice_note_busy = true;
    assert!(!voice_message_allowed(&app, TEXT), "busy elsewhere");
}

#[test]
fn send_blocked_reads_the_composer_slowmode() {
    let mut app = logged_in();
    assert_eq!(voice_send_blocked(&app, TEXT), None);
    if let Some(channel) = app.channels.by_id.get_mut(&TEXT) {
        channel.rate_limit_per_user = Some(60);
    }
    assert_eq!(voice_send_blocked(&app, TEXT), None, "nothing left");
    app.chat.composer.slowmode.insert(TEXT, 42);
    // The owner bypasses slowmode.
    assert_eq!(voice_send_blocked(&app, TEXT), None, "BYPASS_SLOWMODE");

    let everything = Permissions::VIEW_CHANNEL
        | Permissions::SEND_MESSAGES
        | Permissions::ATTACH_FILES
        | Permissions::READ_MESSAGE_HISTORY;
    let mut member = app_with_ready(well_known(), ready_with_everyone(everything));
    if let Some(channel) = member.channels.by_id.get_mut(&TEXT) {
        channel.rate_limit_per_user = Some(60);
    }
    member.chat.composer.slowmode.insert(TEXT, 42);
    assert_eq!(voice_send_blocked(&member, TEXT), Some(42));
    member.chat.composer.slowmode.clear();
    assert_eq!(voice_send_blocked(&member, TEXT), None);
}

#[test]
fn send_voice_message_builds_the_exact_request() {
    for (instance, mode) in [
        (well_known(), UploadPath::Multipart),
        (presigned(), UploadPath::Presigned),
    ] {
        for (seconds, expected) in [(0.4, 1), (2.5, 3), (3.0, 3)] {
            let mut app = app_with(instance.clone());
            app.chat.composer.by_channel.entry(TEXT).or_default().text = "kept".to_owned();
            app.chat
                .composer
                .by_channel
                .get_mut(&TEXT)
                .unwrap()
                .channel_id = TEXT;
            let before = app.chat.composer.by_channel.get(&TEXT).cloned();
            let file = m4a(7);
            let spec = send_one(&mut app, TEXT, file.clone(), seconds);
            assert_eq!(spec.mode, mode);
            assert_eq!(spec.channel_id, TEXT);
            assert_eq!(spec.files, std::slice::from_ref(&file));
            let request = &spec.request;
            assert_eq!(request.content, "");
            assert_eq!(request.flags, Some(VOICE_FLAG));
            assert_eq!(request.nonce, spec.nonce);
            assert!(request.message_reference.is_none());
            assert!(request.sticker_ids.is_empty());
            assert_eq!(request.attachments.len(), 1);
            let attachment = &request.attachments[0];
            assert_eq!(attachment.id, AttachmentPayloadId::Index(0));
            assert_eq!(attachment.filename, file.name);
            assert_eq!(attachment.title.as_deref(), Some(file.name.as_str()));
            assert_eq!(attachment.flags, 0);
            assert_eq!(attachment.duration, Some(expected), "{seconds} s");
            assert_eq!(attachment.waveform.as_deref(), Some("AAECAw=="));
            assert_eq!(attachment.description, None);
            match mode {
                UploadPath::Presigned => {
                    assert_eq!(attachment.content_type.as_deref(), Some("audio/mp4"));
                    assert_eq!(attachment.file_size, Some(file.size));
                }
                UploadPath::Multipart => {
                    assert_eq!(attachment.content_type, None);
                    assert_eq!(attachment.file_size, None);
                }
            }
            // The pending message carries the flag; the job knows its file.
            let id: Snowflake = spec.nonce.parse().unwrap();
            let record = &app.messages.by_channel[&TEXT].items[&id];
            assert_eq!(record.message.flags & VOICE_FLAG, VOICE_FLAG);
            let job = &app.chat.uploads.jobs[&spec.nonce];
            assert_eq!(job.voice, Some(VoiceNoteFile { file: file.clone() }));
            // The composer's draft is untouched; the recorder is idle again.
            assert_eq!(app.chat.composer.by_channel.get(&TEXT).cloned(), before);
            assert_eq!(app.chat.voice_note.note, VoiceNote::Idle);
        }
    }
}

#[test]
fn attachment_payload_carries_duration_and_waveform() {
    // An ordinary attachment still sends neither (today's body, byte for byte).
    let mut app = logged_in();
    let png = FileRef {
        id: 1,
        source: FileSource::Path(PathBuf::from("/home/someone/a.png")),
        name: "a.png".to_owned(),
        size: 10,
        content_type: "image/png".to_owned(),
    };
    app.apply(user(UserAction::AddFiles {
        channel_id: TEXT,
        files: vec![png],
    }));
    let effects = app.apply(user(UserAction::SendDraft(TEXT)));
    let spec = starts(&effects).remove(0);
    assert_eq!(spec.request.flags, None);
    assert_eq!(
        serde_json::to_value(&spec.request.attachments[0]).unwrap(),
        json!({"id": "0", "filename": "a.png", "title": "a.png", "flags": 0})
    );
    assert_eq!(app.chat.uploads.jobs[&spec.nonce].voice, None);
}

#[test]
fn failed_voice_job_keeps_its_file() {
    let mut app = logged_in();
    let spec = send_one(&mut app, TEXT, m4a(7), 3.0);
    let effects = failed(&mut app, &spec.nonce);
    assert!(deletes(&effects).is_empty(), "{effects:?}");
    assert!(app.chat.uploads.jobs.contains_key(&spec.nonce));
}

#[test]
fn retry_reruns_the_voice_job_unchanged() {
    for instance in [well_known(), presigned()] {
        let mut app = app_with(instance);
        let spec = send_one(&mut app, TEXT, m4a(7), 3.0);
        failed(&mut app, &spec.nonce);
        let effects = app.apply(user(UserAction::RetrySend {
            nonce: spec.nonce.clone(),
        }));
        let again = starts(&effects);
        assert_eq!(again, std::slice::from_ref(&spec), "the same job");
        assert_eq!(again[0].request.flags, Some(VOICE_FLAG));
        assert_eq!(again[0].request.attachments[0].duration, Some(3));
        assert_eq!(
            again[0].request.attachments[0].waveform.as_deref(),
            Some("AAECAw==")
        );
        assert!(deletes(&effects).is_empty());
    }
}

#[test]
fn cancel_of_a_voice_job_deletes_instead_of_restoring() {
    let mut app = logged_in();
    let file = m4a(7);
    let spec = send_one(&mut app, TEXT, file.clone(), 3.0);
    let effects = app.apply(user(UserAction::CancelUpload {
        nonce: spec.nonce.clone(),
    }));
    assert_eq!(deletes(&effects), [file]);
    let draft = app.chat.composer.by_channel.get(&TEXT);
    assert!(draft.is_none_or(|draft| draft.attachments.is_empty()));
    let id: Snowflake = spec.nonce.parse().unwrap();
    assert!(
        !app.messages.by_channel[&TEXT].items.contains_key(&id),
        "the pending message goes"
    );
    assert!(app.chat.uploads.jobs.is_empty());
}

#[test]
fn dismissing_a_failed_voice_message_deletes_its_file() {
    let mut app = logged_in();
    let file = m4a(7);
    let spec = send_one(&mut app, TEXT, file.clone(), 3.0);
    failed(&mut app, &spec.nonce);
    let id: Snowflake = spec.nonce.parse().unwrap();
    let effects = app.apply(user(UserAction::DeleteMessage {
        channel_id: TEXT,
        message_id: id,
        confirmed: true,
    }));
    assert_eq!(deletes(&effects), [file]);
    assert!(app.chat.uploads.jobs.is_empty());
}

#[test]
fn dismissing_any_failed_message_drops_its_job() {
    let mut app = logged_in();
    let png = FileRef {
        id: 1,
        source: FileSource::Path(PathBuf::from("/home/someone/a.png")),
        name: "a.png".to_owned(),
        size: 10,
        content_type: "image/png".to_owned(),
    };
    app.apply(user(UserAction::AddFiles {
        channel_id: TEXT,
        files: vec![png],
    }));
    let effects = app.apply(user(UserAction::SendDraft(TEXT)));
    let spec = starts(&effects).remove(0);
    failed(&mut app, &spec.nonce);
    let id: Snowflake = spec.nonce.parse().unwrap();
    let effects = app.apply(user(UserAction::DeleteMessage {
        channel_id: TEXT,
        message_id: id,
        confirmed: true,
    }));
    assert!(deletes(&effects).is_empty(), "not ours to delete");
    assert!(
        app.chat.uploads.jobs.is_empty(),
        "the job goes with its message"
    );
}

#[test]
fn done_deletes_the_voice_file() {
    let mut app = logged_in();
    let file = m4a(7);
    let spec = send_one(&mut app, TEXT, file.clone(), 3.0);
    let message = created(&app, &spec, 1_554_299_000_000_000_001);
    let effects = app.apply(CoreEvent::Upload(UploadEvent::Done {
        nonce: spec.nonce.clone(),
        message: Box::new(message.clone()),
    }));
    assert_eq!(deletes(&effects), std::slice::from_ref(&file));
    // The echo first, then Done: deleted once.
    let mut app = logged_in();
    let spec = send_one(&mut app, TEXT, file.clone(), 3.0);
    let message = created(&app, &spec, 1_554_299_000_000_000_002);
    let echo = app.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(
        message.clone(),
    ))));
    let done = app.apply(CoreEvent::Upload(UploadEvent::Done {
        nonce: spec.nonce.clone(),
        message: Box::new(message),
    }));
    assert_eq!(deletes(&echo).len() + deletes(&done).len(), 1);
}

#[test]
fn logout_deletes_every_voice_file() {
    let mut app = logged_in();
    let a = send_one(&mut app, TEXT, m4a(7), 3.0);
    failed(&mut app, &a.nonce);
    send_one(&mut app, DM, m4a(8), 2.0);
    let effects = app.apply(user(UserAction::Logout));
    let mut ids: Vec<u64> = deletes(&effects).iter().map(|f| f.id).collect();
    ids.sort_unstable();
    assert_eq!(ids, [7, 8]);
}

#[test]
fn debug_hides_paths() {
    let file = m4a(7);
    let texts = [
        format!("{:?}", VoiceNoteFile { file: file.clone() }),
        format!(
            "{:?}",
            VoiceNoteEvent::Encoded {
                session: NoteId(1),
                file: file.clone(),
                duration_s: 1.0,
                waveform: "AAAA".to_owned()
            }
        ),
        format!("{:?}", VoiceNoteCommand::DeleteFile(file.clone())),
    ];
    for text in texts {
        assert!(!text.contains("voice-messages"), "{text}");
        assert!(!text.contains("voice-message-7"), "{text}");
        assert!(!text.contains("/home"), "{text}");
    }
}

#[test]
fn scope_is_account() {
    let event = CoreEvent::VoiceNote(VoiceNoteEvent::Opened { session: NoteId(1) });
    assert_eq!(scope(&event), Scope::Account);
    let action = user(UserAction::VoiceNote(
        flaxative_core::chat::voice_note::VoiceNoteAction::Stop,
    ));
    assert_eq!(scope(&action), Scope::Account);
    let effect = Effect::VoiceNote(VoiceNoteCommand::Discard { session: NoteId(1) });
    assert_eq!(effect_scope(&effect), Scope::Account);
}
