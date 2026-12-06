//! "Forgot your password?" against `wiremock` (#1350): `POST /auth/recover` (the recovery
//! kit), `GET /auth/reset/{token}` and `POST /auth/reset` (an admin's reset link), as the
//! fork's `AuthController.ts` answers them, and their refusals read field by field.

use fluxer_api::{ApiClient, ApiError, FormOutcome};
use fluxer_proto::{LoginResponse, RecoverAccountRequest, ResetPasswordRequest};
use serde_json::json;
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const RECOVER_OK: &str = include_str!("../../../fixtures/rest/recover_ok.json");
const RECOVER_MFA: &str = include_str!("../../../fixtures/rest/recover_mfa.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const INVALID_KEY: &str = include_str!("../../../fixtures/errors/invalid_recovery_key.json");
const INVALID_TOKEN: &str = include_str!("../../../fixtures/errors/invalid_reset_token.json");
const TOKEN: &str = "FixtureResetToken0123456789FixtureResetToken0123456789FixtureRes";

fn client(server: &MockServer) -> ApiClient {
    ApiClient::new(
        Url::parse(&server.uri()).expect("mock server URL"),
        Uuid::parse_str("7b0c1f0e-58a4-4c55-9d3e-2f6f1f0a9b11").expect("installation id"),
    )
}

fn json_body(status: u16, body: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_raw(body.to_owned(), "application/json")
}

fn recover_request() -> RecoverAccountRequest {
    RecoverAccountRequest {
        login: "charles".to_owned(),
        recovery_key: "RKQA-TEST-BBBB-CCCC-DDDD-EEEE-FFFF-0001".to_owned(),
        password: "correct horse battery staple".to_owned(),
    }
}

#[tokio::test]
async fn recover_sends_the_key_and_reads_the_session_and_the_new_key() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/recover"))
        .and(body_json(json!({
            "login": "charles",
            "recovery_key": "RKQA-TEST-BBBB-CCCC-DDDD-EEEE-FFFF-0001",
            "password": "correct horse battery staple",
        })))
        .respond_with(json_body(200, RECOVER_OK))
        .expect(1)
        .mount(&server)
        .await;
    let outcome = client(&server)
        .recover_account(&recover_request())
        .await
        .expect("recover");
    let FormOutcome::Answered(answer) = outcome else {
        panic!("expected an answer, got {outcome:?}");
    };
    assert!(matches!(answer.login, LoginResponse::Ok(_)));
    assert_eq!(
        answer.recovery_key,
        "RKQB-TEST-BBBB-CCCC-DDDD-EEEE-FFFF-0002"
    );
}

#[tokio::test]
async fn recover_reads_a_second_factor_challenge() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/recover"))
        .respond_with(json_body(200, RECOVER_MFA))
        .mount(&server)
        .await;
    let outcome = client(&server)
        .recover_account(&recover_request())
        .await
        .expect("recover");
    let FormOutcome::Answered(answer) = outcome else {
        panic!("expected an answer, got {outcome:?}");
    };
    assert!(matches!(answer.login, LoginResponse::Mfa { .. }));
}

#[tokio::test]
async fn a_wrong_or_used_key_is_a_field_refusal() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/recover"))
        .respond_with(json_body(400, INVALID_KEY))
        .mount(&server)
        .await;
    let outcome = client(&server)
        .recover_account(&recover_request())
        .await
        .expect("a refusal is an outcome");
    let FormOutcome::Refused(fields) = outcome else {
        panic!("expected a refusal, got {outcome:?}");
    };
    assert_eq!(fields.len(), 1);
    assert_eq!(fields[0].path, "recovery_key");
    assert_eq!(fields[0].message, "Invalid username or recovery key.");
}

#[tokio::test]
async fn recover_on_an_email_instance_is_the_servers_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/recover"))
        .respond_with(json_body(
            400,
            r#"{"code":"USERNAME_SIGN_IN_ONLY","message":"This is only available on instances where people sign in with a username."}"#,
        ))
        .mount(&server)
        .await;
    let error = client(&server)
        .recover_account(&recover_request())
        .await
        .expect_err("refused");
    match error {
        ApiError::Http { code, message, .. } => {
            assert_eq!(code.as_deref(), Some("USERNAME_SIGN_IN_ONLY"));
            assert!(message.starts_with("This is only available"));
        }
        other => panic!("expected the server's error, got {other:?}"),
    }
}

#[tokio::test]
async fn recover_rate_limit_is_an_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/recover"))
        .respond_with(
            json_body(
                429,
                r#"{"code":"RATE_LIMITED","message":"You are being rate limited.","retry_after":30}"#,
            )
            .insert_header("retry-after", "30"),
        )
        .mount(&server)
        .await;
    let error = client(&server)
        .recover_account(&recover_request())
        .await
        .expect_err("rate limited");
    assert!(matches!(error, ApiError::RateLimited { .. }), "{error:?}");
}

#[tokio::test]
async fn reset_token_check_reads_valid_and_invalid() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/api/v1/auth/reset/{TOKEN}")))
        .respond_with(json_body(200, r#"{"valid":true}"#))
        .expect(1)
        .mount(&server)
        .await;
    assert!(
        client(&server)
            .validate_reset_token(TOKEN)
            .await
            .expect("check")
    );

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/api/v1/auth/reset/{TOKEN}")))
        .respond_with(json_body(200, r#"{"valid":false}"#))
        .mount(&server)
        .await;
    assert!(
        !client(&server)
            .validate_reset_token(TOKEN)
            .await
            .expect("check")
    );
}

#[tokio::test]
async fn a_token_of_the_wrong_shape_is_never_sent() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(json_body(200, r#"{"valid":true}"#))
        .expect(0)
        .mount(&server)
        .await;
    for odd in [
        "short",
        "../../users/@me",
        &format!("{TOKEN}x"),
        &TOKEN.replace('F', "/"),
    ] {
        // Not a token the server makes: not valid, and not sent anywhere.
        assert!(
            !client(&server)
                .validate_reset_token(odd)
                .await
                .expect("answered without a request")
        );
    }
}

#[tokio::test]
async fn a_transport_error_of_the_check_does_not_name_the_token() {
    // Nothing listens there: the connection is refused.
    let client = ApiClient::new(
        Url::parse("http://127.0.0.1:9/").expect("URL"),
        Uuid::parse_str("7b0c1f0e-58a4-4c55-9d3e-2f6f1f0a9b11").expect("installation id"),
    );
    let error = client
        .validate_reset_token(TOKEN)
        .await
        .expect_err("no server");
    assert!(!format!("{error}").contains(TOKEN), "{error}");
    assert!(!format!("{error:?}").contains(TOKEN), "{error:?}");
}

#[tokio::test]
async fn reset_sends_the_token_and_password_and_reads_the_login_answer() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/reset"))
        .and(body_json(json!({
            "token": TOKEN,
            "password": "correct horse battery staple",
        })))
        .respond_with(json_body(200, LOGIN_OK))
        .expect(1)
        .mount(&server)
        .await;
    let outcome = client(&server)
        .reset_password(&ResetPasswordRequest {
            token: TOKEN.to_owned(),
            password: "correct horse battery staple".to_owned(),
        })
        .await
        .expect("reset");
    assert!(matches!(
        outcome,
        FormOutcome::Answered(LoginResponse::Ok(_))
    ));
}

#[tokio::test]
async fn an_expired_or_used_link_is_a_field_refusal() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/reset"))
        .respond_with(json_body(400, INVALID_TOKEN))
        .mount(&server)
        .await;
    let outcome = client(&server)
        .reset_password(&ResetPasswordRequest {
            token: TOKEN.to_owned(),
            password: "correct horse battery staple".to_owned(),
        })
        .await
        .expect("a refusal is an outcome");
    let FormOutcome::Refused(fields) = outcome else {
        panic!("expected a refusal, got {outcome:?}");
    };
    assert_eq!(fields[0].path, "token");
}

#[tokio::test]
async fn a_web_app_origin_is_asked_without_credentials() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/.well-known/fluxer"))
        .respond_with(json_body(
            200,
            include_str!("../../../fixtures/rest/well_known.json"),
        ))
        .expect(1)
        .mount(&server)
        .await;
    let origin = Url::parse(&server.uri()).expect("URL");
    let api = fluxer_api::web_app_api(&origin)
        .await
        .expect("its discovery");
    assert_eq!(api, "https://fluxer.forked.io/api");
    let requests = server.received_requests().await.expect("recorded");
    let headers = &requests[0].headers;
    assert!(headers.get("authorization").is_none());
    assert!(headers.get("x-fluxer-client-installation-id").is_none());
}

/// `POST /auth/forgot` (#1461): the address goes, a 204 is the answer whether an account uses
/// it or not, and a refused address is read field by field.
#[tokio::test]
async fn forgot_sends_the_address_and_reads_a_refusal() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/forgot"))
        .and(body_json(json!({"email": "charles@example.com"})))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/forgot"))
        .and(body_json(json!({"email": "charles@nomail.invalid"})))
        .respond_with(json_body(
            400,
            include_str!("../../../fixtures/errors/forgot_email_cannot_receive_mail.json"),
        ))
        .mount(&server)
        .await;
    let client = client(&server);
    let request = |email: &str| fluxer_proto::ForgotPasswordRequest {
        email: email.to_owned(),
    };
    let sent = client
        .forgot_password(&request("charles@example.com"))
        .await
        .expect("sent");
    assert!(matches!(sent, FormOutcome::Answered(())), "{sent:?}");
    let refused = client
        .forgot_password(&request("charles@nomail.invalid"))
        .await
        .expect("answered");
    let FormOutcome::Refused(fields) = refused else {
        panic!("expected a refusal, got {refused:?}");
    };
    assert_eq!(fields[0].path, "email");
    assert_eq!(
        fields[0].code.as_deref(),
        Some("EMAIL_DOMAIN_CANNOT_RECEIVE_MAIL")
    );
    assert!(!format!("{:?}", request("charles@example.com")).contains("charles"));
}
