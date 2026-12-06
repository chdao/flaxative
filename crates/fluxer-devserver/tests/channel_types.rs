//! The channel types of the `textchat` scenario (Text chat plan, Task 41; spec §18.6): the
//! forum `#ideas`, the media channel `#gallery`, the announcement channel `#releases` and its
//! thread, the link channel "Docs", the voice channel "Hangout", the private thread and the
//! personal notes; op 14 `threads`/`thread_member_lists`, op 28, and every thread and forum
//! endpoint with the server's validation. REST goes through plain `reqwest` with the demo token
//! and the `X-Fluxer-Features: channel_threads` header the client sends; events come through the
//! real gateway client. Nothing here leaves the loopback interface.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Duration;

use fluxer_api::ApiClient;
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevServer};
use fluxer_gateway::{Compression, Connection, ConnectionEvent, GatewayMachine};
use fluxer_proto::gateway::{
    ClientProperties, ForumUnreadRequest, GuildSubscription, LazyRequest, RequestForumUnreads,
};
use fluxer_proto::models::{
    ArchivedThreads, ChannelFlags, CrosspostSource, FollowedChannel, ForumPostCreated, PostData,
    PurgeResult, ThreadMember, ThreadSearchResponse,
};
use fluxer_proto::{
    Channel, ChannelType, GatewayEvent, LoginRequest, LoginResponse, Message, MessageType,
    ReadyPayload, Snowflake,
};
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE};
use reqwest::{Method, StatusCode};
use secrecy::SecretString;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const RELEASES: Snowflake = Snowflake(1_554_245_923_565_993_990);
const IDEAS: Snowflake = Snowflake(1_554_245_923_565_993_991);
const GALLERY: Snowflake = Snowflake(1_554_245_923_565_993_992);
const DOCS: Snowflake = Snowflake(1_554_245_923_565_993_993);
const HANGOUT: Snowflake = Snowflake(1_554_245_923_565_993_994);
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const LINUS: Snowflake = Snowflake(1_554_240_000_000_000_007);
/// The personal notes channel: its id is the user's.
const NOTES: Snowflake = ME;
/// "Release checklist", joined, under #general.
const RELEASE_CHECKLIST: Snowflake = Snowflake(1_554_256_794_769_948_672);
/// "Old bikeshed", archived, not joined, under #general.
const OLD_BIKESHED: Snowflake = Snowflake(1_554_257_298_086_428_672);
/// "Moderators only", the private thread under #general (joined).
const PRIVATE: Snowflake = Snowflake(1_554_185_575_488_028_672);
/// "1.4 feedback", the announcement thread under #releases (not joined).
const ANNOUNCEMENT_THREAD: Snowflake = Snowflake(1_553_551_396_723_228_675);
/// The user's published (crossposted) and unpublished messages in #releases.
const PUBLISHED: Snowflake = Snowflake(1_553_506_098_240_028_674);
const UNPUBLISHED: Snowflake = Snowflake(1_554_110_078_016_028_674);
/// The pinned post of #ideas, by ada.
const PINNED_POST: Snowflake = Snowflake(1_553_808_088_128_028_682);
/// The first post of #ideas the user follows; READY acks its third message.
const JOINED_POST: Snowflake = Snowflake(1_553_959_083_072_028_683);
const JOINED_POST_THIRD: Snowflake = Snowflake(1_553_962_606_287_388_683);
const JOINED_POST_LAST: Snowflake = Snowflake(1_553_967_891_110_428_683);
/// #ideas tags.
const TAG_BUG: Snowflake = Snowflake(1_554_245_923_565_994_001);
const TAG_FEATURE: Snowflake = Snowflake(1_554_245_923_565_994_002);
const TAG_DESIGN: Snowflake = Snowflake(1_554_245_923_565_994_003);
const TAG_ANNOUNCEMENT: Snowflake = Snowflake(1_554_245_923_565_994_004);
const STEP: Duration = Duration::from_secs(15);

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// A signed-in session on a fresh server: REST with the token, and the gateway after READY.
struct Session {
    server: DevServer,
    http: reqwest::Client,
    token: String,
    gateway: Connection,
    ready: Box<ReadyPayload>,
}

impl Session {
    async fn start(scenario: &str) -> Self {
        let server = DevServer::spawn(&fixtures(), scenario);
        let api = ApiClient::new(server.instance_url.clone(), Uuid::nil());
        let response = api
            .login(&LoginRequest {
                login: DEMO_LOGIN.to_owned(),
                password: DEMO_PASSWORD.to_owned(),
            })
            .await
            .unwrap();
        let LoginResponse::Ok(session) = response else {
            panic!("the demo login asked for MFA");
        };
        let token = session.token;
        let gateway_url = Url::parse(&api.discover().await.unwrap().endpoints.gateway).unwrap();
        let machine = GatewayMachine::new(
            SecretString::from(token.clone()),
            ClientProperties::default(),
        )
        .with_seed(7)
        .with_compression(Compression::ZstdStream);
        let mut gateway = Connection::connect(gateway_url, machine).await.unwrap();
        let ready = loop {
            if let GatewayEvent::Ready(ready) = next_dispatch(&mut gateway).await {
                break ready;
            }
        };
        Self {
            server,
            http: reqwest::Client::new(),
            token,
            gateway,
            ready,
        }
    }

    fn request(&self, method: Method, path: &str, features: bool) -> reqwest::RequestBuilder {
        let request = self
            .http
            .request(method, format!("{}api/v1{path}", self.server.instance_url))
            .header(AUTHORIZATION, &self.token);
        if features {
            // What `fluxer-api` sends on every request.
            request.header(
                "X-Fluxer-Features",
                "view_channel_members_permission,channel_threads",
            )
        } else {
            request
        }
    }

    async fn send(request: reqwest::RequestBuilder) -> (StatusCode, Value) {
        let response = request.send().await.unwrap();
        let status = response.status();
        let bytes = response.bytes().await.unwrap();
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (status, body)
    }

    /// A JSON call with the feature header: the status and the body (`Null` when empty).
    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut request = self.request(method, path, true);
        if let Some(body) = body {
            request = request.json(&body);
        }
        Self::send(request).await
    }

    /// The same call without the feature header.
    async fn call_without_features(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut request = self.request(method, path, false);
        if let Some(body) = body {
            request = request.json(&body);
        }
        Self::send(request).await
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> T {
        let (status, body) = self.call(Method::GET, path, None).await;
        assert_eq!(status, StatusCode::OK, "GET {path}: {body}");
        serde_json::from_value(body).unwrap_or_else(|error| panic!("GET {path}: {error}"))
    }

    async fn messages(&self, channel: Snowflake) -> Vec<Message> {
        self.get(&format!("/channels/{channel}/messages?limit=100"))
            .await
    }

    /// The next dispatch that `pick` accepts; others are skipped.
    async fn next<T>(&mut self, mut pick: impl FnMut(GatewayEvent) -> Option<T>) -> T {
        let deadline = tokio::time::Instant::now() + STEP;
        loop {
            let event = tokio::time::timeout_at(deadline, next_dispatch(&mut self.gateway))
                .await
                .expect("the expected dispatch did not arrive");
            if let Some(found) = pick(event) {
                return found;
            }
        }
    }

    /// Sends op 14 for the scenario's guild.
    fn subscribe(&self, subscription: GuildSubscription) {
        self.gateway
            .send(LazyRequest::guild(GUILD, subscription).into_envelope());
    }
}

async fn next_dispatch(connection: &mut Connection) -> GatewayEvent {
    loop {
        let event = tokio::time::timeout(STEP, connection.next())
            .await
            .expect("no gateway event in time")
            .expect("the connection stopped");
        if let ConnectionEvent::Dispatch(_, event) = event {
            return event;
        }
    }
}

/// `{code}` of an error body, and the first `errors[].path` and `errors[].code` when there is
/// one.
fn codes(body: &Value) -> (String, Option<String>, Option<String>) {
    (
        body["code"].as_str().unwrap_or_default().to_owned(),
        body["errors"][0]["path"].as_str().map(str::to_owned),
        body["errors"][0]["code"].as_str().map(str::to_owned),
    )
}

fn png() -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(48, 32, image::Rgba([200, 60, 90, 255]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    bytes.into_inner()
}

/// The joined threads of READY's guild.
fn ready_threads(ready: &ReadyPayload) -> Vec<Channel> {
    ready.guilds[0]
        .threads
        .clone()
        .expect("threads are enabled")
}

#[tokio::test]
async fn ready_lists_only_joined_threads() {
    let session = Session::start("textchat").await;
    let threads = ready_threads(&session.ready);
    let ids: BTreeSet<Snowflake> = threads.iter().map(|thread| thread.id).collect();
    // Release checklist, the private thread and the three followed posts of #ideas.
    assert_eq!(threads.len(), 5, "{ids:?}");
    assert!(ids.contains(&RELEASE_CHECKLIST));
    assert!(ids.contains(&PRIVATE));
    assert!(ids.contains(&JOINED_POST));
    for thread in &threads {
        assert!(thread.member.is_some(), "{} is joined", thread.id);
        assert!(
            !thread.thread_metadata.as_ref().unwrap().archived,
            "{} is active",
            thread.id
        );
    }
    for absent in [OLD_BIKESHED, ANNOUNCEMENT_THREAD, PINNED_POST] {
        assert!(
            !ids.contains(&absent),
            "{absent} only arrives with THREAD_LIST_SYNC"
        );
    }
    // The forum and media channels themselves are guild channels, as for a capable session.
    let channels = &session.ready.guilds[0].channels;
    let kind = |id: Snowflake| {
        channels
            .iter()
            .find(|channel| channel.id == id)
            .map(|channel| channel.r#type)
    };
    assert_eq!(kind(IDEAS), Some(ChannelType::GuildForum));
    assert_eq!(kind(GALLERY), Some(ChannelType::GuildMedia));
    assert_eq!(kind(RELEASES), Some(ChannelType::GuildAnnouncement));
    assert_eq!(kind(DOCS), Some(ChannelType::GuildLink));
    assert_eq!(kind(HANGOUT), Some(ChannelType::GuildVoice));
    let notes = session
        .ready
        .private_channels
        .iter()
        .find(|channel| channel.id == NOTES)
        .expect("the personal notes channel");
    assert_eq!(notes.r#type, ChannelType::DmPersonalNotes);
}

#[tokio::test]
async fn op14_threads_true_syncs_all_threads() {
    let mut session = Session::start("textchat").await;
    session.subscribe(GuildSubscription {
        active: Some(true),
        threads: Some(true),
        ..GuildSubscription::default()
    });
    let sync = session
        .next(|event| match event {
            GatewayEvent::ThreadListSync(sync) => Some(sync),
            _ => None,
        })
        .await;
    assert_eq!(sync.guild_id, GUILD);
    assert_eq!(
        sync.channel_ids, None,
        "a whole-guild sync names no channels"
    );
    let ids: BTreeSet<Snowflake> = sync.threads.iter().map(|thread| thread.id).collect();
    // Every active thread: Release checklist, the private and the announcement thread, the 23
    // active posts of #ideas and the 8 of #gallery. Archived ones are not in the gateway's
    // store.
    assert_eq!(sync.threads.len(), 34, "{ids:?}");
    for wanted in [
        RELEASE_CHECKLIST,
        PRIVATE,
        ANNOUNCEMENT_THREAD,
        PINNED_POST,
        JOINED_POST,
    ] {
        assert!(ids.contains(&wanted), "{wanted} is synced");
    }
    assert!(
        !ids.contains(&OLD_BIKESHED),
        "archived threads are not synced"
    );
    assert!(
        sync.threads
            .iter()
            .all(|thread| !thread.thread_metadata.as_ref().unwrap().archived)
    );
    let pinned = sync.threads.iter().find(|t| t.id == PINNED_POST).unwrap();
    assert!(pinned.channel_flags().contains(ChannelFlags::PINNED));
    assert_eq!(pinned.parent_id, Some(IDEAS));
    // The user's memberships of the synced threads, and no thread carries its own.
    let members: BTreeSet<Snowflake> = sync
        .members
        .iter()
        .map(|member| member.id.unwrap())
        .collect();
    assert_eq!(members.len(), 5);
    assert!(members.contains(&PRIVATE) && members.contains(&JOINED_POST));
    assert!(sync.members.iter().all(|member| member.user_id == Some(ME)));
}

#[tokio::test]
async fn op14_member_list_update() {
    let mut session = Session::start("textchat").await;
    session.subscribe(GuildSubscription {
        thread_member_lists: Some(vec![PRIVATE]),
        ..GuildSubscription::default()
    });
    let update = session
        .next(|event| match event {
            GatewayEvent::ThreadMemberListUpdate(update) => Some(update),
            _ => None,
        })
        .await;
    assert_eq!(update.guild_id, GUILD);
    assert_eq!(update.thread_id, PRIVATE);
    let users: Vec<Snowflake> = update.members.iter().map(|entry| entry.user_id).collect();
    assert_eq!(users, [ADA, ME]);
    for entry in &update.members {
        let member = entry.member.as_ref().expect("both are guild members");
        assert_eq!(member.user.id(), entry.user_id);
        assert!(entry.join_timestamp.is_some());
        assert!(entry.presence.is_some());
    }
}

#[tokio::test]
async fn op28_forum_unreads() {
    let mut session = Session::start("textchat").await;
    let request = RequestForumUnreads {
        guild_id: GUILD,
        channel_id: IDEAS,
        threads: vec![
            ForumUnreadRequest {
                thread_id: JOINED_POST,
                ack_message_id: Some(JOINED_POST_THIRD),
            },
            ForumUnreadRequest {
                thread_id: PINNED_POST,
                ack_message_id: None,
            },
            ForumUnreadRequest {
                thread_id: Snowflake(JOINED_POST.0 + (1 << 22)),
                ack_message_id: None,
            },
            ForumUnreadRequest {
                thread_id: RELEASE_CHECKLIST,
                ack_message_id: None,
            },
        ],
    };
    session.gateway.send(request.into_envelope());
    let unreads = session
        .next(|event| match event {
            GatewayEvent::ForumUnreads(unreads) => Some(unreads),
            _ => None,
        })
        .await;
    assert_eq!(unreads.guild_id, GUILD);
    assert_eq!(unreads.channel_id, IDEAS);
    // A post of another channel, or no thread at all, is left out.
    assert_eq!(unreads.threads.len(), 2, "{unreads:?}");
    let joined = unreads.threads[0];
    assert_eq!(joined.thread_id, JOINED_POST);
    assert_eq!(joined.count, Some(3), "three messages after the third");
    assert!(!joined.missing);
    let pinned = unreads.threads[1];
    assert_eq!(pinned.thread_id, PINNED_POST);
    assert!(pinned.missing, "never read: the server cannot count it");
    assert_eq!(pinned.count, None);

    // Read to the end: zero.
    let request = RequestForumUnreads {
        guild_id: GUILD,
        channel_id: IDEAS,
        threads: vec![ForumUnreadRequest {
            thread_id: JOINED_POST,
            ack_message_id: Some(JOINED_POST_LAST),
        }],
    };
    session.gateway.send(request.into_envelope());
    let unreads = session
        .next(|event| match event {
            GatewayEvent::ForumUnreads(unreads) => Some(unreads),
            _ => None,
        })
        .await;
    assert_eq!(unreads.threads[0].count, Some(0));
}

#[tokio::test]
async fn create_post_json_events_order_and_ids() {
    let mut session = Session::start("textchat").await;
    let (status, body) = session
        .call(
            Method::POST,
            &format!("/channels/{IDEAS}/threads"),
            Some(json!({
                "name": "Threads in the sidebar",
                "applied_tags": [TAG_FEATURE.to_string(), TAG_DESIGN.to_string()],
                "message": {"content": "Show followed posts under their forum."},
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let created: ForumPostCreated = serde_json::from_value(body).unwrap();
    let post = &created.thread;
    assert_eq!(post.r#type, ChannelType::PublicThread);
    assert_eq!(post.parent_id, Some(IDEAS));
    assert_eq!(post.guild_id, Some(GUILD));
    assert_eq!(post.name.as_deref(), Some("Threads in the sidebar"));
    assert_eq!(post.applied_tags, [TAG_FEATURE, TAG_DESIGN]);
    let starter = created.message.as_ref().expect("the starter message");
    assert_eq!(starter.id, post.id, "the starter's id is the post's");
    assert_eq!(starter.channel_id, post.id);
    assert_eq!(starter.content, "Show followed posts under their forum.");
    assert_eq!(post.last_message_id, Some(post.id));

    // THREAD_CREATE (newly created) first, then the starter's MESSAGE_CREATE.
    let first = session
        .next(|event| match event {
            GatewayEvent::ThreadCreate(thread) => Some(Ok(thread)),
            GatewayEvent::MessageCreate(message) if message.channel_id == post.id => {
                Some(Err(message))
            }
            _ => None,
        })
        .await;
    let thread = first.expect("THREAD_CREATE comes before the starter");
    assert_eq!(thread.id, post.id);
    assert!(thread.newly_created);
    assert!(thread.member.is_some(), "the author follows their post");
    let echoed = session
        .next(|event| match event {
            GatewayEvent::MessageCreate(message) => Some(message),
            _ => None,
        })
        .await;
    assert_eq!(echoed.id, post.id);

    // The post is a channel now: its messages and itself can be fetched.
    let messages = session.messages(post.id).await;
    assert_eq!(messages.len(), 1);
    let fetched: Channel = session.get(&format!("/channels/{}", post.id)).await;
    assert_eq!(fetched.applied_tags, [TAG_FEATURE, TAG_DESIGN]);
}

#[tokio::test]
async fn create_post_multipart() {
    let mut session = Session::start("textchat").await;
    let picture = png();
    let payload = json!({
        "name": "Fresh paint",
        "message": {
            "content": "",
            "attachments": [{"id": "0", "filename": "paint.png", "description": "Red wall"}],
        },
    });
    let boundary = "----fluxer-forum-boundary-41";
    let mut body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"payload_json\"\r\n\
         Content-Type: application/json\r\n\r\n{payload}\r\n--{boundary}\r\n\
         Content-Disposition: form-data; name=\"files[0]\"; filename=\"paint.png\"\r\n\
         Content-Type: image/png\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(&picture);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let (status, body) = Session::send(
        session
            .request(Method::POST, &format!("/channels/{GALLERY}/threads"), true)
            .header(
                CONTENT_TYPE,
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(body),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let created: ForumPostCreated = serde_json::from_value(body).unwrap();
    assert_eq!(created.thread.parent_id, Some(GALLERY));
    // A media channel takes posts without tags.
    assert!(created.thread.applied_tags.is_empty());
    let starter = created.message.unwrap();
    assert_eq!(starter.id, created.thread.id);
    assert_eq!(starter.attachments.len(), 1);
    let attachment = &starter.attachments[0];
    assert_eq!(attachment.filename, "paint.png");
    assert_eq!(attachment.description.as_deref(), Some("Red wall"));
    assert_eq!((attachment.width, attachment.height), (Some(48), Some(32)));
    let (_, content_type, bytes) = {
        let response = session.http.get(&attachment.url).send().await.unwrap();
        let status = response.status();
        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        (
            status,
            content_type,
            response.bytes().await.unwrap().to_vec(),
        )
    };
    assert_eq!(content_type, "image/png");
    assert_eq!(bytes, picture);
    session
        .next(|event| match event {
            GatewayEvent::MessageCreate(message) if message.id == starter.id => Some(()),
            _ => None,
        })
        .await;
}

#[tokio::test]
async fn create_post_tag_rules() {
    let session = Session::start("textchat").await;
    let post = |name: &str, tags: Vec<Snowflake>, content: &str| {
        json!({
            "name": name,
            "applied_tags": tags.iter().map(ToString::to_string).collect::<Vec<_>>(),
            "message": {"content": content},
        })
    };
    let path = format!("/channels/{IDEAS}/threads");

    // #ideas requires a tag (REQUIRE_TAG).
    let (status, body) = session
        .call(Method::POST, &path, Some(post("No tag", vec![], "hi")))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(codes(&body).0, "FORUM_TAG_REQUIRED");
    // A tag the forum does not have.
    let (status, body) = session
        .call(
            Method::POST,
            &path,
            Some(post("Odd tag", vec![Snowflake(42)], "hi")),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(codes(&body).0, "UNKNOWN_FORUM_TAG");
    // At most five tags (the schema's limit, checked before the forum's tags).
    let (status, body) = session
        .call(
            Method::POST,
            &path,
            Some(post("Many tags", vec![TAG_BUG; 6], "hi")),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(
        codes(&body),
        (
            "INVALID_FORM_BODY".to_owned(),
            Some("applied_tags".to_owned()),
            Some("INVALID_FORMAT".to_owned())
        )
    );
    // A title of 1 to 100 characters.
    let (status, body) = session
        .call(
            Method::POST,
            &path,
            Some(post(&"x".repeat(101), vec![TAG_BUG], "hi")),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(codes(&body).1.as_deref(), Some("name"));
    // An empty starter.
    let (status, body) = session
        .call(Method::POST, &path, Some(post("Empty", vec![TAG_BUG], "")))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(codes(&body).0, "CANNOT_SEND_EMPTY_MESSAGE");
    // A moderated tag: the user moderates the forum (MANAGE_THREADS), so it is accepted;
    // duplicates count once.
    let (status, body) = session
        .call(
            Method::POST,
            &path,
            Some(post(
                "Rules",
                vec![TAG_ANNOUNCEMENT, TAG_BUG, TAG_BUG],
                "Be kind.",
            )),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let created: ForumPostCreated = serde_json::from_value(body).unwrap();
    assert_eq!(created.thread.applied_tags, [TAG_ANNOUNCEMENT, TAG_BUG]);
    // Posts go only to forum and media channels through this body; a text channel wants a
    // thread `type`... and a message cannot be sent into the forum itself.
    let (status, body) = session
        .call(
            Method::POST,
            &format!("/channels/{IDEAS}/messages"),
            Some(json!({"content": "hello forum"})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(codes(&body).0, "INVALID_CHANNEL_TYPE");
}

#[tokio::test]
async fn thread_search_202_then_results_paged() {
    let session = Session::start("textchat").await;
    let search = |query: &str| format!("/channels/{IDEAS}/threads/search?{query}");

    // The first search of a channel finds the index still being built.
    let (status, body) = session.call(Method::GET, &search("limit=10"), None).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let ThreadSearchResponse::NotReady { retry_after_s } = serde_json::from_value(body).unwrap()
    else {
        panic!("202 is not-ready");
    };
    assert!(retry_after_s > 0.0);

    let results = |body: Value| match serde_json::from_value(body).unwrap() {
        ThreadSearchResponse::Results(results) => results,
        ThreadSearchResponse::NotReady { .. } => panic!("the index is ready now"),
    };
    let (status, body) = session.call(Method::GET, &search("limit=10"), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let first = results(body);
    assert_eq!(first.total_results, 30);
    assert_eq!(first.threads.len(), 10);
    assert!(first.has_more);
    // Newest activity first.
    let last_ids: Vec<Snowflake> = first
        .threads
        .iter()
        .map(|thread| thread.last_message_id.unwrap())
        .collect();
    assert!(last_ids.windows(2).all(|pair| pair[0] >= pair[1]));
    // The starter of each post, the user's memberships, and a member preview.
    assert_eq!(first.first_messages.len(), 10);
    for thread in &first.threads {
        assert!(
            first
                .first_messages
                .iter()
                .any(|message| message.id == thread.id)
        );
        assert!(!thread.member_ids_preview.is_empty());
    }
    assert!(
        first
            .members
            .iter()
            .all(|member| member.user_id == Some(ME))
    );

    let (_, body) = session
        .call(Method::GET, &search("limit=10&offset=20"), None)
        .await;
    let last = results(body);
    assert_eq!(last.threads.len(), 10);
    assert!(!last.has_more);

    // Filters: archived only, a name, a tag, and creation order.
    let (_, body) = session
        .call(Method::GET, &search("archived=true"), None)
        .await;
    let archived = results(body);
    assert_eq!(archived.total_results, 7);
    assert!(
        archived
            .threads
            .iter()
            .all(|thread| thread.thread_metadata.as_ref().unwrap().archived)
    );
    let (_, body) = session
        .call(Method::GET, &search("name=voice%20MESSAGES"), None)
        .await;
    let named = results(body);
    assert_eq!(named.threads.len(), 1);
    assert_eq!(named.threads[0].name.as_deref(), Some("Voice messages"));
    let (_, body) = session
        .call(
            Method::GET,
            &search(&format!("tag={TAG_ANNOUNCEMENT}")),
            None,
        )
        .await;
    let tagged = results(body);
    assert_eq!(tagged.threads.len(), 1);
    assert_eq!(tagged.threads[0].id, PINNED_POST);
    let (_, body) = session
        .call(
            Method::GET,
            &search(&format!(
                "tag={TAG_BUG}&tag={TAG_FEATURE}&tag_setting=match_all"
            )),
            None,
        )
        .await;
    let both = results(body);
    assert!(!both.threads.is_empty());
    assert!(both.threads.iter().all(|thread| {
        thread.applied_tags.contains(&TAG_BUG) && thread.applied_tags.contains(&TAG_FEATURE)
    }));
    let (_, body) = session
        .call(
            Method::GET,
            &search("sort_by=creation_time&sort_order=asc&limit=2"),
            None,
        )
        .await;
    let oldest = results(body);
    assert!(oldest.threads[0].id < oldest.threads[1].id);

    // The limits of the schema.
    let (status, body) = session.call(Method::GET, &search("limit=26"), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(codes(&body).1.as_deref(), Some("limit"));
}

#[tokio::test]
async fn thread_search_disabled_flag() {
    let session = Session::start("textchat_no_thread_search").await;
    let (status, body) = session
        .call(
            Method::GET,
            &format!("/channels/{IDEAS}/threads/search"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(codes(&body).0, "NOT_FOUND");
    // The archived list, the client's fallback, still answers.
    let archived: ArchivedThreads = session
        .get(&format!("/channels/{IDEAS}/threads/archived/public"))
        .await;
    assert_eq!(archived.threads.len(), 7);
}

#[tokio::test]
async fn post_data_owner_and_first_message() {
    let session = Session::start("textchat").await;
    let unknown = Snowflake(1);
    let (status, body) = session
        .call(
            Method::POST,
            &format!("/channels/{IDEAS}/post-data"),
            Some(json!({"thread_ids": [PINNED_POST.to_string(), JOINED_POST.to_string(), unknown.to_string()]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let data: PostData = serde_json::from_value(body).unwrap();
    assert_eq!(data.threads.len(), 3, "every requested id has an entry");
    let pinned = &data.threads[&PINNED_POST];
    assert_eq!(pinned.owner.as_ref().unwrap().user.id(), ADA);
    let first = pinned.first_message.as_ref().unwrap();
    assert_eq!(first.id, PINNED_POST);
    assert_eq!(first.channel_id, PINNED_POST);
    assert!(data.threads[&JOINED_POST].first_message.is_some());
    assert!(data.threads[&unknown].owner.is_none());
    assert!(data.threads[&unknown].first_message.is_none());

    // 1 to 100 ids.
    let many: Vec<String> = (1..=101).map(|id| id.to_string()).collect();
    let (status, body) = session
        .call(
            Method::POST,
            &format!("/channels/{IDEAS}/post-data"),
            Some(json!({"thread_ids": many})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(codes(&body).1.as_deref(), Some("thread_ids"));
    // Only forum and media channels have posts.
    let (status, body) = session
        .call(
            Method::POST,
            &format!("/channels/{GENERAL}/post-data"),
            Some(json!({"thread_ids": [PINNED_POST.to_string()]})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(codes(&body).0, "INVALID_CHANNEL_TYPE");
}

#[tokio::test]
async fn archived_public_paging() {
    let session = Session::start("textchat").await;
    let page = async |query: String| -> ArchivedThreads {
        session
            .get(&format!(
                "/channels/{IDEAS}/threads/archived/public?{query}"
            ))
            .await
    };
    let first = page("limit=3".to_owned()).await;
    assert_eq!(first.threads.len(), 3);
    assert!(first.has_more);
    let stamps: Vec<_> = first
        .threads
        .iter()
        .map(|thread| {
            thread
                .thread_metadata
                .as_ref()
                .unwrap()
                .archive_timestamp
                .unwrap()
        })
        .collect();
    assert!(
        stamps.windows(2).all(|pair| pair[0] > pair[1]),
        "newest first"
    );
    let before = stamps[2].to_string();
    let second = page(format!("limit=3&before={before}")).await;
    assert_eq!(second.threads.len(), 3);
    assert!(second.has_more);
    let last_before = second.threads[2]
        .thread_metadata
        .as_ref()
        .unwrap()
        .archive_timestamp
        .unwrap()
        .to_string();
    let third = page(format!("limit=3&before={last_before}")).await;
    assert_eq!(third.threads.len(), 1);
    assert!(!third.has_more);
    let all: BTreeSet<Snowflake> = [&first, &second, &third]
        .iter()
        .flat_map(|page| page.threads.iter().map(|thread| thread.id))
        .collect();
    assert_eq!(all.len(), 7);

    // The archived thread of #general, and the limits.
    let general: ArchivedThreads = session
        .get(&format!("/channels/{GENERAL}/threads/archived/public"))
        .await;
    assert_eq!(general.threads.len(), 1);
    assert_eq!(general.threads[0].id, OLD_BIKESHED);
    let (status, body) = session
        .call(
            Method::GET,
            &format!("/channels/{IDEAS}/threads/archived/public?limit=1"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(codes(&body).1.as_deref(), Some("limit"));
    // The private lists: none archived in this scenario.
    let private: ArchivedThreads = session
        .get(&format!("/channels/{GENERAL}/threads/archived/private"))
        .await;
    assert!(private.threads.is_empty());
    let mine: ArchivedThreads = session
        .get(&format!(
            "/channels/{GENERAL}/users/@me/threads/archived/private"
        ))
        .await;
    assert!(mine.threads.is_empty());
}

#[tokio::test]
async fn edit_and_delete_thread_events() {
    let mut session = Session::start("textchat").await;
    // Rename, retag and pin a post.
    let (status, body) = session
        .call(
            Method::PATCH,
            &format!("/channels/{JOINED_POST}"),
            Some(json!({
                "name": "Jump to unread (Alt+Shift+Up)",
                "applied_tags": [TAG_DESIGN.to_string()],
                "flags": 2,
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let edited: Channel = serde_json::from_value(body).unwrap();
    assert_eq!(
        edited.name.as_deref(),
        Some("Jump to unread (Alt+Shift+Up)")
    );
    assert_eq!(edited.applied_tags, [TAG_DESIGN]);
    assert!(edited.channel_flags().contains(ChannelFlags::PINNED));
    let update = session
        .next(|event| match event {
            GatewayEvent::ThreadUpdate(thread) if thread.id == JOINED_POST => Some(thread),
            _ => None,
        })
        .await;
    assert_eq!(update.name, edited.name);
    // One pinned post per forum: the old one lost its pin.
    let old: Channel = session.get(&format!("/channels/{PINNED_POST}")).await;
    assert!(!old.channel_flags().contains(ChannelFlags::PINNED));

    // Close and lock it.
    let (status, body) = session
        .call(
            Method::PATCH,
            &format!("/channels/{JOINED_POST}"),
            Some(json!({"archived": true, "locked": true})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let closed: Channel = serde_json::from_value(body).unwrap();
    let metadata = closed.thread_metadata.unwrap();
    assert!(metadata.archived && metadata.locked);
    // Bad values.
    let (status, body) = session
        .call(
            Method::PATCH,
            &format!("/channels/{JOINED_POST}"),
            Some(json!({"auto_archive_duration": 61})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    // Members: add linus, change the user's own settings, remove linus.
    let (status, _) = session
        .call(
            Method::PUT,
            &format!("/channels/{PRIVATE}/thread-members/{LINUS}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let added = session
        .next(|event| match event {
            GatewayEvent::ThreadMembersUpdate(update) => Some(update),
            _ => None,
        })
        .await;
    assert_eq!(added.id, PRIVATE);
    assert_eq!(added.member_count, 3);
    assert_eq!(added.added_members[0].user_id, Some(LINUS));
    let members: Vec<ThreadMember> = session
        .get(&format!("/channels/{PRIVATE}/thread-members"))
        .await;
    assert_eq!(members.len(), 3);
    let (status, body) = session
        .call(
            Method::PATCH,
            &format!("/channels/{PRIVATE}/thread-members/@me/settings"),
            Some(json!({"flags": 4, "muted": true})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mine: ThreadMember = serde_json::from_value(body).unwrap();
    assert_eq!((mine.flags, mine.muted), (4, true));
    session
        .next(|event| match event {
            GatewayEvent::ThreadMemberUpdate(member) if member.id == Some(PRIVATE) => Some(()),
            _ => None,
        })
        .await;
    let (status, _) = session
        .call(
            Method::DELETE,
            &format!("/channels/{PRIVATE}/thread-members/{LINUS}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let removed = session
        .next(|event| match event {
            GatewayEvent::ThreadMembersUpdate(update) => Some(update),
            _ => None,
        })
        .await;
    assert_eq!(removed.removed_member_ids, [LINUS]);

    // Delete the post: THREAD_DELETE, and it is gone.
    let (status, _) = session
        .call(Method::DELETE, &format!("/channels/{JOINED_POST}"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let deleted = session
        .next(|event| match event {
            GatewayEvent::ThreadDelete {
                id,
                parent_id,
                r#type,
                ..
            } => Some((id, parent_id, r#type)),
            _ => None,
        })
        .await;
    assert_eq!(
        deleted,
        (JOINED_POST, Some(IDEAS), ChannelType::PublicThread)
    );
    let (status, _) = session
        .call(Method::GET, &format!("/channels/{JOINED_POST}"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn crosspost_sets_flag() {
    let mut session = Session::start("textchat").await;
    let path = format!("/channels/{RELEASES}/messages/{UNPUBLISHED}/crosspost");
    let (status, body) = session.call(Method::POST, &path, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let published: Message = serde_json::from_value(body).unwrap();
    assert_eq!(published.id, UNPUBLISHED);
    assert_eq!(published.flags & 1, 1, "CROSSPOSTED");
    let update = session
        .next(|event| match event {
            GatewayEvent::MessageUpdate(update) if update.id == UNPUBLISHED => Some(update),
            _ => None,
        })
        .await;
    assert_eq!(update.flags.map(|flags| flags & 1), Some(1));

    // Once only; the already published one too.
    for message in [UNPUBLISHED, PUBLISHED] {
        let (status, body) = session
            .call(
                Method::POST,
                &format!("/channels/{RELEASES}/messages/{message}/crosspost"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(codes(&body).0, "MESSAGE_ALREADY_CROSSPOSTED");
    }
    // Only in announcement channels.
    let general = session.messages(GENERAL).await;
    let (status, body) = session
        .call(
            Method::POST,
            &format!("/channels/{GENERAL}/messages/{}/crosspost", general[0].id),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(codes(&body).0, "ANNOUNCEMENT_CHANNEL_REQUIRED");
}

#[tokio::test]
async fn follow_creates_system_message() {
    let mut session = Session::start("textchat").await;
    let (status, body) = session
        .call(
            Method::POST,
            &format!("/channels/{RELEASES}/followers"),
            Some(json!({"webhook_channel_id": GENERAL.to_string()})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let followed: FollowedChannel = serde_json::from_value(body).unwrap();
    assert_eq!(followed.channel_id, RELEASES);
    let notice = session
        .next(|event| match event {
            GatewayEvent::MessageCreate(message) if message.channel_id == GENERAL => Some(message),
            _ => None,
        })
        .await;
    assert_eq!(notice.r#type, MessageType::ChannelFollowAdd);
    assert_eq!(notice.content, "Forked #releases");
    let reference = notice.message_reference.as_ref().unwrap();
    assert_eq!(reference.channel_id, RELEASES);
    assert_eq!(reference.guild_id, Some(GUILD));
    // The notice names its source community.
    let source: CrosspostSource = session
        .get(&format!(
            "/channels/{GENERAL}/messages/{}/crosspost-source",
            notice.id
        ))
        .await;
    assert_eq!(source.guild.id, GUILD);
    assert_eq!(source.guild.name, "Forked");

    // Following twice, or into a channel that is not a text channel, is refused; only
    // announcement channels can be followed.
    let (status, _) = session
        .call(
            Method::POST,
            &format!("/channels/{RELEASES}/followers"),
            Some(json!({"webhook_channel_id": GENERAL.to_string()})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, body) = session
        .call(
            Method::POST,
            &format!("/channels/{RELEASES}/followers"),
            Some(json!({"webhook_channel_id": IDEAS.to_string()})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(codes(&body).0, "INVALID_FOLLOW_TARGET_CHANNEL");
    let (status, body) = session
        .call(
            Method::POST,
            &format!("/channels/{GENERAL}/followers"),
            Some(json!({"webhook_channel_id": GENERAL.to_string()})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(codes(&body).0, "ANNOUNCEMENT_CHANNEL_REQUIRED");
    // A message that is neither a copy nor a follow notice has no source.
    let (status, _) = session
        .call(
            Method::GET,
            &format!("/channels/{RELEASES}/messages/{PUBLISHED}/crosspost-source"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn purge_only_own_notes() {
    let mut session = Session::start("textchat").await;
    let (status, body) = session
        .call(
            Method::POST,
            &format!("/channels/{GENERAL}/messages/purge"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(codes(&body).0, "INVALID_CHANNEL_TYPE");
    assert_eq!(session.messages(NOTES).await.len(), 4);

    let (status, body) = session
        .call(
            Method::POST,
            &format!("/channels/{NOTES}/messages/purge"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let purged: PurgeResult = serde_json::from_value(body).unwrap();
    assert_eq!(purged.deleted_count, 4);
    let (channel, ids) = session
        .next(|event| match event {
            GatewayEvent::MessageDeleteBulk {
                channel_id, ids, ..
            } => Some((channel_id, ids)),
            _ => None,
        })
        .await;
    assert_eq!(channel, NOTES);
    assert_eq!(ids.len(), 4);
    assert!(session.messages(NOTES).await.is_empty());
}

#[tokio::test]
async fn thread_routes_404_without_feature_header() {
    let session = Session::start("textchat").await;
    let routes: Vec<(Method, String, Option<Value>)> = vec![
        (
            Method::GET,
            format!("/channels/{IDEAS}/threads/search"),
            None,
        ),
        (
            Method::POST,
            format!("/channels/{IDEAS}/post-data"),
            Some(json!({"thread_ids": [PINNED_POST.to_string()]})),
        ),
        (
            Method::POST,
            format!("/channels/{IDEAS}/threads"),
            Some(
                json!({"name": "x", "applied_tags": [TAG_BUG.to_string()], "message": {"content": "x"}}),
            ),
        ),
        (
            Method::GET,
            format!("/channels/{IDEAS}/threads/archived/public"),
            None,
        ),
        (
            Method::GET,
            format!("/channels/{PRIVATE}/thread-members"),
            None,
        ),
        (
            Method::PUT,
            format!("/channels/{OLD_BIKESHED}/thread-members/@me"),
            None,
        ),
        (
            Method::PATCH,
            format!("/channels/{PRIVATE}/thread-members/@me/settings"),
            Some(json!({"muted": true})),
        ),
    ];
    for (method, path, body) in routes {
        let (status, answer) = session
            .call_without_features(method.clone(), &path, body.clone())
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path}: {answer}");
        assert_eq!(codes(&answer).0, "NOT_FOUND", "{method} {path}");
        let (status, answer) = session.call(method.clone(), &path, body).await;
        assert_ne!(status, StatusCode::NOT_FOUND, "{method} {path}: {answer}");
    }
    // Threads and forums themselves are invisible to such a client.
    for channel in [PRIVATE, IDEAS] {
        let (status, _) = session
            .call_without_features(Method::GET, &format!("/channels/{channel}"), None)
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{channel}");
    }
    // A thread route on a DM channel is not a thread route at all.
    let (status, _) = session
        .call(
            Method::GET,
            &format!("/channels/{NOTES}/threads/archived/public"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn channel_type_fixtures_parse_with_proto_types() {
    let session = Session::start("textchat").await;
    for file in ["forum_posts.json", "media_posts.json", "channel_types.json"] {
        let path = fixtures().join("textchat").join(file);
        let value: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let threads: Vec<Channel> = serde_json::from_value(value["threads"].clone())
            .unwrap_or_else(|error| panic!("{file}: {error}"));
        let messages: Vec<Message> = serde_json::from_value(value["messages"].clone())
            .unwrap_or_else(|error| panic!("{file}: {error}"));
        assert!(!threads.is_empty() && !messages.is_empty(), "{file}");
        for thread in &threads {
            assert!(
                matches!(
                    thread.r#type,
                    ChannelType::PublicThread
                        | ChannelType::PrivateThread
                        | ChannelType::AnnouncementThread
                ),
                "{file}: {}",
                thread.id
            );
            assert!(thread.thread_metadata.is_some(), "{file}: {}", thread.id);
        }
    }
    let posts: Value = serde_json::from_str(
        &std::fs::read_to_string(fixtures().join("textchat/forum_posts.json")).unwrap(),
    )
    .unwrap();
    let posts: Vec<Channel> = serde_json::from_value(posts["threads"].clone()).unwrap();
    assert_eq!(posts.len(), 30);
    let count = |pick: fn(&Channel) -> bool| posts.iter().filter(|post| pick(post)).count();
    assert_eq!(
        count(|post| post.channel_flags().contains(ChannelFlags::PINNED)),
        1
    );
    assert_eq!(count(|post| post.member.is_some()), 3);
    assert_eq!(
        count(|post| post.thread_metadata.as_ref().unwrap().archived),
        7
    );

    // Each channel type as `GET /channels/{id}` answers it.
    let ideas: Channel = session.get(&format!("/channels/{IDEAS}")).await;
    assert_eq!(ideas.r#type, ChannelType::GuildForum);
    assert_eq!(ideas.available_tags.len(), 4);
    assert_eq!(
        ideas
            .available_tags
            .iter()
            .filter(|tag| tag.moderated)
            .count(),
        1
    );
    assert!(ideas.channel_flags().contains(ChannelFlags::REQUIRE_TAG));
    assert!(ideas.default_reaction_emoji.is_some());
    assert!(ideas.topic.is_some(), "the guidelines");
    let gallery: Channel = session.get(&format!("/channels/{GALLERY}")).await;
    assert_eq!(gallery.r#type, ChannelType::GuildMedia);
    assert!(
        gallery
            .channel_flags()
            .contains(ChannelFlags::HIDE_MEDIA_DOWNLOAD_OPTIONS)
    );
    let docs: Channel = session.get(&format!("/channels/{DOCS}")).await;
    assert_eq!(docs.r#type, ChannelType::GuildLink);
    let url = Url::parse(docs.url.as_deref().unwrap()).unwrap();
    assert_ne!(url.host_str(), session.server.instance_url.host_str());
    let notes: Channel = session.get(&format!("/channels/{NOTES}")).await;
    assert_eq!(notes.r#type, ChannelType::DmPersonalNotes);
    let thread: Channel = session
        .get(&format!("/channels/{ANNOUNCEMENT_THREAD}"))
        .await;
    assert_eq!(thread.r#type, ChannelType::AnnouncementThread);
    assert_eq!(thread.parent_id, Some(RELEASES));
    let private: Channel = session.get(&format!("/channels/{PRIVATE}")).await;
    assert_eq!(private.r#type, ChannelType::PrivateThread);
    assert_eq!(
        private.thread_metadata.as_ref().unwrap().invitable,
        Some(false)
    );
    // Messages of the other channels.
    let releases = session.messages(RELEASES).await;
    assert!(
        releases
            .iter()
            .any(|message| message.id == PUBLISHED && message.flags & 1 == 1)
    );
    assert!(
        releases
            .iter()
            .any(|message| message.id == UNPUBLISHED && message.flags & 1 == 0)
    );
    assert_eq!(session.messages(HANGOUT).await.len(), 3);
    assert_eq!(session.messages(PRIVATE).await.len(), 3);
    assert_eq!(session.messages(ANNOUNCEMENT_THREAD).await.len(), 3);
    // A media channel has posts, not messages.
    let (status, body) = session
        .call(Method::GET, &format!("/channels/{GALLERY}/messages"), None)
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(codes(&body).0, "INVALID_CHANNEL_TYPE");
    let unknown = Snowflake(7);
    let (status, _) = session
        .call(Method::GET, &format!("/channels/{unknown}"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// A post's reactions reach its card without opening it (#620): the starter that post data
/// and the thread search return carries the reactions on it, with the user's own marked.
#[tokio::test]
async fn post_starters_carry_their_reactions() {
    let session = Session::start("textchat").await;
    let party = "%F0%9F%8E%89";
    let (status, body) = session
        .call(
            Method::PUT,
            &format!("/channels/{JOINED_POST}/messages/{JOINED_POST}/reactions/{party}/@me"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let mine = |message: &Message| {
        message
            .reactions
            .iter()
            .find(|reaction| reaction.emoji.name == "🎉")
            .map(|reaction| (reaction.count, reaction.me))
    };

    let (status, body) = session
        .call(
            Method::POST,
            &format!("/channels/{IDEAS}/post-data"),
            Some(json!({"thread_ids": [JOINED_POST.to_string()]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let data: PostData = serde_json::from_value(body).unwrap();
    let first = data.threads[&JOINED_POST].first_message.as_ref().unwrap();
    assert_eq!(mine(first), Some((1, true)));

    // The search's starters too (the first answer is the index being built).
    let search = format!("/channels/{IDEAS}/threads/search?limit=25");
    let _ = session.call(Method::GET, &search, None).await;
    let (status, body) = session.call(Method::GET, &search, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ThreadSearchResponse::Results(results) = serde_json::from_value(body).unwrap() else {
        panic!("the index is ready now");
    };
    let first = results
        .first_messages
        .iter()
        .find(|message| message.id == JOINED_POST)
        .expect("the post's starter");
    assert_eq!(mine(first), Some((1, true)));
}
