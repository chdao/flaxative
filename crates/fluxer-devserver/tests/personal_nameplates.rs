//! Personal name banners on the devserver (personal name banners client plan, Task 5; spec §9
//! "Devserver fakes"): the capability only in `cosmetics_personal`, the slot routes as the
//! fork serves them (`PersonalNameplateController.ts`, `member-cosmetics.mdx` "Personal name
//! banners"), the resolve rule (owner, the community's flag, the blocklist, the limit, the
//! fallback), the guild's `nameplate_flags` and its PATCH, the timeline replace, and the
//! other cosmetics scenarios unchanged. Nothing here leaves the loopback interface.

use std::path::PathBuf;
use std::time::Duration;

use fluxer_devserver::DevServer;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

const STEP: Duration = Duration::from_secs(15);

const FORKED: &str = "1554245914976059392";
const QUIET: &str = "1554245914976059410";
const GENERAL: &str = "1554245923565993984";
const QUIET_CHANNEL: &str = "1554245923565994010";
const ADA: &str = "1554240000000000002";
const GRACE: &str = "1554240000000000004";
const AURORA: &str = "1560000000000000101";
const DUNES: &str = "1560000000000000102";
const TIDE: &str = "1560000000000000103";
/// The personal banners of the scenario: ada's (animated) and grace's (from before her limit
/// went to 0).
const ADA_BANNER: &str = "1446000000000000011";
const ADA_ASSET: &str = "a_ada0c0de";
const ADA_REPLACED: &str = "a_ada1c0de";
const GRACE_BANNER: &str = "1446000000000000021";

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

    /// Whether a `GUILD_MEMBER_UPDATE` of `user` in `guild` comes within `wait`.
    async fn member_update_within(&mut self, guild: &str, user: &str, wait: Duration) -> bool {
        tokio::time::timeout(wait, self.member_update(guild, user))
            .await
            .is_ok()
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

    async fn post(&self, path: &str, body: Value) -> (u16, Value) {
        self.call(reqwest::Method::POST, path, Some(body)).await
    }

    async fn put(&self, path: &str, body: Value) -> (u16, Value) {
        self.call(reqwest::Method::PUT, path, Some(body)).await
    }

    async fn patch(&self, path: &str, body: Value) -> (u16, Value) {
        self.call(reqwest::Method::PATCH, path, Some(body)).await
    }

    async fn delete(&self, path: &str) -> (u16, Value) {
        self.call(reqwest::Method::DELETE, path, None).await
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

fn png_uri(width: u32, height: u32) -> String {
    let image = image::RgbaImage::from_pixel(width, height, image::Rgba([40, 120, 200, 255]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    format!("data:image/png;base64,{}", base64(&bytes.into_inner()))
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                text.push(char::from(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                text.push('=');
            }
        }
    }
    text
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

const PERSONAL_ROUTES: [(&str, &str); 5] = [
    ("GET", "/users/@me/nameplates"),
    ("POST", "/users/@me/nameplates"),
    ("PUT", "/users/@me/nameplates/0"),
    ("DELETE", "/users/@me/nameplates/0"),
    ("GET", "/guilds/1554245914976059392/members/@me/cosmetics"),
];

#[tokio::test(flavor = "multi_thread")]
async fn flag_only_in_the_personal_scenario() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_personal");
    let well_known = discovery(&server).await;
    assert_eq!(well_known["features"]["personal_nameplates"], true);
    assert_eq!(well_known["features"]["member_cosmetics"], true);
    let client = Client::connect(&server).await;
    let features = client.ready["gateway_features"].as_array().unwrap();
    assert!(
        features.contains(&json!("personal_nameplates")),
        "{features:?}"
    );
    assert!(features.contains(&json!("member_cosmetics")));
    // Every guild object carries the field, 0 included.
    assert_eq!(
        ready_guild(&client.ready, FORKED)["properties"]["nameplate_flags"],
        0b100
    );
    assert_eq!(
        ready_guild(&client.ready, QUIET)["properties"]["nameplate_flags"],
        0b1
    );
    let typed: fluxer_proto::ReadyPayload = serde_json::from_value(client.ready.clone()).unwrap();
    assert!(typed.personal_nameplates());

    for scenario in ["cosmetics", "cosmetics_unsupported"] {
        let server = DevServer::spawn(&fixtures(), scenario);
        let well_known = discovery(&server).await;
        assert!(
            well_known["features"].get("personal_nameplates").is_none(),
            "{scenario}"
        );
        let client = Client::connect(&server).await;
        let features = client.ready["gateway_features"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        assert!(
            !features.contains(&json!("personal_nameplates")),
            "{scenario}"
        );
        assert!(
            ready_guild(&client.ready, FORKED)["properties"]
                .get("nameplate_flags")
                .is_none(),
            "{scenario}"
        );
        let api = Api::new(&server).await;
        for (method, path) in PERSONAL_ROUTES {
            let method: reqwest::Method = method.parse().unwrap();
            let body = (method == reqwest::Method::POST || method == reqwest::Method::PUT)
                .then(|| json!({"image": png_uri(320, 64)}));
            let (status, _) = api.call(method.clone(), path, body).await;
            assert_eq!(status, 404, "{scenario}: {method} {path}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn upload_replace_delete_by_slot() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_personal");
    let api = Api::new(&server).await;
    let (status, list) = api.get("/users/@me/nameplates").await;
    assert_eq!(status, 200);
    assert_eq!(
        list,
        json!({"nameplates": [], "limits": {"max_personal_nameplates": 1, "upload_max_bytes": 4_194_304}})
    );
    let typed: fluxer_proto::models::PersonalNameplates = serde_json::from_value(list).unwrap();
    assert!(typed.nameplates.is_empty());

    let (status, uploaded) = api
        .post("/users/@me/nameplates", json!({"image": png_uri(320, 64)}))
        .await;
    assert_eq!(status, 200, "{uploaded}");
    assert_eq!(uploaded["slot"], 0);
    assert_eq!(uploaded["animated"], false);
    assert_eq!(uploaded["worn_in_count"], 0);
    let id = uploaded["id"].as_str().unwrap().to_owned();
    let _: fluxer_proto::models::PersonalNameplate =
        serde_json::from_value(uploaded.clone()).unwrap();

    // Full: the limit is 1.
    let (status, full) = api
        .post("/users/@me/nameplates", json!({"image": png_uri(400, 80)}))
        .await;
    assert_eq!(
        (status, full["code"].as_str()),
        (400, Some("MAX_PERSONAL_NAMEPLATES"))
    );

    // Replace by slot: same id, new picture.
    let (status, replaced) = api
        .put(
            "/users/@me/nameplates/0",
            json!({"image": png_uri(400, 80)}),
        )
        .await;
    assert_eq!(status, 200, "{replaced}");
    assert_eq!(replaced["id"], id.as_str());
    assert_ne!(replaced["asset"], uploaded["asset"]);
    // A slot past the limit, a slot that is no slot, and garbage.
    let (status, past) = api
        .put(
            "/users/@me/nameplates/1",
            json!({"image": png_uri(400, 80)}),
        )
        .await;
    assert_eq!(
        (status, past["code"].as_str()),
        (403, Some("MISSING_PERMISSIONS"))
    );
    for slot in ["10", "abc", "-1"] {
        let (status, refused) = api.delete(&format!("/users/@me/nameplates/{slot}")).await;
        assert_eq!(
            (status, refused["code"].as_str()),
            (400, Some("INVALID_FORM_BODY")),
            "{slot}"
        );
    }
    let (status, garbage) = api
        .put("/users/@me/nameplates/0", json!({"image": "not an image"}))
        .await;
    assert_eq!(
        (status, garbage["code"].as_str()),
        (400, Some("INVALID_FORM_BODY"))
    );

    // Wear it here; the list counts it.
    let (status, _) = api
        .put(
            &format!("/guilds/{FORKED}/members/@me/cosmetics"),
            json!({"personal_nameplate_id": id}),
        )
        .await;
    assert_eq!(status, 200);
    let (_, list) = api.get("/users/@me/nameplates").await;
    assert_eq!(list["nameplates"][0]["worn_in_count"], 1);

    // Delete by slot: 204, gone from the list, taken off where worn; an empty slot is
    // unknown after that.
    let (status, body) = api.delete("/users/@me/nameplates/0").await;
    assert_eq!((status, body), (204, Value::Null));
    let (_, list) = api.get("/users/@me/nameplates").await;
    assert_eq!(list["nameplates"], json!([]));
    let (_, mine) = api
        .get(&format!("/guilds/{FORKED}/members/@me/cosmetics"))
        .await;
    assert_eq!(mine["personal_nameplate_id"], Value::Null);
}

#[tokio::test(flavor = "multi_thread")]
async fn busy_slot_answers_503_with_retry_after() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_personal");
    let api = Api::new(&server).await;
    let (_, uploaded) = api
        .post("/users/@me/nameplates", json!({"image": png_uri(320, 64)}))
        .await;
    assert_eq!(api.delete("/users/@me/nameplates/0").await.0, 204);
    let (status, retry_after, busy) = api
        .call_full(
            reqwest::Method::POST,
            "/users/@me/nameplates",
            Some(json!({"image": png_uri(320, 64)})),
        )
        .await;
    assert_eq!(status, 503, "{busy}");
    assert_eq!(busy["code"], "SERVICE_UNAVAILABLE");
    assert_eq!(retry_after.as_deref(), Some("5"));
    // Once the slot is removed, the upload goes into it, with the slot's id.
    tokio::time::sleep(Duration::from_millis(2_300)).await;
    let (status, again) = api
        .post("/users/@me/nameplates", json!({"image": png_uri(320, 64)}))
        .await;
    assert_eq!(status, 200, "{again}");
    assert_eq!(again["id"], uploaded["id"]);
}

/// #1522 item 3: the fork's `PERSONAL_NAMEPLATE_UPLOAD` limit, 5 uploads and replaces
/// together per user in 10 minutes, every request counted (refused ones too, as the route
/// middleware counts them): the sixth is a 429 `RATE_LIMITED` with `Retry-After` and
/// `retry_after`. Another user has their own count; the list and delete are not counted.
#[tokio::test(flavor = "multi_thread")]
async fn uploads_and_replaces_share_a_rate_limit() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_personal");
    let api = Api::new(&server).await;
    let (status, _) = api
        .post("/users/@me/nameplates", json!({"image": png_uri(320, 64)}))
        .await;
    assert_eq!(status, 200);
    // A refused write counts too.
    let (status, _) = api
        .put("/users/@me/nameplates/0", json!({"image": "not an image"}))
        .await;
    assert_eq!(status, 400);
    for width in [400, 500, 600] {
        let (status, body) = api
            .put(
                "/users/@me/nameplates/0",
                json!({"image": png_uri(width, width / 5)}),
            )
            .await;
        assert_eq!(status, 200, "{body}");
    }
    assert_eq!(api.get("/users/@me/nameplates").await.0, 200);
    let (status, retry_after, limited) = api
        .call_full(
            reqwest::Method::PUT,
            "/users/@me/nameplates/0",
            Some(json!({"image": png_uri(700, 140)})),
        )
        .await;
    assert_eq!(status, 429, "{limited}");
    assert_eq!(limited["code"], "RATE_LIMITED");
    assert_eq!(limited["global"], false);
    let seconds: u64 = retry_after
        .as_deref()
        .and_then(|value| value.parse().ok())
        .expect("a whole Retry-After");
    assert!((590..=600).contains(&seconds), "{seconds}");
    assert_eq!(limited["retry_after"].as_u64(), Some(seconds));
    let (status, _, _) = api
        .call_full(
            reqwest::Method::POST,
            "/users/@me/nameplates",
            Some(json!({"image": png_uri(320, 64)})),
        )
        .await;
    assert_eq!(status, 429, "uploads share the count");
    // The list and delete are other limits.
    assert_eq!(api.get("/users/@me/nameplates").await.0, 200);
    assert_eq!(api.delete("/users/@me/nameplates/0").await.0, 204);
}

/// #1522 item 3: `cosmetics_personal_busy` plays a full encode queue: every upload and replace
/// that passes its checks answers 503 `SERVICE_UNAVAILABLE` with `Retry-After: 5`, as the
/// fork's `NameplateImageService` does past `NAMEPLATE_ENCODE_QUEUE_WAIT_MS`.
#[tokio::test(flavor = "multi_thread")]
async fn busy_encoder_answers_503_with_retry_after() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_personal_busy");
    let api = Api::new(&server).await;
    let (status, retry_after, busy) = api
        .call_full(
            reqwest::Method::POST,
            "/users/@me/nameplates",
            Some(json!({"image": png_uri(320, 64)})),
        )
        .await;
    assert_eq!(status, 503, "{busy}");
    assert_eq!(busy["code"], "SERVICE_UNAVAILABLE");
    assert_eq!(retry_after.as_deref(), Some("5"));
    // Its checks come first: a slot with nothing to replace is still unknown.
    let (status, unknown) = api
        .put(
            "/users/@me/nameplates/0",
            json!({"image": png_uri(400, 80)}),
        )
        .await;
    assert_eq!(
        (status, unknown["code"].as_str()),
        (404, Some("UNKNOWN_NAMEPLATE"))
    );
    let (status, list) = api.get("/users/@me/nameplates").await;
    assert_eq!((status, list["nameplates"].clone()), (200, json!([])));
}

#[tokio::test(flavor = "multi_thread")]
async fn slot_id_survives_delete_and_upload() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_personal");
    let api = Api::new(&server).await;
    let (_, first) = api
        .post("/users/@me/nameplates", json!({"image": png_uri(320, 64)}))
        .await;
    let (_, replaced) = api
        .put(
            "/users/@me/nameplates/0",
            json!({"image": png_uri(500, 100)}),
        )
        .await;
    assert_eq!(replaced["id"], first["id"]);
    api.delete("/users/@me/nameplates/0").await;
    // An emptied slot cannot be replaced (moved here from `upload_replace_delete_by_slot`,
    // whose writes now reach the upload limit).
    let (status, unknown) = api
        .put(
            "/users/@me/nameplates/0",
            json!({"image": png_uri(400, 80)}),
        )
        .await;
    assert_eq!(
        (status, unknown["code"].as_str()),
        (404, Some("UNKNOWN_NAMEPLATE"))
    );
    tokio::time::sleep(Duration::from_millis(2_300)).await;
    let (_, second) = api
        .post("/users/@me/nameplates", json!({"image": png_uri(600, 120)}))
        .await;
    assert_eq!(second["id"], first["id"]);
    assert_eq!(second["slot"], 0);
}

/// Spec §5.5: the personal banner where the member wears it, the community shows them and it
/// passes the checks; otherwise the community slot, the fallback.
#[tokio::test(flavor = "multi_thread")]
async fn resolve_hides_in_the_hiding_community_and_falls_back() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_personal");
    let mut client = Client::connect(&server).await;
    // ada in "Forked": her animated personal banner; grace's limit is 0: her fallback,
    // "Tide", although she wears her own there.
    let list = client.member_list(FORKED, GENERAL, 99).await;
    assert_eq!(
        row(&list, ADA).unwrap()["cosmetics"]["nameplate"],
        json!({"id": ADA_BANNER, "asset": ADA_ASSET, "personal": true})
    );
    assert_eq!(
        row(&list, GRACE).unwrap()["cosmetics"]["nameplate"]["id"],
        TIDE
    );
    assert_ne!(
        row(&list, GRACE).unwrap()["cosmetics"]["nameplate"]["id"],
        GRACE_BANNER
    );
    // ada in "Quiet Room", which hides them: her fallback, "Dunes".
    let quiet_list = client.member_list(QUIET, QUIET_CHANNEL, 99).await;
    let quiet = &row(&quiet_list, ADA).unwrap()["cosmetics"]["nameplate"];
    assert_eq!(quiet["id"], DUNES);
    assert!(quiet.get("personal").is_none());

    // The signed-in user wears their own in the hiding community: saved, not shown, and
    // `GET @me/cosmetics` says so.
    let api = Api::new(&server).await;
    let (_, uploaded) = api
        .post("/users/@me/nameplates", json!({"image": png_uri(320, 64)}))
        .await;
    let mine = uploaded["id"].as_str().unwrap();
    let (status, member) = api
        .put(
            &format!("/guilds/{QUIET}/members/@me/cosmetics"),
            json!({"nameplate_id": AURORA, "personal_nameplate_id": mine}),
        )
        .await;
    assert_eq!(status, 200, "{member}");
    assert_eq!(member["cosmetics"]["nameplate"]["id"], AURORA);
    let (status, choices) = api
        .get(&format!("/guilds/{QUIET}/members/@me/cosmetics"))
        .await;
    assert_eq!(status, 200);
    assert_eq!(
        choices,
        json!({"nameplate_id": AURORA, "personal_nameplate_id": mine, "name_font_id": null, "personal_displayed": false})
    );
    let _: fluxer_proto::models::MyGuildCosmetics = serde_json::from_value(choices).unwrap();
    // In "Forked" it shows, and "everywhere" counts the hiding community.
    let (status, member) = api
        .put(
            &format!("/guilds/{FORKED}/members/@me/cosmetics"),
            json!({"personal_nameplate_id": mine}),
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(member["cosmetics"]["nameplate"]["personal"], true);
    let (_, choices) = api
        .get(&format!("/guilds/{FORKED}/members/@me/cosmetics"))
        .await;
    assert_eq!(choices["personal_displayed"], true);
    let (status, accepted) = api
        .put(
            "/users/@me/cosmetics/everywhere",
            json!({"personal_nameplate_id": mine}),
        )
        .await;
    assert_eq!(status, 202);
    assert_eq!(accepted["hidden_count"], 1, "{accepted}");
    // A moderator's reset of the personal slot only leaves the fallback.
    client.seen.clear();
    let (status, _) = api
        .call(
            reqwest::Method::DELETE,
            &format!("/guilds/{FORKED}/members/{ADA}/cosmetics"),
            Some(json!({"personal_nameplate": true})),
        )
        .await;
    assert_eq!(status, 204);
    let update = client.member_update(FORKED, ADA).await;
    assert_eq!(update["cosmetics"]["nameplate"]["id"], AURORA);
}

#[tokio::test(flavor = "multi_thread")]
async fn resolve_refuses_another_owners_id() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_personal");
    let api = Api::new(&server).await;
    // ada's banner, a community banner and an id nobody has: the same answer.
    for id in [ADA_BANNER, AURORA, "1446999999999999999"] {
        let (status, refused) = api
            .put(
                &format!("/guilds/{FORKED}/members/@me/cosmetics"),
                json!({"personal_nameplate_id": id}),
            )
            .await;
        assert_eq!(
            (status, refused["code"].as_str()),
            (404, Some("UNKNOWN_NAMEPLATE")),
            "{id}"
        );
    }
    // A personal id in the community slot is refused too.
    let (status, refused) = api
        .put(
            &format!("/guilds/{FORKED}/members/@me/cosmetics"),
            json!({"nameplate_id": ADA_BANNER}),
        )
        .await;
    assert_eq!(
        (status, refused["code"].as_str()),
        (404, Some("UNKNOWN_NAMEPLATE"))
    );
    // A community that blocks the user's own banner refuses it.
    let (_, uploaded) = api
        .post("/users/@me/nameplates", json!({"image": png_uri(320, 64)}))
        .await;
    let mine = uploaded["id"].as_str().unwrap();
    let (status, _) = api
        .put(
            &format!("/guilds/{FORKED}/nameplate-blocklist"),
            json!({"nameplate_ids": [mine]}),
        )
        .await;
    assert_eq!(status, 200);
    let (status, refused) = api
        .put(
            &format!("/guilds/{FORKED}/members/@me/cosmetics"),
            json!({"personal_nameplate_id": mine}),
        )
        .await;
    assert_eq!(
        (status, refused["code"].as_str()),
        (403, Some("NAMEPLATE_BLOCKED_IN_GUILD"))
    );
}

/// The fork's `PersonalDisplaySwitch.prepare`: only bit 0 may be written; the stored value's
/// other bits stay.
#[tokio::test(flavor = "multi_thread")]
async fn patch_refuses_bit_1_and_keeps_stored_bits() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_personal");
    let api = Api::new(&server).await;
    let mut client = Client::connect(&server).await;
    for bits in [0b10, 0b110, 0b11] {
        let (status, refused) = api
            .patch(
                &format!("/guilds/{FORKED}"),
                json!({"nameplate_flags": bits}),
            )
            .await;
        assert_eq!(
            (status, refused["code"].as_str()),
            (400, Some("INVALID_FORM_BODY")),
            "{bits}"
        );
    }
    let (status, guild) = api
        .patch(&format!("/guilds/{FORKED}"), json!({"nameplate_flags": 1}))
        .await;
    assert_eq!(status, 200, "{guild}");
    assert_eq!(guild["nameplate_flags"], 0b101);
    let update = client.dispatch("GUILD_UPDATE").await;
    assert_eq!(update["nameplate_flags"], 0b101);
    // Flipping it re-sends every personal wearer there: ada falls back to "Aurora".
    let ada = client.member_update(FORKED, ADA).await;
    assert_eq!(ada["cosmetics"]["nameplate"]["id"], AURORA);
    // Back on: her banner again, the unknown bit still there.
    let (_, guild) = api
        .patch(&format!("/guilds/{FORKED}"), json!({"nameplate_flags": 0}))
        .await;
    assert_eq!(guild["nameplate_flags"], 0b100);
    let ada = client.member_update(FORKED, ADA).await;
    assert_eq!(ada["cosmetics"]["nameplate"]["id"], ADA_BANNER);
    // A later READY has the stored value.
    let later = Client::connect(&server).await;
    assert_eq!(
        ready_guild(&later.ready, FORKED)["properties"]["nameplate_flags"],
        0b100
    );
}

/// The scenario's timeline replaces ada's picture: a member update with the new hash where it
/// shows, none where the community hides it; the media path serves the new picture.
#[tokio::test(flavor = "multi_thread")]
async fn timeline_replace_sends_member_updates_with_the_new_hash() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_personal");
    let mut client = Client::connect(&server).await;
    assert!(
        server
            .cosmetics_script()
            .names()
            .contains(&"ada_replaces".to_owned())
    );
    server.cosmetics_script().trigger("ada_replaces").unwrap();
    let update = client.member_update(FORKED, ADA).await;
    assert_eq!(
        update["cosmetics"]["nameplate"],
        json!({"id": ADA_BANNER, "asset": ADA_REPLACED, "personal": true})
    );
    assert!(
        !client
            .member_update_within(QUIET, ADA, Duration::from_millis(500))
            .await,
        "the hiding community gets no update"
    );
    // The old and the new picture differ.
    let well_known = discovery(&server).await;
    let media = well_known["endpoints"]["media"]
        .as_str()
        .unwrap()
        .trim_end_matches('/')
        .to_owned();
    let picture = |asset: &str| {
        format!(
            "{media}/nameplates/{ADA_BANNER}/{}.webp?size=320&animated=false",
            asset.trim_start_matches("a_")
        )
    };
    let old = reqwest::get(picture(ADA_ASSET)).await.unwrap();
    assert_eq!(old.status(), 200);
    let old = old.bytes().await.unwrap();
    let new = reqwest::get(picture(ADA_REPLACED))
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_ne!(old, new, "a replace draws a new picture");
}

fn digest(value: &Value) -> String {
    Sha256::digest(serde_json::to_vec(value).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// What changes from one run to the next: times derived from the clock.
fn steady(mut value: Value) -> Value {
    fn walk(value: &mut Value) {
        match value {
            Value::Object(fields) => {
                for (key, field) in fields.iter_mut() {
                    if matches!(
                        key.as_str(),
                        "communication_disabled_until" | "end_time" | "expires_at"
                    ) && !field.is_null()
                    {
                        *field = json!("<clock>");
                    } else {
                        walk(field);
                    }
                }
            }
            Value::Array(items) => items.iter_mut().for_each(walk),
            _ => {}
        }
    }
    walk(&mut value);
    value
}

/// The discovery document's features, READY and the member list of each available guild of
/// READY (its first text channel, rows 0–99), each as a digest.
async fn cosmetics_digests(name: &str) -> Value {
    let server = DevServer::spawn(&fixtures(), name);
    let well_known = discovery(&server).await;
    let mut client = Client::connect(&server).await;
    let ready = steady(client.ready.clone());
    let mut lists = serde_json::Map::new();
    let guilds: Vec<Value> = ready["guilds"].as_array().cloned().unwrap_or_default();
    for guild in guilds
        .iter()
        .filter(|guild| guild["properties"].is_object())
    {
        let id = guild["id"].as_str().unwrap();
        let Some(channel) = guild["channels"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|channel| channel["type"] == 0)
        else {
            continue;
        };
        let list = client
            .member_list(id, channel["id"].as_str().unwrap(), 99)
            .await;
        lists.insert(id.to_owned(), json!(digest(&steady(list))));
    }
    json!({
        "features": digest(&well_known["features"]),
        "ready": digest(&ready),
        "member_lists": Value::Object(lists),
    })
}

/// The member cosmetics scenarios send the same discovery features, READY and member lists,
/// byte for byte, as before personal name banners (`cosmetics_scenario_digests.json`, written
/// by this test's code on the commit before them, `a2997456a`).
#[tokio::test(flavor = "multi_thread")]
async fn existing_cosmetics_scenarios_unchanged() {
    let path = fixtures().join("cosmetics/scenario/cosmetics_scenario_digests.json");
    let before: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    for (name, digests) in before.as_object().unwrap() {
        assert_eq!(
            &cosmetics_digests(name).await,
            digests,
            "scenario {name} changed its discovery, READY or member lists"
        );
    }
}

/// The request log keeps a small JSON body as sent (personal name banners client plan,
/// Task 10: the client's acceptance test reads which fields reached a server), and nothing for
/// a request without one or to a route whose body may hold a secret.
#[tokio::test(flavor = "multi_thread")]
async fn request_log_keeps_small_json_bodies() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_personal");
    let api = Api::new(&server).await;
    let (status, _) = api
        .patch(&format!("/guilds/{FORKED}"), json!({"nameplate_flags": 1}))
        .await;
    assert_eq!(status, 200);
    let _ = api.get("/users/@me/nameplates").await;
    let entries = server.request_log().entries();
    let patch = entries
        .iter()
        .find(|seen| seen.method == "PATCH" && seen.path == format!("/api/v1/guilds/{FORKED}"))
        .expect("the PATCH is logged");
    assert_eq!(patch.body, Some(json!({"nameplate_flags": 1})));
    let list = entries
        .iter()
        .find(|seen| seen.path == "/api/v1/users/@me/nameplates")
        .expect("the GET is logged");
    assert_eq!(list.body, None);
    let login = entries
        .iter()
        .find(|seen| seen.path == "/api/v1/auth/login")
        .expect("the login is logged");
    assert_eq!(login.body, None, "a password is never kept");
}
