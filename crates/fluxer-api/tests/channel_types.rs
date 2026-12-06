//! Channel-type endpoints against `wiremock` (Text chat plan, Task 37; spec §18.3): fetching a
//! channel, forum posts (JSON and multipart), thread search, post data, the archived lists,
//! thread administration, announcements and personal notes. Answers are Task 36's REST
//! fixtures, shaped like the server's.
//!
//! Routes: `fork:fluxer_api/src/api/channel/controllers/{ThreadController.ts,ForumController.ts,
//! ThreadMemberSettingsController.ts,ChannelFollowController.ts,MessageController.ts,
//! ChannelController.ts}`.

use std::sync::{Arc, Mutex};

use bytes::Bytes;
use fluxer_api::{ApiClient, Progress, UploadBody, UploadFile};
use fluxer_proto::models::{
    ArchivedThreadsQuery, AttachmentPayload, AttachmentPayloadId, EditThreadRequest,
    FollowChannelRequest, ForumPostMessage, StartForumPost, ThreadMemberSettingsPatch,
    ThreadSearchQuery, ThreadSearchResponse, ThreadSortBy,
};
use fluxer_proto::{ChannelType, ForumTagSetting, Snowflake, Timestamp};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_json, header, method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const THREAD_PRIVATE: &str = include_str!("../../../fixtures/rest/thread_private.json");
const FORUM_POST_CREATED: &str = include_str!("../../../fixtures/rest/forum_post_created.json");
const THREAD_SEARCH: &str = include_str!("../../../fixtures/rest/thread_search.json");
const THREAD_SEARCH_NOT_READY: &str =
    include_str!("../../../fixtures/rest/thread_search_not_ready.json");
const ARCHIVED_THREADS: &str = include_str!("../../../fixtures/rest/archived_threads.json");
const CROSSPOST_MESSAGE: &str = include_str!("../../../fixtures/rest/crosspost_message.json");
const CROSSPOST_SOURCE: &str = include_str!("../../../fixtures/rest/crosspost_source.json");
const FOLLOWED_CHANNEL: &str = include_str!("../../../fixtures/rest/followed_channel.json");
const PURGE_NOTES: &str = include_str!("../../../fixtures/rest/purge_notes.json");

const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const FORUM: Snowflake = Snowflake(1_569_950_000_000_000_001);
const POST: Snowflake = Snowflake(1_569_950_000_000_000_201);
const TEXT: Snowflake = Snowflake(1_533_494_601_355_112_451);
const PRIVATE_THREAD: Snowflake = Snowflake(1_569_950_000_000_000_301);
const ANNOUNCEMENTS: Snowflake = Snowflake(1_569_950_000_000_000_004);
const CROSSPOSTED: Snowflake = Snowflake(1_569_950_000_000_000_701);
const NOTES: Snowflake = Snowflake(1_533_492_756_723_935_786);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);

fn client(server: &MockServer) -> ApiClient {
    ApiClient::new(
        Url::parse(&server.uri()).expect("mock server URL"),
        Uuid::nil(),
    )
    .with_token(SecretString::from(TOKEN))
}

fn json_body(status: u16, body: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_raw(body.to_owned(), "application/json")
}

fn no_progress() -> Progress {
    Arc::new(|_, _| {})
}

fn file(name: &str, content_type: &str, data: &'static [u8]) -> UploadFile {
    UploadFile {
        name: name.to_owned(),
        content_type: content_type.to_owned(),
        size: data.len() as u64,
        body: UploadBody::from_bytes(Bytes::from_static(data)),
    }
}

fn post_request() -> StartForumPost {
    StartForumPost {
        name: "Drag and drop between channels".to_owned(),
        auto_archive_duration: Some(4320),
        rate_limit_per_user: None,
        applied_tags: vec![Snowflake(1_569_950_000_000_000_101)],
        message: ForumPostMessage {
            content: "It would help a lot.".to_owned(),
            ..ForumPostMessage::default()
        },
    }
}

async fn expect_empty(server: &MockServer, verb: &str, route: &str) {
    Mock::given(method(verb))
        .and(path(route))
        .and(header("authorization", TOKEN))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(server)
        .await;
}

/// One part of a `multipart/form-data` body: its name, file name, type and bytes.
#[derive(Debug)]
struct FormPart {
    name: String,
    filename: Option<String>,
    content_type: Option<String>,
    data: Vec<u8>,
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// The quoted value after `key` in a header line, not matching inside `filename=`.
fn quoted(line: &str, key: &str) -> Option<String> {
    let mut from = 0;
    while let Some(at) = line[from..].find(key) {
        let start = from + at;
        if start == 0 || matches!(line.as_bytes()[start - 1], b' ' | b';') {
            let rest = line[start + key.len()..].strip_prefix('"')?;
            return Some(rest[..rest.find('"')?].to_owned());
        }
        from = start + key.len();
    }
    None
}

/// Splits a `multipart/form-data` request into its parts (what reqwest writes).
fn form_parts(request: &Request) -> Vec<FormPart> {
    let content_type = request
        .headers
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .expect("content-type header");
    assert!(content_type.starts_with("multipart/form-data"));
    let boundary = content_type
        .split("boundary=")
        .nth(1)
        .expect("boundary")
        .trim_matches('"');
    let delimiter = format!("--{boundary}");
    let mut rest: &[u8] = &request.body;
    let mut sections = Vec::new();
    while let Some(at) = find(rest, delimiter.as_bytes()) {
        sections.push(&rest[..at]);
        rest = &rest[at + delimiter.len()..];
    }
    sections.push(rest);
    let mut parts = Vec::new();
    for section in sections.into_iter().skip(1) {
        if section.starts_with(b"--") {
            break;
        }
        let section = section.strip_prefix(b"\r\n").expect("CRLF after delimiter");
        let split = find(section, b"\r\n\r\n").expect("part headers end");
        let headers = String::from_utf8_lossy(&section[..split]).into_owned();
        let mut part = FormPart {
            name: String::new(),
            filename: None,
            content_type: None,
            data: section[split + 4..]
                .strip_suffix(b"\r\n")
                .expect("CRLF before delimiter")
                .to_vec(),
        };
        for line in headers.split("\r\n") {
            let lower = line.to_ascii_lowercase();
            if lower.starts_with("content-disposition:") {
                part.name = quoted(line, "name=").expect("part name");
                part.filename = quoted(line, "filename=");
            } else if lower.starts_with("content-type:") {
                part.content_type = Some(line["content-type:".len()..].trim().to_owned());
            }
        }
        parts.push(part);
    }
    parts
}

#[tokio::test]
async fn get_channel_thread() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/channels/1569950000000000301"))
        .and(header("authorization", TOKEN))
        .respond_with(json_body(200, THREAD_PRIVATE))
        .expect(1)
        .mount(&server)
        .await;

    let thread = client(&server)
        .get_channel(PRIVATE_THREAD)
        .await
        .expect("channel");
    assert_eq!(thread.id, PRIVATE_THREAD);
    assert_eq!(thread.r#type, ChannelType::PrivateThread);
    assert_eq!(thread.parent_id, Some(TEXT));
}

#[tokio::test]
async fn create_forum_post_json_body() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/channels/1569950000000000001/threads"))
        .and(header("authorization", TOKEN))
        .and(header("content-type", "application/json"))
        .and(body_json(json!({
            "name": "Drag and drop between channels",
            "auto_archive_duration": 4320,
            "applied_tags": ["1569950000000000101"],
            "message": {"content": "It would help a lot."}
        })))
        .respond_with(json_body(201, FORUM_POST_CREATED))
        .expect(1)
        .mount(&server)
        .await;

    let created = client(&server)
        .create_forum_post(FORUM, &post_request())
        .await
        .expect("post created");
    assert_eq!(created.thread.id, POST);
    assert_eq!(created.thread.parent_id, Some(FORUM));
    assert_eq!(
        created.message.as_ref().map(|message| message.id),
        Some(POST)
    );
}

#[tokio::test]
async fn create_forum_post_presigned_sends_upload_filename_in_json() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/channels/1569950000000000001/threads"))
        .and(body_json(json!({
            "name": "Drag and drop between channels",
            "auto_archive_duration": 4320,
            "applied_tags": ["1569950000000000101"],
            "message": {
                "content": "It would help a lot.",
                "attachments": [{
                    "id": "0", "filename": "mock.png", "upload_filename": "uploads/abc/mock.png",
                    "file_size": 9, "content_type": "image/png", "flags": 0
                }]
            }
        })))
        .respond_with(json_body(201, FORUM_POST_CREATED))
        .expect(1)
        .mount(&server)
        .await;

    let mut request = post_request();
    request.message.attachments = vec![AttachmentPayload {
        id: AttachmentPayloadId::Index(0),
        filename: "mock.png".to_owned(),
        upload_filename: Some("uploads/abc/mock.png".to_owned()),
        file_size: Some(9),
        content_type: Some("image/png".to_owned()),
        title: None,
        description: None,
        flags: 0,
        duration: None,
        waveform: None,
    }];
    client(&server)
        .create_forum_post(FORUM, &request)
        .await
        .expect("post created");
}

#[tokio::test]
async fn create_forum_post_multipart_payload_and_files() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/channels/1569950000000000001/threads"))
        .and(header("authorization", TOKEN))
        .respond_with(json_body(201, FORUM_POST_CREATED))
        .expect(1)
        .mount(&server)
        .await;

    let mut request = post_request();
    // The caller's ids are replaced by the part indices; the second file has no entry.
    request.message.attachments = vec![AttachmentPayload {
        id: AttachmentPayloadId::Index(5),
        filename: "SPOILER_mock.png".to_owned(),
        upload_filename: None,
        file_size: None,
        content_type: None,
        title: None,
        description: Some("a mock-up".to_owned()),
        flags: 8,
        duration: None,
        waveform: None,
    }];
    let calls = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&calls);
    let progress: Progress = Arc::new(move |sent, total| sink.lock().unwrap().push((sent, total)));
    let files = vec![
        file("SPOILER_mock.png", "image/png", b"\x89PNG fake"),
        file("notes.txt", "text/plain", b"hello"),
    ];
    let created = client(&server)
        .create_forum_post_with_files(FORUM, &request, files, progress)
        .await
        .expect("post created");
    assert_eq!(created.thread.id, POST);

    let requests = server.received_requests().await.expect("recording");
    let parts = form_parts(&requests[0]);
    let names: Vec<&str> = parts.iter().map(|part| part.name.as_str()).collect();
    assert_eq!(names, ["payload_json", "files[0]", "files[1]"]);
    let payload: Value = serde_json::from_slice(&parts[0].data).expect("payload_json is JSON");
    assert_eq!(
        payload,
        json!({
            "name": "Drag and drop between channels",
            "auto_archive_duration": 4320,
            "applied_tags": ["1569950000000000101"],
            "message": {
                "content": "It would help a lot.",
                "attachments": [
                    {"id": "0", "filename": "SPOILER_mock.png", "description": "a mock-up",
                     "flags": 8},
                    {"id": "1", "filename": "notes.txt", "flags": 0}
                ]
            }
        })
    );
    assert_eq!(parts[1].filename.as_deref(), Some("SPOILER_mock.png"));
    assert_eq!(parts[1].content_type.as_deref(), Some("image/png"));
    assert_eq!(parts[1].data, b"\x89PNG fake");
    assert_eq!(parts[2].filename.as_deref(), Some("notes.txt"));
    assert_eq!(parts[2].data, b"hello");
    assert_eq!(calls.lock().unwrap().last(), Some(&(14, 14)));
}

#[tokio::test]
async fn search_threads_query_string_and_202() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/channels/1569950000000000001/threads/search"))
        .and(query_param("name", "drag"))
        .and(query_param("tag_setting", "match_all"))
        .and(query_param("archived", "true"))
        .and(query_param("sort_by", "relevance"))
        .and(query_param("sort_order", "desc"))
        .and(query_param("limit", "25"))
        .and(query_param("offset", "25"))
        .respond_with(json_body(200, THREAD_SEARCH))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/channels/1533494601355112451/threads/search"))
        .respond_with(json_body(202, THREAD_SEARCH_NOT_READY))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    let query = ThreadSearchQuery {
        name: Some("drag".to_owned()),
        tags: vec![Snowflake(1), Snowflake(2)],
        tag_setting: ForumTagSetting::MatchAll,
        archived: Some(true),
        sort_by: ThreadSortBy::Relevance,
        offset: 25,
        ..ThreadSearchQuery::default()
    };
    let ThreadSearchResponse::Results(results) =
        api.search_threads(FORUM, &query).await.expect("search")
    else {
        panic!("expected results");
    };
    assert!(!results.threads.is_empty());

    let requests = server.received_requests().await.expect("recording");
    let tags: Vec<String> = requests[0]
        .url
        .query_pairs()
        .filter(|(key, _)| key == "tag")
        .map(|(_, value)| value.into_owned())
        .collect();
    assert_eq!(tags, ["1", "2"]);

    let answer = api
        .search_threads(TEXT, &ThreadSearchQuery::default())
        .await
        .expect("202 is not an error");
    assert_eq!(
        answer,
        ThreadSearchResponse::NotReady { retry_after_s: 2.0 }
    );
}

/// Answers a post-data request with an entry per requested id.
struct EchoPostData;

impl Respond for EchoPostData {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).expect("JSON body");
        let threads: serde_json::Map<String, Value> = body["thread_ids"]
            .as_array()
            .expect("thread_ids")
            .iter()
            .map(|id| {
                (
                    id.as_str().expect("string id").to_owned(),
                    json!({"owner": null, "first_message": null}),
                )
            })
            .collect();
        ResponseTemplate::new(200).set_body_json(json!({ "threads": threads }))
    }
}

#[tokio::test]
async fn post_data_chunks_by_100() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/channels/1569950000000000001/post-data"))
        .and(header("authorization", TOKEN))
        .respond_with(EchoPostData)
        .expect(2)
        .mount(&server)
        .await;

    let ids: Vec<Snowflake> = (1..=150).map(Snowflake).collect();
    let api = client(&server);
    let data = api.post_data(FORUM, &ids).await.expect("post data");
    assert_eq!(data.threads.len(), 150);
    assert!(data.threads.keys().copied().eq(ids.iter().copied()));

    let requests = server.received_requests().await.expect("recording");
    let sizes: Vec<usize> = requests
        .iter()
        .map(|request| {
            let body: Value = serde_json::from_slice(&request.body).expect("JSON");
            body["thread_ids"].as_array().expect("ids").len()
        })
        .collect();
    assert_eq!(sizes, [100, 50]);

    // Nothing to ask for: no request.
    let empty = api.post_data(FORUM, &[]).await.expect("empty");
    assert!(empty.threads.is_empty());
    assert_eq!(
        server.received_requests().await.expect("recording").len(),
        2
    );
}

#[tokio::test]
async fn archived_public_before_param() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(
            "/api/v1/channels/1569950000000000004/threads/archived/public",
        ))
        .and(query_param("before", "2026-11-12T12:00:00.000Z"))
        .and(query_param("limit", "50"))
        .respond_with(json_body(200, ARCHIVED_THREADS))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(
            "/api/v1/channels/1569950000000000004/threads/archived/private",
        ))
        .and(query_param_is_missing("before"))
        .and(query_param("limit", "2"))
        .respond_with(json_body(200, ARCHIVED_THREADS))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    let before: Timestamp = "2026-11-12T12:00:00.000Z".parse().expect("timestamp");
    let page = api
        .archived_public_threads(
            ANNOUNCEMENTS,
            &ArchivedThreadsQuery {
                before: Some(before),
                limit: 50,
            },
        )
        .await
        .expect("archived public");
    assert!(!page.threads.is_empty());
    api.archived_private_threads(
        ANNOUNCEMENTS,
        &ArchivedThreadsQuery {
            before: None,
            limit: 0,
        },
    )
    .await
    .expect("archived private");
}

#[tokio::test]
async fn my_archived_private_before_is_snowflake() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(
            "/api/v1/channels/1533494601355112451/users/@me/threads/archived/private",
        ))
        .and(query_param("before", "1569950000000000301"))
        .and(query_param("limit", "100"))
        .respond_with(json_body(200, ARCHIVED_THREADS))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(
            "/api/v1/channels/1533494601355112451/users/@me/threads/archived/private",
        ))
        .and(query_param_is_missing("before"))
        .and(query_param("limit", "25"))
        .respond_with(json_body(200, ARCHIVED_THREADS))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    api.my_archived_private_threads(TEXT, Some(PRIVATE_THREAD), 250)
        .await
        .expect("mine, page 2");
    api.my_archived_private_threads(TEXT, None, 25)
        .await
        .expect("mine, page 1");
}

#[tokio::test]
async fn edit_thread_patch_body() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path("/api/v1/channels/1569950000000000201"))
        .and(header("authorization", TOKEN))
        .and(body_json(
            json!({"locked": true, "applied_tags": [], "flags": 2}),
        ))
        .respond_with(json_body(200, FORUM_POST_CREATED))
        .expect(1)
        .mount(&server)
        .await;

    let edited = client(&server)
        .edit_thread(
            POST,
            &EditThreadRequest {
                locked: Some(true),
                applied_tags: Some(Vec::new()),
                flags: Some(2),
                ..EditThreadRequest::default()
            },
        )
        .await
        .expect("edited");
    assert_eq!(edited.id, POST);
}

#[tokio::test]
async fn delete_channel_path() {
    let server = MockServer::start().await;
    expect_empty(&server, "DELETE", "/api/v1/channels/1569950000000000201").await;
    client(&server).delete_channel(POST).await.expect("deleted");
}

#[tokio::test]
async fn thread_member_add_remove_paths() {
    let server = MockServer::start().await;
    expect_empty(
        &server,
        "PUT",
        "/api/v1/channels/1569950000000000301/thread-members/1554240000000000002",
    )
    .await;
    expect_empty(
        &server,
        "DELETE",
        "/api/v1/channels/1569950000000000301/thread-members/1554240000000000002",
    )
    .await;
    Mock::given(method("PATCH"))
        .and(path(
            "/api/v1/channels/1569950000000000301/thread-members/@me/settings",
        ))
        .and(body_json(json!({"flags": 4, "mute_config": null})))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    api.add_thread_member(PRIVATE_THREAD, ADA)
        .await
        .expect("added");
    api.remove_thread_member(PRIVATE_THREAD, ADA)
        .await
        .expect("removed");
    api.patch_thread_member_settings(
        PRIVATE_THREAD,
        &ThreadMemberSettingsPatch {
            flags: Some(4),
            muted: None,
            mute_config: Some(None),
        },
    )
    .await
    .expect("settings");
}

#[tokio::test]
async fn thread_member_settings_200_with_member_is_ok() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(
            "/api/v1/channels/1569950000000000301/thread-members/@me/settings",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "1569950000000000301",
            "user_id": "1554240000000000002",
            "join_timestamp": "2026-11-12T12:00:00.000Z",
            "flags": 2,
            "muted": true,
            "mute_config": null
        })))
        .expect(1)
        .mount(&server)
        .await;
    client(&server)
        .patch_thread_member_settings(
            PRIVATE_THREAD,
            &ThreadMemberSettingsPatch {
                muted: Some(true),
                ..ThreadMemberSettingsPatch::default()
            },
        )
        .await
        .expect("settings");
}

#[tokio::test]
async fn crosspost_and_follow_paths() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(
            "/api/v1/channels/1569950000000000004/messages/1569950000000000701/crosspost",
        ))
        .and(header("authorization", TOKEN))
        .respond_with(json_body(200, CROSSPOST_MESSAGE))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(
            "/api/v1/channels/1533494601355112451/messages/1569950000000000701/crosspost-source",
        ))
        .respond_with(json_body(200, CROSSPOST_SOURCE))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/channels/1569950000000000004/followers"))
        .and(body_json(
            json!({"webhook_channel_id": "1533494601355112451"}),
        ))
        .respond_with(json_body(200, FOLLOWED_CHANNEL))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    let message = api
        .crosspost(ANNOUNCEMENTS, CROSSPOSTED)
        .await
        .expect("published");
    assert_eq!(message.id, CROSSPOSTED);
    let source = api
        .crosspost_source(TEXT, CROSSPOSTED)
        .await
        .expect("source");
    assert_eq!(source.guild.name, "Fluxer HQ");
    let followed = api
        .follow_channel(
            ANNOUNCEMENTS,
            &FollowChannelRequest {
                webhook_channel_id: TEXT,
            },
        )
        .await
        .expect("followed");
    assert_eq!(followed.channel_id, ANNOUNCEMENTS);
}

#[tokio::test]
async fn purge_notes_path() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/channels/1533492756723935786/messages/purge"))
        .and(header("authorization", TOKEN))
        .respond_with(json_body(200, PURGE_NOTES))
        .expect(1)
        .mount(&server)
        .await;
    let result = client(&server)
        .purge_personal_notes(NOTES)
        .await
        .expect("purged");
    assert_eq!(result.deleted_count, 14);
}

#[tokio::test]
async fn thread_routes_send_features_header() {
    let server = MockServer::start().await;
    // Everything without a more specific answer: 204, after the mocks below.
    Mock::given(wiremock::matchers::any())
        .respond_with(ResponseTemplate::new(204))
        .with_priority(u8::MAX)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/channels/1569950000000000001/threads/search"))
        .respond_with(json_body(200, THREAD_SEARCH))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/channels/1569950000000000001/threads"))
        .respond_with(json_body(201, FORUM_POST_CREATED))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(
            "/api/v1/channels/1569950000000000001/threads/archived/public",
        ))
        .respond_with(json_body(200, ARCHIVED_THREADS))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/channels/1569950000000000001/post-data"))
        .respond_with(EchoPostData)
        .mount(&server)
        .await;

    let api = client(&server);
    api.create_forum_post(FORUM, &post_request())
        .await
        .expect("post");
    api.create_forum_post_with_files(
        FORUM,
        &post_request(),
        vec![file("a.txt", "text/plain", b"a")],
        no_progress(),
    )
    .await
    .expect("post with files");
    api.search_threads(FORUM, &ThreadSearchQuery::default())
        .await
        .expect("search");
    api.post_data(FORUM, &[POST]).await.expect("post data");
    api.archived_public_threads(
        FORUM,
        &ArchivedThreadsQuery {
            before: None,
            limit: 50,
        },
    )
    .await
    .expect("archived");
    api.add_thread_member(PRIVATE_THREAD, ADA)
        .await
        .expect("add");
    api.remove_thread_member(PRIVATE_THREAD, ADA)
        .await
        .expect("remove");
    api.patch_thread_member_settings(PRIVATE_THREAD, &ThreadMemberSettingsPatch::default())
        .await
        .expect("settings");

    let requests = server.received_requests().await.expect("recording");
    assert_eq!(requests.len(), 8);
    for request in &requests {
        let features = request
            .headers
            .get("x-fluxer-features")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        assert!(
            features
                .split(',')
                .any(|feature| feature == "channel_threads"),
            "{} {} without channel_threads",
            request.method,
            request.url.path()
        );
    }
}
