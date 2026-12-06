//! The `dailyuse` scenario (Daily use plan, Task 26a): READY with notification settings, all
//! four relationship types, the 300-member guild "Big" and its passive updates; the user guild
//! settings, status, relationship, read-state and DM pin endpoints, and the presence a watcher
//! sees. REST goes through plain `reqwest` with the demo token, so each body is checked against
//! the `fluxer-proto` types the client reads; events come through the real gateway client.
//! Nothing here leaves the loopback interface.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fluxer_api::ApiClient;
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevServer};
use fluxer_gateway::{
    Compression, Connection, ConnectionEvent, FrameDirection, FrameTap, GatewayMachine,
};
use fluxer_proto::gateway::voice::{
    GatewayError, GatewayErrorCode, VoiceState, VoiceStateUpdateParams,
};
use fluxer_proto::gateway::{ClientProperties, GuildSubscription, LazyRequest, PresenceUpdate};
use fluxer_proto::models::{
    Guild, InviteMetadata, InviteResponse, InviteType, MessageNotifications, ReadStatesAck,
    Relationship, RelationshipType, ReportFlow, ReportOutcomeType, ReportResponse, ReportStep,
    ReportSubmission, UserGuildSettings, UserNote, UserNotes, UserProfileResponse,
};
use fluxer_proto::{
    ChannelType, Envelope, GatewayEvent, LoginRequest, LoginResponse, Message, Opcode, Permissions,
    ReadyPayload, Snowflake, UserStatus,
};
use reqwest::header::AUTHORIZATION;
use reqwest::{Method, StatusCode};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const RELAY: Snowflake = Snowflake(1_554_240_000_000_000_003);
const GRACE: Snowflake = Snowflake(1_554_240_000_000_000_004);
const HEDY: Snowflake = Snowflake(1_554_240_000_000_000_005);
const MALLORY: Snowflake = Snowflake(1_554_240_000_000_000_006);
const LINUS: Snowflake = Snowflake(1_554_240_000_000_000_007);
const NOVA: Snowflake = Snowflake(1_554_240_000_000_000_008);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const ANNOUNCEMENTS: Snowflake = Snowflake(1_554_245_923_565_993_987);
const RELEASES: Snowflake = Snowflake(1_554_245_923_565_993_990);
const GALLERY: Snowflake = Snowflake(1_554_245_923_565_993_992);
const QUIET_CORNER: Snowflake = Snowflake(1_554_245_919_271_026_689);
const OFF_TOPIC: Snowflake = Snowflake(1_554_245_923_565_993_995);
const ARCHIVE: Snowflake = Snowflake(1_554_245_919_271_026_690);
const SMALL_ROOM: Snowflake = Snowflake(1_554_245_923_565_993_997);
const DM_ADA: Snowflake = Snowflake(1_554_246_065_299_914_752);
const GROUP_DM: Snowflake = Snowflake(1_554_246_065_299_914_760);
const BIG: Snowflake = Snowflake(1_554_245_914_976_059_400);
/// Big's text channels: #lobby, #chatter, #help.
const BIG_CHANNELS: [Snowflake; 3] = [
    Snowflake(1_554_245_923_565_994_000),
    Snowflake(1_554_245_923_565_994_001),
    Snowflake(1_554_245_923_565_994_002),
];
/// `SEND_MESSAGES`.
const SEND_MESSAGES: u64 = 1 << 11;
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
        .with_seed(11)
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

    /// A JSON call: the status and the body (`Null` when empty).
    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut request = self
            .http
            .request(method, format!("{}api/v1{path}", self.server.instance_url))
            .header(AUTHORIZATION, &self.token);
        if let Some(body) = body {
            request = request.json(&body);
        }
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

    /// Every dispatch up to and including the first `USER_SETTINGS_UPDATE`, which a settings
    /// PATCH sent after the calls under test causes: what came before it came in between.
    async fn until_settings_echo(&mut self) -> Vec<GatewayEvent> {
        let (status, _) = self
            .call(
                Method::PATCH,
                "/users/@me/settings",
                Some(json!({"theme": "dark"})),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        let mut seen = Vec::new();
        self.next(|event| {
            let done = matches!(event, GatewayEvent::UserSettingsUpdate(_));
            seen.push(event);
            done.then_some(())
        })
        .await;
        seen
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

fn code(body: &Value) -> &str {
    body["code"].as_str().unwrap_or_default()
}

fn relationship(ready: &ReadyPayload, user: Snowflake) -> Option<RelationshipType> {
    ready
        .relationships
        .iter()
        .find(|relationship| relationship.id == user)
        .map(|relationship| relationship.r#type)
}

#[tokio::test]
async fn ready_parses_with_proto_types() {
    let session = Session::start("dailyuse").await;
    let ready = &session.ready;

    // Notification settings: Forked's overrides and the DM scope.
    assert_eq!(ready.user_guild_settings.len(), 2);
    let forked = ready
        .user_guild_settings
        .iter()
        .find(|settings| settings.guild_id == Some(FORKED))
        .expect("Forked's settings");
    let releases = &forked.channel_overrides[&RELEASES];
    assert!(releases.muted && releases.mute_config.is_none());
    let quiet = &forked.channel_overrides[&QUIET_CORNER];
    assert!(quiet.muted);
    let mute = quiet.mute_config.expect("a timed mute");
    assert_eq!(mute.selected_time_window, 900_000);
    let end = mute.end_time.expect("an end time");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let left = end.unix_millis() - i64::try_from(now).unwrap();
    assert!(
        (100_000..=125_000).contains(&left),
        "the category mute ends two minutes after the server started, not {left} ms from now"
    );
    assert!(forked.channel_overrides[&ARCHIVE].collapsed);
    assert_eq!(
        forked.channel_overrides[&GALLERY].message_notifications,
        MessageNotifications::OnlyMentions
    );
    let dms = ready
        .user_guild_settings
        .iter()
        .find(|settings| settings.guild_id.is_none())
        .expect("the DM scope");
    assert!(dms.channel_overrides[&GROUP_DM].muted);

    // Relationships of all four types.
    for (user, kind) in [
        (ADA, RelationshipType::Friend),
        (MALLORY, RelationshipType::Blocked),
        (HEDY, RelationshipType::IncomingRequest),
        (NOVA, RelationshipType::OutgoingRequest),
    ] {
        assert_eq!(relationship(ready, user), Some(kind), "{user}");
    }

    // Forked: the small voice room, full, and the read-only channel.
    let guild = ready.guilds.iter().find(|g| g.id == FORKED).unwrap();
    let small = guild.channels.iter().find(|c| c.id == SMALL_ROOM).unwrap();
    assert_eq!(small.r#type, ChannelType::GuildVoice);
    assert_eq!(small.user_limit, Some(2));
    let mut in_room: Vec<Snowflake> = guild
        .voice_states
        .iter()
        .filter(|state| state.channel_id == Some(SMALL_ROOM))
        .map(|state| state.user_id)
        .collect();
    in_room.sort();
    assert_eq!(in_room, vec![GRACE, LINUS]);
    let announcements = guild
        .channels
        .iter()
        .find(|c| c.id == ANNOUNCEMENTS)
        .unwrap();
    assert!(announcements.permission_overwrites.iter().any(|overwrite| {
        overwrite.id == FORKED
            && overwrite
                .deny
                .contains(Permissions::from_bits_retain(SEND_MESSAGES))
    }));
    assert!(guild.channels.iter().any(|c| c.id == OFF_TOPIC));

    // Big: 300 members, only the user's own in READY.
    let big = ready.guilds.iter().find(|g| g.id == BIG).expect("Big");
    assert_eq!(big.member_count, 300);
    assert!(big.members.iter().all(|member| member.user.id() == ME));

    // #general's history: three invite links on this server, a mention, a blocked author.
    let (status, body) = session
        .call(
            Method::GET,
            &format!("/channels/{GENERAL}/messages?limit=20"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let messages: Vec<Message> = serde_json::from_value(body).unwrap();
    let invite_base = format!("{}invite/", session.server.instance_url);
    for code in ["forked", "oldparty", "w33kend"] {
        let link = format!("{invite_base}{code}");
        assert!(
            messages.iter().any(|m| m.content.contains(&link)),
            "no message links {link}"
        );
    }
    assert!(
        messages
            .iter()
            .any(|m| m.author.id == LINUS && m.mentions.iter().any(|u| u.id == ME))
    );
    assert!(messages.iter().filter(|m| m.author.id == MALLORY).count() >= 3);
}

#[tokio::test]
async fn guild_settings_patch_echoes_update() {
    let mut session = Session::start("dailyuse").await;

    let (status, body) = session
        .call(
            Method::PATCH,
            &format!("/users/@me/guilds/{FORKED}/settings"),
            Some(json!({"muted": true, "mute_config": {"end_time": null, "selected_time_window": -1}})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let answer: UserGuildSettings = serde_json::from_value(body).unwrap();
    assert_eq!(answer.guild_id, Some(FORKED));
    assert!(answer.muted);
    assert_eq!(answer.mute_config.map(|m| m.end_time), Some(None));
    // Scalars are partial: the overrides are untouched, the version bumped.
    assert_eq!(answer.channel_overrides.len(), 4);
    assert_eq!(answer.version, Some(4));
    let echoed = session
        .next(|event| match event {
            GatewayEvent::UserGuildSettingsUpdate(settings) => Some(settings),
            _ => None,
        })
        .await;
    assert_eq!(echoed, answer);

    // The DM scope: `@me`, `guild_id: null`.
    let (status, body) = session
        .call(
            Method::PATCH,
            "/users/@me/guilds/@me/settings",
            Some(json!({"suppress_everyone": true})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let answer: UserGuildSettings = serde_json::from_value(body).unwrap();
    assert_eq!(answer.guild_id, None);
    assert!(answer.suppress_everyone);
    assert!(answer.channel_overrides[&GROUP_DM].muted);
    let echoed = session
        .next(|event| match event {
            GatewayEvent::UserGuildSettingsUpdate(settings) => Some(settings),
            _ => None,
        })
        .await;
    assert_eq!(echoed.guild_id, None);

    // A guild without settings starts from the server's defaults.
    let (status, body) = session
        .call(
            Method::PATCH,
            &format!("/users/@me/guilds/{BIG}/settings"),
            Some(json!({"hide_muted_channels": true})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["message_notifications"], 3);
    assert_eq!(body["mobile_push"], true);
    assert_eq!(body["channel_overrides"], Value::Null);
    assert_eq!(body["version"], 1);

    // A body the schema refuses.
    let (status, body) = session
        .call(
            Method::PATCH,
            &format!("/users/@me/guilds/{FORKED}/settings"),
            Some(json!({"muted": "yes"})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(code(&body), "INVALID_FORM_BODY");

    // Later READYs carry the settings as they are now.
    let again = Session::start_on(&session.server).await;
    let forked = again
        .user_guild_settings
        .iter()
        .find(|settings| settings.guild_id == Some(FORKED))
        .unwrap();
    assert!(forked.muted);
}

impl Session {
    /// READY of a second gateway session on the same server.
    async fn start_on(server: &DevServer) -> Box<ReadyPayload> {
        let api = ApiClient::new(server.instance_url.clone(), Uuid::nil());
        let LoginResponse::Ok(session) = api
            .login(&LoginRequest {
                login: DEMO_LOGIN.to_owned(),
                password: DEMO_PASSWORD.to_owned(),
            })
            .await
            .unwrap()
        else {
            panic!("the demo login asked for MFA");
        };
        let gateway_url = Url::parse(&api.discover().await.unwrap().endpoints.gateway).unwrap();
        let machine = GatewayMachine::new(
            SecretString::from(session.token),
            ClientProperties::default(),
        )
        .with_seed(12);
        let mut gateway = Connection::connect(gateway_url, machine).await.unwrap();
        loop {
            if let GatewayEvent::Ready(ready) = next_dispatch(&mut gateway).await {
                return ready;
            }
        }
    }
}

#[tokio::test]
async fn override_map_replaced_whole() {
    let mut session = Session::start("dailyuse").await;
    let path = format!("/users/@me/guilds/{FORKED}/settings");

    // The map sent replaces the stored one: the other overrides are gone.
    let (status, body) = session
        .call(
            Method::PATCH,
            &path,
            Some(json!({"channel_overrides": {
                OFF_TOPIC.to_string(): {
                    "collapsed": false,
                    "message_notifications": 2,
                    "muted": false,
                    "mute_config": null,
                },
            }})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let answer: UserGuildSettings = serde_json::from_value(body).unwrap();
    assert_eq!(
        answer.channel_overrides.keys().copied().collect::<Vec<_>>(),
        vec![OFF_TOPIC]
    );
    assert_eq!(
        answer.channel_overrides[&OFF_TOPIC].message_notifications,
        MessageNotifications::NoMessages
    );
    // Scalars not sent are kept.
    assert!(!answer.muted);
    assert_eq!(
        answer.message_notifications,
        MessageNotifications::AllMessages
    );
    let echoed = session
        .next(|event| match event {
            GatewayEvent::UserGuildSettingsUpdate(settings) => Some(settings),
            _ => None,
        })
        .await;
    assert_eq!(echoed.channel_overrides, answer.channel_overrides);

    // `null` clears the map, written back as `null`.
    let (status, body) = session
        .call(
            Method::PATCH,
            &path,
            Some(json!({"channel_overrides": null})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["channel_overrides"], Value::Null);

    // An override the schema refuses refuses the whole write.
    let (status, body) = session
        .call(
            Method::PATCH,
            &path,
            Some(json!({"channel_overrides": {"not-an-id": {"muted": true}}})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn op3_recorded_and_echoed() {
    let mut session = Session::start("dailyuse").await;
    let watch = session.server.presence();
    let mut watcher = watch.subscribe();

    let presence = PresenceUpdate {
        status: UserStatus::Dnd,
        afk: false,
        mobile: false,
        custom_status: None,
        activities: None,
    };
    session.gateway.send(Envelope::presence_update(&presence));
    let seen = tokio::time::timeout(STEP, watcher.recv())
        .await
        .expect("no PRESENCE_UPDATE for the watcher")
        .unwrap();
    let typed: GatewayEvent = GatewayEvent::from_dispatch("PRESENCE_UPDATE", seen.clone()).unwrap();
    let GatewayEvent::PresenceUpdate(typed) = typed else {
        panic!("not a presence");
    };
    assert_eq!(typed.user.id(), ME);
    assert_eq!(typed.status, UserStatus::Dnd);
    assert_eq!(watch.ops().len(), 1);
    assert_eq!(watch.ops()[0]["status"], "dnd");

    // The same presence again is recorded but not published twice.
    session.gateway.send(Envelope::presence_update(&presence));
    // Invisible shows as offline, without the custom status.
    session
        .gateway
        .send(Envelope::presence_update(&PresenceUpdate {
            status: UserStatus::Invisible,
            ..presence.clone()
        }));
    let seen = tokio::time::timeout(STEP, watcher.recv())
        .await
        .expect("no PRESENCE_UPDATE for invisible")
        .unwrap();
    assert_eq!(seen["status"], "offline");
    assert_eq!(seen["custom_status"], Value::Null);
    assert_eq!(watch.ops().len(), 3);
    assert_eq!(watch.published().len(), 2);

    // A custom status set in the settings: USER_SETTINGS_UPDATE to the user's sessions, the
    // new presence to the watcher.
    session
        .gateway
        .send(Envelope::presence_update(&PresenceUpdate {
            status: UserStatus::Online,
            ..presence
        }));
    let seen = tokio::time::timeout(STEP, watcher.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(seen["status"], "online");
    let (status, body) = session
        .call(
            Method::PATCH,
            "/users/@me/settings",
            Some(json!({"custom_status": {"text": "heads down", "emoji_name": "🍜"}})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let settings = session
        .next(|event| match event {
            GatewayEvent::UserSettingsUpdate(settings) => Some(settings),
            _ => None,
        })
        .await;
    assert_eq!(
        settings.custom_status().and_then(|status| status.text),
        Some("heads down".to_owned())
    );
    let seen = tokio::time::timeout(STEP, watcher.recv())
        .await
        .expect("no PRESENCE_UPDATE for the custom status")
        .unwrap();
    assert_eq!(seen["custom_status"]["text"], "heads down");
    assert_eq!(seen["status"], "online");

    // A status set in the settings.
    let (status, _) = session
        .call(
            Method::PATCH,
            "/users/@me/settings",
            Some(json!({"status": "idle"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let seen = tokio::time::timeout(STEP, watcher.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(seen["status"], "idle");
}

#[tokio::test]
async fn relationship_verbs_emit_events() {
    let mut session = Session::start("dailyuse").await;
    let added = |event: GatewayEvent| match event {
        GatewayEvent::RelationshipAdd(relationship) => Some(relationship),
        _ => None,
    };
    let updated = |event: GatewayEvent| match event {
        GatewayEvent::RelationshipUpdate(relationship) => Some(relationship),
        _ => None,
    };
    let removed = |event: GatewayEvent| match event {
        GatewayEvent::RelationshipRemove { id, .. } => Some(id),
        _ => None,
    };

    // By tag, to a member of Big: an outgoing request.
    let (status, body) = session
        .call(
            Method::POST,
            "/users/@me/relationships",
            Some(json!({"username": "ash1", "discriminator": "0000"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let request: Relationship = serde_json::from_value(body).unwrap();
    assert_eq!(request.r#type, RelationshipType::OutgoingRequest);
    assert_eq!(
        request.user.as_ref().map(|u| u.username.as_str()),
        Some("ash1")
    );
    let event = session.next(added).await;
    assert_eq!(event.id, request.id);

    // By id: a bot refuses, oneself is refused.
    let (status, body) = session
        .call(
            Method::POST,
            &format!("/users/@me/relationships/{RELAY}"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(code(&body), "FRIEND_REQUEST_BLOCKED");
    let (status, body) = session
        .call(
            Method::POST,
            &format!("/users/@me/relationships/{ME}"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(code(&body), "CANNOT_SEND_FRIEND_REQUEST_TO_SELF");
    // To a blocked user.
    let (status, body) = session
        .call(
            Method::POST,
            &format!("/users/@me/relationships/{MALLORY}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(code(&body), "CANNOT_SEND_FRIEND_REQUEST_TO_BLOCKED_USER");

    // Accept hedy's request (PUT, no body): RELATIONSHIP_UPDATE, a friend.
    let (status, body) = session
        .call(
            Method::PUT,
            &format!("/users/@me/relationships/{HEDY}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["type"], 1);
    let event = session.next(updated).await;
    assert_eq!((event.id, event.r#type), (HEDY, RelationshipType::Friend));
    // Accepting what is not an incoming request.
    let (status, body) = session
        .call(
            Method::PUT,
            &format!("/users/@me/relationships/{NOVA}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(code(&body), "UNKNOWN_USER");

    // A friend nickname.
    let (status, body) = session
        .call(
            Method::PATCH,
            &format!("/users/@me/relationships/{HEDY}"),
            Some(json!({"nickname": "Hedy L."})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let event = session.next(updated).await;
    assert_eq!(event.nickname.as_deref(), Some("Hedy L."));
    let (status, _) = session
        .call(
            Method::PATCH,
            &format!("/users/@me/relationships/{NOVA}"),
            Some(json!({"nickname": "N"})),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Block a friend: RELATIONSHIP_ADD with type 2.
    let (status, body) = session
        .call(
            Method::PUT,
            &format!("/users/@me/relationships/{ADA}"),
            Some(json!({"type": 2})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let event = session.next(added).await;
    assert_eq!((event.id, event.r#type), (ADA, RelationshipType::Blocked));

    // Unblock, cancel: RELATIONSHIP_REMOVE with only the id.
    for user in [MALLORY, NOVA] {
        let (status, body) = session
            .call(
                Method::DELETE,
                &format!("/users/@me/relationships/{user}"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
        assert_eq!(session.next(removed).await, user);
    }
    let (status, body) = session
        .call(
            Method::DELETE,
            &format!("/users/@me/relationships/{MALLORY}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(code(&body), "UNKNOWN_USER");

    // The list says the same.
    let (status, body) = session
        .call(Method::GET, "/users/@me/relationships", None)
        .await;
    assert_eq!(status, StatusCode::OK);
    let list: Vec<Relationship> = serde_json::from_value(body).unwrap();
    let kind = |user| list.iter().find(|r| r.id == user).map(|r| r.r#type);
    assert_eq!(kind(ADA), Some(RelationshipType::Blocked));
    assert_eq!(kind(HEDY), Some(RelationshipType::Friend));
    assert_eq!(kind(MALLORY), None);
    assert_eq!(kind(NOVA), None);
}

#[tokio::test]
async fn unknown_tag_error_code() {
    let session = Session::start("dailyuse").await;
    for (body, status, expected) in [
        (
            json!({"username": "nova", "discriminator": "9999"}),
            StatusCode::BAD_REQUEST,
            "NO_USERS_WITH_FLUXERTAG_EXIST",
        ),
        (
            json!({"username": "nova"}),
            StatusCode::BAD_REQUEST,
            "DISCRIMINATOR_REQUIRED",
        ),
        (
            json!({"username": "ada", "discriminator": "0000"}),
            StatusCode::BAD_REQUEST,
            "ALREADY_FRIENDS",
        ),
        (
            json!({"discriminator": "0000"}),
            StatusCode::BAD_REQUEST,
            "INVALID_FORM_BODY",
        ),
    ] {
        let (got, answer) = session
            .call(Method::POST, "/users/@me/relationships", Some(body.clone()))
            .await;
        assert_eq!(got, status, "{body}: {answer}");
        assert_eq!(code(&answer), expected, "{body}");
    }
    // The tag of an outgoing request answers the request as it is.
    let (status, body) = session
        .call(
            Method::POST,
            "/users/@me/relationships",
            Some(json!({"username": "nova", "discriminator": "0042"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["type"], 4);
}

#[tokio::test]
async fn passive_updates_until_active() {
    let mut session = Session::start("dailyuse").await;

    // Not active: a member of Big posts, the session gets a PASSIVE_UPDATES, not the message.
    session.server.passive_tick();
    let mut passive = None;
    for event in session.until_settings_echo().await {
        match event {
            GatewayEvent::PassiveUpdates(update) => passive = Some(update),
            GatewayEvent::MessageCreate(message) => {
                assert!(
                    !BIG_CHANNELS.contains(&message.channel_id),
                    "a passive guild's message arrived"
                );
            }
            _ => {}
        }
    }
    let passive = passive.expect("no PASSIVE_UPDATES while Big is passive");
    assert_eq!(passive.guild_id, BIG);
    assert!(!passive.channels.is_empty());
    let channel = *passive.channels.keys().next().unwrap();
    let newest = passive.channels[&channel];
    // What it names is in the channel's history.
    let (status, body) = session
        .call(
            Method::GET,
            &format!("/channels/{channel}/messages?limit=1"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body[0]["id"], newest.to_string());

    // A second tick only names what changed since.
    session.server.passive_tick();
    let updates: Vec<_> = session
        .until_settings_echo()
        .await
        .into_iter()
        .filter_map(|event| match event {
            GatewayEvent::PassiveUpdates(update) => Some(update),
            _ => None,
        })
        .collect();
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].channels.len(), 1);

    // Active: the messages arrive, the passive updates stop.
    session.gateway.send(
        LazyRequest::guild(
            BIG,
            GuildSubscription {
                active: Some(true),
                ..GuildSubscription::default()
            },
        )
        .into_envelope(),
    );
    // Op 14 is handled before the PATCH that follows it reaches the session.
    let _ = session.until_settings_echo().await;
    session.server.passive_tick();
    let events = session.until_settings_echo().await;
    assert!(
        events
            .iter()
            .any(|event| matches!(event, GatewayEvent::MessageCreate(m) if BIG_CHANNELS.contains(&m.channel_id)))
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, GatewayEvent::PassiveUpdates(_)))
    );
}

#[tokio::test]
async fn legacy_ack_flag_404() {
    let body = json!({"read_states": [{"channel_id": GENERAL.to_string(), "message_id": "1554250503313948672", "manual": true, "mention_count": 1}]});

    let legacy = Session::start("dailyuse_legacy_ack").await;
    let (status, _) = legacy
        .call(Method::POST, "/read-states/ack", Some(body.clone()))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // The per-message ack still answers.
    let (status, _) = legacy
        .call(
            Method::POST,
            &format!("/channels/{GENERAL}/messages/1554250503313948672/ack"),
            Some(json!({"manual": true, "mention_count": 1})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    drop(legacy);

    // Without the flag: the read states after the write, and MESSAGE_ACK.
    let mut session = Session::start("dailyuse").await;
    let (status, answer) = session
        .call(Method::POST, "/read-states/ack", Some(body))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let states: Vec<fluxer_proto::models::ReadState> =
        serde_json::from_value(answer["read_states"].clone()).unwrap();
    assert_eq!(states.len(), 1);
    assert_eq!(states[0].id, GENERAL);
    assert_eq!(states[0].mention_count, 1);
    assert_eq!(
        states[0].last_message_id,
        Some(Snowflake(1_554_250_503_313_948_672))
    );
    let (channel, mentions) = session
        .next(|event| match event {
            GatewayEvent::MessageAck {
                channel_id,
                mention_count,
                ..
            } => Some((channel_id, mention_count)),
            _ => None,
        })
        .await;
    assert_eq!((channel, mentions), (GENERAL, 1));

    // Refused like the schema refuses: none, more than 100, an unknown channel.
    let empty = ReadStatesAck::default();
    let (status, answer) = session
        .call(
            Method::POST,
            "/read-states/ack",
            Some(serde_json::to_value(&empty).unwrap()),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(code(&answer), "INVALID_FORM_BODY");
    let many: Vec<Value> = (0..101)
        .map(|_| json!({"channel_id": GENERAL.to_string(), "message_id": "1"}))
        .collect();
    let (status, _) = session
        .call(
            Method::POST,
            "/read-states/ack",
            Some(json!({"read_states": many})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, answer) = session
        .call(
            Method::POST,
            "/read-states/ack",
            Some(json!({"read_states": [{"channel_id": "42", "message_id": "1"}]})),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(code(&answer), "UNKNOWN_CHANNEL");
}

#[tokio::test]
async fn dm_pin_emits_pinned_dms_update() {
    let mut session = Session::start("dailyuse").await;
    assert_eq!(session.ready.pinned_dms, vec![DM_ADA]);

    let (status, body) = session
        .call(
            Method::PUT,
            &format!("/users/@me/channels/{GROUP_DM}/pin"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let pinned = session
        .next(|event| match event {
            GatewayEvent::Unknown { name, payload } if name == "USER_PINNED_DMS_UPDATE" => {
                Some(payload)
            }
            _ => None,
        })
        .await;
    assert_eq!(pinned, json!([DM_ADA.to_string(), GROUP_DM.to_string()]));

    let (status, _) = session
        .call(
            Method::DELETE,
            &format!("/users/@me/channels/{DM_ADA}/pin"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let pinned = session
        .next(|event| match event {
            GatewayEvent::Unknown { name, payload } if name == "USER_PINNED_DMS_UPDATE" => {
                Some(payload)
            }
            _ => None,
        })
        .await;
    assert_eq!(pinned, json!([GROUP_DM.to_string()]));

    // Only DMs and group DMs.
    let (status, body) = session
        .call(
            Method::PUT,
            &format!("/users/@me/channels/{GENERAL}/pin"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(code(&body), "INVALID_FORM_BODY");

    // Later READYs carry the pins.
    let again = Session::start_on(&session.server).await;
    assert_eq!(again.pinned_dms, vec![GROUP_DM]);
}

// ---- Daily use 26b: invites, guilds, member voice, reports, profiles, notes -------------------

/// The voice channel "Hangout" of Forked (no user limit).
const HANGOUT: Snowflake = Snowflake(1_554_245_923_565_993_994);
/// "Lounge": a guild the user is not in, joined through the invite `lounge`.
const LOUNGE: Snowflake = Snowflake(1_554_245_914_976_059_410);
/// Lounge's #welcome, where its invite lands.
const LOUNGE_WELCOME: Snowflake = Snowflake(1_554_245_923_565_994_010);
/// A member of Big (its owner, "ash1").
const BIG_OWNER: Snowflake = Snowflake(1_554_240_000_000_001_000);
/// `MUTE_MEMBERS | DEAFEN_MEMBERS | MOVE_MEMBERS`.
const VOICE_MODERATION: u64 = (1 << 22) | (1 << 23) | (1 << 24);

/// A plain request without the token.
async fn anonymous(session: &Session, method: Method, path: &str) -> (StatusCode, Value) {
    let response = session
        .http
        .request(
            method,
            format!("{}api/v1{path}", session.server.instance_url),
        )
        .send()
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.bytes().await.unwrap();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, body)
}

/// The `VOICE_STATE_UPDATE` of `user` that `pick` accepts.
async fn voice_state_of(session: &mut Session, user: Snowflake) -> VoiceState {
    session
        .next(|event| match event {
            GatewayEvent::VoiceStateUpdate(state) if state.user_id == user => Some(*state),
            _ => None,
        })
        .await
}

#[tokio::test]
async fn invite_get_no_auth_and_accept_emits_guild_create() {
    let mut session = Session::start("dailyuse").await;
    assert!(
        session.ready.guilds.iter().all(|guild| guild.id != LOUNGE),
        "the user is not in Lounge yet"
    );

    // Looking an invite up needs no token.
    let (status, body) = anonymous(&session, Method::GET, "/invites/lounge").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let invite: InviteResponse = serde_json::from_value(body).unwrap();
    assert_eq!(invite.r#type, InviteType::Guild);
    let guild = invite
        .guild
        .as_ref()
        .expect("a guild invite names its guild");
    assert_eq!((guild.id, guild.name.as_str()), (LOUNGE, "Lounge"));
    assert_eq!(invite.channel.id, LOUNGE_WELCOME);
    assert_eq!(invite.member_count, 12);
    assert_eq!(invite.presence_count, Some(4));
    assert_eq!(invite.inviter.as_ref().map(|user| user.id), Some(ADA));

    // The three links of #general: a guild the user is in, an unknown code, a group DM.
    let (status, body) = anonymous(&session, Method::GET, "/invites/forked").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let forked: InviteResponse = serde_json::from_value(body).unwrap();
    assert_eq!(forked.guild.map(|guild| guild.id), Some(FORKED));
    assert_eq!(forked.channel.id, GENERAL);
    let (status, body) = anonymous(&session, Method::GET, "/invites/oldparty").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(code(&body), "UNKNOWN_INVITE");
    let (status, body) = anonymous(&session, Method::GET, "/invites/w33kend").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let group: InviteResponse = serde_json::from_value(body).unwrap();
    assert_eq!(group.r#type, InviteType::GroupDm);
    assert_eq!(group.channel.id, GROUP_DM);
    assert!(group.guild.is_none() && group.presence_count.is_none());

    // Accepting needs the token.
    let (status, _) = anonymous(&session, Method::POST, "/invites/lounge").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, body) = session
        .call(Method::POST, "/invites/lounge", Some(json!({})))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let accepted: InviteResponse = serde_json::from_value(body).unwrap();
    assert_eq!(accepted.code, "lounge");
    let joined = session
        .next(|event| match event {
            GatewayEvent::GuildCreate(guild) if guild.id == LOUNGE => Some(guild),
            _ => None,
        })
        .await;
    assert!(joined.channels.iter().any(|c| c.id == LOUNGE_WELCOME));
    assert!(joined.members.iter().any(|member| member.user.id() == ME));
    // A guild the user is already in: the invite comes back and nothing is dispatched.
    let (status, body) = session
        .call(Method::POST, "/invites/forked", Some(json!({})))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let events = session.until_settings_echo().await;
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, GatewayEvent::GuildCreate(_))),
        "{events:?}"
    );
    // Later READYs have the joined guild.
    let again = Session::start_on(&session.server).await;
    assert!(again.guilds.iter().any(|guild| guild.id == LOUNGE));

    // Creating an invite: the modal's defaults, then the same one again unless `unique`.
    let create = json!({"max_age": 604_800, "max_uses": 0, "temporary": false});
    let (status, body) = session
        .call(
            Method::POST,
            &format!("/channels/{GENERAL}/invites"),
            Some(create.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let created: InviteMetadata = serde_json::from_value(body).unwrap();
    assert_eq!(created.max_age, Some(604_800));
    assert_eq!((created.uses, created.max_uses), (0, 0));
    assert!(created.invite.expires_at.is_some());
    assert_eq!(
        created.invite.inviter.as_ref().map(|user| user.id),
        Some(ME)
    );
    let (_, body) = session
        .call(
            Method::POST,
            &format!("/channels/{GENERAL}/invites"),
            Some(create),
        )
        .await;
    let reused: InviteMetadata = serde_json::from_value(body).unwrap();
    assert_eq!(reused.invite.code, created.invite.code);
    let (_, body) = session
        .call(
            Method::POST,
            &format!("/channels/{GENERAL}/invites"),
            Some(json!({"max_age": 0, "unique": true})),
        )
        .await;
    let forever: InviteMetadata = serde_json::from_value(body).unwrap();
    assert_ne!(forever.invite.code, created.invite.code);
    assert!(forever.invite.expires_at.is_none());
    let (status, body) = anonymous(
        &session,
        Method::GET,
        &format!("/invites/{}", created.invite.code),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = session
        .call(Method::GET, &format!("/channels/{GENERAL}/invites"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let listed: Vec<InviteMetadata> = serde_json::from_value(body).unwrap();
    let codes: Vec<&str> = listed
        .iter()
        .map(|invite| invite.invite.code.as_str())
        .collect();
    assert!(codes.contains(&created.invite.code.as_str()), "{codes:?}");
    assert!(codes.contains(&forever.invite.code.as_str()), "{codes:?}");
    assert!(codes.contains(&"forked"), "{codes:?}");
}

#[tokio::test]
async fn create_guild_emits_guild_create() {
    let mut session = Session::start("dailyuse").await;
    // A 1×1 PNG.
    let icon = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    let (status, body) = session
        .call(
            Method::POST,
            "/guilds",
            Some(json!({"name": "Board games", "icon": icon})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let guild: Guild = serde_json::from_value(body).unwrap();
    assert_eq!(guild.name, "Board games");
    assert_eq!(guild.owner_id, ME);
    assert!(guild.icon.is_some());
    let system = guild.system_channel_id.expect("a system channel");
    let created = session
        .next(|event| match event {
            GatewayEvent::GuildCreate(created) if created.id == guild.id => Some(created),
            _ => None,
        })
        .await;
    let names: Vec<(&str, ChannelType)> = created
        .channels
        .iter()
        .map(|channel| (channel.name.as_deref().unwrap_or_default(), channel.r#type))
        .collect();
    assert_eq!(
        names,
        [
            ("Text channels", ChannelType::GuildCategory),
            ("Voice channels", ChannelType::GuildCategory),
            ("general", ChannelType::GuildText),
            ("General", ChannelType::GuildVoice),
        ]
    );
    let general = created.channels.iter().find(|c| c.id == system).unwrap();
    assert_eq!(general.name.as_deref(), Some("general"));
    // The new guild takes messages like any other.
    let (status, body) = session
        .call(
            Method::POST,
            &format!("/channels/{system}/messages"),
            Some(json!({"content": "first!"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // A name of 1 to 100 characters.
    for name in [String::new(), "x".repeat(101)] {
        let (status, body) = session
            .call(Method::POST, "/guilds", Some(json!({"name": name})))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(code(&body), "INVALID_FORM_BODY");
    }
    let (status, body) = session
        .call(
            Method::POST,
            "/guilds",
            Some(json!({"name": "Bad icon", "icon": "not an image"})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn leave_guild_emits_delete() {
    let mut session = Session::start("dailyuse").await;
    let (status, body) = session
        .call(Method::DELETE, &format!("/users/@me/guilds/{FORKED}"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (id, unavailable) = session
        .next(|event| match event {
            GatewayEvent::GuildDelete { id, unavailable } => Some((id, unavailable)),
            _ => None,
        })
        .await;
    assert_eq!((id, unavailable), (FORKED, false));
    let (status, body) = session
        .call(Method::DELETE, &format!("/users/@me/guilds/{FORKED}"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(code(&body), "UNKNOWN_GUILD");
    let again = Session::start_on(&session.server).await;
    assert!(again.guilds.iter().all(|guild| guild.id != FORKED));

    // The owner cannot leave (`CANNOT_LEAVE_GUILD_AS_OWNER` on `guild_id`).
    let (_, body) = session
        .call(Method::POST, "/guilds", Some(json!({"name": "Mine"})))
        .await;
    let mine = body["id"].as_str().unwrap().to_owned();
    let (status, body) = session
        .call(Method::DELETE, &format!("/users/@me/guilds/{mine}"), None)
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["errors"][0]["path"], "guild_id");
    assert_eq!(body["errors"][0]["code"], "CANNOT_LEAVE_GUILD_AS_OWNER");

    // Leaving a group DM: `CHANNEL_DELETE`, quietly with `silent=true`.
    let (status, body) = session
        .call(
            Method::DELETE,
            &format!("/channels/{GROUP_DM}?silent=true"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let gone = session
        .next(|event| match event {
            GatewayEvent::ChannelDelete(channel) => Some(channel.id),
            _ => None,
        })
        .await;
    assert_eq!(gone, GROUP_DM);
}

#[tokio::test]
async fn member_patch_echoes_voice_state() {
    let mut session = Session::start("dailyuse").await;
    let forked = session
        .ready
        .guilds
        .iter()
        .find(|g| g.id == FORKED)
        .unwrap();
    let moderators = forked
        .members
        .iter()
        .find(|member| member.user.id() == ME)
        .map(|member| member.roles.clone())
        .unwrap();
    assert!(forked.roles.iter().any(|role| {
        moderators.contains(&role.id)
            && role
                .permissions
                .contains(Permissions::from_bits_retain(VOICE_MODERATION))
    }));

    let path = format!("/guilds/{FORKED}/members/{GRACE}");
    let (status, body) = session
        .call(Method::PATCH, &path, Some(json!({"mute": true})))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["mute"], true);
    let state = voice_state_of(&mut session, GRACE).await;
    assert!(state.mute && !state.deaf);
    assert_eq!(state.channel_id, Some(SMALL_ROOM));

    let (status, body) = session
        .call(Method::PATCH, &path, Some(json!({"deaf": true})))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let state = voice_state_of(&mut session, GRACE).await;
    assert!(state.mute && state.deaf);

    // Move one connection, then disconnect another member's.
    let (status, body) = session
        .call(
            Method::PATCH,
            &path,
            Some(json!({"channel_id": HANGOUT.to_string(), "connection_id": "small-room-grace"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let state = voice_state_of(&mut session, GRACE).await;
    assert_eq!(state.channel_id, Some(HANGOUT));
    assert_eq!(state.connection_id, "small-room-grace");

    let (status, body) = session
        .call(
            Method::PATCH,
            &format!("/guilds/{FORKED}/members/{LINUS}"),
            Some(json!({"channel_id": null, "connection_id": "small-room-linus"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let state = voice_state_of(&mut session, LINUS).await;
    assert_eq!(state.channel_id, None);

    // A later READY sees where everyone is now.
    let again = Session::start_on(&session.server).await;
    let forked = again.guilds.iter().find(|g| g.id == FORKED).unwrap();
    let rooms: Vec<(Snowflake, Option<Snowflake>)> = forked
        .voice_states
        .iter()
        .map(|state| (state.user_id, state.channel_id))
        .collect();
    assert_eq!(rooms, [(GRACE, Some(HANGOUT))]);

    // Moving needs a voice channel of the guild.
    let (status, body) = session
        .call(
            Method::PATCH,
            &path,
            Some(json!({"channel_id": GENERAL.to_string()})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["errors"][0]["code"], "CHANNEL_MUST_BE_VOICE");
}

#[tokio::test]
async fn member_patch_user_not_in_voice() {
    let session = Session::start("dailyuse").await;
    // Ada is a member of Forked but in no voice channel.
    let path = format!("/guilds/{FORKED}/members/{ADA}");
    for body in [
        json!({"mute": true}),
        json!({"deaf": false}),
        json!({"channel_id": SMALL_ROOM.to_string()}),
        json!({"channel_id": null}),
    ] {
        let (status, answer) = session.call(Method::PATCH, &path, Some(body.clone())).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {answer}");
        assert_eq!(code(&answer), "USER_NOT_IN_VOICE", "{body}");
    }
    // A connection that is not theirs.
    let (status, answer) = session
        .call(
            Method::PATCH,
            &format!("/guilds/{FORKED}/members/{GRACE}"),
            Some(json!({"channel_id": null, "connection_id": "small-room-linus"})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(code(&answer), "USER_NOT_IN_VOICE");
    // Nova is not in Forked at all.
    let (status, answer) = session
        .call(
            Method::PATCH,
            &format!("/guilds/{FORKED}/members/{NOVA}"),
            Some(json!({"mute": true})),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{answer}");
    assert_eq!(code(&answer), "UNKNOWN_MEMBER");
    // In Big the user has no moderation permission.
    let (status, answer) = session
        .call(
            Method::PATCH,
            &format!("/guilds/{BIG}/members/{BIG_OWNER}"),
            Some(json!({"mute": true})),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert_eq!(code(&answer), "MISSING_PERMISSIONS");
}

#[tokio::test]
async fn voice_full_sends_op12() {
    let session = Session::start("dailyuse").await;
    let errors: Arc<Mutex<Vec<GatewayError>>> = Arc::default();
    let seen = Arc::clone(&errors);
    let tap: FrameTap = Arc::new(move |direction, frame: &Envelope| {
        if direction == FrameDirection::Received
            && frame.op == Opcode::GatewayError
            && let Some(error) = frame.d.clone().and_then(|d| serde_json::from_value(d).ok())
        {
            seen.lock().unwrap().push(error);
        }
    });
    let api = ApiClient::new(session.server.instance_url.clone(), Uuid::nil());
    let gateway_url = Url::parse(&api.discover().await.unwrap().endpoints.gateway).unwrap();
    let machine = GatewayMachine::new(
        SecretString::from(session.token.clone()),
        ClientProperties::default(),
    )
    .with_seed(17)
    .with_compression(Compression::None);
    let mut gateway = Connection::connect_with_tap(gateway_url, machine, Some(tap))
        .await
        .unwrap();
    loop {
        if let GatewayEvent::Ready(_) = next_dispatch(&mut gateway).await {
            break;
        }
    }

    // "Small room" holds grace and linus, its limit.
    gateway
        .send(VoiceStateUpdateParams::join(Some(FORKED), SMALL_ROOM, false, false).into_envelope());
    // Answered in order: a join that works proves the refusal has arrived.
    gateway.send(VoiceStateUpdateParams::join(Some(FORKED), HANGOUT, false, false).into_envelope());
    let joined = loop {
        if let GatewayEvent::VoiceStateUpdate(state) = next_dispatch(&mut gateway).await
            && state.user_id == ME
        {
            break state;
        }
    };
    assert_eq!(joined.channel_id, Some(HANGOUT));
    let codes: Vec<GatewayErrorCode> = errors
        .lock()
        .unwrap()
        .iter()
        .map(|error| error.code.clone())
        .collect();
    assert_eq!(codes, [GatewayErrorCode::VoiceChannelFull]);

    // Once someone leaves there is room.
    let (status, body) = session
        .call(
            Method::PATCH,
            &format!("/guilds/{FORKED}/members/{LINUS}"),
            Some(json!({"channel_id": null})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mut moved = VoiceStateUpdateParams::join(Some(FORKED), SMALL_ROOM, false, false);
    moved.connection_id = Some(joined.connection_id.clone());
    gateway.send(moved.into_envelope());
    // The gateway takes the connection out of its channel first (#1540), then announces it
    // in the one it moved to.
    let state = loop {
        if let GatewayEvent::VoiceStateUpdate(state) = next_dispatch(&mut gateway).await
            && state.user_id == ME
            && state.channel_id.is_some()
        {
            break state;
        }
    };
    assert_eq!(state.channel_id, Some(SMALL_ROOM));
    assert_eq!(errors.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn report_flow_parses_with_proto_types() {
    let session = Session::start("dailyuse").await;
    // The flow is public, like the real endpoint.
    let (status, body) = anonymous(
        &session,
        Method::GET,
        "/reports/flows/message?surface=in_app&locale=en-US",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let flow: ReportFlow = serde_json::from_value(body).unwrap();
    assert_eq!(flow.target_type, "message");
    assert_eq!(flow.surface, "in_app");
    let start = flow
        .screens
        .iter()
        .find(|screen| screen.id == flow.start_screen_id)
        .expect("the start screen");
    assert!(!start.options.is_empty());
    assert!(
        flow.screens.iter().any(|screen| screen.checklist.is_some()),
        "a checklist screen"
    );
    assert!(
        flow.screens.iter().any(|screen| screen
            .options
            .iter()
            .all(|o| o.outcome.r#type == ReportOutcomeType::Link)
            && screen.next_screen_id.is_some()
            && screen.checklist.is_none()),
        "an info screen"
    );
    let kinds: std::collections::HashSet<String> = flow
        .screens
        .iter()
        .flat_map(|screen| &screen.options)
        .map(|option| format!("{:?}", option.outcome.r#type))
        .collect();
    for kind in ["Screen", "Submit", "End", "Link"] {
        assert!(kinds.contains(kind), "{kind} in {kinds:?}");
    }
    // Every outcome and next screen leads somewhere that exists.
    let ids: Vec<&str> = flow.screens.iter().map(|s| s.id.as_str()).collect();
    for screen in &flow.screens {
        for target in screen
            .options
            .iter()
            .filter_map(|option| option.outcome.screen_id.as_deref())
            .chain(screen.next_screen_id.as_deref())
        {
            assert!(ids.contains(&target), "{} → {target}", screen.id);
        }
    }
    assert!(!flow.notices.is_empty());

    // Only message reports are walked in the app here.
    let (status, _) = anonymous(&session, Method::GET, "/reports/flows/guild?surface=in_app").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn report_submission_recorded() {
    let session = Session::start("dailyuse").await;
    let (_, body) = session
        .call(Method::GET, "/reports/flows/message?surface=in_app", None)
        .await;
    let flow: ReportFlow = serde_json::from_value(body).unwrap();
    let message = session
        .call(
            Method::GET,
            &format!("/channels/{GENERAL}/messages?limit=1"),
            None,
        )
        .await
        .1[0]["id"]
        .as_str()
        .unwrap()
        .parse::<Snowflake>()
        .unwrap();
    let submission = ReportSubmission {
        channel_id: GENERAL,
        message_id: message,
        revision_hash: flow.revision_hash.clone(),
        locale: None,
        steps: vec![
            ReportStep {
                screen_id: "root_message".to_owned(),
                option_id: Some("private_info".to_owned()),
                item_ids: None,
            },
            ReportStep {
                screen_id: "private_info".to_owned(),
                option_id: None,
                item_ids: Some(vec!["email".to_owned()]),
            },
        ],
    };
    let (status, body) = session
        .call(
            Method::POST,
            "/reports/flows/message/submissions",
            Some(serde_json::to_value(&submission).unwrap()),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let answer: ReportResponse = serde_json::from_value(body).unwrap();
    assert_eq!(answer.status, "pending");
    let filed = session.server.reports();
    assert_eq!(filed.len(), 1);
    assert_eq!(filed[0], serde_json::to_value(&submission).unwrap());

    // A valid walk of an older revision is still filed (`ReportRequestService.ts:185-211`).
    let mut stale = submission.clone();
    stale.revision_hash = "0000".to_owned();
    let (status, body) = session
        .call(
            Method::POST,
            "/reports/flows/message/submissions",
            Some(serde_json::to_value(&stale).unwrap()),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(session.server.reports().len(), 2);

    // Refused: answers that do not fit the flow (409 when made on another revision), no
    // steps, an unknown message, no token.
    let mut lost = submission.clone();
    lost.steps[1].item_ids = Some(vec!["nothing".to_owned()]);
    let (status, body) = session
        .call(
            Method::POST,
            "/reports/flows/message/submissions",
            Some(serde_json::to_value(&lost).unwrap()),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(code(&body), "INVALID_REPORT_FLOW_ANSWERS");
    lost.revision_hash = "0000".to_owned();
    let (status, body) = session
        .call(
            Method::POST,
            "/reports/flows/message/submissions",
            Some(serde_json::to_value(&lost).unwrap()),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "REPORT_FLOW_OUTDATED");
    let mut empty = submission.clone();
    empty.steps.clear();
    let (status, body) = session
        .call(
            Method::POST,
            "/reports/flows/message/submissions",
            Some(serde_json::to_value(&empty).unwrap()),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(code(&body), "INVALID_FORM_BODY");
    let mut unknown = submission.clone();
    unknown.message_id = Snowflake(1);
    let (status, body) = session
        .call(
            Method::POST,
            "/reports/flows/message/submissions",
            Some(serde_json::to_value(&unknown).unwrap()),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(code(&body), "UNKNOWN_MESSAGE");
    let (status, _) = anonymous(&session, Method::POST, "/reports/flows/message/submissions").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // The legacy endpoint files a report too.
    let legacy = json!({"channel_id": GENERAL.to_string(), "message_id": message.to_string(), "category": "spam"});
    let (status, body) = session
        .call(Method::POST, "/reports/message", Some(legacy.clone()))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let filed = session.server.reports();
    assert_eq!(filed.len(), 3);
    assert_eq!(filed[2], legacy);
}

#[tokio::test]
async fn note_put_emits_update() {
    let mut session = Session::start("dailyuse").await;
    let (status, body) = session.call(Method::GET, "/users/@me/notes", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let notes: UserNotes = serde_json::from_value(body).unwrap();
    assert_eq!(
        notes.get(&ADA).map(String::as_str),
        Some("Met at the Forked meetup.")
    );

    let path = format!("/users/@me/notes/{GRACE}");
    let (status, body) = session.call(Method::GET, &path, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(code(&body), "UNKNOWN_USER");

    let (status, body) = session
        .call(
            Method::PUT,
            &path,
            Some(json!({"note": "Runs the voice nights."})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (id, note) = session
        .next(|event| match event {
            GatewayEvent::UserNoteUpdate { id, note } => Some((id, note)),
            _ => None,
        })
        .await;
    assert_eq!((id, note.as_str()), (GRACE, "Runs the voice nights."));
    let (_, body) = session.call(Method::GET, &path, None).await;
    let note: UserNote = serde_json::from_value(body).unwrap();
    assert_eq!(note.note.as_deref(), Some("Runs the voice nights."));

    // `null` clears it, announced as "".
    let (status, _) = session
        .call(Method::PUT, &path, Some(json!({"note": null})))
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (id, note) = session
        .next(|event| match event {
            GatewayEvent::UserNoteUpdate { id, note } => Some((id, note)),
            _ => None,
        })
        .await;
    assert_eq!((id, note.as_str()), (GRACE, ""));
    let (status, _) = session.call(Method::GET, &path, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // At most 256 characters; only known users.
    let (status, _) = session
        .call(Method::PUT, &path, Some(json!({"note": "x".repeat(257)})))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, body) = session
        .call(
            Method::PUT,
            "/users/@me/notes/1",
            Some(json!({"note": "who?"})),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

#[tokio::test]
async fn profile_has_badges_mutuals_timezone_and_connections() {
    let session = Session::start("dailyuse").await;
    let (status, body) = session
        .call(
            Method::GET,
            &format!(
                "/users/{GRACE}/profile?guild_id={FORKED}&with_mutual_friends=true&with_mutual_guilds=true"
            ),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let profile: UserProfileResponse = serde_json::from_value(body).unwrap();
    assert_eq!(profile.user.id, GRACE);
    assert!(!profile.profile_badges.is_empty());
    let friends: Vec<Snowflake> = profile
        .mutual_friends
        .unwrap_or_default()
        .iter()
        .map(|user| user.id)
        .collect();
    assert_eq!(friends, [ADA, LINUS]);
    assert!(
        profile
            .mutual_guilds
            .unwrap_or_default()
            .iter()
            .any(|guild| guild.id == FORKED)
    );
    assert_eq!(profile.timezone_offset, Some(60));
    assert!(!profile.connected_accounts.unwrap_or_default().is_empty());
    assert!(profile.guild_member.is_some());
}

/// `POST /guilds/{id}/channels` (#663): in a community the user owns, a channel under a
/// category and a category; each goes out as `CHANNEL_CREATE`, comes back as the answer and
/// is in the next `READY`. A text channel's name is normalised, a voice channel's is not.
#[tokio::test]
async fn create_guild_channel_emits_channel_create() {
    let mut session = Session::start("dailyuse").await;
    let (_, body) = session
        .call(Method::POST, "/guilds", Some(json!({"name": "Mine"})))
        .await;
    let guild: Guild = serde_json::from_value(body).unwrap();
    let created = session
        .next(|event| match event {
            GatewayEvent::GuildCreate(created) if created.id == guild.id => Some(created),
            _ => None,
        })
        .await;
    let text_category = created
        .channels
        .iter()
        .find(|channel| channel.name.as_deref() == Some("Text channels"))
        .map(|channel| channel.id)
        .unwrap();
    let path = format!("/guilds/{}/channels", guild.id);

    let (status, body) = session
        .call(
            Method::POST,
            &path,
            Some(json!({
                "name": "  Board   Games! ",
                "url": null,
                "type": 0,
                "parent_id": text_category.to_string(),
                "bitrate": null,
                "user_limit": null,
                "voice_connection_limit": null,
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let channel: fluxer_proto::Channel = serde_json::from_value(body).unwrap();
    assert_eq!(channel.name.as_deref(), Some("board-games"));
    assert_eq!(channel.r#type, ChannelType::GuildText);
    assert_eq!(channel.guild_id, Some(guild.id));
    assert_eq!(channel.parent_id, Some(text_category));
    // After #general, the category's only channel.
    assert_eq!(channel.position, Some(1));
    let announced = session
        .next(|event| match event {
            GatewayEvent::ChannelCreate(created) => Some(created),
            _ => None,
        })
        .await;
    assert_eq!(*announced, channel);

    let (status, body) = session
        .call(
            Method::POST,
            &path,
            Some(
                json!({"name": " Late  Night ", "type": 2, "parent_id": null, "bitrate": 64000,
                "user_limit": 0, "voice_connection_limit": 5}),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["name"], "Late Night");
    assert_eq!(body["bitrate"], 64000);

    let (status, body) = session
        .call(
            Method::POST,
            &path,
            Some(json!({"name": "Games", "type": 4, "parent_id": null})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let category = body["id"].as_str().unwrap().to_owned();

    let (status, body) = session
        .call(
            Method::POST,
            &path,
            Some(json!({"name": "Docs", "type": 998, "url": "https://example.com"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["url"], "https://example.com");

    // The messages of a new channel are served like any other's.
    let (status, body) = session
        .call(
            Method::POST,
            &format!("/channels/{}/messages", channel.id),
            Some(json!({"content": "first!"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let again = Session::start_on(&session.server).await;
    let mine = again.guilds.iter().find(|g| g.id == guild.id).unwrap();
    let names: Vec<&str> = mine
        .channels
        .iter()
        .filter_map(|channel| channel.name.as_deref())
        .collect();
    for name in ["board-games", "Late Night", "Games", "Docs"] {
        assert!(names.contains(&name), "{name} not in {names:?}");
    }
    assert!(
        mine.channels
            .iter()
            .any(|c| c.id.to_string() == category && c.r#type == ChannelType::GuildCategory)
    );
}

/// The refusals the create modals show: no `MANAGE_CHANNELS` (in Forked the user only
/// moderates voice), a name empty once normalised, a parent that is not a category, a
/// category under a category, a link without a URL, a guild the user is not in.
#[tokio::test]
async fn create_guild_channel_refusals() {
    let session = Session::start("dailyuse").await;
    let (status, body) = session
        .call(
            Method::POST,
            &format!("/guilds/{FORKED}/channels"),
            Some(json!({"name": "new", "type": 0})),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(code(&body), "MISSING_PERMISSIONS");
    assert_eq!(
        body["message"],
        "You don't have the permissions required to perform this action."
    );

    let (_, body) = session
        .call(Method::POST, "/guilds", Some(json!({"name": "Mine"})))
        .await;
    let guild = body["id"].as_str().unwrap().to_owned();
    let general = body["system_channel_id"].as_str().unwrap().to_owned();
    let path = format!("/guilds/{guild}/channels");

    let (status, body) = session
        .call(
            Method::POST,
            &path,
            Some(json!({"name": " \u{200B} ", "type": 0})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(code(&body), "INVALID_FORM_BODY");
    assert_eq!(body["errors"][0]["path"], "name");
    assert_eq!(
        body["errors"][0]["message"],
        "Name can't be empty after normalization."
    );

    for (request, field, error) in [
        (
            json!({"name": "x", "type": 0, "parent_id": general}),
            "parent_id",
            "PARENT_MUST_BE_CATEGORY",
        ),
        (
            json!({"name": "x", "type": 0, "parent_id": "1554245914976059999"}),
            "parent_id",
            "INVALID_PARENT_CHANNEL",
        ),
        (
            json!({"name": "x", "type": 4, "parent_id": general}),
            "parent_id",
            "CATEGORIES_CANNOT_HAVE_PARENTS",
        ),
        (json!({"name": "x", "type": 998}), "url", "URL_INVALID"),
        (json!({"name": "x", "type": 3}), "type", "BASE_TYPE_CHOICES"),
    ] {
        let (status, body) = session.call(Method::POST, &path, Some(request)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["errors"][0]["path"], field, "{body}");
        assert_eq!(body["errors"][0]["code"], error, "{body}");
    }

    let (status, body) = session
        .call(
            Method::POST,
            "/guilds/1554245914976059999/channels",
            Some(json!({"name": "x", "type": 0})),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(code(&body), "UNKNOWN_GUILD");
}

/// `MAX_GUILD_CHANNELS`: a guild holds at most 500 channels.
#[tokio::test]
async fn create_guild_channel_limit() {
    let session = Session::start("dailyuse").await;
    let (_, body) = session
        .call(Method::POST, "/guilds", Some(json!({"name": "Mine"})))
        .await;
    let path = format!("/guilds/{}/channels", body["id"].as_str().unwrap());
    // A new guild has four channels.
    for n in 4..500 {
        let (status, body) = session
            .call(
                Method::POST,
                &path,
                Some(json!({"name": format!("c{n}"), "type": 2})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{n}: {body}");
    }
    let (status, body) = session
        .call(
            Method::POST,
            &path,
            Some(json!({"name": "one too many", "type": 2})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(code(&body), "MAX_GUILD_CHANNELS");
    assert_eq!(
        body["message"],
        "You've reached the maximum of 500 community channels."
    );
}
