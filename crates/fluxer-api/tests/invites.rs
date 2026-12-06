//! Invites (`/invites/{code}`, `/channels/{id}/invites`) against `wiremock`.
//!
//! Routes as `api/invite/InviteController.ts` serves them; requests as the original sends them
//! (`feat/invite/commands/InviteCommands.tsx`, `InviteModal.tsx`).

use fluxer_api::{ApiClient, ApiError};
use fluxer_proto::models::{ChannelInviteCreate, InviteType};
use fluxer_proto::{Snowflake, errors};
use secrecy::SecretString;
use serde_json::json;
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const GUILD_INVITE: &str = include_str!("../../../fixtures/rest/invite_guild.json");
const GROUP_INVITE: &str = include_str!("../../../fixtures/rest/invite_group_dm.json");
const METADATA: &str = include_str!("../../../fixtures/rest/invite_metadata.json");
const UNKNOWN: &str = include_str!("../../../fixtures/rest/invite_unknown.json");
const GENERAL: Snowflake = Snowflake(1_533_494_601_355_112_451);

fn client(server: &MockServer) -> ApiClient {
    ApiClient::new(
        Url::parse(&server.uri()).expect("mock server URL"),
        Uuid::nil(),
    )
    .with_token(SecretString::from(TOKEN))
}

fn json_body(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.to_owned(), "application/json")
}

/// `GET /invites/{code}` is public (`security: []`): the signed-in client does not send its
/// token with it.
#[tokio::test]
async fn invite_get_has_no_authorization() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/invites/forked"))
        .and(|request: &Request| !request.headers.contains_key("authorization"))
        .and(header(
            "x-fluxer-client-installation-id",
            Uuid::nil().to_string(),
        ))
        .respond_with(json_body(GUILD_INVITE))
        .expect(1)
        .mount(&server)
        .await;

    let invite = client(&server).invite("forked").await.expect("the invite");
    assert_eq!(invite.code, "forked");
    assert_eq!(invite.r#type, InviteType::Guild);
    assert!(invite.guild.is_some());
}

#[tokio::test]
async fn invite_get_group_dm() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/invites/w33kend"))
        .respond_with(json_body(GROUP_INVITE))
        .expect(1)
        .mount(&server)
        .await;

    let invite = client(&server).invite("w33kend").await.expect("the invite");
    assert_eq!(invite.r#type, InviteType::GroupDm);
}

#[tokio::test]
async fn accept_invite_post_empty_object() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/invites/forked"))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({})))
        .respond_with(json_body(GUILD_INVITE))
        .expect(1)
        .mount(&server)
        .await;

    let invite = client(&server)
        .accept_invite("forked")
        .await
        .expect("joined");
    assert_eq!(invite.channel.id, GENERAL);
}

#[tokio::test]
async fn unknown_invite_keeps_its_code() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/invites/gone"))
        .respond_with(ResponseTemplate::new(404).set_body_raw(UNKNOWN, "application/json"))
        .mount(&server)
        .await;

    let error = client(&server).invite("gone").await.expect_err("unknown");
    let ApiError::Http { status, code, .. } = error else {
        panic!("expected an HTTP error, got {error:?}");
    };
    assert_eq!(status, 404);
    assert_eq!(code.as_deref(), Some(errors::UNKNOWN_INVITE));
}

/// The modal's invite: 7 days, no use limit, not temporary; `unique` left out.
#[tokio::test]
async fn create_invite_body_defaults() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/channels/1533494601355112451/invites"))
        .and(body_json(
            json!({"max_age": 604_800, "max_uses": 0, "temporary": false}),
        ))
        .respond_with(json_body(METADATA))
        .expect(1)
        .mount(&server)
        .await;

    let created = client(&server)
        .create_channel_invite(GENERAL, &ChannelInviteCreate::default())
        .await
        .expect("created");
    assert_eq!(created.invite.code, "Xk3mQ9aB");
    assert_eq!(created.max_age, Some(604_800));
}

#[tokio::test]
async fn channel_invites_list() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/channels/1533494601355112451/invites"))
        .respond_with(json_body(&format!("[{METADATA}]")))
        .expect(1)
        .mount(&server)
        .await;

    let invites = client(&server)
        .channel_invites(GENERAL)
        .await
        .expect("the list");
    assert_eq!(invites.len(), 1);
    assert_eq!(invites[0].uses, 0);
}
