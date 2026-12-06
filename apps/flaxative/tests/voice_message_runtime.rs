//! Voice messages end to end (plan Task 8): the runtime records from a `NullHost` fed a
//! generated tone (never a microphone), encodes, uploads to an in-process `DevServer`
//! (`fixtures/scenarios/voice_messages*.toml`) and cleans up its folder; and a call is
//! muted while a message records. Nothing beyond the loopback interface.

#![cfg(feature = "devserver")]

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use base64::Engine as _;
use flaxative::{AppSnapshot, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::{NullControl, NullHost};
use flaxative_core::chat::voice_note::{VoiceNote, VoiceNoteAction};
use flaxative_core::voice::VoiceConnection;
use flaxative_core::{App, Auth, CoreEvent, MessageState, UserAction};
use flaxative_platform::{MemoryTokenStore, Paths, TokenStore};
use flaxative_voice::{FakeRoom, FakeRoomControl};
use fluxer_proto::{Message, Snowflake};
use tokio::sync::mpsc;

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const HANGOUT: Snowflake = Snowflake(1_554_245_923_565_993_994);
const VOICE_FLAG: u64 = 1 << 13;
const STEP: Duration = Duration::from_secs(60);

/// Everything the process logs, from every thread (for `logs_name_nothing`).
fn logs() -> &'static Arc<Mutex<Vec<u8>>> {
    static LOGS: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    LOGS.get_or_init(|| {
        let logs: Arc<Mutex<Vec<u8>>> = Arc::default();
        let writer = {
            let logs = Arc::clone(&logs);
            move || Capture(Arc::clone(&logs))
        };
        let subscriber = tracing_subscriber::fmt()
            .with_env_filter("trace,hyper=info,h2=info,rustls=info,reqwest=info")
            .with_writer(writer)
            .with_ansi(false)
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("one subscriber");
        logs
    })
}

struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    audio: NullControl,
    room: FakeRoomControl,
    folder: PathBuf,
    _applied: mpsc::Receiver<CoreEvent>,
    _dir: tempfile::TempDir,
}

impl Rig {
    async fn start(scenario: &str) -> Self {
        Self::start_with(scenario, |_| {}).await
    }

    /// Starts the runtime; `prepare` gets the cache folder of voice messages first.
    async fn start_with(scenario: &str, prepare: impl FnOnce(&Path)) -> Self {
        let _ = logs();
        let dir = tempfile::tempdir().expect("temp dir");
        let paths = Paths::under(&dir.path().join("home"));
        let folder = paths.cache_dir.join("voice-messages");
        prepare(&folder);
        let (room, room_control) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        audio.set_tone(Some((1000.0, 0.5)));
        let backend = VoiceBackend::new(room, Arc::new(host));
        let config = Config {
            devserver: Some(scenario.to_owned()),
            ..Config::default()
        };
        let (events, applied, handle) = Runtime::new(config, paths)
            .with_voice_backend(backend)
            .start();
        let rig = Self {
            events,
            handle,
            audio,
            room: room_control,
            folder,
            _applied: applied,
            _dir: dir,
        };
        rig.wait("login and READY", |app| {
            matches!(app.session.auth, Auth::LoggedIn { .. })
                && app.guilds.by_id.contains_key(&GUILD)
        })
        .await;
        rig.send(UserAction::SelectChannel(GENERAL)).await;
        rig.wait("#general's messages", |app| {
            app.messages.by_channel.contains_key(&GENERAL)
        })
        .await;
        rig
    }

    async fn send(&self, action: UserAction) {
        self.events
            .send(CoreEvent::User(action))
            .await
            .expect("the runtime is running");
    }

    async fn voice(&self, action: VoiceNoteAction) {
        self.send(UserAction::VoiceNote(action)).await;
    }

    async fn wait(&self, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
        let mut snapshots = self.handle.snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        AppSnapshot::clone(&snapshot)
    }

    /// Lets `ms` of the tone into the microphone, in 10 ms steps the engine keeps up with.
    async fn record(&self, ms: u64) {
        for _ in 0..ms / 10 {
            self.audio.advance(Duration::from_millis(10));
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }

    /// Records until the store has counted `ms`.
    async fn record_until(&self, ms: u64) {
        let want = ms * 48;
        let deadline = tokio::time::Instant::now() + STEP;
        loop {
            let elapsed = match self.handle.snapshot().chat.voice_note.note {
                VoiceNote::Recording { elapsed, .. } => elapsed,
                _ => 0,
            };
            if elapsed >= want {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out recording {ms} ms"
            );
            self.audio.advance(Duration::from_millis(10));
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }

    /// Lets the microphone run until the recorder records (the engine opens the device
    /// when the tap asks for it, a moment after the action).
    async fn until_recording(&self) {
        let deadline = tokio::time::Instant::now() + STEP;
        while !matches!(
            self.handle.snapshot().chat.voice_note.note,
            VoiceNote::Recording { .. }
        ) {
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for: recording"
            );
            self.audio.advance(Duration::from_millis(10));
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// Opens the modal and waits for the recording to start.
    async fn open_modal(&self) {
        self.voice(VoiceNoteAction::OpenModal { channel: GENERAL })
            .await;
        self.until_recording().await;
    }

    /// Waits for the modal's review with its peaks.
    async fn until_reviewing(&self) {
        self.wait("reviewing with peaks", |app| {
            matches!(&app.chat.voice_note.note, VoiceNote::Reviewing { peaks, .. } if peaks.len() == 600)
        })
        .await;
    }

    /// Stops the modal's recording, waits for its review and sends all of it.
    async fn stop_and_send(&self) {
        self.voice(VoiceNoteAction::Stop).await;
        self.until_reviewing().await;
        self.voice(VoiceNoteAction::Send).await;
    }

    /// The user's sent voice message in #general.
    async fn sent_voice_message(&self) -> Message {
        let snapshot = self
            .wait("a voice message is sent", |app| {
                voice_message(app).is_some()
            })
            .await;
        voice_message(&snapshot).expect("the message")
    }

    async fn folder_empty(&self) {
        let folder = self.folder.clone();
        poll("the voice message folder is empty", move || {
            files_in(&folder) == 0
        })
        .await;
    }
}

fn voice_message(app: &App) -> Option<Message> {
    let me = app.session.user()?.id;
    app.messages
        .by_channel
        .get(&GENERAL)?
        .items
        .values()
        .find_map(|record| {
            (record.state == MessageState::Sent
                && record.message.author.id == me
                && record.message.flags & VOICE_FLAG != 0)
                .then(|| record.message.clone())
        })
}

fn files_in(folder: &Path) -> usize {
    std::fs::read_dir(folder).map_or(0, |entries| entries.flatten().count())
}

async fn poll(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + STEP;
    while !condition() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for: {what}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn waveform_points(message: &Message) -> usize {
    let waveform = message.attachments[0]
        .waveform
        .as_deref()
        .expect("a waveform");
    base64::engine::general_purpose::STANDARD
        .decode(waveform)
        .expect("base64")
        .len()
}

/// `GET url` over plain HTTP/1.0 on the loopback interface (the devserver's media route):
/// the body.
async fn download(url: &str) -> Vec<u8> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let url = url::Url::parse(url).expect("a URL");
    let host = url.host_str().expect("a host").to_owned();
    let port = url.port_or_known_default().expect("a port");
    let mut stream = tokio::net::TcpStream::connect((host.as_str(), port))
        .await
        .expect("connect");
    let path = match url.query() {
        Some(query) => format!("{}?{query}", url.path()),
        None => url.path().to_owned(),
    };
    let request = format!("GET {path} HTTP/1.0\r\nHost: {host}:{port}\r\n\r\n");
    stream.write_all(request.as_bytes()).await.expect("send");
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).await.expect("read");
    let split = answer
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("headers end");
    let head = String::from_utf8_lossy(&answer[..split]).into_owned();
    assert!(
        head.starts_with("HTTP/1.") && head.contains(" 200 "),
        "{head}"
    );
    answer[split + 4..].to_vec()
}

/// The checks of a sent voice message of `seconds` (rounded) and `points` waveform points
/// (`points` tenths of a second, rounded up, is how long it is).
async fn check_sent(message: &Message, seconds: f64, points: std::ops::RangeInclusive<usize>) {
    assert_eq!(message.content, "");
    assert_eq!(message.attachments.len(), 1);
    let attachment = &message.attachments[0];
    assert_eq!(attachment.content_type.as_deref(), Some("audio/mp4"));
    assert!(attachment.filename.starts_with("voice-message-"));
    assert!(attachment.filename.ends_with(".m4a"));
    assert_eq!(attachment.duration, Some(seconds));
    let count = waveform_points(message);
    assert!(points.contains(&count), "{count} waveform points");
    let bytes = download(&attachment.url).await;
    let clip = flaxative_audio::clip::decode(&bytes, Some("audio/mp4")).expect("AAC decodes");
    #[allow(clippy::cast_precision_loss)]
    let length = count as f64 / 10.0;
    let decoded = clip.duration().as_secs_f64();
    assert!(
        decoded > length - 0.15 && decoded <= length + 0.05,
        "decoded {decoded} s"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn modal_sends_the_selection() {
    let rig = Rig::start("voice_messages").await;
    rig.open_modal().await;
    rig.record_until(4000).await;
    rig.voice(VoiceNoteAction::Stop).await;
    rig.until_reviewing().await;
    rig.voice(VoiceNoteAction::SetSelection {
        start: 48_000,
        end: 144_000,
    })
    .await;
    rig.voice(VoiceNoteAction::Send).await;
    let message = rig.sent_voice_message().await;
    check_sent(&message, 2.0, 20..=20).await;
    rig.folder_empty().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn both_upload_paths_send_audio_mp4() {
    let rig = Rig::start("voice_messages_presigned").await;
    assert!(rig.handle.snapshot().session.presigned_uploads);
    rig.open_modal().await;
    rig.record_until(1500).await;
    rig.stop_and_send().await;
    let message = rig.sent_voice_message().await;
    check_sent(&message, 2.0, 15..=16).await;
    rig.folder_empty().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn limit_stops_into_review() {
    let rig = Rig::start("voice_messages_limit").await;
    rig.open_modal().await;
    rig.record(2600).await;
    rig.until_reviewing().await;
    rig.voice(VoiceNoteAction::Send).await;
    let message = rig.sent_voice_message().await;
    check_sent(&message, 2.0, 20..=21).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn slowmode_sends_nothing() {
    let rig = Rig::start("voice_messages_slowmode").await;
    assert_eq!(
        rig.handle.snapshot().channels.by_id[&GENERAL].rate_limit_per_user,
        Some(60),
        "READY says #general has slowmode"
    );
    // A text message starts the 60 s slowmode.
    rig.send(UserAction::ComposerEdited {
        channel_id: GENERAL,
        text: "hi".to_owned(),
        cursor: 2,
    })
    .await;
    rig.send(UserAction::SendDraft(GENERAL)).await;
    rig.wait("slowmode runs", |app| {
        app.chat
            .composer
            .slowmode
            .get(&GENERAL)
            .is_some_and(|left| *left > 0)
    })
    .await;
    // The modal records, but its Send is refused while slowmode runs.
    rig.open_modal().await;
    rig.record_until(1000).await;
    rig.voice(VoiceNoteAction::Stop).await;
    rig.until_reviewing().await;
    match flaxative_core::selectors::voice_note::voice_modal(&rig.handle.snapshot()) {
        Some(flaxative_core::selectors::voice_note::VoiceModalModel::Reviewing {
            can_send,
            send_blocked,
            ..
        }) => {
            assert!(!can_send);
            assert!(send_blocked.is_some());
        }
        other => panic!("{other:?}"),
    }
    rig.voice(VoiceNoteAction::Send).await;
    rig.voice(VoiceNoteAction::CloseModal).await;
    rig.wait("idle", |app| app.chat.voice_note.note == VoiceNote::Idle)
        .await;
    assert!(!rig.handle.snapshot().machine.voice.recording_hold);
    assert!(voice_message(&rig.handle.snapshot()).is_none());
    rig.folder_empty().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_upload_then_retry() {
    let rig = Rig::start("voice_messages_flaky").await;
    rig.open_modal().await;
    rig.record_until(1500).await;
    rig.stop_and_send().await;
    let snapshot = rig
        .wait("the upload fails", |app| {
            app.chat.uploads.jobs.values().any(|job| {
                job.voice.is_some() && job.state == flaxative_core::chat::UploadState::Failed
            })
        })
        .await;
    assert_eq!(files_in(&rig.folder), 1, "the .m4a stays for Try again");
    let nonce = snapshot.chat.uploads.jobs.keys().next().unwrap().clone();
    rig.send(UserAction::RetrySend { nonce }).await;
    let message = rig.sent_voice_message().await;
    check_sent(&message, 2.0, 15..=16).await;
    rig.folder_empty().await;
}

/// Cancelled while the upload fails and waits to be retried.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancel_failed_upload() {
    let rig = Rig::start("voice_messages_flaky").await;
    rig.open_modal().await;
    rig.record_until(1000).await;
    rig.stop_and_send().await;
    let snapshot = rig
        .wait("the job exists", |app| {
            app.chat
                .uploads
                .jobs
                .values()
                .any(|job| job.voice.is_some())
        })
        .await;
    let nonce = snapshot.chat.uploads.jobs.keys().next().unwrap().clone();
    rig.send(UserAction::CancelUpload { nonce }).await;
    rig.wait("no job", |app| app.chat.uploads.jobs.is_empty())
        .await;
    rig.folder_empty().await;
    let app = rig.handle.snapshot();
    assert!(
        app.chat
            .composer
            .by_channel
            .get(&GENERAL)
            .is_none_or(|draft| draft.attachments.is_empty())
    );
    assert!(voice_message(&app).is_none());
}

/// Cancelled while its presigned `PUT` is under way (review finding 11).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancel_mid_upload() {
    let rig = Rig::start("voice_messages_slow_upload").await;
    rig.open_modal().await;
    rig.record_until(1000).await;
    rig.stop_and_send().await;
    let snapshot = rig
        .wait("the upload is under way", |app| {
            app.chat.uploads.jobs.values().any(|job| {
                job.voice.is_some() && job.state == flaxative_core::chat::UploadState::Uploading
            })
        })
        .await;
    let nonce = snapshot.chat.uploads.jobs.keys().next().unwrap().clone();
    rig.send(UserAction::CancelUpload { nonce }).await;
    rig.wait("no job", |app| app.chat.uploads.jobs.is_empty())
        .await;
    rig.folder_empty().await;
    // Past the `PUT`'s answer: nothing is sent after it.
    tokio::time::sleep(Duration::from_millis(3500)).await;
    assert!(voice_message(&rig.handle.snapshot()).is_none());
    assert_eq!(files_in(&rig.folder), 0);
}

/// A logout while the recording encodes: the encode's file is deleted, not left for the next
/// start (review finding 5).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn logout_while_encoding() {
    let rig = Rig::start("voice_messages").await;
    rig.open_modal().await;
    rig.record_until(3000).await;
    rig.stop_and_send().await;
    rig.send(UserAction::Logout).await;
    rig.wait("logged out", |app| app.session.user().is_none())
        .await;
    rig.folder_empty().await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        files_in(&rig.folder),
        0,
        "nothing comes back after the encode"
    );
}

/// The microphone goes while the modal records: what was captured is kept for review, and
/// sends (review finding 6).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lost_microphone_keeps_what_was_captured() {
    let rig = Rig::start("voice_messages").await;
    rig.open_modal().await;
    rig.record_until(1500).await;
    // Both of the host's microphones go.
    rig.audio.unplug_input();
    rig.record(100).await;
    rig.audio.unplug_input();
    rig.record(200).await;
    rig.until_reviewing().await;
    assert!(!rig.handle.snapshot().machine.voice.recording_hold);
    rig.voice(VoiceNoteAction::Send).await;
    let message = rig.sent_voice_message().await;
    let seconds = message.attachments[0].duration.expect("a duration");
    assert!((1.0..=3.0).contains(&seconds), "{seconds}");
    rig.folder_empty().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn logout_mid_recording() {
    let rig = Rig::start("voice_messages").await;
    rig.open_modal().await;
    rig.record(1000).await;
    rig.send(UserAction::Logout).await;
    rig.wait("logged out", |app| app.session.user().is_none())
        .await;
    rig.folder_empty().await;
}

/// The start-up sweep (spec §8) is the work of the process that holds the profile (an
/// injected token store stands for it here): left-overs go.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn startup_sweep_removes_leftovers() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(&dir.path().join("home"));
    let folder = paths.cache_dir.join("voice-messages");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("left-over.m4a"), b"not audio").unwrap();
    std::fs::write(folder.join("0123abcd.pcm"), [0u8; 64]).unwrap();
    let (room, _room_control) = FakeRoom::new();
    let (host, _audio) = NullHost::new();
    let config = Config {
        devserver: Some("voice_messages".to_owned()),
        ..Config::default()
    };
    let (_events, _applied, _handle) = Runtime::new(config, paths)
        .with_token_store(Arc::new(MemoryTokenStore::new()) as Arc<dyn TokenStore>)
        .with_voice_backend(VoiceBackend::new(room, Arc::new(host)))
        .start();
    poll("the voice message folder is empty", || {
        files_in(&folder) == 0
    })
    .await;
}

/// Another process (one without the instance lock) leaves the folder alone: the files may
/// be the running instance's (review finding 8).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_sweep_without_the_lock() {
    let rig = Rig::start_with("voice_messages", |folder| {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join("voice-message-1.m4a"), b"in use").unwrap();
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(files_in(&rig.folder), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_exit_leaves_the_folder_empty() {
    let rig = Rig::start("voice_messages").await;
    // Cancel while recording; Re-record twice, then Cancel in review.
    rig.open_modal().await;
    rig.record(500).await;
    rig.voice(VoiceNoteAction::CloseModal).await;
    rig.folder_empty().await;
    rig.voice(VoiceNoteAction::OpenModal { channel: GENERAL })
        .await;
    for _ in 0..3 {
        rig.until_recording().await;
        rig.record_until(600).await;
        rig.voice(VoiceNoteAction::Stop).await;
        rig.wait("reviewing", |app| {
            matches!(app.chat.voice_note.note, VoiceNote::Reviewing { .. })
        })
        .await;
        rig.voice(VoiceNoteAction::Rerecord).await;
    }
    rig.voice(VoiceNoteAction::CloseModal).await;
    rig.wait("idle", |app| app.chat.voice_note.note == VoiceNote::Idle)
        .await;
    rig.folder_empty().await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unwritable_folder_refuses_the_start() {
    use std::os::unix::fs::PermissionsExt;
    // The folder cannot be written: the spool cannot be made, the recording cannot start.
    // (A write error in the middle of a recording, which no test can cause on a real
    // folder, is the store's `Stopped { total: 0 }`: `voice_note_machine.rs`.)
    let rig = Rig::start_with("voice_messages", |folder| {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o500)).unwrap();
    })
    .await;
    // Root writes through the mode bits (the CI container runs the tests as root): there the
    // folder cannot be made unwritable, and the test has nothing to check.
    if std::fs::write(rig.folder.join("probe"), b"").is_ok() {
        eprintln!("the folder is writable despite its mode (running as root?): skipping");
        std::fs::set_permissions(&rig.folder, std::fs::Permissions::from_mode(0o700)).unwrap();
        return;
    }
    rig.voice(VoiceNoteAction::OpenModal { channel: GENERAL })
        .await;
    rig.wait("the start failed", |app| {
        matches!(app.chat.voice_note.note, VoiceNote::OpenFailed { .. })
    })
    .await;
    std::fs::set_permissions(&rig.folder, std::fs::Permissions::from_mode(0o700)).unwrap();
}

/// In a call: the room gets no microphone audio from the start to the stop, the voice state
/// says `self_mute: true` meanwhile and `false` after (Review Focus 1).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn call_gets_no_audio_while_recording() {
    let rig = Rig::start("voice_messages").await;
    rig.send(UserAction::JoinVoice {
        guild_id: Some(GUILD),
        channel_id: HANGOUT,
    })
    .await;
    rig.wait("in the call", |app| {
        matches!(app.voice.connection, VoiceConnection::Connected { .. })
    })
    .await;
    rig.record(300).await;
    poll("the call hears the microphone", || {
        rig.room.mic_muted() == Some(false)
    })
    .await;
    rig.open_modal().await;
    poll("the call's track is muted", || {
        rig.room.mic_muted() == Some(true)
    })
    .await;
    let before = rig.room.mic_frames().len();
    rig.record_until(1500).await;
    assert_eq!(
        rig.room.mic_frames().len(),
        before,
        "no microphone audio reaches the call"
    );
    assert!(rig.handle.snapshot().machine.voice.recording_hold);
    assert!(
        !rig.handle.snapshot().machine.voice.local.self_mute,
        "the user's own switch"
    );
    rig.stop_and_send().await;
    rig.sent_voice_message().await;
    poll("the call hears the microphone again", || {
        rig.room.mic_muted() == Some(false)
    })
    .await;
    rig.record(300).await;
    poll("audio reaches the call", || {
        rig.room.mic_frames().len() > before
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn logs_name_nothing() {
    let rig = Rig::start("voice_messages").await;
    rig.open_modal().await;
    rig.record_until(1000).await;
    rig.stop_and_send().await;
    let message = rig.sent_voice_message().await;
    rig.folder_empty().await;
    let text = String::from_utf8_lossy(&logs().lock().unwrap()).into_owned();
    let name = &message.attachments[0].filename;
    assert!(!text.contains(name.as_str()), "the file name is in the log");
    assert!(
        !text.contains("voice-messages/"),
        "the folder is in the log"
    );
    assert!(!text.contains(&rig.folder.to_string_lossy().into_owned()));
    assert!(!text.contains(".pcm"), "a spool is in the log");
}
