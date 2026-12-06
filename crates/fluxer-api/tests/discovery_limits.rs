//! Discovery answers are read with a cap (#1534 re-review): a web app's confirmation
//! (`web_app_api`) at 64 KiB, the instance's own discovery (`ApiClient::discover`) at
//! 1 MiB. A larger answer is an error, read no further than the cap; a normal one is unchanged.

use fluxer_api::{
    ApiClient, ApiError, DISCOVERY_MAX_BYTES, WEB_APP_DISCOVERY_MAX_BYTES, web_app_api,
};
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");

/// The discovery fixture padded with an unknown member to `size` bytes.
fn padded(size: usize) -> String {
    let mut value: serde_json::Value = serde_json::from_str(WELL_KNOWN).expect("well_known");
    let base = value.to_string().len();
    value["x_padding"] = "a".repeat(size.saturating_sub(base + 16)).into();
    value.to_string()
}

async fn serving(body: String) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/.well-known/fluxer"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body, "application/json"))
        .mount(&server)
        .await;
    server
}

#[test]
fn the_caps_are_as_documented() {
    assert_eq!(WEB_APP_DISCOVERY_MAX_BYTES, 64 * 1024);
    assert_eq!(DISCOVERY_MAX_BYTES, 1024 * 1024);
}

#[tokio::test]
async fn a_web_app_confirmation_over_64_kib_is_refused() {
    let server = serving(padded(WEB_APP_DISCOVERY_MAX_BYTES + 1024)).await;
    let origin = Url::parse(&server.uri()).expect("url");
    let error = web_app_api(&origin).await.expect_err("too large");
    assert!(matches!(error, ApiError::Decode(_)), "{error:?}");
    // Under the cap it is read as before.
    let server = serving(padded(WEB_APP_DISCOVERY_MAX_BYTES - 1024)).await;
    let origin = Url::parse(&server.uri()).expect("url");
    assert_eq!(
        web_app_api(&origin).await.expect("read"),
        "https://fluxer.forked.io/api"
    );
}

#[tokio::test]
async fn an_instance_discovery_over_1_mib_is_refused() {
    let server = serving(padded(DISCOVERY_MAX_BYTES + 4096)).await;
    let client = ApiClient::new(Url::parse(&server.uri()).expect("url"), Uuid::nil());
    let error = client.discover().await.expect_err("too large");
    assert!(matches!(error, ApiError::Decode(_)), "{error:?}");
    let server = serving(padded(200 * 1024)).await;
    let client = ApiClient::new(Url::parse(&server.uri()).expect("url"), Uuid::nil());
    let doc = client.discover().await.expect("read");
    assert_eq!(doc.endpoints.api, "https://fluxer.forked.io/api");
}
