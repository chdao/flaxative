//! Message retention on the devserver (#1589): the capability (discovery's
//! `features.message_retention`) only in the `message_retention` scenario, the
//! guild and channel PATCH taking `message_retention_seconds` (validated, stored, echoed in the
//! answer, the gateway event and the next READY), and a server without it ignoring the key.
//! Nothing here leaves the loopback interface.

use std::path::PathBuf;
use std::time::Duration;

use fluxer_devserver::DevServer;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

const STEP: Duration = Duration::from_secs(15);

const FORKED: &str = "1554245914976059392";
const LOBBY: &str = "1554245919271026688";
const GENERAL: &str = "1554245923565993984";
const RELEASES: &str = "1554245923565993990";
const IDEAS: &str = "1554245923565993991";
const GALLERY: &str = "1554245923565993992";
const HANGOUT: &str = "1554245923565993994";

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
    async fn connect(server: &DevServer) -> Self {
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
        let identify = json!({"op": 2, "d": {"token": token, "properties": {}}}).to_string();
        client.ws.send(Message::text(identify)).await.unwrap();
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

    /// The next dispatch `t` that `wanted` accepts; others are skipped.
    async fn dispatch_where(&mut self, t: &str, wanted: impl Fn(&Value) -> bool) -> Value {
        loop {
            let frame = self.frame().await;
            if frame["op"] == 0 && frame["t"] == t && wanted(&frame["d"]) {
                return frame["d"].clone();
            }
        }
    }

    async fn dispatch(&mut self, t: &str) -> Value {
        self.dispatch_where(t, |_| true).await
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

    async fn patch(&self, path: &str, body: Value) -> (u16, Value) {
        let response = self
            .http
            .patch(format!("{}{path}", self.base))
            .header("authorization", &self.token)
            // As the client: forum and media channels are served to a thread-capable client.
            .header("x-fluxer-features", "channel_threads")
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        let body = if text.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).unwrap()
        };
        (status, body)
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

fn ready_guild<'a>(ready: &'a Value, guild: &str) -> &'a Value {
    ready["guilds"]
        .as_array()
        .unwrap()
        .iter()
        .find(|known| known["id"] == guild)
        .unwrap_or_else(|| panic!("{guild} is not in READY"))
}

fn ready_channel<'a>(ready: &'a Value, channel: &str) -> &'a Value {
    ready_guild(ready, FORKED)["channels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|known| known["id"] == channel)
        .unwrap_or_else(|| panic!("{channel} is not in READY"))
}

#[tokio::test]
async fn the_capability_only_where_the_scenario_says() {
    let server = DevServer::spawn(&fixtures(), "message_retention");
    assert_eq!(
        discovery(&server).await["features"]["message_retention"],
        true
    );
    let client = Client::connect(&server).await;
    // READY says nothing of it, but carries the field, `null` included, on the guild and on
    // every channel with messages.
    assert!(
        !client.ready["gateway_features"]
            .as_array()
            .is_some_and(|features| features.contains(&json!("message_retention")))
    );
    let properties = ready_guild(&client.ready, FORKED)["properties"]
        .as_object()
        .expect("properties");
    assert_eq!(
        properties.get("message_retention_seconds"),
        Some(&Value::Null)
    );
    for channel in [GENERAL, RELEASES, IDEAS, GALLERY, HANGOUT] {
        let channel = ready_channel(&client.ready, channel).as_object().unwrap();
        assert_eq!(channel.get("message_retention_seconds"), Some(&Value::Null));
    }
    assert!(
        ready_channel(&client.ready, LOBBY)
            .get("message_retention_seconds")
            .is_none(),
        "a category has no messages"
    );

    let plain = DevServer::spawn(&fixtures(), "serveradmin");
    assert!(
        discovery(&plain).await["features"]
            .get("message_retention")
            .is_none()
    );
    let client = Client::connect(&plain).await;
    assert!(
        ready_guild(&client.ready, FORKED)["properties"]
            .get("message_retention_seconds")
            .is_none()
    );
}

#[tokio::test]
async fn the_guild_takes_null_or_a_choice() {
    let server = DevServer::spawn(&fixtures(), "message_retention");
    let mut client = Client::connect(&server).await;
    let properties = ready_guild(&client.ready, FORKED)["properties"].clone();
    assert!(
        properties["message_retention_seconds"].is_null(),
        "off at first"
    );
    let api = Api::new(&server).await;
    let path = format!("/guilds/{FORKED}");

    let (status, answer) = api
        .patch(&path, json!({"message_retention_seconds": 604_800}))
        .await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["message_retention_seconds"], 604_800);
    let update = client
        .dispatch_where("GUILD_UPDATE", |d| {
            d["guild_id"] == FORKED || d["id"] == FORKED
        })
        .await;
    assert_eq!(update["message_retention_seconds"], 604_800);

    // Refused: 0 (off is null on a guild), a value not offered, a string.
    for bad in [json!(0), json!(3_600), json!("604800"), json!(-1)] {
        let (status, answer) = api
            .patch(&path, json!({"message_retention_seconds": bad}))
            .await;
        assert_eq!(status, 400, "{bad} refused");
        assert_eq!(answer["code"], "INVALID_FORM_BODY");
        let text = answer.to_string();
        assert!(text.contains("message_retention_seconds"));
        assert!(
            text.contains("MESSAGE_RETENTION_INVALID_DURATION"),
            "{text}"
        );
    }

    // A new connection's READY carries the stored value.
    let again = Client::connect(&server).await;
    assert_eq!(
        ready_guild(&again.ready, FORKED)["properties"]["message_retention_seconds"],
        604_800
    );

    let (status, answer) = api
        .patch(&path, json!({"message_retention_seconds": null}))
        .await;
    assert_eq!(status, 200);
    assert!(answer["message_retention_seconds"].is_null());
}

#[tokio::test]
async fn every_channel_with_messages_takes_null_zero_or_a_choice() {
    let server = DevServer::spawn(&fixtures(), "message_retention");
    let mut client = Client::connect(&server).await;
    let api = Api::new(&server).await;
    for (channel, value) in [
        (GENERAL, json!(0)),
        (RELEASES, json!(86_400)),
        (IDEAS, json!(2_592_000)),
        (GALLERY, json!(31_536_000)),
        (HANGOUT, json!(7_776_000)),
    ] {
        let (status, answer) = api
            .patch(
                &format!("/channels/{channel}"),
                json!({"message_retention_seconds": value}),
            )
            .await;
        assert_eq!(status, 200, "{channel}: {answer}");
        assert_eq!(answer["message_retention_seconds"], value, "{channel}");
        let update = client
            .dispatch_where("CHANNEL_UPDATE", |d| d["id"] == channel)
            .await;
        assert_eq!(update["message_retention_seconds"], value, "{channel}");
    }
    // `null` goes back to the community's.
    let (status, answer) = api
        .patch(
            &format!("/channels/{GENERAL}"),
            json!({"message_retention_seconds": null}),
        )
        .await;
    assert_eq!(status, 200);
    assert!(answer["message_retention_seconds"].is_null());

    for bad in [json!(1), json!(86_401), json!(true)] {
        let (status, _) = api
            .patch(
                &format!("/channels/{RELEASES}"),
                json!({"message_retention_seconds": bad}),
            )
            .await;
        assert_eq!(status, 400, "{bad} refused");
    }

    // A category has no messages: the key is ignored.
    let (status, answer) = api
        .patch(
            &format!("/channels/{LOBBY}"),
            json!({"message_retention_seconds": 86_400}),
        )
        .await;
    assert_eq!(status, 200);
    assert!(
        answer
            .get("message_retention_seconds")
            .is_none_or(Value::is_null)
    );

    let again = Client::connect(&server).await;
    assert_eq!(
        ready_channel(&again.ready, RELEASES)["message_retention_seconds"],
        86_400
    );
    assert!(ready_channel(&again.ready, GENERAL)["message_retention_seconds"].is_null());
}

#[tokio::test]
async fn a_server_without_it_ignores_the_key() {
    let server = DevServer::spawn(&fixtures(), "serveradmin");
    let api = Api::new(&server).await;
    let (status, answer) = api
        .patch(
            &format!("/guilds/{FORKED}"),
            json!({"message_retention_seconds": 3_600}),
        )
        .await;
    assert_eq!(status, 200, "{answer}");
    assert!(answer.get("message_retention_seconds").is_none());
    let (status, answer) = api
        .patch(
            &format!("/channels/{GENERAL}"),
            json!({"message_retention_seconds": 0}),
        )
        .await;
    assert_eq!(status, 200, "{answer}");
    assert!(answer.get("message_retention_seconds").is_none());
}
