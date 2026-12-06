//! Friends, friend requests and blocks (`/users/@me/relationships`) against `wiremock`.
//!
//! Requests as the original sends them (`feat/relationship/commands/RelationshipCommands.ts`);
//! routes as `api/user/controllers/UserRelationshipController.ts` serves them.

use fluxer_api::{ApiClient, ApiError};
use fluxer_proto::models::{FriendRequestByTag, Relationship};
use fluxer_proto::{Snowflake, errors};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const BY_TAG: &str = include_str!("../../../fixtures/rest/relationship_add_by_tag.json");
const RELATIONSHIPS: &str = include_str!("../../../fixtures/rest/relationships.json");
const ERRORS: &str = include_str!("../../../fixtures/rest/relationship_errors.json");
const BOB: Snowflake = Snowflake(1_554_240_000_000_000_003);
const BOB_PATH: &str = "/api/v1/users/@me/relationships/1554240000000000003";

fn client(server: &MockServer) -> ApiClient {
    ApiClient::new(
        Url::parse(&server.uri()).expect("mock server URL"),
        Uuid::nil(),
    )
    .with_token(SecretString::from(TOKEN))
}

/// One relationship as the server answers `POST`/`PUT`/`PATCH` (`RelationshipResponse`).
fn relationship() -> Value {
    let list: Vec<Value> = serde_json::from_str(RELATIONSHIPS).expect("relationships fixture");
    list.into_iter().next().expect("one relationship")
}

/// The request carries no body at all.
fn no_body(request: &Request) -> bool {
    request.body.is_empty()
}

#[tokio::test]
async fn add_by_tag_body() {
    let server = MockServer::start().await;
    let expected: Value = serde_json::from_str(BY_TAG).expect("by-tag fixture");
    Mock::given(method("POST"))
        .and(path("/api/v1/users/@me/relationships"))
        .and(header("authorization", TOKEN))
        .and(body_json(&expected))
        .respond_with(ResponseTemplate::new(200).set_body_json(relationship()))
        .expect(1)
        .mount(&server)
        .await;

    client(&server)
        .send_friend_request_by_tag(&FriendRequestByTag {
            username: "bob".into(),
            discriminator: "0042".into(),
        })
        .await
        .expect("the request is sent");
}

#[tokio::test]
async fn send_to_known_user_posts_empty_object() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(BOB_PATH))
        .and(body_json(json!({})))
        .respond_with(ResponseTemplate::new(200).set_body_json(relationship()))
        .expect(1)
        .mount(&server)
        .await;

    client(&server)
        .send_friend_request(BOB)
        .await
        .expect("the request is sent");
}

#[tokio::test]
async fn accept_is_put_without_body() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path(BOB_PATH))
        .and(no_body)
        .respond_with(ResponseTemplate::new(200).set_body_json(relationship()))
        .expect(1)
        .mount(&server)
        .await;

    client(&server)
        .accept_friend_request(BOB)
        .await
        .expect("accepted");
}

#[tokio::test]
async fn block_is_put_type_2() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path(BOB_PATH))
        .and(body_json(json!({"type": 2})))
        .respond_with(ResponseTemplate::new(200).set_body_json(relationship()))
        .expect(1)
        .mount(&server)
        .await;

    client(&server).block_user(BOB).await.expect("blocked");
}

/// Remove friend, ignore, cancel and unblock are all the same `DELETE` (204).
#[tokio::test]
async fn delete_for_remove_ignore_cancel_unblock() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path(BOB_PATH))
        .and(no_body)
        .respond_with(ResponseTemplate::new(204))
        .expect(4)
        .mount(&server)
        .await;

    let api = client(&server);
    for _ in ["remove", "ignore", "cancel", "unblock"] {
        api.remove_relationship(BOB).await.expect("removed");
    }
}

#[tokio::test]
async fn nickname_patch_null() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(BOB_PATH))
        .and(body_json(json!({"nickname": null})))
        .respond_with(ResponseTemplate::new(200).set_body_json(relationship()))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path(BOB_PATH))
        .and(body_json(json!({"nickname": "Bobby"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(relationship()))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    api.set_friend_nickname(BOB, None).await.expect("cleared");
    api.set_friend_nickname(BOB, Some("Bobby".into()))
        .await
        .expect("set");
}

#[tokio::test]
async fn list_moved_unchanged() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/users/@me/relationships"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(RELATIONSHIPS.to_owned(), "application/json"),
        )
        .expect(1)
        .mount(&server)
        .await;

    let list: Vec<Relationship> = client(&server).relationships().await.expect("the list");
    assert!(!list.is_empty());
}

/// Every refusal of `relationship_errors.json` reaches the caller with its code, which the core
/// maps to the original's strings.
#[tokio::test]
async fn error_code_preserved() {
    let bodies: Vec<Value> = serde_json::from_str(ERRORS).expect("errors fixture");
    for body in bodies {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v1/users/@me/relationships"))
            .respond_with(ResponseTemplate::new(400).set_body_json(&body))
            .mount(&server)
            .await;

        let error = client(&server)
            .send_friend_request_by_tag(&FriendRequestByTag {
                username: "bob".into(),
                discriminator: "0042".into(),
            })
            .await
            .expect_err("refused");
        let ApiError::Http { status, code, .. } = error else {
            panic!("expected an HTTP error, got {error:?}");
        };
        assert_eq!(status, 400);
        assert_eq!(code.as_deref(), body["code"].as_str());
    }
    // The fixture covers the codes the add-friend form maps.
    assert!(ERRORS.contains(errors::DISCRIMINATOR_REQUIRED));
    assert!(ERRORS.contains(errors::NO_USERS_WITH_FLUXERTAG_EXIST));
}
