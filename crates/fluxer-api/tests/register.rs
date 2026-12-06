//! `POST /auth/register` against `wiremock` (#1349): the answers of the fork's
//! `AuthController.ts` `register_account`, and its validation refusals read field by field.

use fluxer_api::{ApiClient, ApiError, RegisterOutcome};
use fluxer_proto::errors::ApiFieldError;
use fluxer_proto::{RegisterRequest, RegisterResponse};
use serde_json::json;
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const REGISTER_OK: &str = include_str!("../../../fixtures/rest/register_ok.json");
const REGISTER_PENDING: &str = include_str!("../../../fixtures/rest/register_pending.json");
const REGISTER_INVALID: &str = include_str!("../../../fixtures/errors/register_invalid.json");
const REGISTRATION_CLOSED: &str = include_str!("../../../fixtures/errors/registration_closed.json");

fn client(server: &MockServer) -> ApiClient {
    ApiClient::new(
        Url::parse(&server.uri()).expect("mock server URL"),
        Uuid::parse_str("7b0c1f0e-58a4-4c55-9d3e-2f6f1f0a9b11").expect("installation id"),
    )
}

fn json_body(status: u16, body: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_raw(body.to_owned(), "application/json")
}

fn request() -> RegisterRequest {
    RegisterRequest {
        email: Some("ada@example.com".to_owned()),
        username: None,
        global_name: Some("Ada".to_owned()),
        password: Some("correct horse battery staple".to_owned()),
        date_of_birth: None,
        consent: true,
        registration_url_code: None,
    }
}

async fn answer(status: u16, body: &str) -> Result<RegisterOutcome, ApiError> {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/register"))
        .respond_with(json_body(status, body))
        .expect(1)
        .mount(&server)
        .await;
    client(&server).register(&request()).await
}

#[tokio::test]
async fn register_sends_the_form_and_reads_the_session() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/register"))
        .and(body_json(json!({
            "email": "ada@example.com",
            "global_name": "Ada",
            "password": "correct horse battery staple",
            "consent": true,
        })))
        .respond_with(json_body(200, REGISTER_OK))
        .expect(1)
        .mount(&server)
        .await;

    let outcome = client(&server)
        .register(&request())
        .await
        .expect("register");

    let RegisterOutcome::Answered(RegisterResponse::Ok(session)) = outcome else {
        panic!("expected a session, got {outcome:?}");
    };
    assert_eq!(session.token, "flx_FIXTUREfixtureFIXTUREfixtureREGISTER");
    assert_eq!(session.user.username, "charles");
}

#[tokio::test]
async fn register_reads_a_pending_approval() {
    let outcome = answer(200, REGISTER_PENDING).await.expect("register");
    assert!(
        matches!(
            outcome,
            RegisterOutcome::Answered(RegisterResponse::PendingApproval { .. })
        ),
        "{outcome:?}"
    );
}

#[tokio::test]
async fn a_validation_refusal_is_read_field_by_field() {
    let outcome = answer(400, REGISTER_INVALID).await.expect("an answer");
    let RegisterOutcome::Refused(fields) = outcome else {
        panic!("expected field errors, got {outcome:?}");
    };
    assert_eq!(
        fields,
        [
            ApiFieldError {
                path: "email".to_owned(),
                code: Some("EMAIL_ALREADY_IN_USE".to_owned()),
                message: "Email is already in use.".to_owned(),
            },
            ApiFieldError {
                path: "password".to_owned(),
                code: Some("PASSWORD_IS_TOO_COMMON".to_owned()),
                message: "Your password is too common. Please choose a less predictable password."
                    .to_owned(),
            },
        ]
    );
}

#[tokio::test]
async fn other_refusals_stay_errors() {
    match answer(403, REGISTRATION_CLOSED).await {
        Err(ApiError::Http {
            status,
            code,
            message,
        }) => {
            assert_eq!(status, 403);
            assert_eq!(code.as_deref(), Some("REGISTRATION_CLOSED"));
            assert_eq!(message, "Registration is closed on this instance.");
        }
        other => panic!("expected an HTTP error, got {other:?}"),
    }
    // An `INVALID_FORM_BODY` without field errors has nothing to show under a field.
    let bare = r#"{"code": "INVALID_FORM_BODY", "message": "Input Validation Error"}"#;
    assert!(matches!(
        answer(400, bare).await,
        Err(ApiError::Http { status: 400, .. })
    ));
    // Neither is a body that is not the API's JSON.
    assert!(matches!(
        answer(400, "<html>bad gateway</html>").await,
        Err(ApiError::Http { status: 400, .. })
    ));
}

#[tokio::test]
async fn a_strange_success_body_is_a_decode_error() {
    assert!(matches!(
        answer(200, r#"{"token": 3}"#).await,
        Err(ApiError::Decode(_))
    ));
}

/// The registration form's username helpers (#1351): suggestions from the display name, and
/// whether a username is free.
#[tokio::test]
async fn username_suggestions_and_availability() {
    use wiremock::matchers::query_param;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/username-suggestions"))
        .and(body_json(serde_json::json!({"global_name": "Charlie D."})))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            include_str!("../../../fixtures/rest/username_suggestions.json"),
            "application/json",
        ))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/auth/username-availability"))
        .and(query_param("username", "charlie d"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            include_str!("../../../fixtures/rest/username_availability.json"),
            "application/json",
        ))
        .expect(1)
        .mount(&server)
        .await;
    let client = client(&server);
    assert_eq!(
        client
            .username_suggestions("Charlie D.")
            .await
            .expect("suggestions"),
        ["charlie_d"]
    );
    assert!(
        !client
            .username_availability("charlie d")
            .await
            .expect("availability")
    );
}
