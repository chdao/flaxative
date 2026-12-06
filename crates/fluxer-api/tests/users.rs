//! `GET /users/{id}/profile` against `wiremock`.

use fluxer_api::{ApiClient, ApiError};
use fluxer_proto::{Snowflake, UserProfileQuery};
use secrecy::SecretString;
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{header, method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, ResponseTemplate};

const PROFILE: &str = include_str!("../../../fixtures/rest/user_profile.json");
const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);

fn client(server: &MockServer) -> ApiClient {
    ApiClient::new(
        Url::parse(&server.uri()).expect("mock server URL"),
        Uuid::nil(),
    )
    .with_token(SecretString::from(TOKEN))
}

#[tokio::test]
async fn profile_sends_the_guild_and_the_flags_asked_for() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/users/1554240000000000002/profile"))
        .and(query_param("guild_id", "1554245914976059392"))
        .and(query_param("with_mutual_guilds", "true"))
        .and(query_param_is_missing("with_mutual_friends"))
        .and(header("authorization", TOKEN))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(PROFILE.to_owned(), "application/json"),
        )
        .expect(1)
        .mount(&server)
        .await;

    let profile = client(&server)
        .user_profile(
            ADA,
            &UserProfileQuery {
                guild_id: Some(GUILD),
                with_mutual_friends: false,
                with_mutual_guilds: true,
            },
        )
        .await
        .expect("the profile");
    assert_eq!(profile.user.id, ADA);
    assert!(profile.guild_member_profile.is_some());
}

#[tokio::test]
async fn profile_without_a_guild_sends_no_query() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/users/1554240000000000002/profile"))
        .and(query_param_is_missing("guild_id"))
        .and(query_param_is_missing("with_mutual_guilds"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(PROFILE.to_owned(), "application/json"),
        )
        .expect(1)
        .mount(&server)
        .await;
    client(&server)
        .user_profile(ADA, &UserProfileQuery::default())
        .await
        .expect("the profile");
}

#[tokio::test]
async fn a_hidden_profile_is_an_http_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/users/1554240000000000002/profile"))
        .respond_with(ResponseTemplate::new(403).set_body_raw(
            r#"{"code":"MISSING_ACCESS","message":"Missing Access"}"#,
            "application/json",
        ))
        .mount(&server)
        .await;
    let error = client(&server)
        .user_profile(ADA, &UserProfileQuery::default())
        .await
        .expect_err("403");
    assert!(
        matches!(error, ApiError::Http { status: 403, ref code, .. } if code.as_deref() == Some("MISSING_ACCESS")),
        "{error:?}"
    );
}

#[tokio::test]
async fn create_dm_posts_the_recipient() {
    const DM: &str = include_str!("../../../fixtures/rest/channel_dm.json");
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/users/@me/channels"))
        .and(wiremock::matchers::body_json(
            serde_json::json!({"recipient_id": "1554240000000000002"}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_raw(DM.to_owned(), "application/json"))
        .expect(1)
        .mount(&server)
        .await;
    let channel = client(&server).create_dm(ADA).await.expect("the DM");
    assert_eq!(channel.r#type, fluxer_proto::ChannelType::Dm);
}

/// `GET /users/check-tag` (#1093): the name and the tag as query parameters, `taken` read.
#[tokio::test]
async fn check_tag_reads_taken() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/users/check-tag"))
        .and(query_param("username", "marty"))
        .and(query_param("discriminator", "0042"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            include_str!("../../../fixtures/rest/user_check_tag.json"),
            "application/json",
        ))
        .expect(1)
        .mount(&server)
        .await;
    assert!(
        client(&server)
            .check_tag("marty", "0042")
            .await
            .expect("checked")
    );
}
