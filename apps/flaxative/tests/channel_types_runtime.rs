//! The channel-type runtime (Text chat plan, Task 42; spec §18): every Phase 5 `ApiRequest`
//! carried out through `fluxer-api`, forum posts with files through the multipart and the
//! presigned paths, and the op 14 thread subscription going out through `Effect::SendGateway`,
//! against an in-process `DevServer` playing `fixtures/scenarios/textchat.toml` (and
//! `textchat_presigned.toml`). Requests the store does not emit yet (its forum, announcement and
//! thread-administration reducers are Tasks 39 and 40) are made with
//! `flaxative::runtime::perform_chat` and `flaxative::upload_rt::perform_upload`, the functions the
//! runtime itself runs them with. Nothing here leaves the loopback interface.

#![cfg(feature = "devserver")]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use flaxative::upload_rt::{FileReader, perform_upload};
use flaxative::{AppSnapshot, Config, Handle, Runtime};
use flaxative_core::chat::{
    ArchivedKind, FileRef, FileSource, ForumPostUploadSpec, UploadCommand, UploadEvent, UploadPath,
};
use flaxative_core::{ApiRequest, ApiResult, App, Auth, CoreEvent, UserAction};
use flaxative_platform::Paths;
use fluxer_api::{ApiClient, ApiError};
use fluxer_proto::models::{
    AttachmentPayload, AttachmentPayloadId, EditThreadRequest, FollowChannelRequest,
    ForumPostCreated, ForumPostMessage, StartForumPost, ThreadMemberSettingsPatch,
    ThreadSearchQuery, ThreadSearchResponse,
};
use fluxer_proto::{MessageType, Snowflake};
use tokio::sync::mpsc;
use uuid::Uuid;

/// The "Forked" guild of `fixtures/gateway/textchat_ready.json`.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// The announcement channel `#releases`.
const RELEASES: Snowflake = Snowflake(1_554_245_923_565_993_990);
/// The forum `#ideas` (30 posts, 23 of them active).
const IDEAS: Snowflake = Snowflake(1_554_245_923_565_993_991);
/// The media channel `#gallery`.
const GALLERY: Snowflake = Snowflake(1_554_245_923_565_993_992);
/// The user, and the id of their personal notes.
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const NOTES: Snowflake = ME;
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// "Release checklist", joined, under `#general`.
const RELEASE_CHECKLIST: Snowflake = Snowflake(1_554_256_794_769_948_672);
/// "1.4 feedback", the announcement thread under `#releases`: not joined, so not in READY.
const ANNOUNCEMENT_THREAD: Snowflake = Snowflake(1_553_551_396_723_228_675);
/// The user's unpublished message in `#releases`.
const UNPUBLISHED: Snowflake = Snowflake(1_554_110_078_016_028_674);
/// The user's published (crossposted) message in `#releases`.
const PUBLISHED: Snowflake = Snowflake(1_553_506_098_240_028_674);
/// `MessageFlags::CROSSPOSTED`.
const CROSSPOSTED: u64 = 1;
const STEP: Duration = Duration::from_secs(30);

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    _applied: mpsc::Receiver<CoreEvent>,
    handle: Handle,
    dir: tempfile::TempDir,
}

fn start(scenario: &str) -> Rig {
    let dir = tempfile::tempdir().expect("temp dir");
    let config = Config {
        devserver: Some(scenario.to_owned()),
        ..Config::default()
    };
    let (events, applied, handle) =
        Runtime::new(config, Paths::under(&dir.path().join("home"))).start();
    Rig {
        events,
        _applied: applied,
        handle,
        dir,
    }
}

async fn wait_for(handle: &Handle, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
    let mut snapshots = handle.snapshots();
    let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
        .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
    AppSnapshot::clone(&snapshot)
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

/// Waits for READY and returns a client signed in as the runtime is.
async fn login(rig: &Rig) -> (AppSnapshot, ApiClient) {
    let app = wait_for(&rig.handle, "login and READY", logged_in).await;
    let token = app.session.token().cloned().expect("a token");
    let client = ApiClient::new(app.session.instance.clone(), Uuid::nil()).with_token(token);
    (app, client)
}

/// Selects `channel` and waits for its first page of messages.
async fn open_channel(rig: &Rig, channel: Snowflake, what: &str) -> AppSnapshot {
    send(rig, UserAction::SelectChannel(channel)).await;
    wait_for(&rig.handle, what, |app| {
        app.messages
            .by_channel
            .get(&channel)
            .is_some_and(|loaded| !loaded.items.is_empty())
    })
    .await
}

async fn perform(client: &ApiClient, request: ApiRequest) -> Result<ApiResult, ApiError> {
    flaxative::runtime::perform_chat(client, request).await
}

/// A 48×32 PNG.
fn png() -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(48, 32, image::Rgba([200, 60, 90, 255]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut bytes, image::ImageFormat::Png)
        .expect("encode a PNG");
    bytes.into_inner()
}

/// A PNG on disk in the rig's directory, by reference.
fn picture(rig: &Rig, name: &str) -> (FileRef, Vec<u8>) {
    let bytes = png();
    let path: PathBuf = rig.dir.path().join(name);
    std::fs::write(&path, &bytes).expect("write the picture");
    let file = FileRef {
        id: 1,
        source: FileSource::Path(path),
        name: name.to_owned(),
        size: bytes.len() as u64,
        content_type: "image/png".to_owned(),
    };
    (file, bytes)
}

/// A media post in `#gallery` with `file` as its starter's only attachment.
fn gallery_post(nonce: &str, title: &str, file: FileRef, mode: UploadPath) -> UploadCommand {
    UploadCommand::StartForumPost(ForumPostUploadSpec {
        nonce: nonce.to_owned(),
        forum_id: GALLERY,
        request: StartForumPost {
            name: title.to_owned(),
            auto_archive_duration: None,
            rate_limit_per_user: None,
            applied_tags: Vec::new(),
            message: ForumPostMessage {
                content: String::new(),
                flags: None,
                attachments: vec![AttachmentPayload {
                    id: AttachmentPayloadId::Index(0),
                    filename: file.name.clone(),
                    upload_filename: None,
                    file_size: None,
                    content_type: None,
                    title: None,
                    description: Some("Red wall".to_owned()),
                    flags: 0,
                    duration: None,
                    waveform: None,
                }],
                sticker_ids: Vec::new(),
            },
        },
        files: vec![file],
        mode,
    })
}

/// Runs a forum post upload and returns the post, after checking its reports: progress up to
/// the whole file, then `ForumPostDone` under the job's nonce.
async fn post_with_files(client: &ApiClient, command: UploadCommand) -> ForumPostCreated {
    let reader = Arc::new(FileReader::default());
    let reports = perform_upload(client.clone(), reader, command).await;
    let (last, progress) = reports.split_last().expect("the job reports");
    assert!(
        progress
            .iter()
            .all(|report| matches!(report, UploadEvent::Progress { nonce, .. } if nonce == "post")),
        "{reports:?}"
    );
    assert!(
        matches!(progress.last(), Some(UploadEvent::Progress { sent, total, .. }) if sent == total && *total > 0),
        "the progress reaches the whole file: {reports:?}"
    );
    match last {
        UploadEvent::ForumPostDone { nonce, created } => {
            assert_eq!(nonce, "post");
            created.as_ref().clone()
        }
        other => panic!("the post was not created: {other:?}"),
    }
}

/// The bytes at `url`.
async fn download(url: &str) -> Bytes {
    ApiClient::new(
        url::Url::parse("http://127.0.0.1/").expect("a URL"),
        Uuid::nil(),
    )
    .fetch_media(url)
    .await
    .expect("download the attachment")
}

/// Checks the post the devserver made, then opens it in full view and waits for its starter.
async fn check_post_and_open(rig: &Rig, created: &ForumPostCreated, bytes: &[u8]) {
    assert_eq!(created.thread.parent_id, Some(GALLERY));
    let starter = created.message.as_ref().expect("the starter message");
    assert_eq!(
        starter.id, created.thread.id,
        "the starter's id is the post's"
    );
    assert_eq!(starter.attachments.len(), 1);
    let attachment = &starter.attachments[0];
    assert_eq!(attachment.filename, "paint.png");
    assert_eq!(attachment.description.as_deref(), Some("Red wall"));
    assert_eq!(&download(&attachment.url).await[..], bytes);

    let post = created.thread.id;
    wait_for(&rig.handle, "THREAD_CREATE of the new post", |app| {
        app.chat.threads.by_id.contains_key(&post)
    })
    .await;
    send(rig, UserAction::OpenThreadFull(post)).await;
    wait_for(&rig.handle, "the new post open with its starter", |app| {
        app.ui.selected_channel == Some(post)
            && app.messages.by_channel.get(&post).is_some_and(|loaded| {
                loaded.items.values().any(|record| {
                    record.message.id == post && record.message.attachments.len() == 1
                })
            })
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn forum_opens_with_posts_after_thread_sync() {
    let rig = start("textchat");
    let (_, client) = login(&rig).await;
    // As the sidebar does: the guild, then the channel.
    send(&rig, UserAction::SelectGuild(Some(GUILD))).await;
    send(&rig, UserAction::SelectChannel(IDEAS)).await;
    // Op 14 `threads: true` goes out through `Effect::SendGateway`; the guild's threads come
    // back with `THREAD_LIST_SYNC`: every active post of the forum, not only the joined ones.
    let app = wait_for(&rig.handle, "the active posts of #ideas", |app| {
        app.chat
            .threads
            .by_parent
            .get(&IDEAS)
            .is_some_and(|posts| posts.len() >= 23)
    })
    .await;
    assert!(
        app.messages
            .by_channel
            .get(&IDEAS)
            .is_none_or(|loaded| loaded.items.is_empty()),
        "a forum has no messages of its own"
    );
    let posts = app.chat.threads.by_parent[&IDEAS].clone();

    // The cards' previews: the starter of every post.
    let result = perform(
        &client,
        ApiRequest::PostData {
            forum_id: IDEAS,
            ids: posts.clone(),
        },
    )
    .await
    .expect("post data");
    let ApiResult::PostData { forum_id, data } = result else {
        panic!("{result:?}")
    };
    assert_eq!(forum_id, IDEAS);
    for post in &posts {
        let entry = data.threads.get(post).expect("an entry per post");
        let starter = entry.first_message.as_ref().expect("a starter");
        assert_eq!(starter.id, *post);
    }
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn create_post_with_image_multipart_then_opens_it() {
    let rig = start("textchat");
    let (app, client) = login(&rig).await;
    assert!(!app.session.presigned_uploads);
    send(&rig, UserAction::SelectChannel(GALLERY)).await;
    let (file, bytes) = picture(&rig, "paint.png");
    let created = post_with_files(
        &client,
        gallery_post("post", "Fresh paint", file, UploadPath::Multipart),
    )
    .await;
    assert_eq!(created.thread.name.as_deref(), Some("Fresh paint"));
    check_post_and_open(&rig, &created, &bytes).await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn create_post_with_image_presigned_then_opens_it() {
    let rig = start("textchat_presigned");
    let (app, client) = login(&rig).await;
    assert!(app.session.presigned_uploads);
    send(&rig, UserAction::SelectChannel(GALLERY)).await;
    let (file, bytes) = picture(&rig, "paint.png");
    let created = post_with_files(
        &client,
        gallery_post("post", "Presigned paint", file, UploadPath::Presigned),
    )
    .await;
    check_post_and_open(&rig, &created, &bytes).await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn forum_post_without_files_is_json() {
    let rig = start("textchat");
    let (_, client) = login(&rig).await;
    let request = StartForumPost {
        name: "Words only".to_owned(),
        auto_archive_duration: None,
        rate_limit_per_user: None,
        applied_tags: Vec::new(),
        message: ForumPostMessage {
            content: "No pictures here".to_owned(),
            ..ForumPostMessage::default()
        },
    };
    // `#ideas` requires a tag; the server's refusal comes back as an error, not a panic.
    let refused = perform(
        &client,
        ApiRequest::CreateForumPost {
            forum_id: IDEAS,
            request: Box::new(request.clone()),
        },
    )
    .await
    .expect_err("a tag is required");
    assert!(
        matches!(refused, ApiError::Http { status: 400, .. }),
        "{refused:?}"
    );

    // Without files the post is one JSON request. (That a media post needs a picture or a
    // clip is the client's own rule, Text chat 39; the server takes it.)
    let result = perform(
        &client,
        ApiRequest::CreateForumPost {
            forum_id: GALLERY,
            request: Box::new(request),
        },
    )
    .await
    .expect("the post is created");
    let ApiResult::ForumPostCreated(created) = result else {
        panic!("{result:?}")
    };
    assert_eq!(created.thread.parent_id, Some(GALLERY));
    assert_eq!(created.thread.name.as_deref(), Some("Words only"));
    let starter = created.message.expect("the starter");
    assert_eq!(starter.id, created.thread.id);
    assert_eq!(starter.content, "No pictures here");
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn thread_search_not_ready_then_results() {
    let rig = start("textchat");
    let (_, client) = login(&rig).await;
    let query = ThreadSearchQuery {
        limit: 10,
        ..ThreadSearchQuery::default()
    };
    let search = || ApiRequest::SearchThreads {
        channel_id: IDEAS,
        query: query.clone(),
    };

    let first = perform(&client, search()).await.expect("the first search");
    let ApiResult::ThreadSearch {
        channel_id,
        query: answered,
        response,
    } = first
    else {
        panic!("{first:?}")
    };
    assert_eq!(channel_id, IDEAS);
    assert_eq!(answered, query, "the result names the query it answers");
    let ThreadSearchResponse::NotReady { retry_after_s } = response else {
        panic!("the index is still being built: {response:?}")
    };
    assert!(retry_after_s > 0.0);

    let second = perform(&client, search()).await.expect("the second search");
    let ApiResult::ThreadSearch {
        response: ThreadSearchResponse::Results(results),
        ..
    } = second
    else {
        panic!("{second:?}")
    };
    assert_eq!(results.total_results, 30);
    assert_eq!(results.threads.len(), 10);
    assert!(results.has_more);
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_thread_fetched_and_messages_shown() {
    let rig = start("textchat");
    let (app, _) = login(&rig).await;
    assert!(
        !app.chat.threads.by_id.contains_key(&ANNOUNCEMENT_THREAD),
        "READY lists only the joined threads"
    );
    // A link to a thread the store does not know: `FetchChannel`, then the thread opens in
    // full view with its messages.
    send(&rig, UserAction::OpenThreadFull(ANNOUNCEMENT_THREAD)).await;
    let app = wait_for(
        &rig.handle,
        "the fetched thread open with messages",
        |app| {
            app.ui.selected_channel == Some(ANNOUNCEMENT_THREAD)
                && app
                    .messages
                    .by_channel
                    .get(&ANNOUNCEMENT_THREAD)
                    .is_some_and(|loaded| !loaded.items.is_empty())
        },
    )
    .await;
    let thread = &app.chat.threads.by_id[&ANNOUNCEMENT_THREAD];
    assert_eq!(thread.parent_id, Some(RELEASES));
    assert_eq!(app.chat.threads.pending_open, None);
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn crosspost_round_trip() {
    let rig = start("textchat");
    let (_, client) = login(&rig).await;
    open_channel(&rig, RELEASES, "the messages of #releases").await;

    let result = perform(
        &client,
        ApiRequest::Crosspost {
            channel_id: RELEASES,
            message_id: UNPUBLISHED,
        },
    )
    .await
    .expect("publish");
    let ApiResult::Crossposted(published) = result else {
        panic!("{result:?}")
    };
    assert_eq!(published.id, UNPUBLISHED);
    assert_eq!(published.flags & CROSSPOSTED, CROSSPOSTED);
    // `MESSAGE_UPDATE` reaches the store.
    wait_for(&rig.handle, "the message marked published", |app| {
        app.messages.by_channel[&RELEASES]
            .items
            .values()
            .any(|record| {
                record.message.id == UNPUBLISHED && record.message.flags & CROSSPOSTED != 0
            })
    })
    .await;

    // Following `#releases` from `#general` adds the system message there.
    open_channel(&rig, GENERAL, "the messages of #general").await;
    let result = perform(
        &client,
        ApiRequest::FollowChannel {
            channel_id: RELEASES,
            request: FollowChannelRequest {
                webhook_channel_id: GENERAL,
            },
        },
    )
    .await
    .expect("follow");
    let ApiResult::Followed(followed) = result else {
        panic!("{result:?}")
    };
    assert_eq!(followed.channel_id, RELEASES);
    wait_for(
        &rig.handle,
        "the follow system message in #general",
        |app| {
            app.messages.by_channel[&GENERAL]
                .items
                .values()
                .any(|record| record.message.r#type == MessageType::ChannelFollowAdd)
        },
    )
    .await;

    // Where a published copy comes from.
    let result = perform(
        &client,
        ApiRequest::CrosspostSource {
            channel_id: RELEASES,
            message_id: PUBLISHED,
        },
    )
    .await;
    match result {
        Ok(ApiResult::CrosspostSource {
            channel_id,
            message_id,
            ..
        }) => assert_eq!((channel_id, message_id), (RELEASES, PUBLISHED)),
        Err(ApiError::Http { status, code, .. }) => {
            assert_ne!(code.as_deref(), Some("CLIENT_NOT_WIRED"), "{status}");
        }
        other => panic!("{other:?}"),
    }
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn purge_notes_round_trip() {
    let rig = start("textchat");
    let (_, client) = login(&rig).await;
    open_channel(&rig, NOTES, "the personal notes").await;

    let result = perform(&client, ApiRequest::PurgeNotes { channel_id: NOTES })
        .await
        .expect("purge");
    let ApiResult::NotesPurged(purged) = result else {
        panic!("{result:?}")
    };
    assert_eq!(purged.deleted_count, 4);
    // `MESSAGE_DELETE_BULK` empties the channel in the store.
    wait_for(&rig.handle, "the notes emptied", |app| {
        app.messages
            .by_channel
            .get(&NOTES)
            .is_some_and(|loaded| loaded.items.is_empty())
    })
    .await;
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn thread_administration_requests_round_trip() {
    let rig = start("textchat");
    let (_, client) = login(&rig).await;

    let result = perform(
        &client,
        ApiRequest::FetchChannel {
            id: RELEASE_CHECKLIST,
        },
    )
    .await
    .expect("fetch the thread");
    let ApiResult::Channel(thread) = result else {
        panic!("{result:?}")
    };
    assert_eq!(thread.id, RELEASE_CHECKLIST);

    let result = perform(
        &client,
        ApiRequest::EditThread {
            thread_id: RELEASE_CHECKLIST,
            request: EditThreadRequest {
                name: Some("Release checklist (1.5)".to_owned()),
                ..EditThreadRequest::default()
            },
        },
    )
    .await
    .expect("rename the thread");
    let ApiResult::ThreadEdited(edited) = result else {
        panic!("{result:?}")
    };
    assert_eq!(edited.name.as_deref(), Some("Release checklist (1.5)"));

    for (request, expected) in [
        (
            ApiRequest::AddThreadMember {
                thread_id: RELEASE_CHECKLIST,
                user_id: ADA,
            },
            ApiResult::ThreadMemberAdded {
                thread_id: RELEASE_CHECKLIST,
                user_id: ADA,
            },
        ),
        (
            ApiRequest::RemoveThreadMember {
                thread_id: RELEASE_CHECKLIST,
                user_id: ADA,
            },
            ApiResult::ThreadMemberRemoved {
                thread_id: RELEASE_CHECKLIST,
                user_id: ADA,
            },
        ),
        (
            ApiRequest::PatchThreadMemberSettings {
                thread_id: RELEASE_CHECKLIST,
                patch: ThreadMemberSettingsPatch {
                    muted: Some(true),
                    ..ThreadMemberSettingsPatch::default()
                },
            },
            ApiResult::ThreadMemberSettingsPatched {
                thread_id: RELEASE_CHECKLIST,
            },
        ),
    ] {
        let result = perform(&client, request)
            .await
            .expect("a thread member call");
        assert_eq!(format!("{result:?}"), format!("{expected:?}"));
    }

    for kind in [
        ArchivedKind::Public,
        ArchivedKind::Private,
        ArchivedKind::MinePrivate,
    ] {
        let result = perform(
            &client,
            ApiRequest::ArchivedThreads {
                channel_id: GENERAL,
                kind,
                before: None,
                limit: flaxative_core::chat::ARCHIVED_PAGE,
            },
        )
        .await
        .unwrap_or_else(|error| panic!("{kind:?}: {error:?}"));
        let ApiResult::ArchivedThreads {
            channel_id,
            kind: answered,
            ..
        } = result
        else {
            panic!("{result:?}")
        };
        assert_eq!((channel_id, answered), (GENERAL, kind));
    }

    let result = perform(
        &client,
        ApiRequest::DeleteChannel {
            id: RELEASE_CHECKLIST,
        },
    )
    .await
    .expect("delete the thread");
    assert!(
        matches!(result, ApiResult::ChannelDeleted { id } if id == RELEASE_CHECKLIST),
        "{result:?}"
    );
    rig.handle.shutdown().await;
}
