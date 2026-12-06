//! Text chat acceptance (Text chat plan, Task 35): one session of the whole client, end to
//! end, on the in-process `DevServer` playing `fixtures/scenarios/textchat.toml`, driven only
//! with the `UserAction`s the views send and checked on the published snapshots (what the
//! views render), on the requests the client sent (`--record`'s `rest.jsonl`) and on the
//! devserver's own state, read back over its REST API.
//!
//! login → open `#general` (acked once, when the list reaches the bottom) → a mention through
//! autocomplete, `:smile:` and a custom emoji through autocomplete → send (the wire content)
//! → reply with the mention off → edit it with Up → two files (multipart) with progress →
//! react, and the script's `MESSAGE_REACTION_ADD_MANY` converges with it → pin (three events)
//! → search (indexing, then results) → jump to a result (highlight) → a thread, and a post in
//! it → a group DM; then the channel types (spec §18): `#ideas` after the op 14 thread sync →
//! gallery and a tag filter → search (202, then results) → a post with an image (multipart)
//! that opens in the panel with its starter → an archived post found by the search, and a
//! thread the client was never told about, with their messages → the private thread in full
//! view → publish in `#releases` → follow it into `#general` → the "Docs" link channel
//! (warning, trust the host) → post to and purge the personal notes. The same upload goes
//! through the presigned flow in `textchat_presigned.toml`.
//!
//! What this cannot cover (an Electron client next to this one, the live instance, synced
//! preferences across clients) is Charles's live checklist, `docs/acceptance/textchat.md`.

#![cfg(feature = "devserver")]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use flaxative::desktop_rt::{Desktop, LinkOpener};
use flaxative::{AppSnapshot, Config, Handle, Runtime};
use flaxative_core::chat::forums::ListState;
use flaxative_core::chat::{
    ArchivedFilter, AutocompleteAction, FileRef, FileSource, ForumAction, SearchAction, UploadEvent,
};
use flaxative_core::selectors::{RowClick, forum_view, row_click, upload_progress};
use flaxative_core::{App, Auth, CoreEvent, MessageState, UserAction};
use flaxative_platform::Paths;
use fluxer_api::ApiClient;
use fluxer_proto::models::{ForumLayout, MessagesQuery, PinsQuery};
use fluxer_proto::{ChannelType, MessageType, ReactionEmoji, Snowflake};
use serde_json::Value;
use tokio::sync::mpsc;
use uuid::Uuid;

/// The "Forked" guild of `fixtures/gateway/textchat_ready.json`.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// The announcement channel `#releases`.
const RELEASES: Snowflake = Snowflake(1_554_245_923_565_993_990);
/// The forum `#ideas` (30 posts, 23 of them active; REQUIRE_TAG).
const IDEAS: Snowflake = Snowflake(1_554_245_923_565_993_991);
/// The link channel "Docs", on a host the client does not trust.
const DOCS: Snowflake = Snowflake(1_554_245_923_565_993_993);
const DOCS_HOST: &str = "docs.example.org";
/// `#ideas`' tags "Bug" and "Feature".
const BUG: Snowflake = Snowflake(1_554_245_923_565_994_001);
const FEATURE: Snowflake = Snowflake(1_554_245_923_565_994_002);
/// The user, and the id of their personal notes.
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const NOTES: Snowflake = ME;
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const GRACE: Snowflake = Snowflake(1_554_240_000_000_000_004);
const LINUS: Snowflake = Snowflake(1_554_240_000_000_000_007);
const BLOBWAVE: Snowflake = Snowflake(1_554_247_000_000_000_001);
/// ada's "Text chat ships this week!", which the script's `reaction-burst` reacts 🚀 to.
const REACTED: Snowflake = Snowflake(1_554_256_543_111_708_672);
/// "Release checklist", the joined thread under `#general`.
const RELEASE_CHECKLIST: Snowflake = Snowflake(1_554_256_794_769_948_672);
/// "Moderators only", the private thread under `#general`.
const PRIVATE_THREAD: Snowflake = Snowflake(1_554_185_575_488_028_672);
/// The user's unpublished message in `#releases`.
const UNPUBLISHED: Snowflake = Snowflake(1_554_110_078_016_028_674);
/// `MessageFlags::CROSSPOSTED`.
const CROSSPOSTED: u64 = 1;
const STEP: Duration = Duration::from_secs(30);
const MIB: usize = 1024 * 1024;

/// The links the client opened, instead of a browser.
#[derive(Default)]
struct FakeBrowser(Mutex<Vec<String>>);

impl LinkOpener for FakeBrowser {
    fn open(&self, url: &url::Url) {
        self.0
            .lock()
            .expect("the fake browser")
            .push(url.to_string());
    }
}

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    applied: mpsc::Receiver<CoreEvent>,
    handle: Handle,
    browser: Arc<FakeBrowser>,
    record_dir: PathBuf,
    dir: tempfile::TempDir,
}

impl Rig {
    fn start(scenario: &str) -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        let record_dir = dir.path().join("record");
        let browser = Arc::new(FakeBrowser::default());
        let desktop = Desktop::new().with_link_opener(Arc::clone(&browser) as _);
        let config = Config {
            devserver: Some(scenario.to_owned()),
            record: Some(record_dir.clone()),
            ..Config::default()
        };
        let (events, applied, handle) =
            Runtime::new(config, Paths::under(&dir.path().join("home")))
                .with_desktop(desktop)
                .start();
        Self {
            events,
            applied,
            handle,
            browser,
            record_dir,
            dir,
        }
    }

    async fn act(&self, action: UserAction) {
        self.events
            .send(CoreEvent::User(action))
            .await
            .expect("the runtime is running");
    }

    async fn wait_for(&self, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
        let mut snapshots = self.handle.snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        AppSnapshot::clone(&snapshot)
    }

    /// Waits for an applied event that `matches`; the ones before it are passed over.
    async fn applied(&mut self, what: &str, matches: impl Fn(&CoreEvent) -> bool) -> CoreEvent {
        tokio::time::timeout(STEP, async {
            loop {
                let event = self.applied.recv().await.expect("the runtime is running");
                if matches(&event) {
                    return event;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
    }

    /// Forgets the events applied so far.
    fn drain_applied(&mut self) {
        while self.applied.try_recv().is_ok() {}
    }

    /// Types `text` into the composer of `channel`, the cursor at its end.
    async fn type_text(&self, channel: Snowflake, text: &str) {
        self.act(UserAction::ComposerEdited {
            channel_id: channel,
            text: text.to_owned(),
            cursor: text.len(),
        })
        .await;
    }

    /// The composer text of `channel` as the store holds it.
    fn draft(&self, channel: Snowflake) -> String {
        self.handle
            .snapshot()
            .chat
            .composer
            .by_channel
            .get(&channel)
            .map(|draft| draft.text.clone())
            .unwrap_or_default()
    }

    /// Selects `channel` and waits for its first page of messages.
    async fn open_channel(&self, channel: Snowflake, what: &str) -> AppSnapshot {
        self.act(UserAction::SelectChannel(channel)).await;
        self.wait_for(what, |app| {
            app.ui.selected_channel == Some(channel)
                && app
                    .messages
                    .by_channel
                    .get(&channel)
                    .is_some_and(|loaded| !loaded.items.is_empty())
        })
        .await
    }

    /// The REST exchanges recorded so far: `{method, path, query, status, request, response}`.
    fn rest(&self) -> Vec<Value> {
        jsonl(&self.record_dir.join(flaxative::record::REST_FILE))
    }

    /// The recorded requests of `method` whose path ends with `suffix`.
    fn requests(&self, method: &str, suffix: &str) -> Vec<Value> {
        self.rest()
            .into_iter()
            .filter(|exchange| {
                exchange["method"] == method
                    && exchange["path"]
                        .as_str()
                        .is_some_and(|path| path.ends_with(suffix))
            })
            .collect()
    }

    /// Waits until `count` requests of `method` to `…suffix` were recorded; returns the last.
    async fn request(&self, what: &str, method: &str, suffix: &str, count: usize) -> Value {
        let deadline = tokio::time::Instant::now() + STEP;
        loop {
            let found = self.requests(method, suffix);
            if found.len() >= count {
                return found[count - 1].clone();
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for the request: {what}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// The gateway dispatches received so far, by name, in order.
    fn dispatches(&self) -> Vec<(String, Value)> {
        jsonl(&self.record_dir.join(flaxative::record::GATEWAY_FILE))
            .into_iter()
            .filter(|line| line["dir"] == "recv" && line["frame"]["op"] == 0)
            .filter_map(|line| {
                Some((
                    line["frame"]["t"].as_str()?.to_owned(),
                    line["frame"]["d"].clone(),
                ))
            })
            .collect()
    }

    /// Waits until every one of `names` was received among the dispatches after the first
    /// `since`.
    async fn dispatched(&self, what: &str, since: usize, names: &[&str]) {
        let deadline = tokio::time::Instant::now() + STEP;
        loop {
            let seen: Vec<String> = self
                .dispatches()
                .into_iter()
                .skip(since)
                .map(|(name, _)| name)
                .filter(|name| names.contains(&name.as_str()))
                .collect();
            if names
                .iter()
                .all(|name| seen.iter().any(|seen| seen == name))
            {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for: {what} ({names:?} in {seen:?})"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// A client signed in as the runtime is: what the devserver holds, read over REST.
    fn server(&self) -> ApiClient {
        let app = self.handle.snapshot();
        let token = app.session.token().cloned().expect("a token");
        ApiClient::new(app.session.instance.clone(), Uuid::nil()).with_token(token)
    }

    /// A file of `size` bytes in the rig's directory, each byte its offset modulo 251.
    fn file(&self, id: u64, name: &str, size: usize, content_type: &str) -> FileRef {
        let path = self.dir.path().join(name);
        std::fs::write(&path, pattern(size)).expect("write the file");
        FileRef {
            id,
            source: FileSource::Path(path),
            name: name.to_owned(),
            size: size as u64,
            content_type: content_type.to_owned(),
        }
    }

    /// A 48×32 PNG on disk, by reference.
    fn picture(&self, id: u64, name: &str) -> (FileRef, Vec<u8>) {
        let image = image::RgbaImage::from_pixel(48, 32, image::Rgba([200, 60, 90, 255]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        image
            .write_to(&mut bytes, image::ImageFormat::Png)
            .expect("encode a PNG");
        let bytes = bytes.into_inner();
        let path = self.dir.path().join(name);
        std::fs::write(&path, &bytes).expect("write the picture");
        let file = FileRef {
            id,
            source: FileSource::Path(path),
            name: name.to_owned(),
            size: bytes.len() as u64,
            content_type: "image/png".to_owned(),
        };
        (file, bytes)
    }

    /// Attaches a 3 MiB file and a small one to `#general` with `text`, sends, and checks the
    /// progress (both files counted, the tray's bar moving) and the message the server made.
    async fn send_two_files(&mut self, text: &str) {
        let big = self.file(1, "big.bin", 3 * MIB + 17, "application/octet-stream");
        let small = self.file(2, "notes.txt", 1000, "text/plain");
        self.drain_applied();
        self.act(UserAction::AddFiles {
            channel_id: GENERAL,
            files: vec![big, small],
        })
        .await;
        self.type_text(GENERAL, text).await;
        self.act(UserAction::SendDraft(GENERAL)).await;

        let progress = self
            .applied("upload progress", |event| {
                matches!(event, CoreEvent::Upload(UploadEvent::Progress { sent, .. }) if *sent > 0)
            })
            .await;
        let CoreEvent::Upload(UploadEvent::Progress { nonce, total, .. }) = progress else {
            unreachable!()
        };
        assert_eq!(
            total,
            (3 * MIB + 17 + 1000) as u64,
            "progress counts both files"
        );
        let done = self
            .applied("the upload is done", |event| {
                matches!(
                    event,
                    CoreEvent::Upload(UploadEvent::Done { .. } | UploadEvent::Failed { .. })
                )
            })
            .await;
        assert!(
            matches!(&done, CoreEvent::Upload(UploadEvent::Done { nonce: done, .. }) if *done == nonce),
            "{done:?}"
        );
        // Applied events are copied out before the store reduces them: the snapshot follows.
        self.wait_for("the tray's bar gone once the upload is done", |app| {
            upload_progress(app, &nonce).is_none()
        })
        .await;

        let app = self
            .wait_for("the message with two files, confirmed", |app| {
                own_message(app, GENERAL, text).is_some_and(|record| record.1 == MessageState::Sent)
            })
            .await;
        let message = own_message(&app, GENERAL, text).expect("the message").0;
        let names: Vec<&str> = message
            .attachments
            .iter()
            .map(|attachment| attachment.filename.as_str())
            .collect();
        assert_eq!(names, ["big.bin", "notes.txt"]);
        assert_eq!(message.attachments[0].size, (3 * MIB + 17) as u64);
        let big = download(&message.attachments[0].url).await;
        assert!(
            big.as_ref() == pattern(3 * MIB + 17).as_slice(),
            "the server holds the file as sent"
        );
        let small = download(&message.attachments[1].url).await;
        assert_eq!(small.as_ref(), pattern(1000).as_slice());
    }
}

fn jsonl(path: &Path) -> Vec<Value> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .collect()
}

fn pattern(size: usize) -> Vec<u8> {
    (0..size).map(|i| (i % 251) as u8).collect()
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

fn logged_in(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. }) && app.guilds.by_id.contains_key(&GUILD)
}

/// The user's message of `channel` with `content`, and its state.
fn own_message(
    app: &App,
    channel: Snowflake,
    content: &str,
) -> Option<(fluxer_proto::Message, MessageState)> {
    app.messages
        .by_channel
        .get(&channel)?
        .items
        .values()
        .find(|record| record.message.author.id == ME && record.message.content == content)
        .map(|record| (record.message.clone(), record.state))
}

/// The 🚀 reaction on `REACTED`: (count, me).
fn rockets(app: &App) -> (u32, bool) {
    app.messages.by_channel[&GENERAL].items[&REACTED]
        .message
        .reactions
        .iter()
        .find(|reaction| reaction.emoji.name == "🚀")
        .map_or((0, false), |reaction| (reaction.count, reaction.me))
}

#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::too_many_lines)] // One session, in order, as the acceptance list reads.
async fn textchat_session_end_to_end() {
    let mut rig = Rig::start("textchat");

    // ---- Login, #general, read state ------------------------------------------------------
    let ready = rig.wait_for("login and READY", logged_in).await;
    assert!(
        !ready.session.presigned_uploads,
        "the fork instance sends multipart"
    );
    rig.act(UserAction::SelectGuild(Some(GUILD))).await;
    rig.open_channel(GENERAL, "the first page of #general")
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        rig.requests("POST", "/ack").is_empty(),
        "nothing is acked before the list reports its bottom"
    );
    rig.act(UserAction::ViewportAtBottom {
        channel_id: GENERAL,
        at_bottom: true,
    })
    .await;
    let ack = rig.request("the ack of #general", "POST", "/ack", 1).await;
    let general_path = format!("/channels/{GENERAL}/messages/");
    assert!(
        ack["path"]
            .as_str()
            .is_some_and(|path| path.contains(&general_path)),
        "{ack}"
    );
    // The same report again, and other events, do not ack again.
    rig.act(UserAction::ViewportAtBottom {
        channel_id: GENERAL,
        at_bottom: true,
    })
    .await;
    rig.act(UserAction::WindowFocus(true)).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(rig.requests("POST", "/ack").len(), 1, "acked once");

    // ---- Composer: a mention and emoji through autocomplete, then send --------------------
    rig.type_text(GENERAL, "hi @ad").await;
    rig.wait_for("the mention popup", |app| {
        app.chat
            .composer
            .autocomplete
            .as_ref()
            .is_some_and(|popup| popup.channel_id == Some(GENERAL))
    })
    .await;
    rig.act(UserAction::ComposerAutocomplete(
        AutocompleteAction::Select(0),
    ))
    .await;
    rig.wait_for("ada picked", |app| {
        app.chat
            .composer
            .by_channel
            .get(&GENERAL)
            .is_some_and(|draft| draft.text == "hi @ada " && draft.mentions.len() == 1)
    })
    .await;
    rig.type_text(GENERAL, "hi @ada :smile: :blobw").await;
    rig.wait_for("the emoji popup", |app| {
        app.chat
            .composer
            .autocomplete
            .as_ref()
            .is_some_and(|popup| popup.channel_id == Some(GENERAL))
    })
    .await;
    rig.act(UserAction::ComposerAutocomplete(
        AutocompleteAction::Select(0),
    ))
    .await;
    rig.wait_for("blobwave picked", |app| {
        app.chat
            .composer
            .by_channel
            .get(&GENERAL)
            .is_some_and(|draft| draft.text == "hi @ada :smile: :blobwave: ")
    })
    .await;
    rig.act(UserAction::SendDraft(GENERAL)).await;
    let wire = format!("hi <@{ADA}> 😄 <:blobwave:{BLOBWAVE}>");
    let sent = rig
        .request(
            "the send",
            "POST",
            &format!("/channels/{GENERAL}/messages"),
            1,
        )
        .await;
    assert_eq!(sent["request"]["content"], wire.as_str(), "{sent}");
    assert!(sent["request"]["nonce"].is_string());
    let app = rig
        .wait_for("the sent message, confirmed", |app| {
            own_message(app, GENERAL, &wire).is_some_and(|record| record.1 == MessageState::Sent)
        })
        .await;
    let first = own_message(&app, GENERAL, &wire).expect("the message").0;
    assert!(rig.draft(GENERAL).is_empty(), "the composer is empty again");
    assert!(
        first.mentions.iter().any(|user| user.id == ADA),
        "the server saw the mention"
    );

    // ---- Reply with the mention off -------------------------------------------------------
    rig.act(UserAction::StartReply {
        channel_id: GENERAL,
        message_id: REACTED,
        mention: true,
    })
    .await;
    rig.act(UserAction::ToggleReplyMention(GENERAL)).await;
    rig.type_text(GENERAL, "Tested it, works for me").await;
    rig.act(UserAction::SendDraft(GENERAL)).await;
    let reply = rig
        .request(
            "the reply",
            "POST",
            &format!("/channels/{GENERAL}/messages"),
            2,
        )
        .await;
    assert_eq!(reply["request"]["content"], "Tested it, works for me");
    assert_eq!(
        reply["request"]["message_reference"]["message_id"],
        REACTED.to_string()
    );
    assert_eq!(
        reply["request"]["allowed_mentions"]["replied_user"], false,
        "the mention toggle was off: {reply}"
    );
    let app = rig
        .wait_for("the reply, confirmed", |app| {
            own_message(app, GENERAL, "Tested it, works for me")
                .is_some_and(|record| record.1 == MessageState::Sent)
        })
        .await;
    let reply = own_message(&app, GENERAL, "Tested it, works for me")
        .expect("the reply")
        .0;
    assert_eq!(reply.r#type, MessageType::Reply);

    // ---- Edit the last message with Up ----------------------------------------------------
    rig.act(UserAction::EditLastMessage(GENERAL)).await;
    rig.wait_for("the inline edit of the reply", |app| {
        app.chat
            .composer
            .by_channel
            .get(&GENERAL)
            .and_then(|draft| draft.edit.as_ref())
            .is_some_and(|edit| edit.message_id == reply.id)
    })
    .await;
    rig.type_text(GENERAL, "Tested it, works for me on Linux")
        .await;
    rig.act(UserAction::SaveEdit(GENERAL)).await;
    let edit = rig
        .request(
            "the edit",
            "PATCH",
            &format!("/channels/{GENERAL}/messages/{}", reply.id),
            1,
        )
        .await;
    assert_eq!(
        edit["request"]["content"],
        "Tested it, works for me on Linux"
    );
    rig.wait_for("the edit, applied", |app| {
        app.messages.by_channel[&GENERAL]
            .items
            .get(&reply.id)
            .is_some_and(|record| {
                record.message.content == "Tested it, works for me on Linux"
                    && record.message.edited_timestamp.is_some()
            })
    })
    .await;

    // ---- Two files, multipart, with progress ----------------------------------------------
    rig.send_two_files("two files").await;

    // ---- React; the script's burst converges with it --------------------------------------
    assert!(
        !rockets(&rig.handle.snapshot()).1,
        "the user has not reacted 🚀"
    );
    rig.act(UserAction::ToggleReaction {
        channel_id: GENERAL,
        message_id: REACTED,
        emoji: ReactionEmoji {
            id: None,
            name: "🚀".to_owned(),
            animated: false,
        },
    })
    .await;
    // `reaction-burst` (ada, grace and linus, one `MESSAGE_REACTION_ADD_MANY`) plays 5 s
    // after the session starts: before or after the user's own, the count ends the same.
    rig.wait_for("the user's 🚀 and the burst", |app| {
        rockets(app) == (4, true)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        rockets(&rig.handle.snapshot()),
        (4, true),
        "neither the echo nor the burst is counted twice"
    );
    let burst = rig
        .dispatches()
        .into_iter()
        .find(|(name, _)| name == "MESSAGE_REACTION_ADD_MANY")
        .expect("the burst came as one MESSAGE_REACTION_ADD_MANY");
    let reactors: Vec<&str> = burst.1["reactions"]
        .as_array()
        .expect("reactions[]")
        .iter()
        .filter_map(|reaction| reaction["user_id"].as_str())
        .collect();
    assert_eq!(
        reactors,
        [ADA.to_string(), GRACE.to_string(), LINUS.to_string()]
    );
    let messages = rig
        .server()
        .messages(
            GENERAL,
            &MessagesQuery {
                limit: 1,
                before: None,
                after: None,
                around: Some(REACTED),
            },
        )
        .await
        .expect("read #general back");
    let on_server = messages
        .iter()
        .find(|message| message.id == REACTED)
        .and_then(|message| {
            message
                .reactions
                .iter()
                .find(|reaction| reaction.emoji.name == "🚀")
        })
        .map(|reaction| reaction.count);
    assert_eq!(on_server, Some(4), "the server counts the same");

    // ---- Pin: three events ----------------------------------------------------------------
    let before_pin = rig.dispatches().len();
    rig.act(UserAction::PinMessage {
        channel_id: GENERAL,
        message_id: first.id,
        pin: true,
        confirmed: true,
    })
    .await;
    rig.wait_for("the message pinned, with the system message", |app| {
        let items = &app.messages.by_channel[&GENERAL].items;
        items
            .get(&first.id)
            .is_some_and(|record| record.message.pinned)
            && items.values().any(|record| {
                record.message.r#type == MessageType::ChannelPinnedMessage
                    && record
                        .message
                        .message_reference
                        .as_ref()
                        .is_some_and(|reference| reference.message_id == Some(first.id))
            })
    })
    .await;
    // The pin's answer marks the message pinned before the server's events arrive, and
    // MESSAGE_UPDATE comes last of the three (#586): waited for, not read at once.
    rig.dispatched(
        "the pin's three events",
        before_pin,
        &["CHANNEL_PINS_UPDATE", "MESSAGE_UPDATE", "MESSAGE_CREATE"],
    )
    .await;
    let pins = rig
        .server()
        .pins(
            GENERAL,
            &PinsQuery {
                limit: 50,
                before: None,
            },
        )
        .await
        .expect("the pins");
    assert!(
        pins.items.iter().any(|pin| pin.message.id == first.id),
        "the server lists the pin"
    );

    // ---- Search: indexing, then results; jump to one --------------------------------------
    rig.act(UserAction::Search(SearchAction::Edit("release".to_owned())))
        .await;
    rig.act(UserAction::Search(SearchAction::Submit)).await;
    rig.wait_for("the server is indexing", |app| app.chat.search.indexing)
        .await;
    let app = rig
        .wait_for("the search results", |app| {
            !app.chat.search.indexing
                && app
                    .chat
                    .search
                    .results
                    .as_ref()
                    .is_some_and(|results| !results.messages.is_empty())
        })
        .await;
    let results = app.chat.search.results.clone().expect("results");
    assert!(results.total > 0);
    assert!(
        results
            .messages
            .iter()
            .all(|message| message.content.to_lowercase().contains("release")),
        "{results:?}"
    );
    // The oldest hit: further back than the first page, so the jump loads the page around it.
    let target = results
        .messages
        .iter()
        .filter(|message| message.channel_id == GENERAL)
        .map(|message| message.id)
        .min()
        .expect("a hit in #general");
    rig.act(UserAction::JumpToMessage {
        channel_id: GENERAL,
        message_id: target,
    })
    .await;
    rig.wait_for("the hit, loaded and highlighted", |app| {
        app.messages.by_channel[&GENERAL]
            .items
            .contains_key(&target)
            && app.chat.nav.jump.as_ref().is_some_and(|jump| {
                jump.channel_id == GENERAL && jump.message_id == target && jump.highlight.is_some()
            })
    })
    .await;
    rig.act(UserAction::Search(SearchAction::Close)).await;
    rig.act(UserAction::JumpToPresent(GENERAL)).await;

    // ---- A thread, and a post in it -------------------------------------------------------
    rig.act(UserAction::OpenThread(RELEASE_CHECKLIST)).await;
    rig.wait_for("the thread in the panel, with its messages", |app| {
        app.chat.threads.open_panel == Some(RELEASE_CHECKLIST)
            && app
                .messages
                .by_channel
                .get(&RELEASE_CHECKLIST)
                .is_some_and(|loaded| !loaded.items.is_empty())
    })
    .await;
    rig.type_text(RELEASE_CHECKLIST, "4. Announce it").await;
    rig.act(UserAction::SendDraft(RELEASE_CHECKLIST)).await;
    let posted = rig
        .request(
            "the post in the thread",
            "POST",
            &format!("/channels/{RELEASE_CHECKLIST}/messages"),
            1,
        )
        .await;
    assert_eq!(posted["request"]["content"], "4. Announce it");
    rig.wait_for("the post in the thread, confirmed", |app| {
        own_message(app, RELEASE_CHECKLIST, "4. Announce it")
            .is_some_and(|record| record.1 == MessageState::Sent)
    })
    .await;
    rig.act(UserAction::CloseThread).await;

    // ---- A group DM -----------------------------------------------------------------------
    let dms_before: Vec<Snowflake> = rig
        .handle
        .snapshot()
        .channels
        .by_id
        .values()
        .filter(|channel| channel.r#type == ChannelType::GroupDm)
        .map(|channel| channel.id)
        .collect();
    rig.act(UserAction::CreateDm {
        recipients: vec![ADA, LINUS],
    })
    .await;
    let app = rig
        .wait_for("the new group DM, selected", |app| {
            app.ui.selected_channel.is_some_and(|selected| {
                !dms_before.contains(&selected)
                    && app
                        .channels
                        .by_id
                        .get(&selected)
                        .is_some_and(|channel| channel.r#type == ChannelType::GroupDm)
            })
        })
        .await;
    let group = &app.channels.by_id[&app.ui.selected_channel.expect("selected")];
    let mut recipients: Vec<Snowflake> = group
        .recipients
        .iter()
        .map(|recipient| recipient.id)
        .collect();
    recipients.sort();
    assert_eq!(recipients, [ADA, LINUS], "{group:?}");
    let created = rig
        .request("the group DM", "POST", "/users/@me/channels", 1)
        .await;
    assert_eq!(
        created["request"]["recipients"],
        serde_json::json!([ADA.to_string(), LINUS.to_string()])
    );

    // ---- #ideas: the posts arrive with the op 14 thread sync ------------------------------
    let known_before_ideas: Vec<Snowflake> = rig
        .handle
        .snapshot()
        .chat
        .threads
        .by_id
        .keys()
        .copied()
        .collect();
    rig.act(UserAction::SelectGuild(Some(GUILD))).await;
    rig.act(UserAction::SelectChannel(IDEAS)).await;
    // "All" (#780): the original's list, which loads the archived posts. The default
    // "Active" would ask for none.
    rig.act(UserAction::Forum(ForumAction::SetArchivedFilter(
        ArchivedFilter::All,
    )))
    .await;
    // The post list is a thread search: the first one of a channel answers 202 (the index is
    // being built) and is asked again after `retry_after`.
    rig.wait_for("the forum search index is being built", |app| {
        forum_view(app, IDEAS).state == ListState::Indexing
    })
    .await;
    rig.wait_for("the active posts of #ideas", |app| {
        app.chat
            .threads
            .by_parent
            .get(&IDEAS)
            .is_some_and(|posts| posts.len() >= 23)
            && forum_view(app, IDEAS).state == ListState::Ready
    })
    .await;
    assert!(
        rig.dispatches()
            .iter()
            .any(|(name, _)| name == "THREAD_LIST_SYNC"),
        "the posts came with THREAD_LIST_SYNC"
    );

    // ---- Gallery, and a tag filter --------------------------------------------------------
    rig.act(UserAction::Forum(ForumAction::SetLayout(ForumLayout::Grid)))
        .await;
    rig.act(UserAction::Forum(ForumAction::ToggleTag(FEATURE)))
        .await;
    let app = rig
        .wait_for("the gallery, filtered by Feature", |app| {
            let view = forum_view(app, IDEAS);
            view.layout == ForumLayout::Grid
                && view
                    .tags
                    .iter()
                    .any(|pill| pill.tag.id == FEATURE && pill.selected)
        })
        .await;
    let shown: Vec<Snowflake> = forum_view(&app, IDEAS)
        .sections
        .iter()
        .flat_map(|section| section.posts.iter().copied())
        .collect();
    assert!(!shown.is_empty());
    for post in &shown {
        let tags = &app.chat.threads.by_id[post].applied_tags;
        assert!(tags.contains(&FEATURE), "{post} is not tagged Feature");
    }

    // ---- Search the forum by name --------------------------------------------------------
    rig.act(UserAction::Forum(ForumAction::Search("old".to_owned())))
        .await;
    // The search's own answer: the snapshot from before the action is the filtered gallery,
    // ready and not empty too (#1475).
    let app = rig
        .wait_for("the forum search results", |app| {
            let view = forum_view(app, IDEAS);
            view.search.query == "old"
                && view.state == ListState::Ready
                && view.sections.iter().any(|s| !s.posts.is_empty())
        })
        .await;
    let found: Vec<Snowflake> = forum_view(&app, IDEAS)
        .sections
        .iter()
        .flat_map(|section| section.posts.iter().copied())
        .collect();
    for post in &found {
        let thread = &app.chat.threads.by_id[post];
        let name = thread.name.as_deref().unwrap_or_default().to_lowercase();
        assert!(name.contains("old"), "{name}");
        assert!(thread.applied_tags.contains(&FEATURE), "{name}");
    }
    let searches = rig.requests("GET", &format!("/channels/{IDEAS}/threads/search"));
    assert_eq!(
        searches.first().map(|search| search["status"].clone()),
        Some(Value::from(202)),
        "the first thread search of #ideas answered 202"
    );
    assert!(
        searches
            .iter()
            .skip(1)
            .all(|search| search["status"] == 200),
        "then results: {searches:?}"
    );
    assert!(
        searches
            .iter()
            .any(|search| search["query"].to_string().contains("old")),
        "the name searched for went out: {searches:?}"
    );
    // A thread the client was never told about: an archived post, in neither READY nor the
    // op 14 sync; only the forum's thread searches name it, and it opens with its messages.
    let archived = *found.first().expect("an archived post");
    assert!(
        !ready.chat.threads.by_id.contains_key(&archived)
            && !known_before_ideas.contains(&archived),
        "neither READY nor the sync listed it"
    );
    assert!(
        !rig.dispatches()
            .iter()
            .any(|(name, d)| name == "THREAD_LIST_SYNC"
                && d.to_string().contains(&archived.to_string())),
        "the sync did not carry it"
    );
    rig.act(UserAction::OpenThread(archived)).await;
    rig.wait_for("the archived post in the panel, with its messages", |app| {
        app.chat.threads.open_panel == Some(archived)
            && app
                .messages
                .by_channel
                .get(&archived)
                .is_some_and(|loaded| !loaded.items.is_empty())
    })
    .await;
    rig.act(UserAction::CloseThread).await;
    rig.act(UserAction::Forum(ForumAction::ClearSearch)).await;
    rig.act(UserAction::Forum(ForumAction::ClearTags)).await;

    // ---- A post with an image (multipart), opened in the panel with its starter -----------
    rig.act(UserAction::Forum(ForumAction::OpenComposer {
        title: Some("Paint the sidebar".to_owned()),
    }))
    .await;
    rig.act(UserAction::Forum(ForumAction::ComposerTags(vec![BUG])))
        .await;
    let (picture, bytes) = rig.picture(3, "paint.png");
    rig.act(UserAction::AddFiles {
        channel_id: IDEAS,
        files: vec![picture],
    })
    .await;
    rig.type_text(IDEAS, "The sidebar could use some colour")
        .await;
    rig.wait_for("the forum composer, ready to post", |app| {
        forum_view(app, IDEAS)
            .composer
            .is_some_and(|composer| composer.can_submit)
    })
    .await;
    rig.act(UserAction::Forum(ForumAction::SubmitPost)).await;
    let app = rig
        .wait_for("the new post open in the panel with its starter", |app| {
            app.chat.threads.open_panel.is_some_and(|post| {
                app.chat.threads.by_id.get(&post).is_some_and(|thread| {
                    thread.parent_id == Some(IDEAS)
                        && thread.name.as_deref() == Some("Paint the sidebar")
                }) && app
                    .chat
                    .forums
                    .first_messages
                    .get(&post)
                    .is_some_and(|starter| {
                        starter
                            .as_ref()
                            .is_some_and(|starter| starter.attachments.len() == 1)
                    })
            })
        })
        .await;
    let post = app.chat.threads.open_panel.expect("the post");
    let thread = &app.chat.threads.by_id[&post];
    assert_eq!(thread.applied_tags, [BUG]);
    let starter = app.chat.forums.first_messages[&post]
        .clone()
        .expect("the starter");
    assert_eq!(starter.id, post, "the starter's id is the post's");
    assert_eq!(starter.content, "The sidebar could use some colour");
    assert_eq!(starter.attachments[0].filename, "paint.png");
    assert_eq!(&download(&starter.attachments[0].url).await[..], &bytes[..]);
    rig.act(UserAction::CloseThread).await;

    // ---- The private thread in full view --------------------------------------------------
    rig.act(UserAction::OpenThreadFull(PRIVATE_THREAD)).await;
    let app = rig
        .wait_for("the private thread in full view", |app| {
            app.ui.selected_channel == Some(PRIVATE_THREAD)
                && app
                    .messages
                    .by_channel
                    .get(&PRIVATE_THREAD)
                    .is_some_and(|loaded| !loaded.items.is_empty())
        })
        .await;
    assert_eq!(
        app.chat.threads.by_id[&PRIVATE_THREAD].r#type,
        ChannelType::PrivateThread
    );

    // ---- Publish in #releases, follow it into #general ------------------------------------
    rig.open_channel(RELEASES, "the messages of #releases")
        .await;
    rig.act(UserAction::Crosspost {
        channel_id: RELEASES,
        message_id: UNPUBLISHED,
        confirmed: true,
    })
    .await;
    rig.request(
        "the crosspost",
        "POST",
        &format!("/channels/{RELEASES}/messages/{UNPUBLISHED}/crosspost"),
        1,
    )
    .await;
    rig.wait_for("the message, published", |app| {
        app.messages.by_channel[&RELEASES]
            .items
            .get(&UNPUBLISHED)
            .is_some_and(|record| record.message.flags & CROSSPOSTED != 0)
    })
    .await;
    rig.act(UserAction::FollowChannel {
        channel_id: RELEASES,
        target_channel_id: GENERAL,
    })
    .await;
    let follow = rig
        .request(
            "the follow",
            "POST",
            &format!("/channels/{RELEASES}/followers"),
            1,
        )
        .await;
    assert_eq!(follow["request"]["webhook_channel_id"], GENERAL.to_string());
    rig.open_channel(GENERAL, "#general again").await;
    rig.wait_for("the follow system message in #general", |app| {
        app.messages.by_channel[&GENERAL]
            .items
            .values()
            .any(|record| record.message.r#type == MessageType::ChannelFollowAdd)
    })
    .await;

    // ---- The "Docs" link channel: warning, trust the host ---------------------------------
    let app = rig.handle.snapshot();
    let docs = app.channels.by_id[&DOCS].clone();
    let RowClick::OpenLink(url) = row_click(&app, &docs) else {
        panic!("a link channel's row opens its link")
    };
    rig.act(UserAction::OpenExternal { url: url.clone() }).await;
    rig.wait_for("the external-link warning", |app| {
        app.chat
            .link_warning
            .as_ref()
            .is_some_and(|warning| warning.host == DOCS_HOST)
    })
    .await;
    assert!(
        rig.browser.0.lock().expect("the fake browser").is_empty(),
        "nothing opens before the user agrees"
    );
    rig.act(UserAction::ConfirmExternal { trust_host: true })
        .await;
    rig.wait_for("the host, trusted", |app| {
        app.chat.link_warning.is_none()
            && app
                .chat
                .links
                .trusted_domains
                .iter()
                .any(|host| host == DOCS_HOST)
    })
    .await;
    // Trusted now: the next click opens at once.
    rig.act(UserAction::OpenExternal { url: url.clone() }).await;
    let deadline = tokio::time::Instant::now() + STEP;
    while rig.browser.0.lock().expect("the fake browser").len() < 2 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the link did not open"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(rig.handle.snapshot().chat.link_warning.is_none());
    assert_eq!(
        *rig.browser.0.lock().expect("the fake browser"),
        [url.clone(), url]
    );

    // ---- Personal notes: post, then purge -------------------------------------------------
    rig.act(UserAction::SelectGuild(None)).await;
    rig.open_channel(NOTES, "the personal notes").await;
    rig.type_text(NOTES, "Buy milk").await;
    rig.act(UserAction::SendDraft(NOTES)).await;
    rig.wait_for("the note, confirmed", |app| {
        own_message(app, NOTES, "Buy milk").is_some_and(|record| record.1 == MessageState::Sent)
    })
    .await;
    rig.act(UserAction::PurgeNotes { confirmed: true }).await;
    rig.request(
        "the purge",
        "POST",
        &format!("/channels/{NOTES}/messages/purge"),
        1,
    )
    .await;
    rig.wait_for("the notes, emptied", |app| {
        app.messages
            .by_channel
            .get(&NOTES)
            .is_some_and(|loaded| loaded.items.is_empty())
    })
    .await;
    let left = rig
        .server()
        .messages(
            NOTES,
            &MessagesQuery {
                limit: 50,
                before: None,
                after: None,
                around: None,
            },
        )
        .await
        .expect("read the notes back");
    assert!(left.is_empty(), "the server purged them: {left:?}");

    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn presigned_upload_end_to_end() {
    let mut rig = Rig::start("textchat_presigned");
    let ready = rig.wait_for("login and READY", logged_in).await;
    assert!(
        ready.session.presigned_uploads,
        "the scenario says presigned"
    );
    rig.act(UserAction::SelectGuild(Some(GUILD))).await;
    rig.open_channel(GENERAL, "the first page of #general")
        .await;
    rig.send_two_files("two files, presigned").await;
    // The presigned flow: the files went to upload URLs (those exchanges are kept out of the
    // recording, so none shows there), and the message names them by `upload_filename`.
    assert!(
        rig.rest().iter().all(|exchange| !exchange["path"]
            .as_str()
            .is_some_and(|path| path.contains("/attachments"))),
        "the upload-URL exchanges stay out of the recording"
    );
    let sends = rig.requests("POST", &format!("/channels/{GENERAL}/messages"));
    let send = sends.last().expect("the send");
    let attachments = send["request"]["attachments"]
        .as_array()
        .expect("the message's attachments, as JSON");
    assert_eq!(attachments.len(), 2, "{send}");
    assert!(
        attachments
            .iter()
            .all(|attachment| attachment["upload_filename"].is_string()),
        "{send}"
    );
    rig.handle.shutdown().await;
}
