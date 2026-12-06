//! Browser sign-in (#1534) against `wiremock`: `POST /auth/handoff/initiate`,
//! `POST /auth/handoff/{code}/status` and `DELETE /auth/handoff/{code}`, as the server's
//! `AuthController.ts` and `DesktopHandoffService.ts` answer them.

use fluxer_api::{ApiClient, ApiError};
use fluxer_proto::HandoffStatusRequest;
use serde_json::json;
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_json, header_exists, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const INITIATE: &str = include_str!("../../../fixtures/rest/handoff_initiate.json");
const PENDING: &str = include_str!("../../../fixtures/rest/handoff_status_pending.json");
const COMPLETED: &str = include_str!("../../../fixtures/rest/handoff_status_completed.json");
const SECRET: &str = "FIXTUREpollSECRETfixturePOLLsecretFIXTUREpo";

fn client(server: &MockServer) -> ApiClient {
    ApiClient::new(
        Url::parse(&server.uri()).expect("mock server URL"),
        Uuid::parse_str("7b0c1f0e-58a4-4c55-9d3e-2f6f1f0a9b11").expect("installation id"),
    )
}

fn json_body(status: u16, body: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_raw(body.to_owned(), "application/json")
}

fn secret() -> HandoffStatusRequest {
    HandoffStatusRequest {
        poll_secret: SECRET.to_owned(),
        grant: None,
    }
}

#[tokio::test]
async fn initiate_sends_no_body_and_no_token() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/handoff/initiate"))
        .and(|request: &Request| {
            request.body.is_empty() && !request.headers.contains_key("authorization")
        })
        .respond_with(json_body(200, INITIATE))
        .expect(1)
        .mount(&server)
        .await;
    let answer = client(&server).initiate_handoff().await.expect("initiate");
    assert_eq!(answer.code, "ABCDEF-GHJKMN");
    assert_eq!(answer.poll_secret.as_deref(), Some(SECRET));
    assert_eq!(answer.return_method.as_deref(), Some("code"));
}

#[tokio::test]
async fn status_posts_the_secret_to_the_normalised_code() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/handoff/ABCDEFGHJKMN/status"))
        .and(body_json(json!({"poll_secret": SECRET})))
        .respond_with(json_body(200, PENDING))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/handoff/ABCDEFGHJKMN/status"))
        .and(header_exists("authorization"))
        .respond_with(json_body(500, "{}"))
        .expect(0)
        .mount(&server)
        .await;
    let answer = client(&server)
        .handoff_status("ABCDEF-GHJKMN", &secret())
        .await
        .expect("status");
    assert_eq!(answer.status, "pending");
    assert_eq!(answer.token, None);
}

#[tokio::test]
async fn completed_status_carries_the_token_and_the_user() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/handoff/ABCDEFGHJKMN/status"))
        .respond_with(json_body(200, COMPLETED))
        .mount(&server)
        .await;
    let answer = client(&server)
        .handoff_status("ABCDEFGHJKMN", &secret())
        .await
        .expect("status");
    assert_eq!(answer.status, "completed");
    assert!(answer.token.is_some());
    let user = answer.user.expect("a user");
    assert_eq!(Some(user.id), answer.user_id);
}

#[tokio::test]
async fn a_code_of_another_shape_is_never_sent() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(json_body(200, PENDING))
        .expect(0)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .respond_with(ResponseTemplate::new(204))
        .expect(0)
        .mount(&server)
        .await;
    for code in ["../users/@me", "ABCDEF%2F", "", "ABCDEF-GHJKM1"] {
        let error = client(&server)
            .handoff_status(code, &secret())
            .await
            .expect_err("refused");
        assert!(
            matches!(error, ApiError::Http { status: 400, .. }),
            "{code}"
        );
        assert!(client(&server).cancel_handoff(code, SECRET).await.is_err());
    }
}

#[tokio::test]
async fn cancel_deletes_with_the_secret() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path("/api/v1/auth/handoff/ABCDEFGHJKMN"))
        .and(body_json(json!({"poll_secret": SECRET})))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    client(&server)
        .cancel_handoff("ABCDEF-GHJKMN", SECRET)
        .await
        .expect("cancel");
}

#[tokio::test]
async fn an_instance_without_the_routes_answers_not_found() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/handoff/initiate"))
        .respond_with(json_body(
            404,
            r#"{"code":"NOT_FOUND","message":"Not found"}"#,
        ))
        .mount(&server)
        .await;
    let error = client(&server).initiate_handoff().await.expect_err("404");
    assert!(matches!(error, ApiError::Http { status: 404, .. }));
}
