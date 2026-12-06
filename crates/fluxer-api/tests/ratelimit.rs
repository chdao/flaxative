//! 429 handling and the mapping of other failures to `ApiError`, against `wiremock`
//! (Foundation plan, Task 6).

use std::time::Duration;

use fluxer_api::{ApiClient, ApiError};
use fluxer_proto::{MessagesQuery, SendMessageRequest, Snowflake};
use secrecy::SecretString;
use serde_json::json;
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const USER_ME: &str = include_str!("../../../fixtures/rest/user_me.json");
const MESSAGES_PAGE: &str = include_str!("../../../fixtures/rest/messages_page.json");

const CHANNEL: Snowflake = Snowflake(1_533_494_601_355_112_451);
const MESSAGES_PATH: &str = "/api/v1/channels/1533494601355112451/messages";

fn client(server: &MockServer) -> ApiClient {
    ApiClient::new(
        Url::parse(&server.uri()).expect("mock server URL"),
        Uuid::nil(),
    )
    .with_token(SecretString::from(
        "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0",
    ))
}

fn json_body(status: u16, body: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_raw(body.to_owned(), "application/json")
}

fn rate_limited(retry_after: &str) -> ResponseTemplate {
    ResponseTemplate::new(429)
        .insert_header("retry-after", retry_after)
        .set_body_json(json!({
            "code": "RATE_LIMITED",
            "message": "You are being rate limited.",
            "global": false,
            "retry_after": 0.05
        }))
}

fn query() -> MessagesQuery {
    MessagesQuery {
        limit: 50,
        before: None,
        after: None,
        around: None,
    }
}

fn send_request() -> SendMessageRequest {
    SendMessageRequest {
        content: "hello".to_owned(),
        nonce: "n-0001".to_owned(),
        ..SendMessageRequest::default()
    }
}

#[tokio::test]
async fn get_retries_once_on_429_then_succeeds() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(MESSAGES_PATH))
        .respond_with(rate_limited("0.05"))
        .up_to_n_times(1)
        .expect(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(MESSAGES_PATH))
        .respond_with(json_body(200, MESSAGES_PAGE))
        .expect(1)
        .with_priority(2)
        .mount(&server)
        .await;

    let started = std::time::Instant::now();
    let page = client(&server)
        .messages(CHANNEL, &query())
        .await
        .expect("messages after one retry");

    assert!(!page.is_empty());
    assert!(
        started.elapsed() >= Duration::from_millis(50),
        "the retry must wait for retry-after"
    );
}

#[tokio::test]
async fn get_429_twice_surfaces_rate_limited() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/users/@me"))
        .respond_with(rate_limited("0.05"))
        .expect(2)
        .mount(&server)
        .await;

    let err = client(&server).me().await.expect_err("still limited");

    assert!(
        matches!(err, ApiError::RateLimited { retry_after } if retry_after == Duration::from_millis(50)),
        "got {err:?}"
    );
}

/// A wait the client is not willing to sit through is surfaced instead of slept on.
#[tokio::test]
async fn get_429_with_a_long_retry_after_is_not_waited_on() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/users/@me"))
        .respond_with(rate_limited("3600"))
        .expect(1)
        .mount(&server)
        .await;

    let err = tokio::time::timeout(Duration::from_secs(10), client(&server).me())
        .await
        .expect("no hour-long sleep")
        .expect_err("limited");

    assert!(
        matches!(err, ApiError::RateLimited { retry_after } if retry_after == Duration::from_secs(3600)),
        "got {err:?}"
    );
}

#[tokio::test]
async fn post_429_surfaces_rate_limited() {
    let server = MockServer::start().await;
    // `expect(1)`: sending a message twice is not safe, so there is no retry.
    Mock::given(method("POST"))
        .and(path(MESSAGES_PATH))
        .respond_with(rate_limited("1.5"))
        .expect(1)
        .mount(&server)
        .await;

    let err = client(&server)
        .send_message(CHANNEL, &send_request())
        .await
        .expect_err("limited");

    assert!(
        matches!(err, ApiError::RateLimited { retry_after } if retry_after == Duration::from_millis(1500)),
        "got {err:?}"
    );
}

#[tokio::test]
async fn retry_after_falls_back_to_the_body_then_to_one_second() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(MESSAGES_PATH))
        .respond_with(
            ResponseTemplate::new(429)
                .set_body_json(json!({"code": "RATE_LIMITED", "retry_after": 2.25})),
        )
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    // Garbage everywhere: no usable header, no JSON body.
    Mock::given(method("POST"))
        .and(path(MESSAGES_PATH))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("retry-after", "-inf")
                .set_body_string("slow down"),
        )
        .with_priority(2)
        .mount(&server)
        .await;

    let api = client(&server);
    let from_body = api
        .send_message(CHANNEL, &send_request())
        .await
        .expect_err("limited");
    let from_default = api
        .send_message(CHANNEL, &send_request())
        .await
        .expect_err("limited");

    assert!(
        matches!(from_body, ApiError::RateLimited { retry_after } if retry_after == Duration::from_millis(2250)),
        "got {from_body:?}"
    );
    assert!(
        matches!(from_default, ApiError::RateLimited { retry_after } if retry_after == Duration::from_secs(1)),
        "got {from_default:?}"
    );
}

#[tokio::test]
async fn other_failures_keep_status_code_and_message() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(MESSAGES_PATH))
        .respond_with(ResponseTemplate::new(403).set_body_json(
            json!({"code": "MISSING_PERMISSIONS", "message": "Missing permissions"}),
        ))
        .mount(&server)
        .await;

    let err = client(&server)
        .messages(CHANNEL, &query())
        .await
        .expect_err("forbidden");

    assert!(
        matches!(
            &err,
            ApiError::Http { status: 403, code: Some(code), message }
                if code == "MISSING_PERMISSIONS" && message == "Missing permissions"
        ),
        "got {err:?}"
    );
}

/// A proxy in front of the instance answers HTML, not the API's JSON error body.
#[tokio::test]
async fn non_json_error_body_is_still_an_http_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/users/@me"))
        .respond_with(ResponseTemplate::new(502).set_body_string("<html>Bad Gateway</html>"))
        .mount(&server)
        .await;

    let err = client(&server).me().await.expect_err("bad gateway");

    assert!(
        matches!(
            &err,
            ApiError::Http {
                status: 502,
                code: None,
                ..
            }
        ),
        "got {err:?}"
    );
}

#[tokio::test]
async fn malformed_success_body_is_a_decode_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/users/@me"))
        .respond_with(json_body(200, r#"{"id": "not-a-snowflake"}"#))
        .mount(&server)
        .await;

    let err = client(&server).me().await.expect_err("decode");

    assert!(matches!(err, ApiError::Decode(_)), "got {err:?}");
    // Sanity: the fixture itself decodes.
    serde_json::from_str::<fluxer_proto::UserPrivate>(USER_ME).expect("user_me.json");
}
