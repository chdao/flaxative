//! Unread counts on the devserver (unread counts plan, Task 9): the capability, READY's counts
//! for a session that identifies with bit 30, `POST /read-states/unread-counts` and the four
//! scenarios. Every count comes from the devserver's own messages. Nothing here leaves the
//! loopback interface.

use std::path::PathBuf;
use std::time::Duration;

use fluxer_devserver::DevServer;
use fluxer_proto::gateway::IDENTIFY_FLAGS;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

const STEP: Duration = Duration::from_secs(15);
const ROUTE: &str = "/read-states/unread-counts";

/// Channels of `fixtures/unread_counts/*.json`.
const ALL_READ: &str = "1554245923565994500";
const THREE_NEW: &str = "1554245923565994501";
const FORTY_TWO: &str = "1554245923565994502";
const FIREHOSE: &str = "1554245923565994503";
const PINGS: &str = "1554245923565994504";
const HUSHED: &str = "1554245923565994505";
const NEVER_OPENED: &str = "1554245923565994506";
const FRONT_DESK: &str = "1554245923565994507";
const STAFF_ONLY: &str = "1554245923565994508";
/// Their newest messages.
const THREE_NEW_NEWEST: &str = "1554451005440000000";
const FORTY_TWO_NEWEST: &str = "1554492948480000000";
const PINGS_NEWEST: &str = "1554576834560000000";
const NEVER_OPENED_NEWEST: &str = "1554660720640000000";
/// The category of "Three New", the DM with ada, a thread of "Forked".
const CATEGORY: &str = "1554245919271026801";
const DM_ADA: &str = "1554246065299914752";
const UNKNOWN: &str = "1554245923565999999";
/// The id of a message `age` places before `newest` (30 s apart, as the scenario generates).
fn older(newest: &str, age: u64) -> String {
    let ms = newest.parse::<u64>().unwrap() >> 22;
    ((ms - age * 30_000) << 22).to_string()
}

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

async fn token(server: &DevServer) -> String {
    let answer: Value = reqwest::Client::new()
        .post(format!("{}api/v1/auth/login", server.instance_url))
        .json(&json!({"login": fluxer_devserver::DEMO_LOGIN, "password": fluxer_devserver::DEMO_PASSWORD}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    answer["token"].as_str().expect("demo signs in").to_owned()
}

/// One gateway session over a plain WebSocket, in plain JSON.
struct Client {
    ws: WebSocketStream<TcpStream>,
    ready: Value,
}

impl Client {
    /// Identifies with `flags` and waits for READY.
    async fn connect(server: &DevServer, flags: Option<u32>) -> Self {
        let token = token(server).await;
        let port = server.instance_url.port().unwrap();
        let stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let url = format!("ws://127.0.0.1:{port}/gateway");
        let (ws, _) = tokio_tungstenite::client_async(url, stream).await.unwrap();
        let mut client = Self {
            ws,
            ready: Value::Null,
        };
        let hello = client.frame().await;
        assert_eq!(hello["op"], 10);
        let mut identify = json!({"token": token, "properties": {}});
        if let Some(flags) = flags {
            identify["flags"] = json!(flags);
        }
        let frame = json!({"op": 2, "d": identify}).to_string();
        client.ws.send(Message::text(frame)).await.unwrap();
        client.ready = client.dispatch("READY").await;
        client
    }

    async fn frame(&mut self) -> Value {
        loop {
            let message = tokio::time::timeout(STEP, self.ws.next())
                .await
                .expect("the gateway said nothing")
                .expect("the gateway closed")
                .unwrap();
            if let Message::Text(text) = message {
                return serde_json::from_str(text.as_str()).unwrap();
            }
        }
    }

    /// The next dispatch `t`; the others are dropped.
    async fn dispatch(&mut self, t: &str) -> Value {
        loop {
            let frame = self.frame().await;
            if frame["op"] == 0 && frame["t"] == t {
                return frame["d"].clone();
            }
        }
    }

    /// READY's read state of `channel`.
    fn row(&self, channel: &str) -> Option<&Value> {
        self.ready["read_states"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == channel)
    }
}

/// REST as the signed-in user.
struct Api {
    base: String,
    token: String,
    http: reqwest::Client,
}

impl Api {
    async fn new(server: &DevServer) -> Self {
        Self {
            base: format!("{}api/v1", server.instance_url),
            token: token(server).await,
            http: reqwest::Client::new(),
        }
    }

    async fn post_full(&self, path: &str, body: &Value) -> (u16, Option<String>, Value) {
        let response = self
            .http
            .post(format!("{}{path}", self.base))
            .header("authorization", &self.token)
            .json(body)
            .send()
            .await
            .unwrap();
        let status = response.status().as_u16();
        let retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let text = response.text().await.unwrap();
        let body = serde_json::from_str(&text).unwrap_or(Value::Null);
        (status, retry_after, body)
    }

    async fn post(&self, path: &str, body: Value) -> (u16, Value) {
        let (status, _, body) = self.post_full(path, &body).await;
        (status, body)
    }

    /// The route for `channels`, which must answer 200.
    async fn counts(&self, channels: &[&str]) -> Vec<Value> {
        let (status, body) = self.post(ROUTE, json!({"channel_ids": channels})).await;
        assert_eq!(status, 200, "{body}");
        body["unread_counts"].as_array().unwrap().clone()
    }

    async fn ack(&self, channel: &str, message: &str, manual: bool) {
        let entry = json!({"channel_id": channel, "message_id": message, "manual": manual});
        let (status, body) = self
            .post("/read-states/ack", json!({"read_states": [entry]}))
            .await;
        assert_eq!(status, 200, "{body}");
    }
}

async fn discovery(server: &DevServer) -> Value {
    reqwest::get(format!("{}api/.well-known/fluxer", server.instance_url))
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

fn lists_feature(ready: &Value) -> bool {
    ready["gateway_features"]
        .as_array()
        .is_some_and(|features| features.iter().any(|feature| feature == "unread_counts"))
}

fn has_keys(row: &Value) -> bool {
    row.get("unread_count").is_some() || row.get("unread_through").is_some()
}

#[tokio::test]
async fn discovery_and_ready_advertise_it() {
    let server = DevServer::spawn(&fixtures(), "unread_counts");
    assert_eq!(discovery(&server).await["features"]["unread_counts"], true);
    let client = Client::connect(&server, Some(IDENTIFY_FLAGS)).await;
    assert!(lists_feature(&client.ready));
    // Even a session without the flag is told the server counts.
    let plain = Client::connect(&server, Some(14)).await;
    assert!(lists_feature(&plain.ready));
}

#[tokio::test]
async fn not_when_advertised_is_false() {
    let server = DevServer::spawn(&fixtures(), "unread_counts_upstream");
    assert!(
        discovery(&server).await["features"]
            .get("unread_counts")
            .is_none_or(|flag| flag != true)
    );
    let client = Client::connect(&server, Some(IDENTIFY_FLAGS)).await;
    assert!(!lists_feature(&client.ready));
    for row in client.ready["read_states"].as_array().unwrap() {
        assert!(!has_keys(row), "{row}");
    }
    let api = Api::new(&server).await;
    let (status, _) = api.post(ROUTE, json!({"channel_ids": [THREE_NEW]})).await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn ready_rows_carry_counts_from_the_store() {
    let server = DevServer::spawn(&fixtures(), "unread_counts");
    let client = Client::connect(&server, Some(IDENTIFY_FLAGS)).await;
    let count = |channel: &str| client.row(channel).unwrap()["unread_count"].clone();
    assert_eq!(count(THREE_NEW), 3);
    assert_eq!(count(FORTY_TWO), 42);
    assert_eq!(count(FIREHOSE), 100);
    assert_eq!(count(PINGS), 7);
    assert_eq!(count(FRONT_DESK), 2);
    // The devserver does not skip muted rows: the client's own rule is what is tested.
    assert_eq!(count(HUSHED), 5);
    assert_eq!(
        client.row(THREE_NEW).unwrap()["unread_through"],
        THREE_NEW_NEWEST
    );
    // A read row, a refused channel: no key.
    assert!(!has_keys(client.row(ALL_READ).unwrap()));
    assert!(!has_keys(client.row(STAFF_ONLY).unwrap()));
    // No read state, no row.
    assert!(client.row(NEVER_OPENED).is_none());
    // DMs (and threads) are never counted.
    assert!(!has_keys(client.row(DM_ADA).unwrap()));
    // The rows still parse as the client reads them.
    let typed: fluxer_proto::ReadyPayload = serde_json::from_value(client.ready.clone()).unwrap();
    assert!(typed.unread_counts());
}

#[tokio::test]
async fn ready_counts_false_leaves_the_keys_out() {
    for scenario in ["unread_counts_passive", "unread_counts_flaky"] {
        let server = DevServer::spawn(&fixtures(), scenario);
        let client = Client::connect(&server, Some(IDENTIFY_FLAGS)).await;
        assert!(lists_feature(&client.ready), "{scenario}");
        for row in client.ready["read_states"].as_array().unwrap() {
            assert!(!has_keys(row), "{scenario}: {row}");
        }
    }
}

#[tokio::test]
async fn only_a_session_with_bit_30_gets_counts() {
    let server = DevServer::spawn(&fixtures(), "unread_counts");
    for flags in [None, Some(14)] {
        let client = Client::connect(&server, flags).await;
        for row in client.ready["read_states"].as_array().unwrap() {
            assert!(!has_keys(row), "{flags:?}: {row}");
        }
    }
    let client = Client::connect(&server, Some(1 << 30)).await;
    assert_eq!(client.row(THREE_NEW).unwrap()["unread_count"], 3);
}

#[tokio::test]
async fn route_counts_from_the_marker() {
    let server = DevServer::spawn(&fixtures(), "unread_counts");
    let api = Api::new(&server).await;
    let answer = api
        .counts(&[FORTY_TWO, THREE_NEW, FIREHOSE, ALL_READ])
        .await;
    assert_eq!(
        answer,
        vec![
            json!({"channel_id": FORTY_TWO, "last_message_id": older(FORTY_TWO_NEWEST, 42), "unread_count": 42, "unread_through": FORTY_TWO_NEWEST}),
            json!({"channel_id": THREE_NEW, "last_message_id": older(THREE_NEW_NEWEST, 3), "unread_count": 3, "unread_through": THREE_NEW_NEWEST}),
            answer[2].clone(),
            answer[3].clone(),
        ]
    );
    assert_eq!(answer[2]["unread_count"], 100);
    assert_eq!(answer[3]["unread_count"], 0);
    assert_eq!(answer[3]["unread_through"], answer[3]["last_message_id"]);
}

#[tokio::test]
async fn route_counts_from_the_start_without_a_read_state() {
    let server = DevServer::spawn(&fixtures(), "unread_counts");
    let api = Api::new(&server).await;
    assert_eq!(
        api.counts(&[NEVER_OPENED]).await,
        vec![
            json!({"channel_id": NEVER_OPENED, "last_message_id": null, "unread_count": 4, "unread_through": NEVER_OPENED_NEWEST})
        ]
    );
}

#[tokio::test]
async fn route_counts_after_an_ack() {
    let server = DevServer::spawn(&fixtures(), "unread_counts");
    let api = Api::new(&server).await;
    api.ack(THREE_NEW, THREE_NEW_NEWEST, false).await;
    assert_eq!(
        api.counts(&[THREE_NEW]).await,
        vec![
            json!({"channel_id": THREE_NEW, "last_message_id": THREE_NEW_NEWEST, "unread_count": 0, "unread_through": THREE_NEW_NEWEST})
        ]
    );
    // A later READY has no count on the row any more.
    let client = Client::connect(&server, Some(IDENTIFY_FLAGS)).await;
    assert!(!has_keys(client.row(THREE_NEW).unwrap()));
}

#[tokio::test]
async fn route_counts_after_a_manual_ack() {
    let server = DevServer::spawn(&fixtures(), "unread_counts");
    let api = Api::new(&server).await;
    api.ack(THREE_NEW, THREE_NEW_NEWEST, false).await;
    // "Mark unread" from the fifth newest message: it and the four after it are unread again.
    let marker = older(THREE_NEW_NEWEST, 5);
    api.ack(THREE_NEW, &marker, true).await;
    assert_eq!(
        api.counts(&[THREE_NEW]).await,
        vec![
            json!({"channel_id": THREE_NEW, "last_message_id": marker, "unread_count": 5, "unread_through": THREE_NEW_NEWEST})
        ]
    );
}

#[tokio::test]
async fn route_leaves_out_refused_dm_and_unknown_channels() {
    let server = DevServer::spawn(&fixtures(), "unread_counts");
    let api = Api::new(&server).await;
    let answer = api
        .counts(&[
            UNKNOWN, STAFF_ONLY, DM_ADA, CATEGORY, PINGS, FRONT_DESK, PINGS,
        ])
        .await;
    let channels: Vec<&Value> = answer.iter().map(|entry| &entry["channel_id"]).collect();
    // In request order, each channel once.
    assert_eq!(channels, [PINGS, FRONT_DESK]);
    // A refused channel and an unknown one are answered alike.
    let (unknown_status, unknown) = api.post(ROUTE, json!({"channel_ids": [UNKNOWN]})).await;
    let (refused_status, refused) = api.post(ROUTE, json!({"channel_ids": [STAFF_ONLY]})).await;
    assert_eq!((unknown_status, &unknown), (refused_status, &refused));
    assert_eq!(unknown, json!({"unread_counts": []}));
}

#[tokio::test]
async fn route_refuses_0_and_101_ids() {
    let server = DevServer::spawn(&fixtures(), "unread_counts");
    let api = Api::new(&server).await;
    let many: Vec<String> = (0..101u64)
        .map(|index| (10_000 + index).to_string())
        .collect();
    for body in [
        json!({"channel_ids": []}),
        json!({"channel_ids": many}),
        json!({"channel_ids": ["not a snowflake"]}),
        json!({}),
    ] {
        let (status, answer) = api.post(ROUTE, body.clone()).await;
        assert_eq!(status, 400, "{body}: {answer}");
    }
    let hundred: Vec<String> = (0..100u64)
        .map(|index| (10_000 + index).to_string())
        .collect();
    let (status, _) = api.post(ROUTE, json!({"channel_ids": hundred})).await;
    assert_eq!(status, 200);
}

#[tokio::test]
async fn route_failures_fail_the_first_n_calls() {
    let server = DevServer::spawn(&fixtures(), "unread_counts_flaky");
    let api = Api::new(&server).await;
    for _ in 0..2 {
        let (status, _) = api.post(ROUTE, json!({"channel_ids": [THREE_NEW]})).await;
        assert_eq!(status, 503);
    }
    assert_eq!(api.counts(&[THREE_NEW]).await[0]["unread_count"], 3);
}

#[tokio::test]
async fn route_is_rate_limited_to_10_per_10_seconds() {
    let server = DevServer::spawn(&fixtures(), "unread_counts");
    let api = Api::new(&server).await;
    for _ in 0..10 {
        api.counts(&[THREE_NEW]).await;
    }
    let (status, retry_after, body) = api
        .post_full(ROUTE, &json!({"channel_ids": [THREE_NEW]}))
        .await;
    assert_eq!(status, 429);
    assert_eq!(body["code"], "RATE_LIMITED");
    let wait: f64 = retry_after.unwrap().parse().unwrap();
    assert!(wait > 0.0 && wait <= 10.0, "{wait}");
}

#[tokio::test]
async fn the_request_log_records_the_route() {
    let server = DevServer::spawn(&fixtures(), "unread_counts");
    let api = Api::new(&server).await;
    server.request_log().clear();
    api.counts(&[PINGS, FRONT_DESK]).await;
    let entries = server.request_log().entries();
    let calls: Vec<_> = entries
        .iter()
        .filter(|seen| seen.method == "POST" && seen.path == "/api/v1/read-states/unread-counts")
        .collect();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].body,
        Some(json!({"channel_ids": [PINGS, FRONT_DESK]}))
    );
}

#[tokio::test]
async fn the_timeline_changes_the_store() {
    let server = DevServer::spawn(&fixtures(), "unread_counts");
    let mut first = Client::connect(&server, Some(IDENTIFY_FLAGS)).await;
    let created = first.dispatch("MESSAGE_CREATE").await;
    assert_eq!(created["channel_id"], THREE_NEW);
    let deleted = first.dispatch("MESSAGE_DELETE").await;
    assert_eq!(deleted["id"], FORTY_TWO_NEWEST);
    let acked = first.dispatch("MESSAGE_ACK").await;
    assert_eq!(acked["channel_id"], PINGS);
    assert_eq!(acked["message_id"], PINGS_NEWEST);

    let api = Api::new(&server).await;
    let answer = api.counts(&[THREE_NEW, FORTY_TWO, PINGS]).await;
    let counts: Vec<&Value> = answer.iter().map(|entry| &entry["unread_count"]).collect();
    assert_eq!(counts, [4, 41, 0]);
    assert_eq!(answer[0]["unread_through"], created["id"]);
    // A delete does not move the horizon back below the channel's `last_message_id`, as on
    // the fork (Task 15: otherwise a client whose channel still names the deleted message
    // can never use the count).
    assert_eq!(answer[1]["unread_through"], FORTY_TWO_NEWEST);

    let later = Client::connect(&server, Some(IDENTIFY_FLAGS)).await;
    assert_eq!(later.row(THREE_NEW).unwrap()["unread_count"], 4);
    assert_eq!(later.row(FORTY_TWO).unwrap()["unread_count"], 41);
    assert_eq!(
        later.row(FORTY_TWO).unwrap()["unread_through"],
        FORTY_TWO_NEWEST
    );
    assert!(!has_keys(later.row(PINGS).unwrap()));
}

#[tokio::test]
async fn the_passive_community_is_left_to_the_route() {
    const LOBBY: &str = "1554245923565994000";
    const CHATTER: &str = "1554245923565994001";
    let server = DevServer::spawn(&fixtures(), "unread_counts_passive");
    let mut client = Client::connect(&server, Some(IDENTIFY_FLAGS)).await;
    let api = Api::new(&server).await;
    let total = |answer: &[Value]| -> u64 {
        answer
            .iter()
            .map(|entry| entry["unread_count"].as_u64().unwrap())
            .sum()
    };
    // READY reads both channels to the end and carries no count; Big's news arrives only as
    // `PASSIVE_UPDATES` (every two seconds here), and the route counts it.
    for channel in [LOBBY, CHATTER] {
        assert!(!has_keys(client.row(channel).unwrap()));
    }
    let update = client.dispatch("PASSIVE_UPDATES").await;
    assert_eq!(update["guild_id"], "1554245914976059400");
    assert!(total(&api.counts(&[LOBBY, CHATTER]).await) >= 1);
}
