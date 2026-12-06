//! Reporting a message against `wiremock`: the server-driven flow
//! (`api/report/ReportController.ts:33,61`) and the legacy fixed-category report (`:115`).

use fluxer_api::ApiClient;
use fluxer_proto::Snowflake;
use fluxer_proto::models::{MessageReport, ReportSubmission};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_json, method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, ResponseTemplate};

const FLOW: &str = include_str!("../../../fixtures/rest/report_flow_message.json");
const SUBMISSION: &str = include_str!("../../../fixtures/rest/report_submission.json");
const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";

/// `ReportResponse` (`packages/schema/src/domains/report/ReportSchemas.ts:67-71`).
const REPORT_RESPONSE: &str = r#"{
  "report_id": "1570000000000000001",
  "status": "pending",
  "reported_at": "2026-11-14T18:00:00.000Z"
}"#;

fn client(server: &MockServer) -> ApiClient {
    ApiClient::new(
        Url::parse(&server.uri()).expect("mock server URL"),
        Uuid::nil(),
    )
    .with_token(SecretString::from(TOKEN))
}

fn json_response(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.to_owned(), "application/json")
}

#[tokio::test]
async fn report_flow_get_and_submit() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/reports/flows/message"))
        .and(query_param("surface", "in_app"))
        .and(query_param("locale", "en-US"))
        .respond_with(json_response(FLOW))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/reports/flows/message"))
        .and(query_param("surface", "in_app"))
        .and(query_param_is_missing("locale"))
        .respond_with(json_response(FLOW))
        .expect(1)
        .mount(&server)
        .await;
    let expected: Value = serde_json::from_str(SUBMISSION).expect("fixture");
    Mock::given(method("POST"))
        .and(path("/api/v1/reports/flows/message/submissions"))
        .and(body_json(expected))
        .respond_with(json_response(REPORT_RESPONSE))
        .expect(1)
        .mount(&server)
        .await;
    let api = client(&server);

    let flow = api
        .report_flow("message", Some("en-US"))
        .await
        .expect("the flow");
    assert_eq!(flow.start_screen_id, "root_message");
    assert!(flow.screen(&flow.start_screen_id).is_some());
    api.report_flow("message", None)
        .await
        .expect("the flow in the server's locale");

    let submission: ReportSubmission = serde_json::from_str(SUBMISSION).expect("fixture");
    assert_eq!(submission.revision_hash, flow.revision_hash);
    let filed = api.submit_message_report(&submission).await.expect("filed");
    assert_eq!(filed.report_id, Snowflake(1_570_000_000_000_000_001));
    assert_eq!(filed.status, "pending");
}

#[tokio::test]
async fn legacy_message_report() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/reports/message"))
        .and(body_json(json!({
            "channel_id": "1533494601355112451",
            "message_id": "1569823346768498692",
            "category": "other",
        })))
        .respond_with(json_response(REPORT_RESPONSE))
        .expect(1)
        .mount(&server)
        .await;
    let filed = client(&server)
        .report_message_legacy(&MessageReport {
            channel_id: Snowflake(1_533_494_601_355_112_451),
            message_id: Snowflake(1_569_823_346_768_498_692),
            category: "other".to_owned(),
        })
        .await
        .expect("filed");
    assert_eq!(filed.status, "pending");
}

/// A flow answer this client cannot read is a decode error, not a panic: the caller falls
/// back to the legacy report (spec §17 Q14).
#[tokio::test]
async fn unreadable_flow_is_a_decode_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/reports/flows/message"))
        .respond_with(json_response(r#"{"screens": 5}"#))
        .mount(&server)
        .await;
    let error = client(&server)
        .report_flow("message", None)
        .await
        .expect_err("not a flow");
    assert!(
        matches!(error, fluxer_api::ApiError::Decode(_)),
        "{error:?}"
    );
}
