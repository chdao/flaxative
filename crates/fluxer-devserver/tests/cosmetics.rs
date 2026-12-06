//! Member cosmetics on the devserver (member cosmetics plan, Task 18): the capability in the
//! discovery document and READY, the routes answered as the fork server answers them
//! (`CosmeticsController.ts`, `CosmeticsService.ts`, `WearCheck.ts`), the member key in member
//! lists, the media paths of banners and fonts, the `cosmetics_unsupported` and
//! `cosmetics_large` scenarios, and every older scenario unchanged. The gateway is spoken to
//! with a plain WebSocket. Nothing here leaves the loopback interface.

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

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// The token of the server's own user: `demo` signs in, or `other` on a second world's
/// scenario (`[instance] login`).
async fn token(server: &DevServer) -> String {
    for login in [fluxer_devserver::DEMO_LOGIN, fluxer_devserver::OTHER_LOGIN] {
        let answer: Value = reqwest::Client::new()
            .post(format!("{}api/v1/auth/login", server.instance_url))
            .json(&json!({"login": login, "password": fluxer_devserver::DEMO_PASSWORD}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if let Some(token) = answer["token"].as_str() {
            return token.to_owned();
        }
    }
    panic!("nobody signs in on {}", server.instance_url);
}

/// One gateway session over a plain WebSocket, in plain JSON.
struct Client {
    ws: WebSocketStream<TcpStream>,
    ready: Value,
    /// Dispatches received while waiting for something else: `(t, d)`.
    seen: Vec<(String, Value)>,
}

impl Client {
    /// HELLO, IDENTIFY, READY.
    async fn connect(server: &DevServer) -> Self {
        let token = token(server).await;
        Self::connect_with(server, token).await
    }

    /// [`Client::connect`] with `token` (another persona's).
    async fn connect_with(server: &DevServer, token: String) -> Self {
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
        let identify = json!({"token": token, "properties": {}});
        client.send(2, identify).await;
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

    /// The next dispatch called `t`; others are kept in `seen`.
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

    /// The next dispatch called `t` of the community `guild`; others are kept in `seen`.
    async fn guild_dispatch(&mut self, t: &str, guild: &str) -> Value {
        let mut other = Vec::new();
        let found = loop {
            let d = self.dispatch(t).await;
            if d["guild_id"] == guild {
                break d;
            }
            other.push((t.to_owned(), d));
        };
        // Put the skipped ones back in front, in the order they came.
        self.seen.splice(0..0, other);
        found
    }

    /// The member list of `channel` in `guild`, rows `0..=end`, as the op 14 is answered.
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

/// The scenarios that were there before member cosmetics.
fn older_scenarios() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(fixtures().join("scenarios"))
        .unwrap()
        .filter_map(|entry| {
            let name = entry.unwrap().file_name().into_string().ok()?;
            let name = name.strip_suffix(".toml")?.to_owned();
            (!name.starts_with("cosmetics")).then_some(name)
        })
        .collect();
    names.sort();
    names
}

/// What changes from one run to the next in a READY or a member list: the session id's
/// counter is per server and stays; times derived from the clock (timeouts, expiring mutes)
/// do not.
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

fn digest(value: &Value) -> String {
    let bytes = serde_json::to_vec(value).unwrap();
    Sha256::digest(&bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// READY and the member list of every available guild of READY (its first text channel,
/// rows 0–99), each as a digest, for one scenario.
async fn scenario_digests(name: &str) -> Value {
    let server = DevServer::spawn(&fixtures(), name);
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
    json!({"ready": digest(&ready), "member_lists": Value::Object(lists)})
}

/// Every scenario that was there before member cosmetics sends the same READY and the same
/// member lists, byte for byte, as on the commit before them (`origin/cosmetics` at
/// `3bfd7e8d4`, where `existing_scenario_digests.json` was written by this test's code, which
/// then wrote the file instead of comparing with it).
#[tokio::test(flavor = "multi_thread")]
async fn existing_scenarios_unchanged() {
    let path = fixtures().join("cosmetics/scenario/existing_scenario_digests.json");
    let before: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let mut now = serde_json::Map::new();
    for name in older_scenarios() {
        if before.get(&name).is_some() {
            now.insert(name.clone(), scenario_digests(&name).await);
        }
    }
    let now = Value::Object(now);
    for (name, digests) in before.as_object().unwrap() {
        assert_eq!(
            now.get(name),
            Some(digests),
            "scenario {name} changed its READY or member lists"
        );
    }
    // A scenario added since (by another feature) was never "before": only the ones in the
    // file are pinned, and each of them must still be there (the loop above fails on a
    // missing one).
}

const FORKED: &str = "1554245914976059392";
const SECOND: &str = "1554245914976059393";
const GENERAL: &str = "1554245923565993984";
const ME: &str = "1554240000000000001";
const ADA: &str = "1554240000000000002";
const RELAY: &str = "1554240000000000003";
const GRACE: &str = "1554240000000000004";
const ORLA: &str = "1554240000000000011";
const ZOE: &str = "1554240000000000012";
const AURORA: &str = "1560000000000000101";
const DUNES: &str = "1560000000000000102";
const TIDE: &str = "1560000000000000103";
const SANS: &str = "1560000000000000201";
const SERIF: &str = "1560000000000000202";
const HARBOUR: &str = "1560000000000000301";
const FIREFLIES: &str = "1560000000000000302";
const ELSEWHERE: &str = "1560000000000000401";

async fn discovery(server: &DevServer) -> Value {
    reqwest::get(format!("{}api/.well-known/fluxer", server.instance_url))
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

/// REST as the signed-in user, with the token of the scenario.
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

    /// `(status, body)`; an empty body is `null`.
    async fn call(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> (u16, Value) {
        let mut request = self
            .http
            .request(method, format!("{}{path}", self.base))
            .header("authorization", &self.token);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        let body = if text.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).unwrap()
        };
        (status, body)
    }

    async fn get(&self, path: &str) -> (u16, Value) {
        self.call(reqwest::Method::GET, path, None).await
    }

    async fn put(&self, path: &str, body: Value) -> (u16, Value) {
        self.call(reqwest::Method::PUT, path, Some(body)).await
    }
}

/// A row of a member list update: the member of `user`, `None` when the list lacks them.
fn row<'a>(list: &'a Value, user: &str) -> Option<&'a Value> {
    list["ops"]
        .as_array()?
        .iter()
        .flat_map(|op| op["items"].as_array().into_iter().flatten())
        .map(|item| &item["member"])
        .find(|member| member["user"]["id"] == user)
}

/// A PNG data URI of `width` × `height`.
fn png_uri(width: u32, height: u32) -> String {
    let image = image::RgbaImage::from_pixel(width, height, image::Rgba([200, 80, 40, 255]));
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

#[tokio::test(flavor = "multi_thread")]
async fn cosmetics_scenario_advertises_in_well_known_and_ready() {
    let server = DevServer::spawn(&fixtures(), "cosmetics");
    let well_known = discovery(&server).await;
    assert_eq!(well_known["features"]["member_cosmetics"], true);
    let typed: fluxer_proto::models::WellKnown = serde_json::from_value(well_known).unwrap();
    assert!(typed.member_cosmetics());

    let mut client = Client::connect(&server).await;
    let features = client.ready["gateway_features"].as_array().unwrap();
    assert!(
        features.contains(&json!("member_cosmetics")),
        "{features:?}"
    );
    // Game activity stays on: the scenario is `activity`'s.
    assert!(
        features.contains(&json!("presence_activities")),
        "{features:?}"
    );
    let ready: fluxer_proto::ReadyPayload = serde_json::from_value(client.ready.clone()).unwrap();
    assert!(ready.member_cosmetics());

    // The members wear what the scenario says, in the member list.
    let list = client.member_list(FORKED, GENERAL, 99).await;
    let ada = row(&list, ADA).unwrap();
    assert_eq!(
        ada["cosmetics"]["nameplate"],
        json!({"id": AURORA, "asset": "a_1f2e3d4c"})
    );
    assert_eq!(
        ada["cosmetics"]["name_font"],
        json!({"id": SANS, "asset": "e2239cb5", "format": "ttf", "family": "Cosmetics Sans"})
    );
    assert_eq!(
        row(&list, RELAY).unwrap()["cosmetics"]["nameplate"]["id"],
        HARBOUR
    );
    let grace = row(&list, GRACE).unwrap();
    assert_eq!(grace["cosmetics"]["nameplate"]["id"], TIDE);
    assert_eq!(grace["presence"]["activities"][0]["name"], "Example Racer");
    let orla = row(&list, ORLA).unwrap();
    assert_eq!(orla["cosmetics"]["nameplate"]["id"], DUNES);
    assert_eq!(orla["presence"]["status"], "offline");
    let zoe = row(&list, ZOE).unwrap();
    assert_eq!(zoe["user"]["global_name"], "Zoé");
    assert_eq!(
        zoe["cosmetics"],
        json!({"nameplate": null, "name_font": {
        "id": SERIF, "asset": "2339a7b0", "format": "otf", "family": "Cosmetics Serif"}})
    );
    // Nobody else wears anything, and no key says so.
    let me = row(&list, ME).unwrap();
    assert!(me.get("cosmetics").is_none(), "{me}");
    // Every row reads as the client's types read it.
    for op in list["ops"].as_array().unwrap() {
        for item in op["items"].as_array().unwrap() {
            if item["member"].is_object() {
                let member: fluxer_proto::GuildMember =
                    serde_json::from_value(item["member"].clone()).unwrap();
                if member.user.id().to_string() == ADA {
                    assert!(
                        member
                            .cosmetics
                            .unwrap()
                            .nameplate
                            .unwrap()
                            .asset
                            .is_animated()
                    );
                }
            }
        }
    }

    // The scripted step: another member adds a banner to "Second Guild".
    assert_eq!(
        server.cosmetics_script().names(),
        vec!["lanterns".to_owned()]
    );
    server.cosmetics_script().trigger("lanterns").unwrap();
    let update = client.dispatch("GUILD_NAMEPLATES_UPDATE").await;
    let update: fluxer_proto::models::GuildNameplatesUpdate =
        serde_json::from_value(update).unwrap();
    assert_eq!(update.guild_id.to_string(), SECOND);
    let names: Vec<&str> = update
        .nameplates
        .iter()
        .map(|plate| plate.name.as_str())
        .collect();
    assert_eq!(names, ["Harbour lights", "Fireflies", "Lanterns"]);
    assert_eq!(update.nameplates[0].worn_by, Some(1));
    assert!(update.nameplates[0].user.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn unsupported_scenario_advertises_nothing() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_unsupported");
    let well_known = discovery(&server).await;
    assert!(
        well_known["features"].get("member_cosmetics").is_none(),
        "{well_known}"
    );
    let mut client = Client::connect(&server).await;
    let features = client.ready["gateway_features"].as_array().unwrap();
    assert!(
        !features.contains(&json!("member_cosmetics")),
        "{features:?}"
    );
    assert!(!client.ready.to_string().contains("\"cosmetics\""));

    // The same members, none with the key.
    let list = client.member_list(FORKED, GENERAL, 99).await;
    for user in [ADA, RELAY, GRACE, ORLA, ZOE] {
        let member = row(&list, user).unwrap();
        assert!(member.get("cosmetics").is_none(), "{member}");
    }

    // Every route and media path answers as an unknown route on upstream.
    let api = Api::new(&server).await;
    let routes = [
        (
            reqwest::Method::GET,
            "/cosmetics/catalogue".to_owned(),
            None,
        ),
        (
            reqwest::Method::GET,
            format!("/guilds/{SECOND}/nameplates"),
            None,
        ),
        (
            reqwest::Method::POST,
            format!("/guilds/{SECOND}/nameplates"),
            Some(json!({"name": "Mine", "image": png_uri(320, 64)})),
        ),
        (
            reqwest::Method::PATCH,
            format!("/guilds/{SECOND}/nameplates/{HARBOUR}"),
            Some(json!({"name": "Renamed"})),
        ),
        (
            reqwest::Method::DELETE,
            format!("/guilds/{SECOND}/nameplates/{HARBOUR}"),
            None,
        ),
        (
            reqwest::Method::PUT,
            format!("/guilds/{FORKED}/members/@me/cosmetics"),
            Some(json!({"nameplate_id": AURORA})),
        ),
        (
            reqwest::Method::PUT,
            "/users/@me/cosmetics/everywhere".to_owned(),
            Some(json!({"nameplate_id": AURORA})),
        ),
        (
            reqwest::Method::DELETE,
            format!("/guilds/{FORKED}/members/{ADA}/cosmetics"),
            Some(json!({})),
        ),
        (
            reqwest::Method::GET,
            format!("/guilds/{FORKED}/nameplate-blocklist"),
            None,
        ),
        (
            reqwest::Method::PUT,
            format!("/guilds/{FORKED}/nameplate-blocklist"),
            Some(json!({"nameplate_ids": []})),
        ),
    ];
    for (method, path, body) in routes {
        let (status, answer) = api.call(method.clone(), &path, body).await;
        assert_eq!(
            (status, &answer["code"]),
            (404, &json!("NOT_FOUND")),
            "{method} {path}"
        );
    }
    for path in [
        format!("nameplates/{AURORA}/1f2e3d4c.webp"),
        format!("nameplates/{AURORA}/a_1f2e3d4c.webp?animated=true"),
        format!("cosmetic-fonts/{SANS}/e2239cb5.ttf"),
    ] {
        let response = reqwest::get(format!("{}media/{path}", server.instance_url))
            .await
            .unwrap();
        assert_eq!(response.status(), 404, "{path}");
    }
}

/// The calls of `fluxer-api` (plan Task 17) against the devserver, method, path and body as
/// spec §5.4, each answer read with the client's types.
#[tokio::test(flavor = "multi_thread")]
async fn routes_answer_as_the_server() {
    use fluxer_proto::models::{
        CosmeticsCatalogue, EverywhereAccepted, Nameplate, NameplateBlocklist,
    };

    let server = DevServer::spawn(&fixtures(), "cosmetics");
    let mut client = Client::connect(&server).await;
    let api = Api::new(&server).await;

    // `cosmetics_catalogue`: instance banners without uploader or count, the fonts, limits.
    let (status, body) = api.get("/cosmetics/catalogue").await;
    assert_eq!(status, 200);
    assert!(body["nameplates"][0].get("worn_by").is_none(), "{body}");
    assert!(body["nameplates"][0].get("user").is_none(), "{body}");
    let catalogue: CosmeticsCatalogue = serde_json::from_value(body).unwrap();
    assert_eq!(catalogue.nameplates.len(), 3);
    assert!(
        catalogue
            .nameplates
            .iter()
            .all(|plate| plate.guild_id.is_none())
    );
    assert_eq!(
        catalogue
            .nameplates
            .iter()
            .filter(|plate| plate.animated)
            .count(),
        1
    );
    assert_eq!(catalogue.fonts.len(), 2);
    assert_eq!(catalogue.limits.max_guild_nameplates, 20);

    // `guild_nameplates`: a member's list, with uploader and wearer count.
    let (status, body) = api.get(&format!("/guilds/{SECOND}/nameplates")).await;
    assert_eq!(status, 200);
    let list: Vec<Nameplate> = serde_json::from_value(body).unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].worn_by, Some(1), "relay wears Harbour lights");
    assert_eq!(list[1].worn_by, Some(0));
    assert_eq!(list[0].user.as_ref().unwrap().id.to_string(), ADA);
    // Not a member of that community: as an unknown community.
    let (status, body) = api.get("/guilds/1554245914976059399/nameplates").await;
    assert_eq!(
        (status, body["code"].as_str()),
        (404, Some("UNKNOWN_GUILD"))
    );
    // The timed step `lanterns` (6 s in) may come at any point on a loaded runner: play it
    // now, so every wait below must pick its own community's update.
    server.cosmetics_script().trigger("lanterns").unwrap();

    // `create_guild_nameplate`: the signed-in user owns "Forked".
    let (status, body) = api
        .call(
            reqwest::Method::POST,
            &format!("/guilds/{FORKED}/nameplates"),
            Some(json!({"name": "Night shift", "image": png_uri(320, 64)})),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let created: Nameplate = serde_json::from_value(body).unwrap();
    assert_eq!(created.guild_id.unwrap().to_string(), FORKED);
    assert_eq!(
        (created.name.as_str(), created.worn_by, created.animated),
        ("Night shift", Some(0), false)
    );
    assert_eq!(created.user.as_ref().unwrap().id.to_string(), ME);
    let update = client
        .guild_dispatch("GUILD_NAMEPLATES_UPDATE", FORKED)
        .await;
    assert_eq!(update["guild_id"], FORKED);
    assert_eq!(update["nameplates"][0]["id"], json!(created.id));
    // Too small, a format the server refuses, a name too short.
    for body in [
        json!({"name": "Tiny", "image": png_uri(100, 20)}),
        json!({"name": "Text", "image": "data:text/plain;base64,aGVsbG8="}),
        json!({"name": "x", "image": png_uri(320, 64)}),
    ] {
        let (status, answer) = api
            .call(
                reqwest::Method::POST,
                &format!("/guilds/{FORKED}/nameplates"),
                Some(body),
            )
            .await;
        assert_eq!(
            (status, answer["code"].as_str()),
            (400, Some("INVALID_FORM_BODY")),
            "{answer}"
        );
    }
    // Not the owner of "Second Guild" and without CREATE_EXPRESSIONS there.
    let (status, answer) = api
        .call(
            reqwest::Method::POST,
            &format!("/guilds/{SECOND}/nameplates"),
            Some(json!({"name": "Mine", "image": png_uri(320, 64)})),
        )
        .await;
    assert_eq!(
        (status, answer["code"].as_str()),
        (403, Some("MISSING_PERMISSIONS"))
    );

    // `rename_guild_nameplate`: only `name`.
    let path = format!("/guilds/{FORKED}/nameplates/{}", created.id);
    let (status, body) = api
        .call(
            reqwest::Method::PATCH,
            &path,
            Some(json!({"name": "Day shift"})),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let renamed: Nameplate = serde_json::from_value(body).unwrap();
    assert_eq!(renamed.name, "Day shift");
    assert_eq!(
        client
            .guild_dispatch("GUILD_NAMEPLATES_UPDATE", FORKED)
            .await["nameplates"][0]["name"],
        "Day shift"
    );
    let (status, _) = api
        .call(
            reqwest::Method::PATCH,
            &path,
            Some(json!({"name": "Day shift", "image": "x"})),
        )
        .await;
    assert_eq!(status, 400);

    // `set_member_cosmetics`: the member answers with what it wears; GUILD_MEMBER_UPDATE.
    let (status, body) = api
        .put(
            &format!("/guilds/{FORKED}/members/@me/cosmetics"),
            json!({"nameplate_id": created.id, "name_font_id": SERIF}),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let member: fluxer_proto::GuildMember = serde_json::from_value(body.clone()).unwrap();
    let worn = member.cosmetics.unwrap();
    assert_eq!(worn.nameplate.unwrap().id, created.id);
    assert_eq!(worn.name_font.unwrap().family.as_str(), "Cosmetics Serif");
    assert_eq!(body["user"]["username"], "charlie");
    assert!(body.get("guild_id").is_none());
    let event = client.dispatch("GUILD_MEMBER_UPDATE").await;
    assert_eq!(
        (event["guild_id"].as_str(), event["user"]["id"].as_str()),
        (Some(FORKED), Some(ME))
    );
    assert_eq!(event["cosmetics"]["nameplate"]["id"], json!(created.id));
    // An omitted key is kept, `null` takes it off.
    let (_, body) = api
        .put(
            &format!("/guilds/{FORKED}/members/@me/cosmetics"),
            json!({"name_font_id": null}),
        )
        .await;
    assert_eq!(body["cosmetics"]["nameplate"]["id"], json!(created.id));
    assert_eq!(body["cosmetics"]["name_font"], Value::Null);
    client.dispatch("GUILD_MEMBER_UPDATE").await;
    // The member list and a later READY say so too.
    let list = client.member_list(FORKED, GENERAL, 99).await;
    assert_eq!(
        row(&list, ME).unwrap()["cosmetics"]["nameplate"]["id"],
        json!(created.id)
    );
    let later = Client::connect(&server).await;
    let own = later.ready["guilds"][0]["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|member| member["user"]["id"] == ME)
        .unwrap();
    assert_eq!(own["cosmetics"]["nameplate"]["id"], json!(created.id));

    // `delete_guild_nameplate`: 204, off its wearer, out of the list.
    let (status, _) = api.call(reqwest::Method::DELETE, &path, None).await;
    assert_eq!(status, 204);
    let event = client.dispatch("GUILD_MEMBER_UPDATE").await;
    assert_eq!(event["user"]["id"], ME);
    assert!(event.get("cosmetics").is_none(), "{event}");
    let update = client
        .guild_dispatch("GUILD_NAMEPLATES_UPDATE", FORKED)
        .await;
    assert_eq!(update["nameplates"], json!([]));
    let (status, body) = api.call(reqwest::Method::DELETE, &path, None).await;
    assert_eq!(
        (status, body["code"].as_str()),
        (404, Some("UNKNOWN_NAMEPLATE"))
    );

    // `set_cosmetics_everywhere`: 202; "Forked" blocks Fireflies and is skipped.
    let (status, body) = api
        .put(
            "/users/@me/cosmetics/everywhere",
            json!({"nameplate_id": FIREFLIES}),
        )
        .await;
    assert_eq!(status, 202, "{body}");
    let accepted: EverywhereAccepted = serde_json::from_value(body).unwrap();
    assert_eq!((accepted.guild_count, accepted.skipped_count), (1, 1));
    let event = client.dispatch("GUILD_MEMBER_UPDATE").await;
    assert_eq!(event["guild_id"], SECOND);
    assert_eq!(event["cosmetics"]["nameplate"]["id"], FIREFLIES);
    let (status, body) = api
        .put(
            "/users/@me/cosmetics/everywhere",
            json!({"name_font_id": SANS}),
        )
        .await;
    assert_eq!(
        (status, &body),
        (202, &json!({"guild_count": 2, "skipped_count": 0}))
    );

    // `reset_member_cosmetics`: the owner takes ada's banner off; her font stays.
    let (status, _) = api
        .call(
            reqwest::Method::DELETE,
            &format!("/guilds/{FORKED}/members/{ADA}/cosmetics"),
            Some(json!({"nameplate": true})),
        )
        .await;
    assert_eq!(status, 204);
    let event = loop {
        let event = client.dispatch("GUILD_MEMBER_UPDATE").await;
        if event["user"]["id"] == ADA {
            break event;
        }
    };
    assert_eq!(event["cosmetics"]["nameplate"], Value::Null);
    assert_eq!(event["cosmetics"]["name_font"]["id"], SANS);
    // No body: both.
    let (status, _) = api
        .call(
            reqwest::Method::DELETE,
            &format!("/guilds/{FORKED}/members/{GRACE}/cosmetics"),
            None,
        )
        .await;
    assert_eq!(status, 204);
    // Not a moderator of "Second Guild".
    let (status, body) = api
        .call(
            reqwest::Method::DELETE,
            &format!("/guilds/{SECOND}/members/{ADA}/cosmetics"),
            Some(json!({})),
        )
        .await;
    assert_eq!(
        (status, body["code"].as_str()),
        (403, Some("MISSING_PERMISSIONS"))
    );

    // `nameplate_blocklist` and `set_nameplate_blocklist`: replacing it takes a newly blocked
    // banner off its wearers here.
    let (status, body) = api
        .get(&format!("/guilds/{FORKED}/nameplate-blocklist"))
        .await;
    assert_eq!(status, 200);
    let blocklist: NameplateBlocklist = serde_json::from_value(body).unwrap();
    assert_eq!(blocklist.nameplate_ids.len(), 1);
    let (status, body) = api
        .put(
            &format!("/guilds/{FORKED}/nameplate-blocklist"),
            json!({"nameplate_ids": [HARBOUR, FIREFLIES, HARBOUR]}),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, json!({"nameplate_ids": [HARBOUR, FIREFLIES]}));
    let event = loop {
        let event = client.dispatch("GUILD_MEMBER_UPDATE").await;
        if event["user"]["id"] == RELAY {
            break event;
        }
    };
    assert_eq!(event["guild_id"], FORKED);
    assert!(event.get("cosmetics").is_none(), "{event}");
    let (status, body) = api
        .put(
            &format!("/guilds/{SECOND}/nameplate-blocklist"),
            json!({"nameplate_ids": []}),
        )
        .await;
    assert_eq!(
        (status, body["code"].as_str()),
        (403, Some("MISSING_PERMISSIONS"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn non_member_wear_is_unknown_nameplate() {
    let server = DevServer::spawn(&fixtures(), "cosmetics");
    let api = Api::new(&server).await;
    let path = format!("/guilds/{FORKED}/members/@me/cosmetics");
    // A banner of a community the user is not in answers as a banner that does not exist.
    let (status, foreign) = api.put(&path, json!({"nameplate_id": ELSEWHERE})).await;
    assert_eq!(status, 404);
    let (status, unknown) = api
        .put(&path, json!({"nameplate_id": "1560000000000009999"}))
        .await;
    assert_eq!(status, 404);
    assert_eq!(foreign, unknown);
    assert_eq!(foreign["code"], "UNKNOWN_NAMEPLATE");
    let (status, body) = api
        .put(
            "/users/@me/cosmetics/everywhere",
            json!({"nameplate_id": ELSEWHERE}),
        )
        .await;
    assert_eq!(
        (status, body["code"].as_str()),
        (404, Some("UNKNOWN_NAMEPLATE"))
    );
    // A banner of a community the user is in may be worn in another.
    let (status, body) = api.put(&path, json!({"nameplate_id": HARBOUR})).await;
    assert_eq!(status, 200, "{body}");
    let (status, body) = api
        .put(&path, json!({"name_font_id": "1560000000000009999"}))
        .await;
    assert_eq!(
        (status, body["code"].as_str()),
        (404, Some("UNKNOWN_COSMETIC_FONT"))
    );
    // Neither refusal changed anything.
    assert_eq!(
        api.put(&path, json!({})).await.1["cosmetics"],
        json!({"nameplate": {"id": HARBOUR, "asset": "c0ffee12"}, "name_font": null})
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn blocked_wear_is_403() {
    let server = DevServer::spawn(&fixtures(), "cosmetics");
    let api = Api::new(&server).await;
    let (status, body) = api
        .put(
            &format!("/guilds/{FORKED}/members/@me/cosmetics"),
            json!({"nameplate_id": FIREFLIES}),
        )
        .await;
    assert_eq!(
        (status, body["code"].as_str()),
        (403, Some("NAMEPLATE_BLOCKED_IN_GUILD"))
    );
    // Where it is not blocked, the same banner is worn.
    let (status, body) = api
        .put(
            &format!("/guilds/{SECOND}/members/@me/cosmetics"),
            json!({"nameplate_id": FIREFLIES}),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["cosmetics"]["nameplate"]["asset"], "a_deadbeef");
}

#[tokio::test(flavor = "multi_thread")]
async fn media_serves_still_and_animated_banners_and_fonts() {
    use image::AnimationDecoder;
    use image::codecs::webp::WebPDecoder;

    let server = DevServer::spawn(&fixtures(), "cosmetics");
    let media = |path: String| {
        let url = format!("{}media/{path}", server.instance_url);
        async move { reqwest::get(url).await.unwrap() }
    };
    // Still: the hash without `a_`, as the client builds it for any banner.
    let response = media(format!("nameplates/{AURORA}/1f2e3d4c.webp")).await;
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-type"], "image/webp");
    let bytes = response.bytes().await.unwrap();
    let decoder = WebPDecoder::new(std::io::Cursor::new(&bytes)).unwrap();
    assert!(!decoder.has_animation());
    let still = image::load_from_memory(&bytes).unwrap().to_rgba8();
    assert_eq!(still.dimensions(), (640, 128));
    assert_eq!(
        still,
        fluxer_devserver::images::nameplate_frames(
            fluxer_proto::Snowflake(1_560_000_000_000_000_101),
            false
        )[0]
    );

    // Animated: the `a_` hash with `animated=true`; 12 frames from the still one.
    let response = media(format!("nameplates/{AURORA}/a_1f2e3d4c.webp?animated=true")).await;
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-type"], "image/webp");
    let bytes = response.bytes().await.unwrap();
    let decoder = WebPDecoder::new(std::io::Cursor::new(&bytes)).unwrap();
    assert!(decoder.has_animation());
    let frames = decoder.into_frames().collect_frames().unwrap();
    assert_eq!(frames.len(), 12);
    assert_eq!(frames[0].buffer(), &still);
    // `animated=false` on an animated hash is the still picture.
    let response = media(format!(
        "nameplates/{AURORA}/a_1f2e3d4c.webp?animated=false"
    ))
    .await;
    let bytes = response.bytes().await.unwrap();
    assert!(
        !WebPDecoder::new(std::io::Cursor::new(&bytes))
            .unwrap()
            .has_animation()
    );

    // Fonts: the files, verbatim, typed as the media proxy types them.
    for (path, file, content_type) in [
        (
            format!("cosmetic-fonts/{SANS}/e2239cb5.ttf"),
            "cosmetics-sans.ttf",
            "font/ttf",
        ),
        (
            format!("cosmetic-fonts/{SERIF}/2339a7b0.otf"),
            "cosmetics-serif.otf",
            "font/otf",
        ),
    ] {
        let response = media(path.clone()).await;
        assert_eq!(response.status(), 200, "{path}");
        assert_eq!(response.headers()["content-type"], content_type);
        assert_eq!(response.headers()["x-content-type-options"], "nosniff");
        assert!(
            response.headers()["cache-control"]
                .to_str()
                .unwrap()
                .contains("immutable")
        );
        let bytes = response.bytes().await.unwrap();
        assert_eq!(
            bytes.as_ref(),
            std::fs::read(fixtures().join("fonts").join(file)).unwrap()
        );
    }
    // The wrong extension, the wrong hash, an unknown font, a malformed banner path.
    for path in [
        format!("cosmetic-fonts/{SANS}/e2239cb5.otf"),
        format!("cosmetic-fonts/{SANS}/e2239cb5.woff2"),
        format!("cosmetic-fonts/{SANS}/00000000.ttf"),
        "cosmetic-fonts/1560000000000009999/e2239cb5.ttf".to_owned(),
        format!("nameplates/{AURORA}/..%2Fx.webp"),
        format!("nameplates/{AURORA}/1f2e3d4c.png"),
        "nameplates/abc/1f2e3d4c.webp".to_owned(),
    ] {
        assert_eq!(media(path.clone()).await.status(), 404, "{path}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn large_scenario_has_1000_members_200_banners() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_large");
    let api = Api::new(&server).await;
    let (_, catalogue) = api.get("/cosmetics/catalogue").await;
    let banners = catalogue["nameplates"].as_array().unwrap();
    assert_eq!(banners.len(), 200);
    assert_eq!(
        banners
            .iter()
            .filter(|banner| banner["animated"] == true)
            .count(),
        10
    );

    let mut client = Client::connect(&server).await;
    assert_eq!(client.ready["guilds"][0]["member_count"], 1000);
    // The whole list, in ten ranges of a hundred rows (the most one op 14 may ask).
    let ranges: Vec<Value> = (0..10).map(|n| json!([n * 100, n * 100 + 99])).collect();
    let mut channels = serde_json::Map::new();
    channels.insert(GENERAL.to_owned(), Value::Array(ranges));
    let mut subscriptions = serde_json::Map::new();
    subscriptions.insert(
        FORKED.to_owned(),
        json!({"member_list_channels": Value::Object(channels)}),
    );
    client
        .send(14, json!({"subscriptions": Value::Object(subscriptions)}))
        .await;
    let list = client.dispatch("GUILD_MEMBER_LIST_UPDATE").await;
    assert_eq!(list["member_count"], 1000);
    let worn: std::collections::BTreeSet<String> = list["ops"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|op| op["items"].as_array().cloned().unwrap_or_default())
        .filter_map(|item| {
            Some(
                item["member"]["cosmetics"]["nameplate"]["id"]
                    .as_str()?
                    .to_owned(),
            )
        })
        .collect();
    assert_eq!(worn.len(), 200);
    let wearers = list["ops"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|op| op["items"].as_array().cloned().unwrap_or_default())
        .filter(|item| item["member"].get("cosmetics").is_some())
        .count();
    assert_eq!(wearers, 200);
}

/// Every persona's READY says the server has member cosmetics, not only the first one's (the
/// real server says it in every session's): the second login of `cosmetics_accounts` sees it.
#[tokio::test(flavor = "multi_thread")]
async fn every_personas_ready_says_member_cosmetics() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_accounts");
    let first = Client::connect(&server).await;
    let answer: Value = reqwest::Client::new()
        .post(format!("{}api/v1/auth/login", server.instance_url))
        .json(&json!({
            "login": fluxer_devserver::SECOND_LOGIN,
            "password": fluxer_devserver::DEMO_PASSWORD,
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = answer["token"].as_str().expect("demo2 signs in").to_owned();
    let second = Client::connect_with(&server, token).await;
    assert_ne!(first.ready["user"]["id"], second.ready["user"]["id"]);
    for ready in [&first.ready, &second.ready] {
        assert!(
            ready["gateway_features"]
                .as_array()
                .is_some_and(|features| features.contains(&json!("member_cosmetics"))),
            "{}",
            ready["gateway_features"]
        );
    }
    // On upstream, neither says it.
    let server = DevServer::spawn(&fixtures(), "multi");
    let ready = Client::connect(&server).await.ready;
    assert!(
        !ready["gateway_features"]
            .as_array()
            .is_some_and(|features| features.contains(&json!("member_cosmetics")))
    );
}

/// Leaving a community takes its banners off wherever the user wears them (the fork's
/// `source_left` clearing job), with a `GUILD_MEMBER_UPDATE`; other banners stay on.
#[tokio::test(flavor = "multi_thread")]
async fn leaving_the_source_community_takes_its_banners_off() {
    let server = DevServer::spawn(&fixtures(), "cosmetics");
    let api = Api::new(&server).await;
    let mut client = Client::connect(&server).await;
    // "Harbour lights" of "Second Guild", worn in "Forked".
    let (status, body) = api
        .put(
            &format!("/guilds/{FORKED}/members/@me/cosmetics"),
            json!({"nameplate_id": HARBOUR, "name_font_id": SANS}),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let worn = client.guild_dispatch("GUILD_MEMBER_UPDATE", FORKED).await;
    assert_eq!(worn["cosmetics"]["nameplate"]["id"], HARBOUR);

    let (status, body) = api
        .call(
            reqwest::Method::DELETE,
            &format!("/users/@me/guilds/{SECOND}"),
            None,
        )
        .await;
    assert_eq!(status, 204, "{body}");
    let cleared = client.guild_dispatch("GUILD_MEMBER_UPDATE", FORKED).await;
    assert_eq!(cleared["user"]["id"], ME);
    assert_eq!(cleared["cosmetics"]["nameplate"], Value::Null, "{cleared}");
    assert_eq!(cleared["cosmetics"]["name_font"]["id"], SANS, "{cleared}");
    // relay, a member of "Second Guild" still, keeps it.
    let list = client.member_list(FORKED, GENERAL, 99).await;
    assert_eq!(
        row(&list, RELAY).unwrap()["cosmetics"]["nameplate"]["id"],
        HARBOUR
    );
    let mine = &row(&list, ME).unwrap()["cosmetics"];
    assert_eq!(mine["nameplate"], Value::Null, "{mine}");
    assert_eq!(mine["name_font"]["id"], SANS, "{mine}");
}

/// What a member wears reaches the other sessions' member lists as the real gateway sends it:
/// a `GUILD_MEMBER_LIST_UPDATE` after the `GUILD_MEMBER_UPDATE`, to a session subscribed to
/// the guild's list; and a member in voice carries it in `READY`'s voice states.
#[tokio::test(flavor = "multi_thread")]
async fn member_lists_and_voice_states_carry_what_members_wear() {
    let server = DevServer::spawn(&fixtures(), "cosmetics");
    let api = Api::new(&server).await;
    let mut client = Client::connect(&server).await;
    let in_voice: Vec<&Value> = client.ready["guilds"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|guild| guild["id"] == FORKED)
        .flat_map(|guild| guild["voice_states"].as_array().into_iter().flatten())
        .filter_map(|state| state.get("member"))
        .collect();
    let ada = in_voice
        .iter()
        .find(|member| member["user"]["id"] == ADA)
        .expect("ada is in voice");
    assert_eq!(ada["cosmetics"]["nameplate"]["id"], AURORA, "{ada}");
    assert_eq!(ada["cosmetics"]["name_font"]["id"], SANS, "{ada}");
    assert!(
        in_voice
            .iter()
            .filter(|member| member["user"]["id"] != ADA && member["user"]["id"] != GRACE)
            .all(|member| member.get("cosmetics").is_none()),
        "{in_voice:?}"
    );

    let list = client.member_list(FORKED, GENERAL, 99).await;
    assert!(row(&list, ME).unwrap().get("cosmetics").is_none());
    let (status, body) = api
        .put(
            &format!("/guilds/{FORKED}/members/@me/cosmetics"),
            json!({"nameplate_id": TIDE}),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let update = client.dispatch("GUILD_MEMBER_LIST_UPDATE").await;
    assert_eq!(update["guild_id"], FORKED);
    assert_eq!(
        row(&update, ME).unwrap()["cosmetics"]["nameplate"]["id"],
        TIDE,
        "{update}"
    );
    // Nothing changes for a guild the session's list is not of.
    let (status, body) = api
        .put(
            &format!("/guilds/{SECOND}/members/@me/cosmetics"),
            json!({"nameplate_id": TIDE}),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let _ = client.guild_dispatch("GUILD_MEMBER_UPDATE", SECOND).await;
    assert!(
        client
            .seen
            .iter()
            .all(|(t, _)| t != "GUILD_MEMBER_LIST_UPDATE"),
        "{:?}",
        client.seen
    );
}
