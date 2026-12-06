//! The text chat runtime (Text chat 21) against an in-process `DevServer` playing
//! `fixtures/scenarios/textchat.toml` (and `textchat_presigned.toml`), with fake desktop
//! services (file dialogs, clipboard) where a test needs one. Nothing here needs a display,
//! a clipboard, a file dialog or anything beyond the loopback interface.

#![cfg(feature = "devserver")]

use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use flaxative::desktop_rt::{Desktop, TextClipboard};
use flaxative::upload_rt::{OpenedFile, UploadReader};
use flaxative::{AppSnapshot, Config, Handle, Runtime};
use flaxative_core::chat::{CopyWhat, FileRef, FileSource, UploadEvent};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreEvent, EffectId, MessageState, UserAction,
};
use flaxative_platform::Paths;
use fluxer_api::ApiClient;
use fluxer_proto::models::{SearchRequest, SearchResponse, SearchScope};
use fluxer_proto::{ReactionEmoji, Snowflake};
use futures_util::Stream;
use tokio::sync::mpsc;
use uuid::Uuid;

/// The "Forked" guild of `fixtures/gateway/textchat_ready.json`.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Its `#general`.
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// The message of `#general` the scenario's reaction steps react to.
const REACTED: Snowflake = Snowflake(1_554_256_543_111_708_672);
const STEP: Duration = Duration::from_secs(30);
const MIB: usize = 1024 * 1024;

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    applied: mpsc::Receiver<CoreEvent>,
    handle: Handle,
    dir: tempfile::TempDir,
}

fn config(scenario: &str, record: Option<PathBuf>) -> Config {
    Config {
        devserver: Some(scenario.to_owned()),
        record,
        ..Config::default()
    }
}

fn start_with(runtime: impl FnOnce(Config, Paths) -> Runtime, config: Config) -> Rig {
    let dir = tempfile::tempdir().expect("temp dir");
    let (events, applied, handle) = runtime(config, Paths::under(&dir.path().join("home"))).start();
    Rig {
        events,
        applied,
        handle,
        dir,
    }
}

fn start(scenario: &str) -> Rig {
    start_with(Runtime::new, config(scenario, None))
}

async fn wait_for(handle: &Handle, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
    let mut snapshots = handle.snapshots();
    let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
        .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
    AppSnapshot::clone(&snapshot)
}

/// Waits for an applied event that `matches`.
async fn applied(rig: &mut Rig, what: &str, matches: impl Fn(&CoreEvent) -> bool) -> CoreEvent {
    tokio::time::timeout(STEP, async {
        loop {
            let event = rig.applied.recv().await.expect("the runtime is running");
            if matches(&event) {
                return event;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
}

async fn send(rig: &Rig, action: UserAction) {
    rig.events
        .send(CoreEvent::User(action))
        .await
        .expect("the runtime is running");
}

fn logged_in(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. }) && app.guilds.by_id.contains_key(&GUILD)
}

/// Logs in, opens `#general` and waits for its first page.
async fn open_general(rig: &Rig) {
    wait_for(&rig.handle, "login and READY", logged_in).await;
    send(rig, UserAction::SelectChannel(GENERAL)).await;
    wait_for(&rig.handle, "the first page of #general", |app| {
        app.messages
            .by_channel
            .get(&GENERAL)
            .is_some_and(|channel| !channel.items.is_empty())
    })
    .await;
}

/// A file of `size` bytes in the rig's directory, each byte its offset modulo 251.
fn file_of(rig: &Rig, name: &str, size: usize) -> FileRef {
    let path = rig.dir.path().join(name);
    let bytes: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
    std::fs::write(&path, bytes).expect("write the file");
    FileRef {
        id: 0,
        source: FileSource::Path(path),
        name: name.to_owned(),
        size: size as u64,
        content_type: "application/octet-stream".to_owned(),
    }
}

/// Puts `files` in the tray of `#general` with `text` and sends the draft.
async fn send_files(rig: &Rig, text: &str, files: Vec<FileRef>) {
    let files = files
        .into_iter()
        .enumerate()
        .map(|(index, file)| FileRef {
            id: index as u64 + 1,
            ..file
        })
        .collect();
    send(
        rig,
        UserAction::AddFiles {
            channel_id: GENERAL,
            files,
        },
    )
    .await;
    send(
        rig,
        UserAction::ComposerEdited {
            channel_id: GENERAL,
            text: text.to_owned(),
            cursor: text.len(),
        },
    )
    .await;
    send(rig, UserAction::SendDraft(GENERAL)).await;
}

/// The sent message of `#general` with `text`, once the server has confirmed it.
async fn sent_message(rig: &Rig, text: &str) -> fluxer_proto::Message {
    let app = wait_for(&rig.handle, "the message with files, confirmed", |app| {
        app.messages
            .by_channel
            .get(&GENERAL)
            .is_some_and(|channel| {
                channel.items.values().any(|record| {
                    record.message.content == text && record.state == MessageState::Sent
                })
            })
    })
    .await;
    app.messages.by_channel[&GENERAL]
        .items
        .values()
        .find(|record| record.message.content == text)
        .map(|record| record.message.clone())
        .expect("the message")
}

/// The bytes at `url` (the devserver serves uploads back under `/media/attachments/`).
async fn download(url: &str) -> Bytes {
    ApiClient::new(
        url::Url::parse("http://127.0.0.1/").expect("a URL"),
        Uuid::nil(),
    )
    .fetch_media(url)
    .await
    .expect("download the attachment")
}

fn pattern(size: usize) -> Vec<u8> {
    (0..size).map(|i| (i % 251) as u8).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn send_with_two_files_multipart_progress_and_done() {
    let mut rig = start("textchat");
    open_general(&rig).await;
    let big = file_of(&rig, "big.bin", 3 * MIB + 17);
    let small = file_of(&rig, "notes.txt", 1000);
    send_files(&rig, "two files", vec![big, small]).await;

    let progress = applied(&mut rig, "upload progress", |event| {
        matches!(event, CoreEvent::Upload(UploadEvent::Progress { .. }))
    })
    .await;
    let CoreEvent::Upload(UploadEvent::Progress { total, .. }) = progress else {
        unreachable!()
    };
    assert_eq!(
        total,
        (3 * MIB + 17 + 1000) as u64,
        "progress counts both files"
    );
    let done = applied(&mut rig, "the upload is done", |event| {
        matches!(
            event,
            CoreEvent::Upload(UploadEvent::Done { .. } | UploadEvent::Failed { .. })
        )
    })
    .await;
    assert!(
        matches!(done, CoreEvent::Upload(UploadEvent::Done { .. })),
        "{done:?}"
    );

    let message = sent_message(&rig, "two files").await;
    let names: Vec<&str> = message
        .attachments
        .iter()
        .map(|attachment| attachment.filename.as_str())
        .collect();
    assert_eq!(names, ["big.bin", "notes.txt"]);
    let first = download(&message.attachments[0].url).await;
    assert_eq!(first.as_ref(), pattern(3 * MIB + 17).as_slice());
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn presigned_scenario_uploads_parts() {
    let mut rig = start("textchat_presigned");
    open_general(&rig).await;
    assert!(
        rig.handle.snapshot().session.presigned_uploads,
        "the scenario says presigned"
    );
    // Over the 10 MiB threshold: a multipart upload of three parts (10, 10 and 1 MiB).
    let size = 21 * MIB + 5;
    let large = file_of(&rig, "large.bin", size);
    let small = file_of(&rig, "small.bin", 4096);
    send_files(&rig, "presigned", vec![large, small]).await;

    let done = applied(&mut rig, "the upload is done", |event| {
        matches!(
            event,
            CoreEvent::Upload(UploadEvent::Done { .. } | UploadEvent::Failed { .. })
        )
    })
    .await;
    assert!(
        matches!(done, CoreEvent::Upload(UploadEvent::Done { .. })),
        "{done:?}"
    );
    let message = sent_message(&rig, "presigned").await;
    assert_eq!(message.attachments.len(), 2);
    assert_eq!(message.attachments[0].size, size as u64);
    let large = download(&message.attachments[0].url).await;
    assert_eq!(large.len(), size);
    assert!(
        large.as_ref() == pattern(size).as_slice(),
        "the parts were put together in order"
    );
    let small = download(&message.attachments[1].url).await;
    assert_eq!(small.as_ref(), pattern(4096).as_slice());
    rig.handle.shutdown().await;
}

/// A body that yields one chunk, then waits forever; `dropped` is set once it is dropped.
struct Stalled {
    first: Option<Bytes>,
    dropped: Arc<AtomicBool>,
}

impl Stream for Stalled {
    type Item = std::io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match self.first.take() {
            Some(chunk) => Poll::Ready(Some(Ok(chunk))),
            None => Poll::Pending,
        }
    }
}

impl Drop for Stalled {
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::SeqCst);
    }
}

/// Every file is 2 chunks of 64 KiB, of which only the first ever arrives.
struct StalledReader {
    dropped: Arc<AtomicBool>,
}

impl UploadReader for StalledReader {
    fn open(&self, _file: &FileRef) -> Result<OpenedFile, String> {
        Ok(OpenedFile {
            size: 128 * 1024,
            content_type: None,
            body: Box::pin(Stalled {
                first: Some(Bytes::from(vec![7; 64 * 1024])),
                dropped: Arc::clone(&self.dropped),
            }),
        })
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_aborts_upload() {
    let dropped = Arc::new(AtomicBool::new(false));
    let reader = Arc::new(StalledReader {
        dropped: Arc::clone(&dropped),
    });
    let mut rig = start_with(
        move |config, paths| Runtime::new(config, paths).with_upload_reader(reader),
        config("textchat", None),
    );
    open_general(&rig).await;
    let file = file_of(&rig, "stalled.bin", 128 * 1024);
    send_files(&rig, "never sent", vec![file]).await;

    let progress = applied(
        &mut rig,
        "the first chunk is on its way",
        |event| matches!(event, CoreEvent::Upload(UploadEvent::Progress { sent, .. }) if *sent > 0),
    )
    .await;
    let CoreEvent::Upload(UploadEvent::Progress { nonce, .. }) = progress else {
        unreachable!()
    };
    assert!(!dropped.load(Ordering::SeqCst), "the upload is still going");
    send(&rig, UserAction::CancelUpload { nonce }).await;

    let deadline = tokio::time::Instant::now() + STEP;
    while !dropped.load(Ordering::SeqCst) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the upload was not aborted"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // Nothing more is reported for a cancelled job.
    tokio::time::sleep(Duration::from_millis(500)).await;
    while let Ok(event) = rig.applied.try_recv() {
        assert!(
            !matches!(
                event,
                CoreEvent::Upload(UploadEvent::Done { .. } | UploadEvent::Failed { .. })
            ),
            "{event:?}"
        );
    }
    let app = rig.handle.snapshot();
    assert!(
        !app.messages.by_channel[&GENERAL]
            .items
            .values()
            .any(|record| record.message.content == "never sent"
                && record.state == MessageState::Sent),
        "the message was not sent"
    );
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn react_round_trip_through_gateway() {
    let mut rig = start("textchat");
    open_general(&rig).await;
    wait_for(&rig.handle, "the reacted message is loaded", |app| {
        app.messages.by_channel[&GENERAL]
            .items
            .contains_key(&REACTED)
    })
    .await;
    let emoji = ReactionEmoji {
        id: None,
        name: "👩‍💻".to_owned(),
        animated: false,
    };
    let count = |app: &App| {
        app.messages.by_channel[&GENERAL].items[&REACTED]
            .message
            .reactions
            .iter()
            .find(|reaction| reaction.emoji.name == "👩‍💻")
            .map_or(0, |reaction| reaction.count)
    };
    let before = count(&rig.handle.snapshot());
    send(
        &rig,
        UserAction::ToggleReaction {
            channel_id: GENERAL,
            message_id: REACTED,
            emoji: emoji.clone(),
        },
    )
    .await;
    applied(&mut rig, "the server's answer", |event| {
        matches!(event, CoreEvent::Api(ApiResult::ReactionDone { .. }))
    })
    .await;
    applied(&mut rig, "the gateway's echo", |event| {
        matches!(event, CoreEvent::Gateway(_)) && format!("{event:?}").contains("Reaction")
    })
    .await;
    // Applied events are copied out before the store reduces them: the snapshot follows.
    wait_for(&rig.handle, "the reaction in the store", |app| {
        count(app) == before + 1
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let app = rig.handle.snapshot();
    let reaction = app.messages.by_channel[&GENERAL].items[&REACTED]
        .message
        .reactions
        .iter()
        .find(|reaction| reaction.emoji.name == emoji.name)
        .cloned()
        .expect("the reaction is on the message");
    assert_eq!(reaction.count, before + 1, "the echo is not counted twice");
    assert!(reaction.me);
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn search_indexing_then_results() {
    let rig = start("textchat");
    let app = wait_for(&rig.handle, "login and READY", logged_in).await;
    let token = app.session.token().cloned().expect("a token");
    let client = ApiClient::new(app.session.instance.clone(), Uuid::nil()).with_token(token);
    let request = || SearchRequest {
        content: Some("release".to_owned()),
        scope: Some(SearchScope::Current),
        context_channel_id: Some(GENERAL),
        context_guild_id: Some(GUILD),
        ..SearchRequest::default()
    };

    let first = flaxative::runtime::perform_search(&client, EffectId(1), &request())
        .await
        .expect("the first search is answered");
    let ApiResult::SearchResults {
        id: EffectId(1),
        response: first,
    } = first
    else {
        panic!("{first:?}")
    };
    assert!(
        matches!(*first, SearchResponse::Indexing),
        "the channel is being indexed: {first:?}"
    );

    let second = flaxative::runtime::perform_search(&client, EffectId(2), &request())
        .await
        .expect("the second search is answered");
    let ApiResult::SearchResults {
        id: EffectId(2),
        response: second,
    } = second
    else {
        panic!("{second:?}")
    };
    let SearchResponse::Results(results) = *second else {
        panic!("still indexing")
    };
    assert!(results.total > 0, "{results:?}");
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn record_mode_never_contains_upload_or_signed_urls() {
    let record_dir = tempfile::tempdir().expect("record dir");
    let mut rig = start_with(
        Runtime::new,
        config("textchat_presigned", Some(record_dir.path().to_path_buf())),
    );
    open_general(&rig).await;
    let file = file_of(&rig, "secret-name-path.bin", 12 * MIB);
    let path_text = match &file.source {
        FileSource::Path(path) => path.display().to_string(),
        _ => unreachable!(),
    };
    send_files(&rig, "recorded upload", vec![file]).await;
    applied(&mut rig, "the upload is done", |event| {
        matches!(event, CoreEvent::Upload(UploadEvent::Done { .. }))
    })
    .await;
    sent_message(&rig, "recorded upload").await;
    // The devserver's upload URLs are `<instance>/uploads/<token>`.
    let upload_urls = format!("{}uploads/", rig.handle.snapshot().session.instance);
    rig.handle.shutdown().await;

    let recorded = files_under(record_dir.path());
    assert!(!recorded.is_empty(), "something was recorded");
    let rest = recorded
        .iter()
        .find(|(path, _)| path.ends_with(flaxative::record::REST_FILE))
        .expect("the REST recording");
    assert!(rest.1.contains("/messages"), "the session was recorded");
    for (path, content) in &recorded {
        if let Some(line) = content.lines().find(|line| line.contains(&upload_urls)) {
            panic!("{} holds an upload URL: {line}", path.display());
        }
        assert!(
            !content.contains(&path_text),
            "{} holds a file path",
            path.display()
        );
        // Signed attachment URLs: the devserver does not sign its URLs, so the unit test of
        // `record` (which strips `ex`, `is` and `hm`) is where that is checked.
    }
}

/// Text written to the clipboard, in order.
#[derive(Default)]
struct FakeClipboard(Mutex<Vec<String>>);

impl TextClipboard for FakeClipboard {
    fn write_text(&self, text: String) {
        self.0.lock().expect("the fake clipboard").push(text);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn clipboard_text_effect_executes() {
    let clipboard = Arc::new(FakeClipboard::default());
    let desktop = Desktop::new().with_text_clipboard(Arc::clone(&clipboard) as _);
    let rig = start_with(
        move |config, paths| Runtime::new(config, paths).with_desktop(desktop),
        config("textchat", None),
    );
    open_general(&rig).await;
    send(
        &rig,
        UserAction::CopyMessage(CopyWhat::IdPair, GENERAL, REACTED),
    )
    .await;
    let deadline = tokio::time::Instant::now() + STEP;
    loop {
        if !clipboard.0.lock().expect("the fake clipboard").is_empty() {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "nothing was copied");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        *clipboard.0.lock().expect("the fake clipboard"),
        [format!("{GENERAL}-{REACTED}")]
    );
    rig.handle.shutdown().await;
}

/// #783: a message of ada in her DM gives the DM its own entry in the guild rail as it
/// arrives (badge 1), and reading the DM takes the entry away again.
#[tokio::test(flavor = "multi_thread")]
async fn unread_dm_enters_and_leaves_the_rail() {
    use flaxative_core::selectors::rail_dms;
    /// The DM with ada of the READY.
    const ADA_DM: Snowflake = Snowflake(1_554_246_065_299_914_752);

    let rig = start("textchat");
    open_general(&rig).await;
    let app = rig.handle.snapshot();
    assert!(rail_dms(&app).is_empty(), "{:?}", rail_dms(&app));

    let script = rig.handle.chat_script().expect("the devserver runs");
    script.trigger("ada-dms").expect("ada writes");
    let app = wait_for(&rig.handle, "ada's DM in the rail", |app| {
        !rail_dms(app).is_empty()
    })
    .await;
    let rows = rail_dms(&app);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].channel_id, ADA_DM);
    assert_eq!(rows[0].mention_count, 1);
    assert!(rows[0].unread);

    // The user opens the DM and its newest message is in view: it is read, the entry goes.
    send(&rig, UserAction::SelectChannel(ADA_DM)).await;
    send(
        &rig,
        UserAction::ViewportAtBottom {
            channel_id: ADA_DM,
            at_bottom: true,
        },
    )
    .await;
    wait_for(&rig.handle, "the entry gone once read", |app| {
        rail_dms(app).is_empty()
    })
    .await;
    rig.handle.shutdown().await;
}

/// A pin far back in #general, outside the page the channel opened with (#848): "Jump" in
/// the pins popout asks the dev server for the page around it, and once that is in, the
/// message is the list's to bring to its middle, lit up, the popout closed.
#[tokio::test(flavor = "multi_thread")]
async fn jump_to_a_pin_outside_the_loaded_history() {
    use flaxative_core::chat::navigation;
    use flaxative_ui::screens::main::pins;

    // The scenario's history is the same on every start: one run scrolls up to learn a
    // message older than the first page.
    let scout = start("textchat");
    open_general(&scout).await;
    let first_page = scout.handle.snapshot().messages.by_channel[&GENERAL]
        .items
        .len();
    send(&scout, UserAction::ScrolledToOldest(GENERAL)).await;
    let app = wait_for(&scout.handle, "the page before the first one", |app| {
        app.messages.by_channel[&GENERAL].items.len() > first_page
    })
    .await;
    let pinned = *app.messages.by_channel[&GENERAL]
        .items
        .keys()
        .next()
        .expect("older messages");
    scout.handle.shutdown().await;

    // Another run, with the first page only, pins it on the server.
    let rig = start("textchat");
    open_general(&rig).await;
    let app = rig.handle.snapshot();
    let token = app.session.token().cloned().expect("a token");
    let client = ApiClient::new(app.session.instance.clone(), Uuid::nil()).with_token(token);
    flaxative::runtime::perform_chat(
        &client,
        ApiRequest::Pin {
            channel_id: GENERAL,
            message_id: pinned,
        },
    )
    .await
    .expect("the pin");

    send(&rig, UserAction::OpenPins(GENERAL)).await;
    let app = wait_for(&rig.handle, "the pins popout lists the pin", |app| {
        app.chat
            .pins
            .by_channel
            .get(&GENERAL)
            .is_some_and(|list| list.items.iter().any(|pin| pin.message.id == pinned))
    })
    .await;
    assert!(
        !app.messages.by_channel[&GENERAL]
            .items
            .contains_key(&pinned),
        "the pin is outside the loaded history"
    );

    // "Jump", as the popout tells the store.
    let jump = pins::Message::Jump {
        channel_id: GENERAL,
        message_id: pinned,
    };
    for action in pins::update(jump, &app, &mut Default::default()) {
        send(&rig, action).await;
    }
    let app = wait_for(&rig.handle, "the history around the pin", |app| {
        app.messages.by_channel[&GENERAL]
            .items
            .contains_key(&pinned)
            && navigation::reveal(app, GENERAL).is_some_and(|(id, _)| id == pinned)
    })
    .await;
    assert_eq!(app.chat.pins.open, None, "the popout closed");
    assert!(navigation::is_highlighted(&app, GENERAL, pinned));
    assert_eq!(app.ui.selected_channel, Some(GENERAL));
    assert!(
        navigation::jump_to_present(&app, GENERAL),
        "the history around the pin does not reach the present"
    );
    rig.handle.shutdown().await;
}

/// Every file below `dir`, with its content.
fn files_under(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in std::fs::read_dir(&next).expect("read the record directory") {
            let path = entry.expect("directory entry").path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let bytes = std::fs::read(&path).expect("read a recorded file");
                found.push((path, String::from_utf8_lossy(&bytes).into_owned()));
            }
        }
    }
    found
}
