//! Read-state acknowledgements against `wiremock`: `POST /read-states/ack` and the
//! per-message fallback the original uses when that route is missing (Daily use spec §3.9,
//! `ReadStates.ts:935-998`), and the fork's `POST /read-states/unread-counts`.

use fluxer_api::{ApiClient, ApiError};
use fluxer_proto::Snowflake;
use fluxer_proto::models::{AckBody, ReadStateAckEntry, ReadStatesAck, UnreadCountsRequest};
use secrecy::SecretString;
use serde_json::json;
use std::time::Duration;
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const ACK_REQUEST: &str = include_str!("../../../fixtures/rest/read_states_ack.json");
const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const CHANNEL: Snowflake = Snowflake(1_533_494_601_355_112_451);
const MESSAGE: Snowflake = Snowflake(1_569_823_346_768_498_691);

/// `ReadStateAckResponse` (`packages/schema/src/domains/channel/ChannelRequestSchemas.ts:458-460`)
/// with one `ReadStateResponse` (`.../gateway/GatewaySchemas.ts:44-51`): the read states as
/// the server holds them after the write.
const ACK_RESPONSE: &str = r#"{
  "read_states": [
    {
      "id": "1533494601355112451",
      "mention_count": 2,
      "last_message_id": "1569823346768498691",
      "last_pin_timestamp": null,
      "version": "42"
    }
  ]
}"#;

fn client(server: &MockServer) -> ApiClient {
    ApiClient::new(
        Url::parse(&server.uri()).expect("mock server URL"),
        Uuid::nil(),
    )
    .with_token(SecretString::from(TOKEN))
}

fn manual_mark() -> ReadStatesAck {
    ReadStatesAck {
        read_states: vec![ReadStateAckEntry {
            channel_id: CHANNEL,
            message_id: MESSAGE,
            mention_count: Some(2),
            manual: true,
        }],
    }
}

#[tokio::test]
async fn read_states_ack_returns_the_server_read_states() {
    let server = MockServer::start().await;
    let expected: serde_json::Value = serde_json::from_str(ACK_REQUEST).expect("fixture");
    Mock::given(method("POST"))
        .and(path("/api/v1/read-states/ack"))
        .and(body_json(expected))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(ACK_RESPONSE.to_owned(), "application/json"),
        )
        .expect(1)
        .mount(&server)
        .await;
    let states = client(&server)
        .ack_read_states(&manual_mark())
        .await
        .expect("acked");
    assert_eq!(states.len(), 1);
    assert_eq!(states[0].id, CHANNEL);
    assert_eq!(states[0].last_message_id, Some(MESSAGE));
    assert_eq!(states[0].mention_count, 2);
    assert_eq!(states[0].version, Some(42));
}

/// An instance without `/read-states/ack` answers 404 (or 405); the caller sees
/// `is_missing_endpoint` and sends the per-message ack with the same mention count.
#[tokio::test]
async fn read_states_ack_then_fallback_on_404() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/read-states/ack"))
        .respond_with(ResponseTemplate::new(404).set_body_raw(
            r#"{"code":"UNKNOWN_ENDPOINT","message":"Not Found"}"#,
            "application/json",
        ))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!(
            "/api/v1/channels/{CHANNEL}/messages/{MESSAGE}/ack"
        )))
        .and(body_json(json!({"manual": true, "mention_count": 2})))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let api = client(&server);

    let error = api
        .ack_read_states(&manual_mark())
        .await
        .expect_err("no such route");
    assert!(error.is_missing_endpoint(), "{error:?}");
    for entry in manual_mark().read_states {
        api.ack(
            entry.channel_id,
            entry.message_id,
            &AckBody {
                manual: entry.manual,
                mention_count: entry.mention_count,
            },
        )
        .await
        .expect("fallback ack");
    }
}

#[test]
fn missing_endpoint_is_404_or_405_only() {
    let http = |status: u16| ApiError::Http {
        status,
        code: None,
        message: String::new(),
    };
    assert!(http(404).is_missing_endpoint());
    assert!(http(405).is_missing_endpoint());
    for status in [400, 403, 500, 502] {
        assert!(!http(status).is_missing_endpoint(), "{status}");
    }
    assert!(!ApiError::Unauthorized.is_missing_endpoint());
}

#[tokio::test]
async fn manual_ack_carries_mention_count() {
    let server = MockServer::start().await;
    let route = format!("/api/v1/channels/{CHANNEL}/messages/{MESSAGE}/ack");
    Mock::given(method("POST"))
        .and(path(route.as_str()))
        .and(body_json(json!({"manual": true, "mention_count": 3})))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(route.as_str()))
        .and(body_json(json!({"manual": true, "mention_count": 0})))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(route.as_str()))
        .and(body_json(json!({})))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let api = client(&server);
    for body in [
        AckBody {
            manual: true,
            mention_count: Some(3),
        },
        AckBody {
            manual: true,
            mention_count: Some(0),
        },
        AckBody::default(),
    ] {
        api.ack(CHANNEL, MESSAGE, &body).await.expect("ack");
    }
}

/// `POST /read-states/unread-counts` answer of the fork (`fixtures/dailyuse`).
const UNREAD_COUNTS_RESPONSE: &str =
    include_str!("../../../fixtures/dailyuse/unread_counts_response.json");

fn unread_counts_request() -> UnreadCountsRequest {
    UnreadCountsRequest {
        channel_ids: vec![
            Snowflake(1_554_245_923_565_993_984),
            Snowflake(1_554_245_923_565_993_985),
            Snowflake(1_554_245_927_860_961_281),
        ],
    }
}

#[tokio::test]
async fn unread_counts_posts_the_ids() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/read-states/unread-counts"))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({"channel_ids": [
            "1554245923565993984",
            "1554245923565993985",
            "1554245927860961281"
        ]})))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(UNREAD_COUNTS_RESPONSE.to_owned(), "application/json"),
        )
        .expect(1)
        .mount(&server)
        .await;
    let answer = client(&server)
        .unread_counts(&unread_counts_request())
        .await
        .expect("counted");
    let counts: Vec<_> = answer
        .unread_counts
        .iter()
        .map(|entry| (entry.channel_id, entry.unread_count))
        .collect();
    assert_eq!(
        counts,
        vec![
            (Snowflake(1_554_245_923_565_993_984), 7),
            (Snowflake(1_554_245_923_565_993_985), 100),
            (Snowflake(1_554_245_927_860_961_281), 0),
        ],
        "in request order"
    );
    assert_eq!(
        answer.unread_counts[0].unread_through,
        Some(Snowflake(1_554_250_000_000_000_009))
    );
}

/// The route is rate-limited (10 per 10 s). The call is not retried by the client: the 429
/// reaches the caller with the wait the server asked for, and the caller schedules it.
#[tokio::test]
async fn a_429_carries_the_retry_time() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/read-states/unread-counts"))
        .respond_with(ResponseTemplate::new(429).set_body_raw(
            r#"{"code":"RATE_LIMITED","message":"You are being rate limited.","retry_after":4,"global":false}"#,
            "application/json",
        ))
        .expect(1)
        .mount(&server)
        .await;
    let error = client(&server)
        .unread_counts(&unread_counts_request())
        .await
        .expect_err("rate limited");
    assert!(matches!(error, ApiError::RateLimited { .. }), "{error:?}");
    assert_eq!(error.retry_after(), Some(Duration::from_secs(4)));
}

/// An instance without the route (upstream, an older fork) answers 404 or 405.
#[tokio::test]
async fn a_404_is_reported_as_missing() {
    for status in [404, 405] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v1/read-states/unread-counts"))
            .respond_with(ResponseTemplate::new(status).set_body_raw(
                r#"{"code":"UNKNOWN_ENDPOINT","message":"Not Found"}"#,
                "application/json",
            ))
            .expect(1)
            .mount(&server)
            .await;
        let error = client(&server)
            .unread_counts(&unread_counts_request())
            .await
            .expect_err("no such route");
        assert!(error.is_missing_endpoint(), "{status}: {error:?}");
        assert!(
            matches!(error, ApiError::Http { status: s, .. } if s == status),
            "{error:?}"
        );
    }
}
