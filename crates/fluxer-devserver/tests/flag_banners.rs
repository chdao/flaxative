//! Flag banners on the devserver (#1528): the capability only in `cosmetics_flags`, members'
//! flags in payloads (shown by the community, hidden by bit 2), the wear routes' `flag`, the
//! reset, `GET …/members/@me/cosmetics`, the guild PATCH with and without
//! `nameplate_flags_mask`, and the stand-in flag art. Nothing here leaves the loopback
//! interface.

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
const GENERAL: &str = "1554245923565993984";
const ADA: &str = "1554240000000000002";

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

const RELAY: &str = "1554240000000000003";
const ZOE: &str = "1554240000000000012";
const NADIA: &str = "1554240000000000014";

#[tokio::test(flavor = "multi_thread")]
async fn flags_only_in_the_flag_scenario() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_flags");
    assert_eq!(discovery(&server).await["features"]["flag_banners"], true);
    let mut client = Client::connect(&server).await;
    let features = client.ready["gateway_features"].as_array().unwrap();
    assert!(features.contains(&json!("flag_banners")), "{features:?}");
    let typed: fluxer_proto::ReadyPayload = serde_json::from_value(client.ready.clone()).unwrap();
    assert!(typed.flag_banners());
    // The members' flags in "Forked"; a flag alone still sends `cosmetics`.
    let list = client.member_list(FORKED, GENERAL, 99).await;
    let flag = |user: &str| row(&list, user).map(|member| member["cosmetics"]["flag"].clone());
    assert_eq!(flag(ADA), Some(json!("CA")));
    assert_eq!(flag(RELAY), Some(json!("SE")));
    assert_eq!(flag(ZOE), Some(json!("CA-QC")));
    let nadia = row(&list, NADIA).expect("nadia");
    assert_eq!(
        nadia["cosmetics"],
        json!({"nameplate": null, "name_font": null, "flag": "US-MD"})
    );
    // "Quiet Room" hides flags: ada's is not sent there.
    let quiet = ready_guild(&client.ready, QUIET);
    assert_eq!(quiet["properties"]["nameplate_flags"], 5);

    for scenario in ["cosmetics", "cosmetics_personal"] {
        let server = DevServer::spawn(&fixtures(), scenario);
        assert!(
            discovery(&server).await["features"]
                .get("flag_banners")
                .is_none(),
            "{scenario}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn wear_reset_and_my_choices() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_flags");
    let api = Api::new(&server).await;
    let path = format!("/guilds/{FORKED}/members/@me/cosmetics");
    let (status, member) = api.put(&path, json!({"flag": "JP"})).await;
    assert_eq!(status, 200, "{member}");
    assert_eq!(member["cosmetics"]["flag"], "JP");
    let (_, mine) = api.get(&path).await;
    assert_eq!(
        (mine["flag"].clone(), mine["flag_displayed"].clone()),
        (json!("JP"), json!(true))
    );
    // Not a code of the list: refused on `flag`.
    let (status, refused) = api.put(&path, json!({"flag": "ZZ"})).await;
    assert_eq!(
        (status, refused["code"].as_str()),
        (400, Some("INVALID_FORM_BODY"))
    );
    // Clearing.
    let (_, member) = api.put(&path, json!({"flag": null})).await;
    assert!(
        member.get("cosmetics").is_none() || member["cosmetics"].get("flag").is_none(),
        "{member}"
    );
    // Everywhere: the flag in every community, hidden where it is hidden.
    let (status, answer) = api
        .put("/users/@me/cosmetics/everywhere", json!({"flag": "US-MD"}))
        .await;
    assert_eq!(status, 202, "{answer}");
    let (_, quiet) = api
        .get(&format!("/guilds/{QUIET}/members/@me/cosmetics"))
        .await;
    assert_eq!(
        (quiet["flag"].clone(), quiet["flag_displayed"].clone()),
        (json!("US-MD"), json!(false))
    );
    // The moderator reset (the user owns "Forked"): `{flag: true}` takes it off.
    let me = server_user(&api).await;
    let (status, _) = api
        .call(
            reqwest::Method::DELETE,
            &format!("/guilds/{FORKED}/members/{me}/cosmetics"),
            Some(json!({"flag": true})),
        )
        .await;
    assert_eq!(status, 204);
    let (_, mine) = api.get(&path).await;
    assert_eq!(mine["flag"], Value::Null);
}

async fn server_user(api: &Api) -> String {
    let (_, me) = api.get("/users/@me").await;
    me["id"].as_str().expect("id").to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn patch_with_and_without_the_mask() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_flags");
    let api = Api::new(&server).await;
    let mut client = Client::connect(&server).await;
    let guild = format!("/guilds/{FORKED}");
    // Hide flags: mask 4. ada's member update drops her flag.
    let (status, answer) = api
        .patch(
            &guild,
            json!({"nameplate_flags": 4, "nameplate_flags_mask": 4}),
        )
        .await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["nameplate_flags"], 4);
    let ada = client.member_update(FORKED, ADA).await;
    assert!(ada["cosmetics"].get("flag").is_none(), "{ada}");
    // The legacy PATCH (bit 0 alone) keeps bit 2.
    let (_, answer) = api.patch(&guild, json!({"nameplate_flags": 1})).await;
    assert_eq!(answer["nameplate_flags"], 5);
    // Both, from one PATCH.
    let (_, answer) = api
        .patch(
            &guild,
            json!({"nameplate_flags": 0, "nameplate_flags_mask": 5}),
        )
        .await;
    assert_eq!(answer["nameplate_flags"], 0);
    // Refused: a bit outside the mask, a mask without flags, bit 2 without a mask, a bad mask.
    for body in [
        json!({"nameplate_flags": 4, "nameplate_flags_mask": 1}),
        json!({"nameplate_flags_mask": 4}),
        json!({"nameplate_flags": 4}),
        json!({"nameplate_flags": 0, "nameplate_flags_mask": 2}),
    ] {
        let (status, refused) = api.patch(&guild, body.clone()).await;
        assert_eq!(
            (status, refused["code"].as_str()),
            (400, Some("INVALID_FORM_BODY")),
            "{body}"
        );
    }
}
