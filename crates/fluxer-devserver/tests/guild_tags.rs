//! Community tags on the devserver (#1530): the capability only in `guild_tags`, the `tag` keys
//! of the fork's contract on users and guilds (READY, member lists, messages), the routes and
//! `GUILD_TAG_UPDATE`. Nothing here leaves the loopback interface.

#![allow(dead_code, reason = "helpers shared in shape with flag_banners.rs")]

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
const QUIET: &str = "1554245914976059410";
const CUBE: &str = "1530000000000000001";
const GENERAL: &str = "1554245923565993984";
const ME: &str = "1554240000000000001";
const ADA: &str = "1554240000000000002";
const GRACE: &str = "1554240000000000004";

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
    seen: Vec<(String, Value)>,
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
            seen: Vec::new(),
        };
        let hello = client.frame().await;
        assert_eq!(hello["op"], 10);
        client
            .send(2, json!({"token": token, "properties": {}}))
            .await;
        client.ready = client.dispatch("READY").await;
        client
    }

    async fn send(&mut self, op: u8, d: Value) {
        let frame = json!({"op": op, "d": d}).to_string();
        self.ws.send(Message::text(frame)).await.unwrap();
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

    async fn dispatch(&mut self, t: &str) -> Value {
        if let Some(at) = self.seen.iter().position(|(seen, _)| seen == t) {
            return self.seen.remove(at).1;
        }
        loop {
            let frame = self.frame().await;
            if frame["op"] == 0 {
                let d = frame["d"].clone();
                if frame["t"] == t {
                    return d;
                }
                self.seen
                    .push((frame["t"].as_str().unwrap_or_default().to_owned(), d));
            }
        }
    }

    #[allow(dead_code, reason = "shared with flag_banners.rs")]
    /// The next `GUILD_MEMBER_UPDATE` of `user` in `guild`; others are kept.
    async fn member_update(&mut self, guild: &str, user: &str) -> Value {
        let mut other = Vec::new();
        let found = loop {
            let d = self.dispatch("GUILD_MEMBER_UPDATE").await;
            if d["guild_id"] == guild && d["user"]["id"] == user {
                break d;
            }
            other.push(("GUILD_MEMBER_UPDATE".to_owned(), d));
        };
        self.seen.splice(0..0, other);
        found
    }

    async fn member_list(&mut self, guild: &str, channel: &str, end: u64) -> Value {
        let mut channels = serde_json::Map::new();
        channels.insert(channel.to_owned(), json!([[0, end]]));
        let mut subscriptions = serde_json::Map::new();
        subscriptions.insert(
            guild.to_owned(),
            json!({"member_list_channels": Value::Object(channels)}),
        );
        self.send(14, json!({"subscriptions": Value::Object(subscriptions)}))
            .await;
        loop {
            let update = self.dispatch("GUILD_MEMBER_LIST_UPDATE").await;
            if update["guild_id"] == guild && update["channel_id"] == channel {
                return update;
            }
        }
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

    /// `(status, Retry-After, body)`; an empty body is `null`.
    async fn call_full(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> (u16, Option<String>, Value) {
        let mut request = self
            .http
            .request(method, format!("{}{path}", self.base))
            .header("authorization", &self.token);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        let retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let text = response.text().await.unwrap();
        let body = if text.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).unwrap()
        };
        (status, retry_after, body)
    }

    async fn call(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> (u16, Value) {
        let (status, _, body) = self.call_full(method, path, body).await;
        (status, body)
    }

    async fn get(&self, path: &str) -> (u16, Value) {
        self.call(reqwest::Method::GET, path, None).await
    }

    async fn put(&self, path: &str, body: Value) -> (u16, Value) {
        self.call(reqwest::Method::PUT, path, Some(body)).await
    }

    async fn patch(&self, path: &str, body: Value) -> (u16, Value) {
        self.call(reqwest::Method::PATCH, path, Some(body)).await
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

fn row<'a>(list: &'a Value, user: &str) -> Option<&'a Value> {
    list["ops"]
        .as_array()?
        .iter()
        .flat_map(|op| op["items"].as_array().into_iter().flatten())
        .map(|item| &item["member"])
        .find(|member| member["user"]["id"] == user)
}

fn user_in<'a>(ready: &'a Value, id: &str) -> &'a Value {
    ready["users"]
        .as_array()
        .unwrap()
        .iter()
        .find(|user| user["id"] == id)
        .unwrap_or_else(|| panic!("{id} is not in READY's users"))
}

#[tokio::test]
async fn the_capability_and_the_tag_keys() {
    let server = DevServer::spawn(&fixtures(), "guild_tags");
    let known = discovery(&server).await;
    assert_eq!(known["features"]["guild_tags"], true);
    let mut client = Client::connect(&server).await;
    let ready = client.ready.clone();
    assert!(
        ready["gateway_features"]
            .as_array()
            .unwrap()
            .contains(&json!("guild_tags"))
    );
    // Users: a wearer carries the community's current tag; the own object always says.
    assert_eq!(user_in(&ready, ADA)["tag"]["text"], "FRKD");
    assert_eq!(user_in(&ready, ADA)["tag"]["guild_id"], FORKED);
    assert_eq!(user_in(&ready, GRACE)["tag"]["text"], "CUBE");
    assert_eq!(ready["user"]["id"], ME);
    assert!(ready["user"].as_object().unwrap().contains_key("tag"));
    assert_eq!(ready["user"]["tag"], Value::Null);
    // Guilds: their tag, null included; Quiet Room hides other communities' tags (bit 3).
    assert_eq!(
        ready_guild(&ready, FORKED)["properties"]["tag"]["text"],
        "FRKD"
    );
    let quiet = &ready_guild(&ready, QUIET)["properties"];
    assert_eq!(quiet["tag"]["text"], "SHH");
    assert_eq!(quiet["nameplate_flags"].as_u64().unwrap() & 8, 8);
    // The member list carries them too.
    let list = client.member_list(FORKED, GENERAL, 99).await;
    assert_eq!(row(&list, ADA).unwrap()["user"]["tag"]["text"], "FRKD");
    // And REST answers.
    let api = Api::new(&server).await;
    let (status, messages) = api
        .get(&format!("/channels/{GENERAL}/messages?limit=50"))
        .await;
    assert_eq!(status, 200);
    let ada = messages
        .as_array()
        .unwrap()
        .iter()
        .find(|message| message["author"]["id"] == ADA);
    if let Some(ada) = ada {
        assert_eq!(ada["author"]["tag"]["text"], "FRKD");
    }

    // Without the scenario: no key, no route.
    let plain = DevServer::spawn(&fixtures(), "cosmetics_flags");
    assert!(discovery(&plain).await["features"]["guild_tags"].is_null());
    let client = Client::connect(&plain).await;
    assert!(user_in(&client.ready, ADA).get("tag").is_none());
    let (status, _) = Api::new(&plain)
        .await
        .get(&format!("/guild-tags/{CUBE}"))
        .await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn the_routes_and_the_event() {
    let server = DevServer::spawn(&fixtures(), "guild_tags");
    let mut client = Client::connect(&server).await;
    let api = Api::new(&server).await;
    // The card: with an invite, without a tag.
    let (status, card) = api.get(&format!("/guild-tags/{CUBE}")).await;
    assert_eq!(status, 200);
    assert_eq!(card["invite_code"], "cubehq");
    assert_eq!(card["name"], "Cube Club");
    let (status, _) = api.get("/guild-tags/1530000000000000099").await;
    assert_eq!(status, 404);
    // Wearing: not a member, then a member's.
    let (status, _) = api
        .put("/users/@me/guild-tag", json!({"guild_id": CUBE}))
        .await;
    assert_eq!(status, 404);
    let (status, answer) = api
        .put("/users/@me/guild-tag", json!({"guild_id": FORKED}))
        .await;
    assert_eq!(status, 200);
    assert_eq!(answer["tag"]["text"], "FRKD");
    let me = client.dispatch("USER_UPDATE").await;
    assert_eq!(me["tag"]["guild_id"], FORKED);
    let (_, worn) = api.get("/users/@me/guild-tag").await;
    assert_eq!(worn["tag"]["text"], "FRKD");
    // Setting the community's tag: the rule, the badge, the event.
    let (status, _) = api
        .put(&format!("/guilds/{FORKED}/tag"), json!({"text": "a.b"}))
        .await;
    assert_eq!(status, 400);
    let (status, _) = api
        .put(
            &format!("/guilds/{FORKED}/tag"),
            json!({"text": "FORK", "badge": {"emoji_id": "1", "emoji_name": "x"}}),
        )
        .await;
    assert_eq!(status, 400, "both badge keys");
    let (status, tag) = api
        .put(
            &format!("/guilds/{FORKED}/tag"),
            json!({"text": "FORK", "badge": {"emoji_name": "🍴"}, "invite_code": null}),
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(tag["text"], "FORK");
    let update = client.dispatch("GUILD_TAG_UPDATE").await;
    assert_eq!(update["guild_id"], FORKED);
    assert_eq!(update["tag"]["text"], "FORK");
    // A community the user does not manage.
    let (status, _) = api
        .put(&format!("/guilds/{QUIET}/tag"), json!({"text": "QR"}))
        .await;
    assert_eq!(status, 403);
    // Removing it.
    let (status, _) = api
        .call(
            reqwest::Method::DELETE,
            &format!("/guilds/{FORKED}/tag"),
            None,
        )
        .await;
    assert_eq!(status, 204);
    let update = client.dispatch("GUILD_TAG_UPDATE").await;
    assert_eq!(update["tag"], Value::Null);
    // The hide bit goes through the Moderation PATCH with mask 8.
    let (status, _) = api
        .patch(
            &format!("/guilds/{FORKED}"),
            json!({"nameplate_flags": 8, "nameplate_flags_mask": 8}),
        )
        .await;
    assert_eq!(status, 200);
}
