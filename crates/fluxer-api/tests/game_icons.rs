//! The own game icon lookup against `wiremock` (game icons client plan, Task 3; spec §6.7, as
//! amended after the privacy review: the app id is never in a URL, where edge access logs
//! would pair it with the client's address): `POST /game-icons/steam/lookup` with
//! `{"app_id": n}` and the session's token, answered with the fixtures of `fixtures/rest`.
//!
//! Every server here is a local `MockServer`; nothing is sent to a real instance.

use std::num::NonZeroU32;

use fluxer_api::{ApiClient, ApiError};
use fluxer_proto::models::{GameIcon, IconHash, IconSource, OwnGameIcon};
use secrecy::SecretString;
use serde_json::json;
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const ICON: &str = include_str!("../../../fixtures/rest/own_game_icon.json");
const NULL: &str = include_str!("../../../fixtures/rest/own_game_icon_null.json");
const COVER: &str = include_str!("../../../fixtures/rest/own_game_icon_cover.json");

const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const APP: NonZeroU32 = NonZeroU32::new(1_000_001).expect("not zero");
const LOOKUP_PATH: &str = "/api/v1/game-icons/steam/lookup";

fn client(server: &MockServer) -> ApiClient {
    ApiClient::new(
        Url::parse(&server.uri()).expect("mock server URL"),
        Uuid::nil(),
    )
    .with_token(SecretString::from(TOKEN))
}

fn json_body(status: u16, body: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_raw(body.to_owned(), "application/json")
}

#[tokio::test]
async fn own_game_icon_posts_the_id_in_the_body() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(LOOKUP_PATH))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({ "app_id": 1_000_001 })))
        .respond_with(json_body(200, ICON))
        .expect(1)
        .mount(&server)
        .await;

    let answer = client(&server).own_game_icon(APP).await.expect("answer");
    assert_eq!(
        answer.icon,
        Some(GameIcon {
            source: IconSource::Steam,
            hash: IconHash::parse("3f9c0a7d12e4b8a6").expect("hash"),
            cover: None,
        })
    );
}

/// #1523: the answer's icon may carry the cover picture's hash.
#[tokio::test]
async fn own_game_icon_reads_its_cover() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(LOOKUP_PATH))
        .respond_with(json_body(200, COVER))
        .expect(1)
        .mount(&server)
        .await;

    let answer = client(&server).own_game_icon(APP).await.expect("answer");
    let icon = answer.icon.expect("an icon");
    assert_eq!(
        icon.hash,
        IconHash::parse("3f9c0a7d12e4b8a6").expect("hash")
    );
    assert_eq!(icon.cover, IconHash::parse("6a1e5c3b9d07f24e"));
}

#[tokio::test]
async fn own_game_icon_null_is_none() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(LOOKUP_PATH))
        .respond_with(json_body(200, NULL))
        .expect(1)
        .mount(&server)
        .await;

    let answer = client(&server).own_game_icon(APP).await.expect("answer");
    assert_eq!(answer, OwnGameIcon { icon: None });
}

#[tokio::test]
async fn own_game_icon_404_is_none() {
    // The feature is off for this user (spec §6.7): no icon, not an error.
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(LOOKUP_PATH))
        .respond_with(json_body(
            404,
            r#"{"code":"NOT_FOUND","message":"Not found"}"#,
        ))
        .expect(1)
        .mount(&server)
        .await;

    let answer = client(&server).own_game_icon(APP).await.expect("answer");
    assert_eq!(answer, OwnGameIcon { icon: None });
}

#[tokio::test]
async fn own_game_icon_garbage_is_none() {
    for body in [
        r#"{"icon":"3f9c0a7d12e4b8a6"}"#,
        r#"{"icon":{"source":"steam","hash":"../../etc/passwd"}}"#,
        r#"{"icon":{"source":"epic","hash":"3f9c0a7d12e4b8a6"}}"#,
        r"[]",
        r"42",
        r"{}",
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path(LOOKUP_PATH))
            .respond_with(json_body(200, body))
            .expect(1)
            .mount(&server)
            .await;

        let answer = client(&server).own_game_icon(APP).await.expect(body);
        assert_eq!(answer, OwnGameIcon { icon: None }, "{body}");
    }
}

#[tokio::test]
async fn own_game_icon_server_error_is_an_error() {
    // A 5xx stays an error: the core counts it as a null answer (one retry later).
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(LOOKUP_PATH))
        .respond_with(json_body(503, r#"{"code":"UNAVAILABLE","message":"busy"}"#))
        .mount(&server)
        .await;

    let error = client(&server).own_game_icon(APP).await.expect_err("a 503");
    assert!(
        matches!(error, ApiError::Http { status: 503, .. }),
        "{error:?}"
    );
}

#[tokio::test]
async fn own_game_icon_transport_error_names_no_app_id() {
    // Logs print an API error with `%error`: a transport error must not carry the URL, whose
    // path holds the app id (spec §5.4).
    // A port nobody listens on (wiremock keeps a dropped server's port answering).
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a free port")
        .port();
    let api = ApiClient::new(
        Url::parse(&format!("http://127.0.0.1:{port}")).expect("URL"),
        Uuid::nil(),
    )
    .with_token(SecretString::from(TOKEN));

    let error = api.own_game_icon(APP).await.expect_err("nothing listens");
    assert!(matches!(error, ApiError::Transport(_)), "{error:?}");
    let printed = format!("{error} {error:?}");
    assert!(!printed.contains("1000001"), "{printed}");
    assert!(!printed.contains("game-icons"), "{printed}");
}

#[tokio::test]
async fn own_game_icon_url_holds_no_app_id() {
    // Every request the server sees: the path and the query hold no id (spec §6.7 amended).
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(LOOKUP_PATH))
        .respond_with(json_body(200, NULL))
        .mount(&server)
        .await;
    for id in [1, 1_000_001, u32::MAX] {
        let app_id = NonZeroU32::new(id).expect("not zero");
        client(&server).own_game_icon(app_id).await.expect("answer");
    }
    let received = server.received_requests().await.expect("recorded");
    assert_eq!(received.len(), 3);
    for (request, id) in received.iter().zip([1, 1_000_001, u32::MAX]) {
        assert_eq!(request.url.path(), LOOKUP_PATH);
        assert_eq!(request.url.query(), None);
        let body: serde_json::Value = serde_json::from_slice(&request.body).expect("JSON");
        assert_eq!(body, json!({ "app_id": id }));
    }
}
