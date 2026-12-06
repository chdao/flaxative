//! Guild membership (create, leave, leave a group DM), creating channels (#663) and member
//! voice moderation against `wiremock`.
//!
//! Routes as `api/guild/controllers/GuildBaseController.ts`,
//! `api/channel/controllers/ChannelController.ts` and `GuildMemberController.ts` serve them;
//! requests as the original sends them (`useLeaveGuild.tsx`, `useLeaveGroup.tsx`,
//! `feat/member/commands/GuildMemberCommands.ts:35,66`).

use fluxer_api::{ApiClient, ApiError};
use fluxer_proto::models::{
    GuildChannelCreate, GuildCreateRequest, GuildUpdateRequest, MemberVoicePatch,
};
use fluxer_proto::{ChannelType, Snowflake, errors};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_json, method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const GUILD_CREATE: &str = include_str!("../../../fixtures/rest/guild_create.json");
const MEMBER: &str = include_str!("../../../fixtures/rest/member.json");
const VOICE_PATCHES: &str = include_str!("../../../fixtures/rest/member_voice_patch.json");
const CHANNEL_TEXT: &str = include_str!("../../../fixtures/rest/channel_text.json");
const NAME_EMPTY: &str = include_str!("../../../fixtures/errors/channel_name_empty.json");
const MAX_CHANNELS: &str = include_str!("../../../fixtures/errors/max_guild_channels.json");
const NO_PERMISSION: &str = include_str!("../../../fixtures/errors/missing_permissions.json");
const CHANNELS_PATH: &str = "/api/v1/guilds/1533494601170563073/channels";
/// The category #general of `channel_text.json` is in.
const CATEGORY: Snowflake = Snowflake(1_533_494_601_300_586_498);
const GUILD: Snowflake = Snowflake(1_533_494_601_170_563_073);
const GROUP: Snowflake = Snowflake(1_554_246_065_299_914_760);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const VOICE: Snowflake = Snowflake(1_533_494_601_414_258_700);
const MEMBER_PATH: &str = "/api/v1/guilds/1533494601170563073/members/1554240000000000002";

fn client(server: &MockServer) -> ApiClient {
    ApiClient::new(
        Url::parse(&server.uri()).expect("mock server URL"),
        Uuid::nil(),
    )
    .with_token(SecretString::from(TOKEN))
}

/// The URL has no query string at all (not even a bare `?`).
fn no_query(request: &Request) -> bool {
    request.url.query().is_none()
}

#[tokio::test]
async fn create_guild_with_icon_data_uri() {
    let server = MockServer::start().await;
    let icon = "data:image/png;base64,iVBORw0KGgo=";
    Mock::given(method("POST"))
        .and(path("/api/v1/guilds"))
        .and(body_json(json!({"name": "Board games", "icon": icon})))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(GUILD_CREATE.to_owned(), "application/json"),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/guilds"))
        .and(body_json(json!({"name": "No icon"})))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(GUILD_CREATE.to_owned(), "application/json"),
        )
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    let guild = api
        .create_guild(&GuildCreateRequest {
            name: "Board games".into(),
            icon: Some(icon.into()),
            template: None,
        })
        .await
        .expect("created");
    assert_eq!(guild.id, Snowflake(1_570_000_000_000_000_001));
    assert_eq!(
        guild.system_channel_id,
        Some(Snowflake(1_570_000_000_000_000_003))
    );
    api.create_guild(&GuildCreateRequest {
        name: "No icon".into(),
        icon: None,
        template: None,
    })
    .await
    .expect("created without an icon");
}

/// `delete_messages` travels only when true.
#[tokio::test]
async fn leave_guild_query_flags() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path("/api/v1/users/@me/guilds/1533494601170563073"))
        .and(no_query)
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/api/v1/users/@me/guilds/1533494601170563073"))
        .and(query_param("delete_messages", "true"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    api.leave_guild(GUILD, false).await.expect("left");
    api.leave_guild(GUILD, true)
        .await
        .expect("left, deleting messages");
}

/// `silent` and `delete_messages` each travel only when true.
#[tokio::test]
async fn leave_group_query_flags() {
    let server = MockServer::start().await;
    let group = "/api/v1/channels/1554246065299914760";
    Mock::given(method("DELETE"))
        .and(path(group))
        .and(no_query)
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(group))
        .and(query_param("silent", "true"))
        .and(query_param_is_missing("delete_messages"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(group))
        .and(query_param_is_missing("silent"))
        .and(query_param("delete_messages", "true"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(group))
        .and(query_param("silent", "true"))
        .and(query_param("delete_messages", "true"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    for (silent, delete_messages) in [(false, false), (true, false), (false, true), (true, true)] {
        api.leave_group_dm(GROUP, silent, delete_messages)
            .await
            .expect("left the group");
    }
}

/// Mute, deafen, move and disconnect each send only their fields, as in
/// `member_voice_patch.json`; a disconnect sends `channel_id: null`.
#[tokio::test]
async fn member_voice_patch_mute_deaf_move_disconnect() {
    let bodies: Vec<Value> = serde_json::from_str(VOICE_PATCHES).expect("voice patch fixture");
    let patches = [
        MemberVoicePatch::mute(true),
        MemberVoicePatch::deaf(false),
        MemberVoicePatch::move_to(VOICE, Some("c0nn3ct10n".into())),
        MemberVoicePatch::disconnect(Some("c0nn3ct10n".into())),
    ];
    assert_eq!(bodies.len(), patches.len());
    for (patch, body) in patches.iter().zip(&bodies) {
        let server = MockServer::start().await;
        Mock::given(method("PATCH"))
            .and(path(MEMBER_PATH))
            .and(body_json(body))
            .respond_with(
                ResponseTemplate::new(200).set_body_raw(MEMBER.to_owned(), "application/json"),
            )
            .expect(1)
            .mount(&server)
            .await;

        client(&server)
            .update_member_voice(GUILD, ADA, patch)
            .await
            .unwrap_or_else(|error| panic!("{body} was not sent: {error}"));
    }
    assert_eq!(bodies[3]["channel_id"], Value::Null);
}

#[tokio::test]
async fn member_voice_error_code_preserved() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(MEMBER_PATH))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "code": "USER_NOT_IN_VOICE",
            "message": "User is not in a voice channel"
        })))
        .mount(&server)
        .await;

    let error = client(&server)
        .update_member_voice(GUILD, ADA, &MemberVoicePatch::disconnect(None))
        .await
        .expect_err("refused");
    let ApiError::Http { status, code, .. } = error else {
        panic!("expected an HTTP error, got {error:?}");
    };
    assert_eq!(status, 400);
    assert_eq!(code.as_deref(), Some(errors::USER_NOT_IN_VOICE));
}

#[tokio::test]
async fn error_code_preserved() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/guilds"))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({
            "code": "UNCLAIMED_ACCOUNT_CANNOT_CREATE_GUILDS",
            "message": "Unclaimed accounts cannot create guilds"
        })))
        .mount(&server)
        .await;

    let error = client(&server)
        .create_guild(&GuildCreateRequest {
            name: "Board games".into(),
            icon: None,
            template: None,
        })
        .await
        .expect_err("refused");
    let ApiError::Http { status, code, .. } = error else {
        panic!("expected an HTTP error, got {error:?}");
    };
    assert_eq!(status, 403);
    assert_eq!(
        code.as_deref(),
        Some(errors::UNCLAIMED_ACCOUNT_CANNOT_CREATE_GUILDS)
    );
}

#[tokio::test]
async fn create_guild_channel_posts_the_modal_body() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(CHANNELS_PATH))
        .and(body_json(json!({
            "name": "general",
            "url": null,
            "type": 0,
            "parent_id": "1533494601300586498",
            "bitrate": null,
            "user_limit": null,
            "voice_connection_limit": null,
        })))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(CHANNEL_TEXT.to_owned(), "application/json"),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(CHANNELS_PATH))
        .and(body_json(json!({
            "name": "Games",
            "url": null,
            "type": 4,
            "parent_id": null,
            "bitrate": null,
            "user_limit": null,
            "voice_connection_limit": null,
        })))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(CHANNEL_TEXT.to_owned(), "application/json"),
        )
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    let channel = api
        .create_guild_channel(
            GUILD,
            &GuildChannelCreate::channel(
                ChannelType::GuildText,
                "general".to_owned(),
                None,
                Some(CATEGORY),
            ),
        )
        .await
        .expect("created");
    assert_eq!(channel.id, Snowflake(1_533_494_601_355_112_451));
    assert_eq!(channel.r#type, ChannelType::GuildText);
    assert_eq!(channel.parent_id, Some(CATEGORY));
    api.create_guild_channel(GUILD, &GuildChannelCreate::category("Games".to_owned()))
        .await
        .expect("category created");
}

/// Each refusal the modal shows keeps its code and the server's message; a validation
/// refusal reads as its fields' messages (`extractErrorMessage`).
#[tokio::test]
async fn create_guild_channel_refusals() {
    for (status, body, want_code, want_message) in [
        (
            403,
            NO_PERMISSION,
            errors::MISSING_PERMISSIONS,
            "You don't have the permissions required to perform this action.",
        ),
        (
            400,
            MAX_CHANNELS,
            errors::MAX_GUILD_CHANNELS,
            "You've reached the maximum of 500 community channels.",
        ),
        (
            400,
            NAME_EMPTY,
            errors::INVALID_FORM_BODY,
            "Name can't be empty after normalization.",
        ),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path(CHANNELS_PATH))
            .respond_with(
                ResponseTemplate::new(status).set_body_raw(body.to_owned(), "application/json"),
            )
            .mount(&server)
            .await;
        let error = client(&server)
            .create_guild_channel(GUILD, &GuildChannelCreate::category(" ".to_owned()))
            .await
            .expect_err("refused");
        let ApiError::Http {
            status: got,
            code,
            message,
        } = error
        else {
            panic!("expected an HTTP error, got {error:?}");
        };
        assert_eq!(got, status);
        assert_eq!(code.as_deref(), Some(want_code));
        assert_eq!(message, want_message);
    }
}

/// Several field errors: each distinct message once, in order.
#[tokio::test]
async fn validation_messages_are_joined_once_each() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(CHANNELS_PATH))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "code": "INVALID_FORM_BODY",
            "message": "Input Validation Error",
            "errors": [
                {"path": "name", "code": "STRING_LENGTH_INVALID", "message": "Too long."},
                {"path": "url", "code": "URL_INVALID", "message": "Bad URL."},
                {"path": "name", "code": "STRING_LENGTH_INVALID", "message": "Too long."}
            ]
        })))
        .mount(&server)
        .await;
    let error = client(&server)
        .create_guild_channel(GUILD, &GuildChannelCreate::category("x".to_owned()))
        .await
        .expect_err("refused");
    let ApiError::Http { message, .. } = error else {
        panic!("expected an HTTP error, got {error:?}");
    };
    assert_eq!(message, "Too long. Bad URL.");
}

/// A community save refused field by field keeps the fields (#749): `ApiError::Invalid`, with
/// the joined message; a wrong answer to the identity check stays `ApiError::Http`.
#[tokio::test]
async fn update_guild_keeps_field_errors() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(format!("/api/v1/guilds/{GUILD}")))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "code": "INVALID_FORM_BODY",
            "message": "Input Validation Error",
            "errors": [
                {"path": "name", "code": "STRING_LENGTH_INVALID", "message": "Too long."},
                {"path": "icon", "code": "INVALID_IMAGE", "message": "Bad image."}
            ]
        })))
        .mount(&server)
        .await;
    let error = client(&server)
        .update_guild(GUILD, &GuildUpdateRequest::default())
        .await
        .expect_err("refused");
    let ApiError::Invalid { message, fields } = error else {
        panic!("expected field errors, got {error:?}");
    };
    assert_eq!(message, "Too long. Bad image.");
    let paths: Vec<&str> = fields.iter().map(|field| field.path.as_str()).collect();
    assert_eq!(paths, ["name", "icon"]);

    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(format!("/api/v1/guilds/{GUILD}")))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "code": "INVALID_FORM_BODY",
            "message": "Input Validation Error",
            "errors": [{"path": "password", "code": "INVALID_PASSWORD", "message": "Wrong."}]
        })))
        .mount(&server)
        .await;
    let error = client(&server)
        .update_guild(GUILD, &GuildUpdateRequest::default())
        .await
        .expect_err("refused");
    assert!(error.is_sudo_verification_failure(), "{error:?}");
}
