//! The `serveradmin` scenarios (Server administration plan, Task 21a): the two READYs (the user
//! as the owner of "Forked", and as a moderator under ada), the community settings PATCH, the
//! role endpoints with the server's permission and hierarchy checks, the reorder lock and the
//! scripted "other client" that reorders roles and channels. REST goes through plain `reqwest`
//! with the demo token and bodies built from the `fluxer-proto` request types, so each request
//! is the one the client sends and each answer is read with the types the client reads; events
//! come through the real gateway client. Nothing here leaves the loopback interface.

use std::path::PathBuf;
use std::time::Duration;

use fluxer_api::ApiClient;
use fluxer_devserver::{AdminStep, DEMO_LOGIN, DEMO_PASSWORD, DevServer};
use fluxer_gateway::{Compression, Connection, ConnectionEvent, GatewayMachine};
use fluxer_proto::gateway::ClientProperties;
use fluxer_proto::models::{
    GuildUpdateRequest, MessageNotifications, RoleCreateRequest, RolePosition, RoleUpdateRequest,
    SystemChannelFlags, guild_features,
};
use fluxer_proto::{
    Channel, ExplicitContentFilter, GatewayEvent, Guild, GuildMember, LoginRequest, LoginResponse,
    MfaLevel, Permissions, ReadyPayload, Role, Snowflake, UserPartial, VerificationLevel,
};
use reqwest::header::AUTHORIZATION;
use reqwest::{Method, StatusCode};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const GRACE: Snowflake = Snowflake(1_554_240_000_000_000_004);
const BRAMBLE_BOT: Snowflake = Snowflake(1_554_240_000_000_000_101);
const ROWDY: Snowflake = Snowflake(1_554_240_000_000_000_102);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const ANNOUNCEMENTS: Snowflake = Snowflake(1_554_245_923_565_993_987);
const HANGOUT: Snowflake = Snowflake(1_554_245_923_565_993_994);
const EVERYONE: Snowflake = FORKED;
const ADMINS: Snowflake = Snowflake(1_554_245_932_155_928_570);
const MODERATORS: Snowflake = Snowflake(1_554_245_932_155_928_576);
const HELPERS: Snowflake = Snowflake(1_554_245_932_155_928_580);
const MEMBERS: Snowflake = Snowflake(1_554_245_932_155_928_590);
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
        .with_seed(21)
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

    /// Forked as a new `READY` sees it.
    async fn forked_in_new_ready(&self) -> (Guild, Vec<Role>) {
        let api = ApiClient::new(self.server.instance_url.clone(), Uuid::nil());
        let gateway_url = Url::parse(&api.discover().await.unwrap().endpoints.gateway).unwrap();
        let machine = GatewayMachine::new(
            SecretString::from(self.token.clone()),
            ClientProperties::default(),
        )
        .with_seed(22);
        let mut gateway = Connection::connect(gateway_url, machine).await.unwrap();
        let ready = loop {
            if let GatewayEvent::Ready(ready) = next_dispatch(&mut gateway).await {
                break ready;
            }
        };
        let guild = ready
            .guilds
            .iter()
            .find(|guild| guild.id == FORKED)
            .expect("Forked is in READY");
        (
            guild.properties.clone().expect("Forked has properties"),
            guild.roles.clone(),
        )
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

/// The code of the first field error of an `INVALID_FORM_BODY` answer, and its path.
fn field_error(body: &Value) -> (&str, &str) {
    assert_eq!(code(body), "INVALID_FORM_BODY", "{body}");
    (
        body["errors"][0]["path"].as_str().unwrap_or_default(),
        body["errors"][0]["code"].as_str().unwrap_or_default(),
    )
}

fn forked(ready: &ReadyPayload) -> &fluxer_proto::GuildReadyData {
    ready
        .guilds
        .iter()
        .find(|guild| guild.id == FORKED)
        .expect("Forked is in READY")
}

fn role(roles: &[Role], id: Snowflake) -> &Role {
    roles
        .iter()
        .find(|role| role.id == id)
        .expect("the role exists")
}

fn json<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap()
}

#[tokio::test]
async fn both_readys_parse_with_proto_types() {
    // The fixtures themselves, as the client's types read them.
    for name in ["serveradmin_ready.json", "serveradmin_moderator_ready.json"] {
        let text = std::fs::read_to_string(fixtures().join("gateway").join(name)).unwrap();
        let frame: Value = serde_json::from_str(&text).unwrap();
        let ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).unwrap();
        assert_eq!(forked(&ready).roles.len(), 5, "{name}");
    }
    let members: Value = serde_json::from_str(
        &std::fs::read_to_string(fixtures().join("serveradmin/members.json")).unwrap(),
    )
    .unwrap();
    let extra: Vec<GuildMember> = serde_json::from_value(members["members"].clone()).unwrap();
    let users: Vec<UserPartial> = serde_json::from_value(members["users"].clone()).unwrap();
    assert_eq!(extra.len(), 34);
    assert_eq!(users.len(), 34);

    for (scenario, owner) in [("serveradmin", ME), ("serveradmin_moderator", ADA)] {
        let session = Session::start(scenario).await;
        let guild = forked(&session.ready);
        let properties = guild.properties.as_ref().expect("Forked has properties");
        assert_eq!(properties.owner_id, owner, "{scenario}");
        assert_eq!(properties.afk_channel_id, Some(HANGOUT));
        assert_eq!(properties.afk_timeout, 900);
        assert_eq!(properties.system_channel_id, Some(GENERAL));
        assert!(
            properties
                .system_channel_flags
                .contains(SystemChannelFlags::SUPPRESS_JOIN_NOTIFICATIONS)
        );
        assert_eq!(properties.verification_level, VerificationLevel::Low);
        assert_eq!(properties.mfa_level, MfaLevel::None);
        assert_eq!(
            properties.explicit_content_filter,
            ExplicitContentFilter::MembersWithoutRoles
        );
        assert_eq!(
            properties.default_message_notifications,
            MessageNotifications::OnlyMentions
        );
        assert!(
            properties
                .features
                .iter()
                .any(|feature| feature == guild_features::BANNER)
        );
        assert!(
            !properties
                .features
                .iter()
                .any(|feature| feature == guild_features::INVITES_DISABLED)
        );
        // Admins > Moderators > Helpers > Members > @everyone; Helpers and Members share a
        // position and Helpers has the lower id.
        let roles = &guild.roles;
        assert_eq!(role(roles, EVERYONE).position, 0);
        assert_eq!(role(roles, ADMINS).position, 3);
        assert!(
            role(roles, ADMINS)
                .permissions
                .contains(Permissions::ADMINISTRATOR)
        );
        assert_eq!(role(roles, MODERATORS).position, 2);
        assert_eq!(role(roles, HELPERS).position, role(roles, MEMBERS).position);
        assert!(HELPERS < MEMBERS);
        let moderators = role(roles, MODERATORS).permissions;
        for needed in [
            Permissions::KICK_MEMBERS,
            Permissions::BAN_MEMBERS,
            Permissions::MODERATE_MEMBERS,
            Permissions::MANAGE_ROLES,
            Permissions::MANAGE_CHANNELS,
            Permissions::MANAGE_NICKNAMES,
        ] {
            assert!(moderators.contains(needed), "Moderators lack {needed:?}");
        }
        assert!(!moderators.contains(Permissions::MANAGE_GUILD));
        assert!(!moderators.contains(Permissions::ADMINISTRATOR));
        assert_eq!(guild.member_count, 40);
        // READY carries only the user's own member, holding Moderators.
        let me = guild
            .members
            .iter()
            .find(|member| member.user.id() == ME)
            .expect("the user's member");
        assert_eq!(me.roles, vec![MODERATORS]);
        // The added members' users are in READY: the bot, and rowdy.
        let bot = session
            .ready
            .users
            .iter()
            .find(|user| user.id == BRAMBLE_BOT)
            .expect("the bot is a user of READY");
        assert!(bot.bot);
        assert!(session.ready.users.iter().any(|user| user.id == ROWDY));
        assert!(session.ready.users.iter().any(|user| user.id == GRACE));
    }
}

#[tokio::test]
async fn timed_out_member_is_timed_out_from_the_start() {
    let session = Session::start("serveradmin").await;
    let member = session
        .server
        .admin_script()
        .member(FORKED, ROWDY)
        .expect("rowdy is a member of Forked");
    let member: GuildMember = serde_json::from_value(member).unwrap();
    let until = member
        .communication_disabled_until
        .expect("rowdy is timed out");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let now = fluxer_proto::Timestamp::from_unix_millis(i64::try_from(now).unwrap()).unwrap();
    assert!(until > now, "the timeout lies ahead: {until:?}");
}

#[tokio::test]
async fn guild_patch_echoes_update() {
    let mut session = Session::start("serveradmin").await;
    let body = GuildUpdateRequest {
        name: Some("Forked HQ".to_owned()),
        afk_timeout: Some(1800),
        verification_level: Some(VerificationLevel::High),
        system_channel_flags: Some(SystemChannelFlags::empty()),
        afk_channel_id: Some(None),
        features: Some(vec![
            guild_features::ANIMATED_ICON.to_owned(),
            guild_features::BANNER.to_owned(),
            guild_features::INVITES_DISABLED.to_owned(),
        ]),
        ..GuildUpdateRequest::default()
    };
    let (status, answer) = session
        .call(
            Method::PATCH,
            &format!("/guilds/{FORKED}"),
            Some(json(&body)),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let answer: Guild = serde_json::from_value(answer).unwrap();
    assert_eq!(answer.name, "Forked HQ");
    assert_eq!(answer.afk_timeout, 1800);
    assert_eq!(answer.afk_channel_id, None);
    assert_eq!(answer.verification_level, VerificationLevel::High);
    assert!(answer.system_channel_flags.is_empty());
    assert!(
        answer
            .features
            .iter()
            .any(|feature| feature == guild_features::INVITES_DISABLED)
    );
    // Untouched fields stay as they were.
    assert_eq!(answer.system_channel_id, Some(GENERAL));
    assert_eq!(
        answer.default_message_notifications,
        MessageNotifications::OnlyMentions
    );

    let update = session
        .next(|event| match event {
            GatewayEvent::GuildUpdate(guild) => Some(guild),
            _ => None,
        })
        .await;
    assert_eq!(*update, answer);

    // A later READY has the new settings.
    let (properties, _) = session.forked_in_new_ready().await;
    assert_eq!(properties.name, "Forked HQ");
    assert_eq!(properties.afk_timeout, 1800);
    assert_eq!(properties.verification_level, VerificationLevel::High);

    // Removing a feature that is toggleable works; the whole list is what counts.
    let (status, answer) = session
        .call(
            Method::PATCH,
            &format!("/guilds/{FORKED}"),
            Some(json!({"features": ["ANIMATED_ICON", "BANNER"]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let features: Vec<String> = serde_json::from_value(answer["features"].clone()).unwrap();
    assert!(
        !features
            .iter()
            .any(|f| f == guild_features::INVITES_DISABLED)
    );
}

#[tokio::test]
async fn guild_patch_validation_limits() {
    let session = Session::start("serveradmin").await;
    let path = format!("/guilds/{FORKED}");
    for (body, field, error) in [
        (json!({"afk_timeout": 59}), "afk_timeout", "INVALID_FORMAT"),
        (
            json!({"afk_timeout": 3601}),
            "afk_timeout",
            "INVALID_FORMAT",
        ),
        (json!({"name": "   "}), "name", "STRING_LENGTH_INVALID"),
        (
            json!({"name": "x".repeat(101)}),
            "name",
            "STRING_LENGTH_INVALID",
        ),
        (
            json!({"verification_level": 7}),
            "verification_level",
            "INVALID_FORMAT",
        ),
        (
            json!({"explicit_content_filter": 3}),
            "explicit_content_filter",
            "INVALID_FORMAT",
        ),
        (
            json!({"default_message_notifications": 2}),
            "default_message_notifications",
            "INVALID_FORMAT",
        ),
        (
            json!({"afk_channel_id": GENERAL.to_string()}),
            "afk_channel_id",
            "AFK_CHANNEL_MUST_BE_VOICE",
        ),
        (
            json!({"system_channel_id": HANGOUT.to_string()}),
            "system_channel_id",
            "SYSTEM_CHANNEL_MUST_BE_TEXT",
        ),
        (
            json!({"system_channel_id": "1554245923565999999"}),
            "system_channel_id",
            "SYSTEM_CHANNEL_MUST_BE_IN_GUILD",
        ),
        (
            json!({"content_warning_text": "x".repeat(201)}),
            "content_warning_text",
            "CONTENT_EXCEEDS_MAX_LENGTH",
        ),
    ] {
        let (status, answer) = session.call(Method::PATCH, &path, Some(body.clone())).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body} → {answer}");
        assert_eq!(field_error(&answer), (field, error), "{body}");
    }
    // A valid change still goes through after all those refusals, and nothing of them stuck.
    let (status, answer) = session
        .call(Method::PATCH, &path, Some(json!({"afk_timeout": 60})))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(answer["name"], "Forked");
    assert_eq!(answer["afk_timeout"], 60);

    let (status, answer) = session
        .call(
            Method::PATCH,
            "/guilds/1554245914976059999",
            Some(json!({"name": "x"})),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(code(&answer), "UNKNOWN_GUILD");
}

#[tokio::test]
async fn feature_outside_toggleable_refused() {
    let session = Session::start("serveradmin").await;
    let path = format!("/guilds/{FORKED}");
    // Adding a feature the user cannot toggle is refused, and nothing changes.
    let (status, answer) = session
        .call(
            Method::PATCH,
            &path,
            Some(
                json!({"features": ["ANIMATED_ICON", "BANNER", "ANIMATED_BANNER"], "name": "Nope"}),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(
        field_error(&answer),
        ("features", "GUILD_FEATURE_NOT_TOGGLEABLE")
    );
    assert_eq!(
        answer["errors"][0]["message"],
        "This feature cannot be toggled."
    );
    // Leaving out a feature that is not toggleable does not remove it (the server keeps it).
    let (status, answer) = session
        .call(
            Method::PATCH,
            &path,
            Some(json!({"features": ["HIDE_OWNER_CROWN"]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let features: Vec<String> = serde_json::from_value(answer["features"].clone()).unwrap();
    assert!(features.iter().any(|f| f == guild_features::BANNER));
    assert!(features.iter().any(|f| f == guild_features::ANIMATED_ICON));
    assert!(
        features
            .iter()
            .any(|f| f == guild_features::HIDE_OWNER_CROWN)
    );
    assert_eq!(answer["name"], "Forked");
}

#[tokio::test]
async fn moderator_cannot_patch_guild() {
    let session = Session::start("serveradmin_moderator").await;
    let (status, answer) = session
        .call(
            Method::PATCH,
            &format!("/guilds/{FORKED}"),
            Some(json!({"name": "Mine now"})),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(code(&answer), "MISSING_PERMISSIONS");
}

#[tokio::test]
async fn role_crud_emits_events() {
    let mut session = Session::start("serveradmin").await;
    let roles_path = format!("/guilds/{FORKED}/roles");

    // Create: `{name: "New role"}` as the client sends it.
    let (status, created) = session
        .call(
            Method::POST,
            &roles_path,
            Some(json(&RoleCreateRequest::named("New role".to_owned()))),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let created: Role = serde_json::from_value(created).unwrap();
    assert_eq!(created.name, "New role");
    assert_eq!(created.position, 1);
    assert_eq!(created.color, 0);
    assert!(!created.hoist && !created.mentionable);
    // Without `permissions`, @everyone's.
    let everyone = role(&forked(&session.ready).roles, EVERYONE).permissions;
    assert_eq!(created.permissions, everyone);
    let (guild, role_event) = session
        .next(|event| match event {
            GatewayEvent::GuildRoleCreate { guild_id, role } => Some((guild_id, role)),
            _ => None,
        })
        .await;
    assert_eq!(guild, FORKED);
    assert_eq!(role_event, created);

    // Update: only the fields sent change.
    let update = RoleUpdateRequest {
        name: Some("Regulars".to_owned()),
        color: Some(0x00ff_8800),
        hoist: Some(true),
        permissions: Some(Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES),
        ..RoleUpdateRequest::default()
    };
    let (status, updated) = session
        .call(
            Method::PATCH,
            &format!("{roles_path}/{}", created.id),
            Some(json(&update)),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    let updated: Role = serde_json::from_value(updated).unwrap();
    assert_eq!(updated.name, "Regulars");
    assert_eq!(updated.color, 0x00ff_8800);
    assert!(updated.hoist);
    assert!(!updated.mentionable);
    assert_eq!(
        updated.permissions,
        Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES
    );
    let (guild, role_event) = session
        .next(|event| match event {
            GatewayEvent::GuildRoleUpdate { guild_id, role } => Some((guild_id, role)),
            _ => None,
        })
        .await;
    assert_eq!(guild, FORKED);
    assert_eq!(role_event, updated);

    // @everyone: name, hoist and mentionable are ignored; the permissions apply.
    let (status, everyone_role) = session
        .call(
            Method::PATCH,
            &format!("{roles_path}/{EVERYONE}"),
            Some(json!({"name": "everybody", "hoist": true, "permissions": "1024"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{everyone_role}");
    assert_eq!(everyone_role["name"], "@everyone");
    assert_eq!(everyone_role["hoist"], false);
    assert_eq!(everyone_role["permissions"], "1024");

    // Delete: 204, `GUILD_ROLE_DELETE {role_id}`; a later READY no longer has it.
    let (status, _) = session
        .call(
            Method::DELETE,
            &format!("{roles_path}/{}", created.id),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (guild, deleted) = session
        .next(|event| match event {
            GatewayEvent::GuildRoleDelete { guild_id, role_id } => Some((guild_id, role_id)),
            _ => None,
        })
        .await;
    assert_eq!((guild, deleted), (FORKED, created.id));
    let (_, roles) = session.forked_in_new_ready().await;
    assert!(roles.iter().all(|role| role.id != created.id));
    assert_eq!(
        role(&roles, EVERYONE).permissions,
        Permissions::VIEW_CHANNEL
    );

    // @everyone cannot be deleted; an unknown role is UNKNOWN_ROLE.
    for id in [EVERYONE, Snowflake(1_554_245_932_155_928_999)] {
        let (status, answer) = session
            .call(Method::DELETE, &format!("{roles_path}/{id}"), None)
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(code(&answer), "UNKNOWN_ROLE");
    }
}

#[tokio::test]
async fn deleting_a_role_takes_it_from_its_members() {
    let session = Session::start("serveradmin").await;
    let (status, _) = session
        .call(
            Method::DELETE,
            &format!("/guilds/{FORKED}/roles/{ADMINS}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let grace = session
        .server
        .admin_script()
        .member(FORKED, GRACE)
        .expect("grace is a member");
    assert_eq!(grace["roles"], json!([]));
}

#[tokio::test]
async fn role_create_validation_and_limit() {
    let session = Session::start("serveradmin").await;
    let roles_path = format!("/guilds/{FORKED}/roles");
    for (body, field, error) in [
        (json!({}), "name", "INVALID_FORMAT"),
        (json!({"name": ""}), "name", "INVALID_FORMAT"),
        (
            json!({"name": " \u{200B} "}),
            "name",
            "STRING_LENGTH_INVALID",
        ),
        (
            json!({"name": "x".repeat(101)}),
            "name",
            "STRING_LENGTH_INVALID",
        ),
        (
            json!({"name": "a", "color": 16_777_216}),
            "color",
            "COLOR_VALUE_TOO_HIGH",
        ),
        (
            json!({"name": "a", "permissions": "lots"}),
            "permissions",
            "INVALID_INTEGER_FORMAT",
        ),
    ] {
        let (status, answer) = session
            .call(Method::POST, &roles_path, Some(body.clone()))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body} → {answer}");
        assert_eq!(field_error(&answer), (field, error), "{body}");
    }
    // Forked has 5 roles; at a limit of 6 the second new role is refused.
    session.server.admin_script().set_max_roles(6);
    let (status, _) = session
        .call(Method::POST, &roles_path, Some(json!({"name": "sixth"})))
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, answer) = session
        .call(Method::POST, &roles_path, Some(json!({"name": "seventh"})))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(code(&answer), "MAX_GUILD_ROLES");
    assert_eq!(
        answer["message"],
        "You've reached the maximum of 6 community roles."
    );
}

#[tokio::test]
async fn role_positions_emit_bulk_with_changed_roles_only() {
    let mut session = Session::start("serveradmin").await;
    // Move Members above Moderators, as the client builds it: every role but @everyone with
    // its new position.
    let order = [ADMINS, MEMBERS, MODERATORS, HELPERS];
    let body: Vec<RolePosition> = order
        .iter()
        .zip((1..=4).rev())
        .map(|(id, position)| RolePosition { id: *id, position })
        .collect();
    let (status, answer) = session
        .call(
            Method::PATCH,
            &format!("/guilds/{FORKED}/roles"),
            Some(json(&body)),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{answer}");
    let (guild, roles) = session
        .next(|event| match event {
            GatewayEvent::GuildRoleUpdateBulk { guild_id, roles } => Some((guild_id, roles)),
            _ => None,
        })
        .await;
    assert_eq!(guild, FORKED);
    // Before: Admins 3, Moderators 2, Helpers 1, Members 1. After (the server renumbers):
    // Admins 4, Members 3, Moderators 2, Helpers 1. Moderators and Helpers keep theirs.
    let mut changed: Vec<(Snowflake, i32)> =
        roles.iter().map(|role| (role.id, role.position)).collect();
    changed.sort();
    assert_eq!(changed, vec![(ADMINS, 4), (MEMBERS, 3)]);

    // The same order again changes nothing: no event, still 204.
    let (status, _) = session
        .call(
            Method::PATCH,
            &format!("/guilds/{FORKED}/roles"),
            Some(json(&body)),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // @everyone cannot be reordered; an unknown id is refused.
    for (id, error) in [
        (EVERYONE, "CANNOT_REORDER_EVERYONE_ROLE"),
        (Snowflake(1_554_245_932_155_928_999), "INVALID_ROLE_ID"),
    ] {
        let (status, answer) = session
            .call(
                Method::PATCH,
                &format!("/guilds/{FORKED}/roles"),
                Some(json!([{"id": id.to_string(), "position": 1}])),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(field_error(&answer), ("id", error));
    }

    let (_, roles) = session.forked_in_new_ready().await;
    assert_eq!(role(&roles, MEMBERS).position, 3);
    assert_eq!(role(&roles, ADMINS).position, 4);
}

#[tokio::test]
async fn moderator_cannot_edit_role_above() {
    let session = Session::start("serveradmin_moderator").await;
    let roles_path = format!("/guilds/{FORKED}/roles");
    // Admins is above the user's Moderators, and Moderators is the user's own highest role:
    // neither can be edited, deleted or moved.
    for target in [ADMINS, MODERATORS] {
        let (status, answer) = session
            .call(
                Method::PATCH,
                &format!("{roles_path}/{target}"),
                Some(json!({"name": "mine"})),
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{target}: {answer}");
        assert_eq!(code(&answer), "MISSING_PERMISSIONS");
        let (status, _) = session
            .call(Method::DELETE, &format!("{roles_path}/{target}"), None)
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    let (status, answer) = session
        .call(
            Method::PATCH,
            &roles_path,
            Some(json!([{"id": ADMINS.to_string(), "position": 1}])),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert_eq!(code(&answer), "MISSING_PERMISSIONS");
    // A role below the user's highest can be edited.
    let (status, answer) = session
        .call(
            Method::PATCH,
            &format!("{roles_path}/{HELPERS}"),
            Some(json!({"name": "Helping hands"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["name"], "Helping hands");
    // A role below: Members can be moved above Helpers; roles the user cannot manage keep
    // their place.
    let (status, answer) = session
        .call(
            Method::PATCH,
            &roles_path,
            Some(json!([
                {"id": MEMBERS.to_string(), "position": 2},
                {"id": HELPERS.to_string(), "position": 1},
            ])),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{answer}");
    let roles = session.server.admin_script().roles(FORKED);
    let position = |id: Snowflake| {
        roles
            .iter()
            .find(|role| role["id"] == json!(id.to_string()))
            .and_then(|role| role["position"].as_i64())
            .unwrap()
    };
    assert!(position(ADMINS) > position(MODERATORS));
    assert!(position(MODERATORS) > position(MEMBERS));
    assert!(position(MEMBERS) > position(HELPERS));
    // Creating a role needs only MANAGE_ROLES.
    let (status, _) = session
        .call(Method::POST, &roles_path, Some(json!({"name": "Fresh"})))
        .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn moderator_cannot_grant_what_they_lack() {
    let session = Session::start("serveradmin_moderator").await;
    let roles_path = format!("/guilds/{FORKED}/roles");
    // MANAGE_GUILD is not the user's: neither on a new role nor on one below them.
    let (status, answer) = session
        .call(
            Method::POST,
            &roles_path,
            Some(json!({"name": "Sneaky", "permissions": Permissions::MANAGE_GUILD.bits().to_string()})),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert_eq!(code(&answer), "MISSING_PERMISSIONS");
    let (status, answer) = session
        .call(
            Method::PATCH,
            &format!("{roles_path}/{MEMBERS}"),
            Some(json!({"permissions": (Permissions::MANAGE_GUILD | Permissions::VIEW_CHANNEL).bits().to_string()})),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert_eq!(code(&answer), "MISSING_PERMISSIONS");
    // What the user has can be granted.
    let (status, answer) = session
        .call(
            Method::PATCH,
            &format!("{roles_path}/{MEMBERS}"),
            Some(json!({"permissions": (Permissions::KICK_MEMBERS | Permissions::VIEW_CHANNEL).bits().to_string()})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    // The owner may grant anything.
    let owner = Session::start("serveradmin").await;
    let (status, _) = owner
        .call(
            Method::PATCH,
            &format!("{roles_path}/{MEMBERS}"),
            Some(json!({"permissions": Permissions::MANAGE_GUILD.bits().to_string()})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn resource_locked_once() {
    let session = Session::start("serveradmin").await;
    session.server.admin_script().lock_next_reorder();
    let body = json!([{"id": MEMBERS.to_string(), "position": 2}]);
    let path = format!("/guilds/{FORKED}/roles");
    let response = session
        .http
        .patch(format!("{}api/v1{path}", session.server.instance_url))
        .header(AUTHORIZATION, &session.token)
        .json(&body)
        .send()
        .await
        .unwrap();
    // `ResourceLockedError`: 423 with the generic code and `Retry-After: 2`.
    assert_eq!(response.status(), StatusCode::LOCKED);
    assert_eq!(
        response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok()),
        Some("2")
    );
    let answer: Value = response.json().await.unwrap();
    assert_eq!(code(&answer), "GENERAL_ERROR");
    // Only once.
    let (status, _) = session.call(Method::PATCH, &path, Some(body)).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn scripted_reorder_emits_bulk() {
    let mut session = Session::start("serveradmin").await;
    let script = session.server.admin_script();
    assert_eq!(
        script.names(),
        vec![
            "other-client-reorders-roles".to_owned(),
            "other-client-reorders-channels".to_owned()
        ]
    );
    script.trigger("other-client-reorders-roles").unwrap();
    let roles = session
        .next(|event| match event {
            GatewayEvent::GuildRoleUpdateBulk { guild_id, roles } if guild_id == FORKED => {
                Some(roles)
            }
            _ => None,
        })
        .await;
    let mut changed: Vec<(Snowflake, i32)> =
        roles.iter().map(|role| (role.id, role.position)).collect();
    changed.sort();
    assert_eq!(changed, vec![(MODERATORS, 1), (HELPERS, 2)]);

    script.trigger("other-client-reorders-channels").unwrap();
    let channels: Vec<Channel> = session
        .next(|event| match event {
            GatewayEvent::ChannelUpdateBulk { channels } => Some(channels),
            _ => None,
        })
        .await;
    let before: Vec<(Snowflake, Option<i32>)> = forked(&session.ready)
        .channels
        .iter()
        .filter(|channel| channel.id == GENERAL || channel.id == ANNOUNCEMENTS)
        .map(|channel| (channel.id, channel.position))
        .collect();
    assert_eq!(channels.len(), 2);
    for channel in &channels {
        let other = before
            .iter()
            .find(|(id, _)| *id != channel.id)
            .expect("the other channel");
        assert_eq!(
            channel.position, other.1,
            "{:?} took the other's place",
            channel.id
        );
    }
    // Later READYs agree.
    let (_, roles) = session.forked_in_new_ready().await;
    assert_eq!(role(&roles, HELPERS).position, 2);

    // Any step can be run, named or not.
    script
        .run(&AdminStep::SwapRoles {
            guild_id: FORKED,
            role_ids: [HELPERS, MODERATORS],
        })
        .unwrap();
    let roles = session
        .next(|event| match event {
            GatewayEvent::GuildRoleUpdateBulk { roles, .. } => Some(roles),
            _ => None,
        })
        .await;
    assert_eq!(roles.len(), 2);
    assert!(script.trigger("nobody").is_err());
}

// ---- Task 21b: channels, members, bans, invites, the identity check ----------------------------

const LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);
const ARCHIVE: Snowflake = Snowflake(1_554_245_919_271_026_690);
const OFF_TOPIC: Snowflake = Snowflake(1_554_245_923_565_993_995);
const OLD_NEWS: Snowflake = Snowflake(1_554_245_923_565_993_996);
const RELAY_BOT: Snowflake = Snowflake(1_554_240_000_000_000_003);
const MALLORY: Snowflake = Snowflake(1_554_240_000_000_000_006);
const LINUS: Snowflake = Snowflake(1_554_240_000_000_000_007);
const JUNIPER: Snowflake = Snowflake(1_554_240_000_000_000_104);
const SPAMFARM: Snowflake = Snowflake(1_554_240_000_000_000_201);
const SUDO_HEADER: &str = "x-fluxer-sudo-mode-jwt";

impl Session {
    /// [`Session::call`] that also sends `X-Fluxer-Sudo-Mode-JWT` when given, and returns the
    /// one the answer carries.
    async fn call_sudo(
        &self,
        method: Method,
        path: &str,
        body: Value,
        token: Option<&str>,
    ) -> (StatusCode, Value, Option<String>) {
        let mut request = self
            .http
            .request(method, format!("{}api/v1{path}", self.server.instance_url))
            .header(AUTHORIZATION, &self.token)
            .json(&body);
        if let Some(token) = token {
            request = request.header(SUDO_HEADER, token);
        }
        let response = request.send().await.unwrap();
        let status = response.status();
        let header = response
            .headers()
            .get(SUDO_HEADER)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let bytes = response.bytes().await.unwrap();
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (status, body, header)
    }

    /// Forked's channels as a new `READY` sees them.
    async fn forked_channels_in_new_ready(&self) -> Vec<Channel> {
        let api = ApiClient::new(self.server.instance_url.clone(), Uuid::nil());
        let gateway_url = Url::parse(&api.discover().await.unwrap().endpoints.gateway).unwrap();
        let machine = GatewayMachine::new(
            SecretString::from(self.token.clone()),
            ClientProperties::default(),
        )
        .with_seed(23);
        let mut gateway = Connection::connect(gateway_url, machine).await.unwrap();
        let ready = loop {
            if let GatewayEvent::Ready(ready) = next_dispatch(&mut gateway).await {
                break ready;
            }
        };
        ready
            .guilds
            .iter()
            .find(|guild| guild.id == FORKED)
            .map(|guild| guild.channels.clone())
            .unwrap_or_default()
    }
}

fn channel(channels: &[Channel], id: Snowflake) -> &Channel {
    channels
        .iter()
        .find(|channel| channel.id == id)
        .expect("the channel exists")
}

/// The ids of `channels` in the order the sidebar shows them (`sortChannelsForOrdering`):
/// categories and channels without one by position, each category's channels after it.
fn sidebar_order(channels: &[Channel]) -> Vec<Snowflake> {
    let key = |channel: &Channel| (channel.position.unwrap_or(0), channel.id);
    let mut roots: Vec<&Channel> = channels
        .iter()
        .filter(|channel| channel.parent_id.is_none())
        .collect();
    roots.sort_by_key(|channel| key(channel));
    let mut order = Vec::new();
    for root in roots {
        order.push(root.id);
        let mut children: Vec<&Channel> = channels
            .iter()
            .filter(|channel| channel.parent_id == Some(root.id))
            .collect();
        children.sort_by_key(|channel| key(channel));
        order.extend(children.iter().map(|channel| channel.id));
    }
    order
}

fn member_of(body: Value) -> GuildMember {
    serde_json::from_value(body).expect("a GuildMember")
}

#[tokio::test]
async fn channel_patch_echoes_update() {
    let mut session = Session::start("serveradmin").await;
    // A text channel: the name is normalised, topic and slowmode set.
    let update = fluxer_proto::models::ChannelUpdateRequest {
        name: Some("Board Games".to_owned()),
        topic: Some(Some("Dice and cards".to_owned())),
        rate_limit_per_user: Some(30),
        ..Default::default()
    };
    let (status, answer) = session
        .call(
            Method::PATCH,
            &format!("/channels/{GENERAL}"),
            Some(json(&update)),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let answer: Channel = serde_json::from_value(answer).unwrap();
    assert_eq!(answer.name.as_deref(), Some("board-games"));
    assert_eq!(answer.topic.as_deref(), Some("Dice and cards"));
    assert_eq!(answer.rate_limit_per_user, Some(30));
    assert_eq!(answer.parent_id, Some(LOBBY));
    let event = session
        .next(|event| match event {
            GatewayEvent::ChannelUpdate(channel) if channel.id == GENERAL => Some(channel),
            _ => None,
        })
        .await;
    assert_eq!(*event, answer);
    // The body was recorded as sent.
    let recorded = session.server.admin_script().recorded();
    let last = recorded.last().expect("a recorded request");
    assert_eq!(last.method, "PATCH");
    assert_eq!(last.path, format!("/api/v1/channels/{GENERAL}"));
    assert_eq!(last.body, json(&update));

    // The announcement switch, and a cleared topic.
    let (status, answer) = session
        .call(
            Method::PATCH,
            &format!("/channels/{GENERAL}"),
            Some(json!({"type": 5, "topic": null})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["type"], 5);
    assert_eq!(answer["topic"], Value::Null);

    // A voice channel: the bitrate is clamped to the guild's maximum (96 kbps without an
    // AUDIO_BITRATE feature), the limits and the region set.
    let (status, answer) = session
        .call(
            Method::PATCH,
            &format!("/channels/{HANGOUT}"),
            Some(json!({
                "name": "Big Hangout",
                "bitrate": 200_000,
                "user_limit": 10,
                "voice_connection_limit": 3,
                "rtc_region": "us-east",
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let voice: Channel = serde_json::from_value(answer).unwrap();
    assert_eq!(voice.name.as_deref(), Some("Big Hangout"));
    assert_eq!(voice.bitrate, Some(96_000));
    assert_eq!(voice.user_limit, Some(10));
    assert_eq!(voice.voice_connection_limit, Some(3));
    assert_eq!(voice.rtc_region.as_deref(), Some("us-east"));

    // Limits: topic, slowmode, user limit, connection limit, a region that does not exist.
    for (body, path) in [
        (json!({"topic": "x".repeat(1025)}), "topic"),
        (
            json!({"rate_limit_per_user": 21_601}),
            "rate_limit_per_user",
        ),
        (json!({"name": ""}), "name"),
    ] {
        let (status, answer) = session
            .call(Method::PATCH, &format!("/channels/{GENERAL}"), Some(body))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
        assert_eq!(field_error(&answer).0, path);
    }
    for (body, path) in [
        (json!({"user_limit": 100}), "user_limit"),
        (
            json!({"voice_connection_limit": 0}),
            "voice_connection_limit",
        ),
        (json!({"bitrate": 7_999}), "bitrate"),
        (json!({"rtc_region": "moon-base"}), "rtc_region"),
    ] {
        let (status, answer) = session
            .call(Method::PATCH, &format!("/channels/{HANGOUT}"), Some(body))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
        assert_eq!(field_error(&answer).0, path);
    }
    // A category keeps the case of its name; a later READY has every change.
    let (status, answer) = session
        .call(
            Method::PATCH,
            &format!("/channels/{LOBBY}"),
            Some(json!({"name": "Front Room"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["name"], "Front Room");
    let channels = session.forked_channels_in_new_ready().await;
    assert_eq!(
        channel(&channels, LOBBY).name.as_deref(),
        Some("Front Room")
    );
    assert_eq!(channel(&channels, HANGOUT).bitrate, Some(96_000));
    assert_eq!(
        channel(&channels, GENERAL).name.as_deref(),
        Some("board-games")
    );
}

#[tokio::test]
async fn overwrites_replaced_whole() {
    let mut session = Session::start("serveradmin").await;
    let before = channel(&forked(&session.ready).channels, ANNOUNCEMENTS)
        .permission_overwrites
        .clone();
    assert_eq!(
        before.len(),
        1,
        "announcements starts with its @everyone override"
    );
    let helpers = fluxer_proto::PermissionOverwrite::role(
        HELPERS,
        Permissions::SEND_MESSAGES,
        Permissions::empty(),
    );
    let mallory = fluxer_proto::PermissionOverwrite::member(
        MALLORY,
        Permissions::empty(),
        Permissions::VIEW_CHANNEL,
    );
    let update = fluxer_proto::models::ChannelUpdateRequest {
        permission_overwrites: Some(vec![helpers.clone(), mallory.clone()]),
        ..Default::default()
    };
    let (status, answer) = session
        .call(
            Method::PATCH,
            &format!("/channels/{ANNOUNCEMENTS}"),
            Some(json(&update)),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let answer: Channel = serde_json::from_value(answer).unwrap();
    // The list sent replaced the old one: the @everyone override is gone.
    assert_eq!(answer.permission_overwrites, vec![helpers, mallory]);
    let event = session
        .next(|event| match event {
            GatewayEvent::ChannelUpdate(channel) if channel.id == ANNOUNCEMENTS => Some(channel),
            _ => None,
        })
        .await;
    assert_eq!(event.permission_overwrites, answer.permission_overwrites);
    // An empty list removes every override.
    let (status, answer) = session
        .call(
            Method::PATCH,
            &format!("/channels/{ANNOUNCEMENTS}"),
            Some(json!({"permission_overwrites": []})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["permission_overwrites"], json!([]));
    // A malformed override is refused.
    let (status, answer) = session
        .call(
            Method::PATCH,
            &format!("/channels/{ANNOUNCEMENTS}"),
            Some(json!({"permission_overwrites": [{"id": "1", "type": 7}]})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
}

#[tokio::test]
async fn positions_apply_parent_and_sibling_and_emit_bulk() {
    let mut session = Session::start("serveradmin").await;
    let path = format!("/guilds/{FORKED}/channels");
    // Drag #off-topic into Lobby, just below #general: one element, as the client sends it.
    let moved =
        fluxer_proto::models::ChannelPosition::moved(OFF_TOPIC, Some(LOBBY), Some(GENERAL), 1);
    let (status, answer) = session
        .call(Method::PATCH, &path, Some(json(&vec![moved])))
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{answer}");
    let channels = session
        .next(|event| match event {
            GatewayEvent::ChannelUpdateBulk { channels } => Some(channels),
            _ => None,
        })
        .await;
    // The bulk event carries every channel of the guild, renumbered.
    assert_eq!(channels.len(), forked(&session.ready).channels.len());
    assert_eq!(channel(&channels, OFF_TOPIC).parent_id, Some(LOBBY));
    let order = sidebar_order(&channels);
    let lobby_at = order.iter().position(|id| *id == LOBBY).unwrap();
    assert_eq!(
        &order[lobby_at..lobby_at + 4],
        &[LOBBY, GENERAL, OFF_TOPIC, ANNOUNCEMENTS]
    );
    // A later READY agrees.
    let ready_channels = session.forked_channels_in_new_ready().await;
    assert_eq!(sidebar_order(&ready_channels), order);
    let recorded = session.server.admin_script().recorded();
    assert_eq!(recorded.last().unwrap().body, json(&vec![moved]));

    // A category first: no parent, nothing before it.
    let first = fluxer_proto::models::ChannelPosition::moved(ARCHIVE, None, None, 0);
    let (status, _) = session
        .call(Method::PATCH, &path, Some(json(&vec![first])))
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let channels = session
        .next(|event| match event {
            GatewayEvent::ChannelUpdateBulk { channels } => Some(channels),
            _ => None,
        })
        .await;
    let order = sidebar_order(&channels);
    assert_eq!(
        &order[..2],
        &[ARCHIVE, OLD_NEWS],
        "a category moves with its channels"
    );

    // Refusals, as the server words them.
    for (moved, field, code_expected) in [
        // The sibling must share the new parent.
        (
            fluxer_proto::models::ChannelPosition::moved(OFF_TOPIC, Some(LOBBY), Some(OLD_NEWS), 1),
            "preceding_sibling_id",
            "PRECEDING_CHANNEL_MUST_SHARE_PARENT",
        ),
        // A category has no parent.
        (
            fluxer_proto::models::ChannelPosition::moved(ARCHIVE, Some(LOBBY), None, 0),
            "parent_id",
            "CATEGORIES_CANNOT_HAVE_PARENTS",
        ),
        // A voice channel cannot go above the text channels of its category.
        (
            fluxer_proto::models::ChannelPosition::moved(HANGOUT, Some(LOBBY), None, 0),
            "preceding_sibling_id",
            "VOICE_CHANNELS_CANNOT_BE_ABOVE_TEXT_CHANNELS",
        ),
        // Not relative to itself.
        (
            fluxer_proto::models::ChannelPosition::moved(GENERAL, Some(LOBBY), Some(GENERAL), 0),
            "preceding_sibling_id",
            "CANNOT_POSITION_CHANNEL_RELATIVE_TO_ITSELF",
        ),
    ] {
        let (status, answer) = session
            .call(Method::PATCH, &path, Some(json(&vec![moved])))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
        assert_eq!(field_error(&answer), (field, code_expected));
    }

    // 50 channels per category: a full category takes no more.
    let (status, full) = session
        .call(
            Method::POST,
            &path,
            Some(json!({"type": 4, "name": "Full"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{full}");
    let full = full["id"].as_str().unwrap().to_owned();
    for index in 0..50 {
        let (status, answer) = session
            .call(
                Method::POST,
                &path,
                Some(json!({"type": 0, "name": format!("room-{index}"), "parent_id": full})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }
    let (status, answer) = session
        .call(
            Method::PATCH,
            &path,
            Some(json!([{"id": OFF_TOPIC.to_string(), "parent_id": full, "lock_permissions": false}])),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(code(&answer), "MAX_CATEGORY_CHANNELS");
}

#[tokio::test]
async fn delete_category_orphans_children() {
    let mut session = Session::start("serveradmin").await;
    let (status, _) = session
        .call(Method::DELETE, &format!("/channels/{ARCHIVE}"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    // Its channel loses its parent first, then the category goes.
    let orphan = session
        .next(|event| match event {
            GatewayEvent::ChannelUpdate(channel) => Some(channel),
            GatewayEvent::ChannelDelete(channel) => panic!("{:?} deleted first", channel.id),
            _ => None,
        })
        .await;
    assert_eq!(orphan.id, OLD_NEWS);
    assert_eq!(orphan.parent_id, None);
    let deleted = session
        .next(|event| match event {
            GatewayEvent::ChannelDelete(channel) => Some(channel),
            _ => None,
        })
        .await;
    assert_eq!(deleted.id, ARCHIVE);
    assert_eq!(deleted.guild_id, Some(FORKED));
    // A text channel.
    let (status, _) = session
        .call(Method::DELETE, &format!("/channels/{OFF_TOPIC}"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let deleted = session
        .next(|event| match event {
            GatewayEvent::ChannelDelete(channel) => Some(channel),
            _ => None,
        })
        .await;
    assert_eq!(deleted.id, OFF_TOPIC);
    // A later READY has neither, and #old-news without a category.
    let channels = session.forked_channels_in_new_ready().await;
    assert!(
        channels
            .iter()
            .all(|channel| channel.id != ARCHIVE && channel.id != OFF_TOPIC)
    );
    assert_eq!(channel(&channels, OLD_NEWS).parent_id, None);
    // A deleted channel is unknown.
    let (status, answer) = session
        .call(Method::DELETE, &format!("/channels/{ARCHIVE}"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{answer}");
}

#[tokio::test]
async fn follower_stats_count_following_channels() {
    let session = Session::start("serveradmin").await;
    let (status, answer) = session
        .call(
            Method::GET,
            &format!("/channels/{GENERAL}/follower-stats"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let stats: fluxer_proto::models::FollowerStats = serde_json::from_value(answer).unwrap();
    assert!(!stats.has_followers());
}

#[tokio::test]
async fn member_patch_nick_roles_timeout() {
    let mut session = Session::start("serveradmin").await;
    let member_path = format!("/guilds/{FORKED}/members/{MALLORY}");
    // Nickname.
    let (status, answer) = session
        .call(
            Method::PATCH,
            &member_path,
            Some(json(&fluxer_proto::models::MemberUpdateRequest::nick(
                "Mal",
            ))),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let answer = member_of(answer);
    assert_eq!(answer.nick.as_deref(), Some("Mal"));
    let (guild, event) = session
        .next(|event| match event {
            GatewayEvent::GuildMemberUpdate { guild_id, member } => Some((guild_id, member)),
            _ => None,
        })
        .await;
    assert_eq!(guild, FORKED);
    assert_eq!(event.user.id(), MALLORY);
    assert_eq!(event.nick.as_deref(), Some("Mal"));
    // A blank nickname clears it; over 32 characters is refused.
    let (status, answer) = session
        .call(Method::PATCH, &member_path, Some(json!({"nick": null})))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert!(member_of(answer).nick.is_none());
    let (status, answer) = session
        .call(
            Method::PATCH,
            &member_path,
            Some(json!({"nick": "x".repeat(33)})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(field_error(&answer).0, "nick");

    // Roles: the whole list.
    let (status, answer) = session
        .call(
            Method::PATCH,
            &member_path,
            Some(json(&fluxer_proto::models::MemberUpdateRequest::roles(
                vec![HELPERS],
            ))),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(member_of(answer).roles, vec![HELPERS]);
    // One role at a time: PUT and DELETE, 204 and the member's update.
    let role_path = format!("{member_path}/roles/{MEMBERS}");
    let (status, _) = session.call(Method::PUT, &role_path, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let roles = session
        .next(|event| match event {
            GatewayEvent::GuildMemberUpdate { member, .. }
                if member.user.id() == MALLORY && member.roles.len() == 2 =>
            {
                Some(member.roles)
            }
            _ => None,
        })
        .await;
    assert_eq!(roles, vec![HELPERS, MEMBERS]);
    let (status, _) = session.call(Method::DELETE, &role_path, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let member = session
        .server
        .admin_script()
        .member(FORKED, MALLORY)
        .unwrap();
    assert_eq!(member["roles"], json!([HELPERS.to_string()]));
    // @everyone and unknown roles are refused.
    let (status, _) = session
        .call(
            Method::PUT,
            &format!("{member_path}/roles/{EVERYONE}"),
            None,
        )
        .await;
    assert!(status.is_client_error());

    // Timeout: an hour with a reason, then removed.
    let until = fluxer_proto::Timestamp::from_unix_millis(
        i64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis(),
        )
        .unwrap()
            + 3_600_000,
    )
    .unwrap();
    let timeout =
        fluxer_proto::models::MemberUpdateRequest::timeout(until, Some("Spam".to_owned()));
    let (status, answer) = session
        .call(Method::PATCH, &member_path, Some(json(&timeout)))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(member_of(answer).communication_disabled_until, Some(until));
    let (status, answer) = session
        .call(
            Method::PATCH,
            &member_path,
            Some(json(
                &fluxer_proto::models::MemberUpdateRequest::remove_timeout(),
            )),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(member_of(answer).communication_disabled_until, None);
    // More than 365 days is refused.
    let far =
        fluxer_proto::Timestamp::from_unix_millis(until.unix_millis() + 366 * 86_400_000).unwrap();
    let (status, answer) = session
        .call(
            Method::PATCH,
            &member_path,
            Some(json(&fluxer_proto::models::MemberUpdateRequest::timeout(
                far, None,
            ))),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(
        field_error(&answer),
        (
            "communication_disabled_until",
            "TIMEOUT_CANNOT_EXCEED_365_DAYS"
        )
    );
    // Nobody times out themselves or an administrator.
    for target in [ME, GRACE] {
        let (status, answer) = session
            .call(
                Method::PATCH,
                &format!("/guilds/{FORKED}/members/{target}"),
                Some(json(&timeout)),
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{target}: {answer}");
        assert_eq!(code(&answer), "MISSING_PERMISSIONS");
    }

    // The user's own nickname through `@me`.
    let (status, answer) = session
        .call(
            Method::PATCH,
            &format!("/guilds/{FORKED}/members/@me"),
            Some(json(&fluxer_proto::models::MemberUpdateRequest::nick(
                "Chuck",
            ))),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let answer = member_of(answer);
    assert_eq!(answer.user.id(), ME);
    assert_eq!(answer.nick.as_deref(), Some("Chuck"));
    // An unknown member.
    let (status, answer) = session
        .call(
            Method::PATCH,
            &format!("/guilds/{FORKED}/members/{SPAMFARM}"),
            Some(json!({"nick": "x"})),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{answer}");
    assert_eq!(code(&answer), "UNKNOWN_MEMBER");
}

#[tokio::test]
async fn kick_and_ban_events_in_order() {
    let mut session = Session::start("serveradmin").await;
    // Kick: 204, then `GUILD_MEMBER_REMOVE`.
    let (status, _) = session
        .call(
            Method::DELETE,
            &format!("/guilds/{FORKED}/members/{MALLORY}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (guild, user) = session
        .next(|event| match event {
            GatewayEvent::GuildMemberRemove { guild_id, user } => Some((guild_id, user.id())),
            _ => None,
        })
        .await;
    assert_eq!((guild, user), (FORKED, MALLORY));
    assert!(
        session
            .server
            .admin_script()
            .member(FORKED, MALLORY)
            .is_none()
    );

    // Ban: `GUILD_BAN_ADD`, then `GUILD_MEMBER_REMOVE`, in that order.
    let ban = fluxer_proto::models::BanCreateRequest {
        delete_message_seconds: 86_400,
        reason: Some("Spamming".to_owned()),
        ban_duration_seconds: 3_600,
    };
    let (status, answer) = session
        .call(
            Method::PUT,
            &format!("/guilds/{FORKED}/bans/{LINUS}"),
            Some(json(&ban)),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{answer}");
    let first = session
        .next(|event| match event {
            GatewayEvent::GuildBanAdd { guild_id, user } => Some(("ban", guild_id, user.id())),
            GatewayEvent::GuildMemberRemove { guild_id, user } => {
                Some(("remove", guild_id, user.id()))
            }
            _ => None,
        })
        .await;
    assert_eq!(first, ("ban", FORKED, LINUS));
    let second = session
        .next(|event| match event {
            GatewayEvent::GuildMemberRemove { guild_id, user } => Some((guild_id, user.id())),
            _ => None,
        })
        .await;
    assert_eq!(second, (FORKED, LINUS));
    // The bans list has it, temporary, by the user.
    let (status, bans) = session
        .call(Method::GET, &format!("/guilds/{FORKED}/bans"), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    let bans = fluxer_proto::models::GuildBan::list_from_value(bans);
    assert_eq!(bans.len(), 4);
    let linus = bans.iter().find(|ban| ban.user.id == LINUS).unwrap();
    assert_eq!(linus.reason.as_deref(), Some("Spamming"));
    assert_eq!(linus.moderator_id, ME);
    let expires = linus.expires_at.expect("a temporary ban expires");
    let length = expires.unix_millis() - linus.banned_at.unix_millis();
    assert!((3_599_000..=3_601_000).contains(&length), "{length}");
    // Banning a user who is not a member works too (no member removal); limits apply.
    let (status, answer) = session
        .call(
            Method::PUT,
            &format!("/guilds/{FORKED}/bans/{JUNIPER}"),
            Some(json!({"delete_message_seconds": 0, "reason": null, "ban_duration_seconds": 30})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(field_error(&answer).0, "ban_duration_seconds");
    // Nobody bans themselves or the owner... the user is the owner: themselves.
    let (status, answer) = session
        .call(
            Method::PUT,
            &format!("/guilds/{FORKED}/bans/{ME}"),
            Some(json(&fluxer_proto::models::BanCreateRequest::default())),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{answer}");
    assert_eq!(code(&answer), "UNKNOWN_MEMBER");
}

#[tokio::test]
async fn unban_and_not_banned_error() {
    let mut session = Session::start("serveradmin").await;
    let (status, bans) = session
        .call(Method::GET, &format!("/guilds/{FORKED}/bans"), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    let bans = fluxer_proto::models::GuildBan::list_from_value(bans);
    assert_eq!(bans.len(), 3);
    assert_eq!(
        bans.iter().filter(|ban| ban.expires_at.is_some()).count(),
        1
    );
    let path = format!("/guilds/{FORKED}/bans/{SPAMFARM}");
    let (status, _) = session.call(Method::DELETE, &path, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (guild, user) = session
        .next(|event| match event {
            GatewayEvent::GuildBanRemove { guild_id, user } => Some((guild_id, user.id())),
            _ => None,
        })
        .await;
    assert_eq!((guild, user), (FORKED, SPAMFARM));
    let (status, answer) = session.call(Method::DELETE, &path, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(field_error(&answer), ("user_id", "USER_IS_NOT_BANNED"));
    let (_, bans) = session
        .call(Method::GET, &format!("/guilds/{FORKED}/bans"), None)
        .await;
    assert_eq!(bans.as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn members_search_filters_sort_paging() {
    use fluxer_proto::models::{
        JoinSourceType, MemberSearchRequest, MemberSearchResponse, SortOrder,
    };
    let session = Session::start("serveradmin").await;
    let path = format!("/guilds/{FORKED}/members-search");
    let search = |request: MemberSearchRequest| {
        let session = &session;
        let path = path.clone();
        async move {
            let (status, answer) = session
                .call(Method::POST, &path, Some(json(&request)))
                .await;
            assert_eq!(status, StatusCode::OK, "{answer}");
            let answer: MemberSearchResponse = serde_json::from_value(answer).unwrap();
            answer
        }
    };
    // Paging: 40 members, newest first.
    let first = search(MemberSearchRequest {
        limit: 12,
        ..MemberSearchRequest::default()
    })
    .await;
    assert!(!first.indexing);
    assert_eq!(first.guild_id, FORKED);
    assert_eq!(first.total_result_count, 40);
    assert_eq!(first.page_result_count, 12);
    assert_eq!(first.members.len(), 12);
    let joined: Vec<i64> = first
        .members
        .iter()
        .map(|member| member.joined_at)
        .collect();
    assert!(
        joined.windows(2).all(|pair| pair[0] >= pair[1]),
        "{joined:?}"
    );
    assert_eq!(
        first.members[0].id,
        format!("{FORKED}:{}", first.members[0].user_id)
    );
    let last = search(MemberSearchRequest {
        limit: 12,
        offset: 36,
        ..MemberSearchRequest::default()
    })
    .await;
    assert_eq!(last.page_result_count, 4);
    assert_eq!(last.total_result_count, 40);
    // Oldest first.
    let oldest = search(MemberSearchRequest {
        limit: 100,
        sort_order: SortOrder::Asc,
        ..MemberSearchRequest::default()
    })
    .await;
    let joined: Vec<i64> = oldest
        .members
        .iter()
        .map(|member| member.joined_at)
        .collect();
    assert!(
        joined.windows(2).all(|pair| pair[0] <= pair[1]),
        "{joined:?}"
    );
    assert_eq!(oldest.members.len(), 40);
    // A query: username, nickname or id.
    let by_name = search(MemberSearchRequest {
        query: Some("JUNI".to_owned()),
        ..MemberSearchRequest::default()
    })
    .await;
    assert_eq!(by_name.total_result_count, 1);
    assert_eq!(by_name.members[0].user_id, JUNIPER);
    assert_eq!(by_name.members[0].nickname.as_deref(), Some("~juniper"));
    let by_id = search(MemberSearchRequest {
        query: Some(GRACE.to_string()),
        ..MemberSearchRequest::default()
    })
    .await;
    assert_eq!(by_id.total_result_count, 1);
    assert_eq!(by_id.members[0].user_id, GRACE);
    // Roles: members with all of them.
    let with_helpers = search(MemberSearchRequest {
        role_ids: vec![HELPERS],
        limit: 100,
        ..MemberSearchRequest::default()
    })
    .await;
    assert!(
        with_helpers
            .members
            .iter()
            .all(|member| member.role_ids.contains(&HELPERS))
    );
    assert!(
        with_helpers
            .members
            .iter()
            .any(|member| member.user_id == RELAY_BOT && member.is_bot)
    );
    assert_eq!(with_helpers.total_result_count, 4);
    // Dates: joined on or after 2026-10-20.
    let since = 1_792_454_400; // 2026-10-20T00:00:00Z
    let recent = search(MemberSearchRequest {
        joined_at_gte: Some(since),
        limit: 100,
        ..MemberSearchRequest::default()
    })
    .await;
    assert!(
        recent
            .members
            .iter()
            .all(|member| member.joined_at >= since)
    );
    assert!(recent.total_result_count > 0 && recent.total_result_count < 40);
    // The owner has MANAGE_GUILD: how each joined is shown, and can be filtered.
    let bots = search(MemberSearchRequest {
        join_source_type: vec![JoinSourceType::BotInvite],
        limit: 100,
        ..MemberSearchRequest::default()
    })
    .await;
    assert!(bots.total_result_count >= 1);
    assert!(
        bots.members.iter().all(|member| {
            member.supplemental.join_source_type == Some(JoinSourceType::BotInvite)
        })
    );
    // Limits.
    let (status, answer) = session
        .call(Method::POST, &path, Some(json!({"limit": 101})))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    let (status, _) = session
        .call(Method::POST, &path, Some(json!({"query": "x".repeat(101)})))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn indexing_first_answer() {
    use fluxer_proto::models::{MemberSearchRequest, MemberSearchResponse};
    let session = Session::start("serveradmin").await;
    session.server.admin_script().index_members_first();
    let path = format!("/guilds/{FORKED}/members-search");
    let body = json(&MemberSearchRequest::default());
    let (status, answer) = session.call(Method::POST, &path, Some(body.clone())).await;
    assert_eq!(status, StatusCode::OK);
    let answer: MemberSearchResponse = serde_json::from_value(answer).unwrap();
    assert!(answer.indexing);
    assert!(answer.members.is_empty());
    assert_eq!(answer.total_result_count, 0);
    // The next one has the members.
    let (_, answer) = session.call(Method::POST, &path, Some(body)).await;
    let answer: MemberSearchResponse = serde_json::from_value(answer).unwrap();
    assert!(!answer.indexing);
    assert_eq!(answer.total_result_count, 40);
}

#[tokio::test]
async fn invite_delete_event() {
    let mut session = Session::start("serveradmin").await;
    let list_path = format!("/guilds/{FORKED}/invites");
    let (status, invites) = session.call(Method::GET, &list_path, None).await;
    assert_eq!(status, StatusCode::OK, "{invites}");
    let invites: Vec<fluxer_proto::models::invite::InviteMetadata> =
        serde_json::from_value(invites).unwrap();
    // The scenario's three, and the daily-use scenario's `forked` only once.
    assert_eq!(invites.len(), 3);
    // One made now is listed too.
    let (status, created) = session
        .call(
            Method::POST,
            &format!("/channels/{GENERAL}/invites"),
            Some(json!({"max_age": 3600, "max_uses": 0, "unique": true})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let (_, invites) = session.call(Method::GET, &list_path, None).await;
    assert_eq!(invites.as_array().unwrap().len(), 4);

    for code_to_delete in ["forked", created["code"].as_str().unwrap()] {
        let (status, _) = session
            .call(Method::DELETE, &format!("/invites/{code_to_delete}"), None)
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (code_seen, channel_id, guild_id) = session
            .next(|event| match event {
                GatewayEvent::InviteDelete {
                    code,
                    channel_id,
                    guild_id,
                } => Some((code, channel_id, guild_id)),
                _ => None,
            })
            .await;
        assert_eq!(code_seen, code_to_delete);
        assert_eq!(channel_id, Some(GENERAL));
        assert_eq!(guild_id, Some(FORKED));
        let (status, answer) = session
            .call(Method::DELETE, &format!("/invites/{code_to_delete}"), None)
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(code(&answer), "UNKNOWN_INVITE");
    }
    let (_, invites) = session.call(Method::GET, &list_path, None).await;
    assert_eq!(invites.as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn sudo_required_then_password_then_token() {
    use fluxer_proto::models::{GuildDeleteRequest, Secret, SudoVerification};
    let mut session = Session::start("serveradmin").await;
    let path = format!("/guilds/{FORKED}/delete");
    // No token, no verification: the identity check is asked for.
    let (status, answer, header) = session
        .call_sudo(
            Method::POST,
            &path,
            json(&GuildDeleteRequest::default()),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert_eq!(code(&answer), "SUDO_MODE_REQUIRED");
    assert_eq!(answer["has_mfa"], false);
    assert_eq!(answer["methods"]["password"], true);
    assert!(header.is_none());
    // A token the server never issued is no better.
    let (status, answer, _) = session
        .call_sudo(Method::POST, &path, json!({}), Some("forged"))
        .await;
    assert_eq!(
        (status, code(&answer)),
        (StatusCode::FORBIDDEN, "SUDO_MODE_REQUIRED")
    );
    // The same request again with the password: done, and a token comes back.
    let body = json(&GuildDeleteRequest {
        sudo: SudoVerification::password(Secret::new(fluxer_devserver::DEMO_PASSWORD)),
    });
    let (status, answer, header) = session
        .call_sudo(Method::POST, &path, body.clone(), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{answer}");
    assert!(
        header.is_some_and(|token| !token.is_empty()),
        "the answer carries the sudo token"
    );
    let gone = session
        .next(|event| match event {
            GatewayEvent::GuildDelete { id, unavailable } => Some((id, unavailable)),
            _ => None,
        })
        .await;
    assert_eq!(gone, (FORKED, false));
    let recorded = session.server.admin_script().recorded();
    let last = recorded.last().unwrap();
    assert_eq!(last.path, format!("/api/v1{path}"));
    assert_eq!(last.body, body);
    assert_eq!(
        last.sudo_token, None,
        "verified by the password, not a token"
    );
    // Later READYs no longer have it.
    assert!(session.forked_channels_in_new_ready().await.is_empty());

    // On a fresh server: the transfer, verified with the password, hands out a token; with
    // it the delete is not asked again (and fails on the owner check instead), without it,
    // it is.
    let session = Session::start("serveradmin").await;
    let (status, answer, header) = session
        .call_sudo(
            Method::POST,
            &format!("/guilds/{FORKED}/transfer-ownership"),
            json!({"new_owner_id": GRACE.to_string(), "password": fluxer_devserver::DEMO_PASSWORD}),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let token = header.expect("the sudo token");
    let (status, answer, _) = session
        .call_sudo(Method::POST, &path, json!({}), Some(&token))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert_eq!(code(&answer), "MISSING_PERMISSIONS");
    let (status, answer, _) = session
        .call_sudo(Method::POST, &path, json!({}), None)
        .await;
    assert_eq!(
        (status, code(&answer)),
        (StatusCode::FORBIDDEN, "SUDO_MODE_REQUIRED")
    );
}

#[tokio::test]
async fn wrong_password_field_error() {
    let session = Session::start("serveradmin").await;
    let (status, answer, header) = session
        .call_sudo(
            Method::POST,
            &format!("/guilds/{FORKED}/delete"),
            json!({"password": "not it"}),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(field_error(&answer), ("password", "INVALID_PASSWORD"));
    assert!(header.is_none());
    let body: fluxer_proto::errors::ApiErrorBody = serde_json::from_value(answer).unwrap();
    assert!(body.is_sudo_verification_failure());
    // Nothing was deleted, and nothing recorded.
    assert!(!session.forked_channels_in_new_ready().await.is_empty());
    assert!(
        session
            .server
            .admin_script()
            .recorded()
            .iter()
            .all(|request| !request.path.ends_with("/delete"))
    );
}

#[tokio::test]
async fn totp_when_account_has_2fa() {
    let session = Session::start("serveradmin").await;
    session.server.admin_script().set_account_has_2fa(true);
    let path = format!("/guilds/{FORKED}/transfer-ownership");
    // With an authenticator, the password is not accepted.
    let (status, answer, _) = session
        .call_sudo(
            Method::POST,
            &path,
            json!({"new_owner_id": GRACE.to_string(), "password": fluxer_devserver::DEMO_PASSWORD}),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert_eq!(code(&answer), "SUDO_MODE_REQUIRED");
    assert_eq!(answer["has_mfa"], true);
    assert_eq!(answer["methods"]["totp"], true);
    // A wrong code is a field error on `mfa_code`.
    let (status, answer, _) = session
        .call_sudo(
            Method::POST,
            &path,
            json!({"new_owner_id": GRACE.to_string(), "mfa_method": "totp", "mfa_code": "123456"}),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(field_error(&answer), ("mfa_code", "INVALID_MFA_CODE"));
    // The scenario's code works.
    let (status, answer, header) = session
        .call_sudo(
            Method::POST,
            &path,
            json!({
                "new_owner_id": GRACE.to_string(),
                "mfa_method": "totp",
                "mfa_code": fluxer_devserver::MFA_CODE,
            }),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert!(header.is_some());
    // An `mfa_level` change asks too; with an authenticator the owner may require 2FA. The
    // user is no longer the owner, so a fresh session checks it.
    let session = Session::start("serveradmin").await;
    let guild_path = format!("/guilds/{FORKED}");
    let (status, answer, _) = session
        .call_sudo(Method::PATCH, &guild_path, json!({"mfa_level": 1}), None)
        .await;
    assert_eq!(
        (status, code(&answer)),
        (StatusCode::FORBIDDEN, "SUDO_MODE_REQUIRED")
    );
    // Without 2FA on the account the change itself is refused after the check.
    let (status, answer, _) = session
        .call_sudo(
            Method::PATCH,
            &guild_path,
            json!({"mfa_level": 1, "password": fluxer_devserver::DEMO_PASSWORD}),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(
        field_error(&answer),
        ("mfa_level", "MUST_ENABLE_2FA_BEFORE_REQUIRING_FOR_MODS")
    );
    session.server.admin_script().set_account_has_2fa(true);
    let (status, answer, _) = session
        .call_sudo(
            Method::PATCH,
            &guild_path,
            json!({"mfa_level": 1, "mfa_method": "totp", "mfa_code": fluxer_devserver::MFA_CODE}),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["mfa_level"], 1);
    // The same level again is not a change and asks nothing.
    let (status, answer, _) = session
        .call_sudo(Method::PATCH, &guild_path, json!({"mfa_level": 1}), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
}

#[tokio::test]
async fn transfer_changes_owner_and_emits_guild_update() {
    use fluxer_proto::models::{Secret, SudoVerification, TransferOwnershipRequest};
    let mut session = Session::start("serveradmin").await;
    let path = format!("/guilds/{FORKED}/transfer-ownership");
    let request = |new_owner_id| {
        json(&TransferOwnershipRequest {
            new_owner_id,
            sudo: SudoVerification::password(Secret::new(fluxer_devserver::DEMO_PASSWORD)),
        })
    };
    // Not to a bot, not to someone who is not a member.
    let (status, answer, _) = session
        .call_sudo(Method::POST, &path, request(RELAY_BOT), None)
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(code(&answer), "CANNOT_TRANSFER_OWNERSHIP_TO_BOT");
    let (status, answer, _) = session
        .call_sudo(Method::POST, &path, request(SPAMFARM), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{answer}");
    assert_eq!(code(&answer), "UNKNOWN_MEMBER");
    // To grace: the answer and `GUILD_UPDATE` carry the new owner.
    let (status, answer, header) = session
        .call_sudo(Method::POST, &path, request(GRACE), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert!(header.is_some());
    let guild: Guild = serde_json::from_value(answer).unwrap();
    assert_eq!(guild.owner_id, GRACE);
    let event = session
        .next(|event| match event {
            GatewayEvent::GuildUpdate(guild) => Some(guild),
            _ => None,
        })
        .await;
    assert_eq!(event.owner_id, GRACE);
    let (properties, _) = session.forked_in_new_ready().await;
    assert_eq!(properties.owner_id, GRACE);
    // No longer the owner: another transfer is refused.
    let (status, answer, _) = session
        .call_sudo(Method::POST, &path, request(ADA), None)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert_eq!(code(&answer), "MISSING_PERMISSIONS");
}

#[tokio::test]
async fn moderator_refusals() {
    use fluxer_proto::models::{MemberSearchRequest, MemberSearchResponse};
    let session = Session::start("serveradmin_moderator").await;
    let forbidden = |status: StatusCode, answer: &Value| {
        assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
        assert_eq!(code(answer), "MISSING_PERMISSIONS");
    };
    // grace (Admins) is above the user, ada owns the guild: neither can be managed. Kicking
    // the owner reads as an unknown member (`removeMember`).
    let (status, answer) = session
        .call(
            Method::DELETE,
            &format!("/guilds/{FORKED}/members/{ADA}"),
            None,
        )
        .await;
    assert_eq!(
        (status, code(&answer)),
        (StatusCode::NOT_FOUND, "UNKNOWN_MEMBER")
    );
    for target in [GRACE, ADA] {
        let member_path = format!("/guilds/{FORKED}/members/{target}");
        if target == GRACE {
            let (status, answer) = session.call(Method::DELETE, &member_path, None).await;
            forbidden(status, &answer);
        }
        let (status, answer) = session
            .call(Method::PATCH, &member_path, Some(json!({"nick": "x"})))
            .await;
        forbidden(status, &answer);
        let (status, answer) = session
            .call(
                Method::PUT,
                &format!("/guilds/{FORKED}/bans/{target}"),
                Some(json(&fluxer_proto::models::BanCreateRequest::default())),
            )
            .await;
        forbidden(status, &answer);
    }
    // A role above the user's own cannot be given; one below can.
    let (status, answer) = session
        .call(
            Method::PUT,
            &format!("/guilds/{FORKED}/members/{MALLORY}/roles/{ADMINS}"),
            None,
        )
        .await;
    forbidden(status, &answer);
    let (status, _) = session
        .call(
            Method::PUT,
            &format!("/guilds/{FORKED}/members/{MALLORY}/roles/{HELPERS}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    // The guild invites need MANAGE_GUILD.
    let (status, answer) = session
        .call(Method::GET, &format!("/guilds/{FORKED}/invites"), None)
        .await;
    forbidden(status, &answer);
    let (status, answer) = session.call(Method::DELETE, "/invites/forked", None).await;
    forbidden(status, &answer);
    // An override that grants what the user lacks.
    let (status, answer) = session
        .call(
            Method::PATCH,
            &format!("/channels/{GENERAL}"),
            Some(json!({"permission_overwrites": [
                {"id": HELPERS.to_string(), "type": 0, "allow": Permissions::MANAGE_GUILD.bits().to_string(), "deny": "0"}
            ]})),
        )
        .await;
    forbidden(status, &answer);
    // Deleting the guild: the identity check first, then the owner check.
    let (status, answer, _) = session
        .call_sudo(
            Method::POST,
            &format!("/guilds/{FORKED}/delete"),
            json!({"password": fluxer_devserver::DEMO_PASSWORD}),
            None,
        )
        .await;
    forbidden(status, &answer);
    // The members page: no join details without MANAGE_GUILD.
    let (status, answer) = session
        .call(
            Method::POST,
            &format!("/guilds/{FORKED}/members-search"),
            Some(json(&MemberSearchRequest {
                limit: 100,
                ..MemberSearchRequest::default()
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let answer: MemberSearchResponse = serde_json::from_value(answer).unwrap();
    assert!(
        answer
            .members
            .iter()
            .all(|member| member.supplemental == Default::default())
    );
    // A member below the user can be kicked.
    let (status, _) = session
        .call(
            Method::DELETE,
            &format!("/guilds/{FORKED}/members/{MALLORY}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

// ---- the rest of the server reads the administration state (#723) ---------------------------

/// A role made and given through the administration routes, and a channel's overrides set
/// there, decide what the chat checks allow: @everyone may not write in #general, the new
/// role may, and the moderator can write once they hold it.
#[tokio::test]
async fn chat_checks_read_roles_and_overrides_as_they_are_now() {
    let session = Session::start("serveradmin_moderator").await;
    let send = || async {
        session
            .call(
                Method::POST,
                &format!("/channels/{GENERAL}/messages"),
                Some(json!({"content": "Can I still talk here?"})),
            )
            .await
    };
    assert_eq!(send().await.0, StatusCode::OK);

    let (status, role) = session
        .call(
            Method::POST,
            &format!("/guilds/{FORKED}/roles"),
            Some(json!({"name": "Speakers"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{role}");
    let speakers = role["id"].as_str().expect("the role's id").to_owned();
    let send_messages = Permissions::SEND_MESSAGES.bits().to_string();
    let (status, body) = session
        .call(
            Method::PATCH,
            &format!("/channels/{GENERAL}"),
            Some(json!({"permission_overwrites": [
                {"id": EVERYONE.to_string(), "type": 0, "deny": send_messages},
                {"id": speakers, "type": 0, "allow": send_messages},
            ]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = send().await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(code(&body), "MISSING_PERMISSIONS");

    let (status, body) = session
        .call(
            Method::PATCH,
            &format!("/guilds/{FORKED}/members/@me"),
            Some(json!({"roles": [MODERATORS.to_string(), speakers]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = send().await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// A member's roles changed through the administration routes are those of their member
/// list row.
#[tokio::test]
async fn member_list_rows_carry_the_roles_as_they_are_now() {
    use fluxer_proto::gateway::{
        GuildSubscription, LazyRequest, MemberListItem, MemberListOp, MemberListRange,
    };

    let mut session = Session::start("serveradmin").await;
    let (status, body) = session
        .call(
            Method::PATCH,
            &format!("/guilds/{FORKED}/members/{MALLORY}"),
            Some(json!({"roles": [HELPERS.to_string()]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    session.gateway.send(
        LazyRequest::guild(
            FORKED,
            GuildSubscription {
                active: Some(true),
                member_list_channels: Some([(GENERAL, vec![MemberListRange(0, 99)])].into()),
                ..GuildSubscription::default()
            },
        )
        .into_envelope(),
    );
    let update = session
        .next(|event| match event {
            GatewayEvent::GuildMemberListUpdate(update) => Some(update),
            _ => None,
        })
        .await;
    let rows: Vec<&GuildMember> = update
        .ops
        .iter()
        .flat_map(|op| match op {
            MemberListOp::Sync { items, .. } => items.as_slice(),
            _ => &[],
        })
        .filter_map(|item| match item {
            MemberListItem::Member(member) => Some(&member.member),
            _ => None,
        })
        .collect();
    let mallory = rows
        .iter()
        .find(|member| member.user.id() == MALLORY)
        .expect("mallory's row");
    assert_eq!(mallory.roles, vec![HELPERS]);
}
