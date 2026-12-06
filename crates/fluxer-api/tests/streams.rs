//! Stream preview endpoints against `wiremock` (Screen share plan, Task 7; spec §3.6).

use std::sync::{Arc, Mutex};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use bytes::Bytes;
use fluxer_api::{ApiClient, ApiError, Exchange, Observer};
use fluxer_proto::Snowflake;
use fluxer_proto::stream::{StreamKey, StreamPreviewUploadUrl};
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const UPLOAD_URL: &str = include_str!("../../../fixtures/rest/stream_preview_upload_url.json");

const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const CHANNEL: Snowflake = Snowflake(1_554_245_927_860_961_280);
const PREVIEW_PATH: &str =
    "/api/v1/streams/1554245914976059392:1554245927860961280:amber-kestrel/preview";
const UPLOAD_URL_PATH: &str =
    "/api/v1/streams/1554245914976059392:1554245927860961280:amber-kestrel/preview/upload-url";
/// A JPEG's first bytes; the endpoints do not look inside.
const JPEG: &[u8] = &[
    0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00,
];

fn key() -> StreamKey {
    StreamKey::new(Some(GUILD), Some(CHANNEL), "amber-kestrel")
}

/// The signed-in client, with an observer that records every exchange it is shown (the
/// application's `--record` mode).
fn client(server: &MockServer) -> (ApiClient, Arc<Mutex<Vec<String>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let observer: Observer = Arc::new(move |exchange: &Exchange<'_>| {
        let mut text = format!("{} {}", exchange.method, exchange.url);
        if let Some(body) = exchange.request_body {
            text.push_str(&String::from_utf8_lossy(body));
        }
        text.push_str(&String::from_utf8_lossy(exchange.response_body));
        sink.lock().expect("lock").push(text);
    });
    let api = ApiClient::new(
        Url::parse(&server.uri()).expect("mock server URL"),
        Uuid::nil(),
    )
    .with_token(SecretString::from(TOKEN))
    .with_observer(observer);
    (api, seen)
}

/// The fixture with its upload URL pointing at the mock server.
fn upload_url_response(server: &MockServer) -> Value {
    let mut body: Value = serde_json::from_str(UPLOAD_URL).expect("fixture");
    body["upload_url"] = json!(format!(
        "{}/stream-previews/amber-kestrel.jpg?X-Amz-Signature=fixture-signature-not-real",
        server.uri()
    ));
    body
}

#[tokio::test]
async fn preview_get_404_is_none() {
    let server = MockServer::start().await;
    let (api, seen) = client(&server);
    Mock::given(method("GET"))
        .and(path(PREVIEW_PATH))
        .and(header("authorization", TOKEN))
        .respond_with(ResponseTemplate::new(404).set_body_raw(
            r#"{"code":"UNKNOWN_STREAM_PREVIEW","message":"Unknown stream preview"}"#,
            "application/json",
        ))
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(
        api.stream_preview(&key())
            .await
            .expect("404 is not an error"),
        None
    );

    server.reset().await;
    Mock::given(method("GET"))
        .and(path(PREVIEW_PATH))
        .and(header("authorization", TOKEN))
        .respond_with(ResponseTemplate::new(200).set_body_raw(JPEG.to_vec(), "image/jpeg"))
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(
        api.stream_preview(&key()).await.expect("preview"),
        Some(Bytes::from_static(JPEG))
    );

    // Any other failure stays an error.
    server.reset().await;
    Mock::given(method("GET"))
        .and(path(PREVIEW_PATH))
        .respond_with(ResponseTemplate::new(403).set_body_raw(
            r#"{"code":"MISSING_PERMISSIONS","message":"Missing permissions"}"#,
            "application/json",
        ))
        .mount(&server)
        .await;
    assert!(matches!(
        api.stream_preview(&key()).await,
        Err(ApiError::Http { status: 403, .. })
    ));

    // Frame content never reaches the recorder.
    assert!(seen.lock().expect("lock").is_empty(), "{seen:?}");
}

#[tokio::test]
async fn upload_url_then_put_without_auth() {
    let server = MockServer::start().await;
    let (api, seen) = client(&server);
    Mock::given(method("POST"))
        .and(path(UPLOAD_URL_PATH))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({
            "channel_id": "1554245927860961280",
            "content_type": "image/jpeg"
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(upload_url_response(&server)))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/stream-previews/amber-kestrel.jpg"))
        .and(header("content-type", "image/jpeg"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;

    let upload: StreamPreviewUploadUrl = api
        .stream_preview_upload_url(&key(), CHANNEL)
        .await
        .expect("upload url");
    assert!(
        upload
            .upload_url
            .expose_secret()
            .ends_with("X-Amz-Signature=fixture-signature-not-real")
    );
    assert_eq!(upload.max_bytes, 1_000_000);
    api.put_stream_preview(&upload, Bytes::from_static(JPEG))
        .await
        .expect("put");

    let requests = server.received_requests().await.expect("recorded");
    let put = requests
        .iter()
        .find(|request| request.method.as_str() == "PUT")
        .expect("the PUT was sent");
    assert_eq!(put.body, JPEG);
    assert_eq!(
        put.url.query(),
        Some("X-Amz-Signature=fixture-signature-not-real")
    );
    // The presigned URL is the credential: no token, no client headers.
    for name in [
        "authorization",
        "x-fluxer-features",
        "x-fluxer-capabilities",
        "x-fluxer-client-installation-id",
    ] {
        assert!(!put.headers.contains_key(name), "the PUT carried {name}");
    }

    // Neither the upload URL nor the frame reached the recorder.
    {
        let seen = seen.lock().expect("lock");
        assert!(
            !seen
                .iter()
                .any(|text| text.contains("X-Amz-Signature") || text.contains("stream-previews")),
            "{seen:?}"
        );
    }

    // A failed PUT is an error whose text does not hold the URL.
    server.reset().await;
    Mock::given(method("PUT"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&server)
        .await;
    let error = api
        .put_stream_preview(&upload, Bytes::from_static(JPEG))
        .await
        .expect_err("403");
    assert!(
        matches!(error, ApiError::Http { status: 403, .. }),
        "{error:?}"
    );
    let text = format!("{error} {error:?}");
    assert!(!text.contains("X-Amz-Signature"), "{text}");

    // A transport failure does not print the URL either.
    let dead = {
        let mut body = upload_url_response(&server);
        body["upload_url"] = json!(
            "http://127.0.0.1:9/stream-previews/x.jpg?X-Amz-Signature=fixture-signature-not-real"
        );
        serde_json::from_value::<StreamPreviewUploadUrl>(body).expect("upload url")
    };
    let error = api
        .put_stream_preview(&dead, Bytes::from_static(JPEG))
        .await
        .expect_err("nothing listens on port 9");
    let text = format!("{error} {error:?}");
    assert!(!text.contains("X-Amz-Signature"), "{text}");
    assert!(!text.contains("stream-previews"), "{text}");
}

#[tokio::test]
async fn post_preview_sends_base64() {
    let server = MockServer::start().await;
    let (api, seen) = client(&server);
    Mock::given(method("POST"))
        .and(path(PREVIEW_PATH))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({
            "channel_id": "1554245927860961280",
            "thumbnail": STANDARD.encode(JPEG),
            "content_type": "image/jpeg"
        })))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    api.post_stream_preview(&key(), CHANNEL, JPEG)
        .await
        .expect("post preview");

    // The frame is not recorded.
    let seen = seen.lock().expect("lock");
    assert!(
        !seen
            .iter()
            .any(|text| text.contains(&STANDARD.encode(JPEG))),
        "{seen:?}"
    );
}
