//! Community settings, deletion and ownership transfer against `wiremock`.
//!
//! Routes as `api/guild/controllers/GuildBaseController.ts:211-277` (PATCH `/guilds/{id}`,
//! POST `/guilds/{id}/delete`, 204) and `GuildMemberController.ts:194-224` (POST
//! `/guilds/{id}/transfer-ownership`, the guild) serve them; bodies as
//! `S/guild/GuildRequestSchemas.ts` shapes them (the fixtures of `fixtures/rest`).

use fluxer_api::ApiClient;
use fluxer_proto::models::{
    GuildDeleteRequest, GuildUpdateRequest, Secret, SudoVerification, TransferOwnershipRequest,
};
use fluxer_proto::{Guild, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const GUILD_UPDATE: &str = include_str!("../../../fixtures/rest/guild_update_request.json");
const GUILD_ADMIN: &str = include_str!("../../../fixtures/rest/guild_response_admin.json");
const TRANSFER: &str = include_str!("../../../fixtures/rest/transfer_ownership.json");
const DELETE_SUDO: &str = include_str!("../../../fixtures/rest/guild_delete_sudo.json");
const GUILD: Snowflake = Snowflake(1_533_494_601_170_563_073);
const GUILD_PATH: &str = "/api/v1/guilds/1533494601170563073";

fn client(server: &MockServer) -> ApiClient {
    ApiClient::new(
        Url::parse(&server.uri()).expect("mock server URL"),
        Uuid::nil(),
    )
    .with_token(SecretString::from(TOKEN))
}

fn fixture(text: &str) -> Value {
    serde_json::from_str(text).expect("fixture is JSON")
}

fn guild_answer() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(GUILD_ADMIN.to_owned(), "application/json")
}

#[tokio::test]
async fn update_guild_patch_body_and_answer() {
    let server = MockServer::start().await;
    // The whole fixture: every field the Overview and Moderation tabs write, the full feature
    // list and the identity check's code (a change of `mfa_level`).
    Mock::given(method("PATCH"))
        .and(path(GUILD_PATH))
        .and(body_json(fixture(GUILD_UPDATE)))
        .respond_with(guild_answer())
        .expect(1)
        .mount(&server)
        .await;
    // Only what changed goes out: a rename is `{name}`.
    Mock::given(method("PATCH"))
        .and(path(GUILD_PATH))
        .and(body_json(json!({"name": "Renamed"})))
        .respond_with(guild_answer())
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    let request: GuildUpdateRequest = serde_json::from_str(GUILD_UPDATE).expect("request");
    let answer = api.update_guild(GUILD, &request).await.expect("updated");
    let expected: Guild = serde_json::from_str(GUILD_ADMIN).expect("guild");
    assert_eq!(answer.value, expected);
    assert_eq!(answer.token, None, "no sudo header in the answer");

    let rename = GuildUpdateRequest {
        name: Some("Renamed".into()),
        ..GuildUpdateRequest::default()
    };
    let answer = api.update_guild(GUILD, &rename).await.expect("renamed");
    assert_eq!(answer.value.id, GUILD);
}

#[tokio::test]
async fn delete_guild_is_post_delete() {
    let server = MockServer::start().await;
    // A first try is `{}`; the replay after the identity check carries the password.
    Mock::given(method("POST"))
        .and(path(format!("{GUILD_PATH}/delete")))
        .and(body_json(json!({})))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{GUILD_PATH}/delete")))
        .and(body_json(fixture(DELETE_SUDO)))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    let answer = api
        .delete_guild(GUILD, &GuildDeleteRequest::default())
        .await
        .expect("deleted");
    assert_eq!(answer.value, ());
    assert_eq!(answer.token, None);

    let verified = GuildDeleteRequest {
        sudo: SudoVerification::password(Secret::new("fixture-password-not-real")),
    };
    api.delete_guild(GUILD, &verified)
        .await
        .expect("deleted with the password");
}

#[tokio::test]
async fn transfer_ownership_body() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("{GUILD_PATH}/transfer-ownership")))
        .and(body_json(fixture(TRANSFER)))
        .respond_with(guild_answer())
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{GUILD_PATH}/transfer-ownership")))
        .and(body_json(json!({
            "new_owner_id": "1533771692336222210",
            "mfa_method": "totp",
            "mfa_code": "123456",
        })))
        .respond_with(guild_answer())
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    let new_owner = Snowflake(1_533_771_692_336_222_210);
    let request = TransferOwnershipRequest {
        new_owner_id: new_owner,
        sudo: SudoVerification::default(),
    };
    let answer = api
        .transfer_ownership(GUILD, &request)
        .await
        .expect("transferred");
    assert_eq!(answer.value.id, GUILD);

    let verified = TransferOwnershipRequest {
        new_owner_id: new_owner,
        sudo: SudoVerification::totp(Secret::new("123456")),
    };
    api.transfer_ownership(GUILD, &verified)
        .await
        .expect("transferred with the code");
}
