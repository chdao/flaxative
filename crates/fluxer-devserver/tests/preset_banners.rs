//! Preset name banners on the devserver (preset banners spec §7.3): the capability only in
//! `cosmetics_presets` (and `cosmetics_presets_off`), members' presets in payloads, the wear
//! routes' `preset` with the fork's one-of rule (spec §4.3), `GET …/members/@me/cosmetics`, the
//! reset, "everywhere" and the standing choice, the feature off for one user, and the request
//! log. Nothing here leaves the loopback interface.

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
}

async fn discovery(server: &DevServer) -> Value {
    reqwest::get(format!("{}api/.well-known/fluxer", server.instance_url))
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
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
const LINUS: &str = "1554240000000000005";
const HEDY: &str = "1554240000000000006";
const GRACE: &str = "1554240000000000004";
const BOB: &str = "1554240000000000015";
const MALLORY: &str = "1554240000000000016";
/// The picture "Dunes".
const DUNES: &str = "1560000000000000102";

async fn server_user(api: &Api) -> String {
    let (_, me) = api.get("/users/@me").await;
    me["id"].as_str().expect("id").to_owned()
}

fn mine(guild: &str) -> String {
    format!("/guilds/{guild}/members/@me/cosmetics")
}

/// `(status, code, the field error's path)` of a refusal.
fn refusal(status: u16, body: &Value) -> (u16, Option<String>, Option<String>) {
    let path = body["errors"][0]["path"].as_str().map(str::to_owned);
    (status, body["code"].as_str().map(str::to_owned), path)
}

#[tokio::test(flavor = "multi_thread")]
async fn discovery_and_ready_advertise_it() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_presets");
    let features = discovery(&server).await["features"].clone();
    assert_eq!(features["preset_banners"], true);
    assert_eq!(features["flag_banners"], true);
    let typed: fluxer_proto::models::WellKnown =
        serde_json::from_value(discovery(&server).await).unwrap();
    assert!(typed.preset_banners());
    let client = Client::connect(&server).await;
    let listed = client.ready["gateway_features"].as_array().unwrap();
    assert!(listed.contains(&json!("preset_banners")), "{listed:?}");
    let typed: fluxer_proto::ReadyPayload = serde_json::from_value(client.ready.clone()).unwrap();
    assert!(typed.preset_banners());
    // Off for one user is still advertised: the fork's discovery says "on for someone".
    let server = DevServer::spawn(&fixtures(), "cosmetics_presets_off");
    assert_eq!(discovery(&server).await["features"]["preset_banners"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn not_when_the_key_is_false() {
    for scenario in ["cosmetics", "cosmetics_personal", "cosmetics_flags"] {
        let server = DevServer::spawn(&fixtures(), scenario);
        assert!(
            discovery(&server).await["features"]
                .get("preset_banners")
                .is_none(),
            "{scenario}"
        );
        let client = Client::connect(&server).await;
        let listed = client.ready["gateway_features"].as_array().unwrap();
        assert!(!listed.contains(&json!("preset_banners")), "{scenario}");
        // The routes ignore `preset`, as an old server does: a malformed one too.
        let api = Api::new(&server).await;
        for preset in [json!("ocean"), json!("OCEAN"), json!(7)] {
            let (status, member) = api.put(&mine(FORKED), json!({"preset": preset})).await;
            assert_eq!(status, 200, "{scenario}: {member}");
            assert!(
                member.get("cosmetics").is_none() || member["cosmetics"].get("preset").is_none(),
                "{scenario}: {member}"
            );
        }
        let (_, mine) = api.get(&mine(FORKED)).await;
        assert!(mine.get("preset").is_none(), "{scenario}: {mine}");
        assert!(mine.get("preset_displayed").is_none(), "{scenario}: {mine}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn wear_clear_keep() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_presets");
    let api = Api::new(&server).await;
    let mut client = Client::connect(&server).await;
    let me = server_user(&api).await;
    // Wear a banner first: the preset does not change `nameplate`.
    let (_, before) = api.put(&mine(FORKED), json!({"nameplate_id": DUNES})).await;
    let nameplate = before["cosmetics"]["nameplate"].clone();
    assert_eq!(nameplate["id"], DUNES);
    let _ = client.member_update(FORKED, &me).await;
    let (status, member) = api.put(&mine(FORKED), json!({"preset": "ocean"})).await;
    assert_eq!(status, 200, "{member}");
    assert_eq!(member["cosmetics"]["preset"], "ocean");
    assert_eq!(member["cosmetics"]["nameplate"], nameplate);
    let update = client.member_update(FORKED, &me).await;
    assert_eq!(update["cosmetics"]["preset"], "ocean");
    // Absent keeps it.
    let (_, member) = api.put(&mine(FORKED), json!({"name_font_id": null})).await;
    assert_eq!(member["cosmetics"]["preset"], "ocean");
    // `null` clears it, and only it.
    let (_, member) = api.put(&mine(FORKED), json!({"preset": null})).await;
    assert!(member["cosmetics"].get("preset").is_none(), "{member}");
    assert_eq!(member["cosmetics"]["nameplate"], nameplate);
    // A member wearing only a preset.
    let (_, _) = api.put(&mine(FORKED), json!({"nameplate_id": null})).await;
    let (_, member) = api.put(&mine(FORKED), json!({"preset": "pearl"})).await;
    assert_eq!(
        member["cosmetics"],
        json!({"nameplate": null, "name_font": null, "preset": "pearl"})
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unlisted_code_is_refused() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_presets");
    let api = Api::new(&server).await;
    for preset in [
        json!("zz_future"),
        json!("OCEAN"),
        json!("a"),
        json!(7),
        json!({}),
        json!("seventeen_letters"),
    ] {
        let (status, body) = api.put(&mine(FORKED), json!({"preset": preset})).await;
        assert_eq!(
            refusal(status, &body),
            (
                400,
                Some("INVALID_FORM_BODY".to_owned()),
                Some("preset".to_owned())
            ),
            "{preset}: {body}"
        );
        let (status, body) = api
            .put("/users/@me/cosmetics/everywhere", json!({"preset": preset}))
            .await;
        assert_eq!(status, 400, "{preset}: {body}");
    }
    // Every code of the fork's list is taken.
    let codes: Vec<String> = serde_json::from_str(
        &std::fs::read_to_string(fixtures().join("cosmetics/presets/codes.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(codes.len(), 20);
    for code in &codes {
        let (status, member) = api.put(&mine(FORKED), json!({"preset": code})).await;
        assert_eq!(status, 200, "{code}: {member}");
        assert_eq!(member["cosmetics"]["preset"], json!(code));
    }
}

/// What the user wears in "Forked" after `body`, starting from `start`: `(flag, preset)` as
/// `GET …/members/@me/cosmetics` reports them.
async fn after(api: &Api, start: Value, body: Value) -> (u16, Value, Value) {
    let (status, _) = api
        .put(&mine(FORKED), json!({"flag": null, "preset": null}))
        .await;
    assert_eq!(status, 200);
    let (status, _) = api.put(&mine(FORKED), start).await;
    assert_eq!(status, 200);
    let (status, _) = api.put(&mine(FORKED), body).await;
    let (_, mine) = api.get(&mine(FORKED)).await;
    (status, mine["flag"].clone(), mine["preset"].clone())
}

#[tokio::test(flavor = "multi_thread")]
async fn one_of_flag_and_preset() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_presets");
    let api = Api::new(&server).await;
    let flag = || json!({"flag": "JP"});
    let preset = || json!({"preset": "ember"});
    // Spec §4.3, row by row, from a worn flag and from a worn preset.
    for start in [flag(), preset()] {
        // A preset (no flag key, or `flag: null`): the preset, no flag.
        for body in [
            json!({"preset": "dusk"}),
            json!({"preset": "dusk", "flag": null}),
        ] {
            assert_eq!(
                after(&api, start.clone(), body.clone()).await,
                (200, Value::Null, json!("dusk")),
                "{start} then {body}"
            );
        }
        // A flag (no preset key, or `preset: null`): the flag, no preset.
        for body in [json!({"flag": "SE"}), json!({"flag": "SE", "preset": null})] {
            assert_eq!(
                after(&api, start.clone(), body.clone()).await,
                (200, json!("SE"), Value::Null),
                "{start} then {body}"
            );
        }
        // Both codes: refused, nothing changes.
        let body = json!({"flag": "SE", "preset": "dusk"});
        let worn = if start == flag() {
            (json!("JP"), Value::Null)
        } else {
            (Value::Null, json!("ember"))
        };
        assert_eq!(
            after(&api, start.clone(), body.clone()).await,
            (400, worn.0.clone(), worn.1.clone()),
            "{start} then {body}"
        );
        let (status, refused) = api.put(&mine(FORKED), body.clone()).await;
        assert_eq!(
            refusal(status, &refused),
            (
                400,
                Some("INVALID_FORM_BODY".to_owned()),
                Some("preset".to_owned())
            )
        );
        let (status, _) = api.put("/users/@me/cosmetics/everywhere", body).await;
        assert_eq!(status, 400);
        // `null` alone clears only its own.
        let (status, flag_after, preset_after) =
            after(&api, start.clone(), json!({"preset": null})).await;
        assert_eq!((status, flag_after), (200, worn.0.clone()), "{start}");
        assert_eq!(preset_after, Value::Null, "{start}");
        let (status, flag_after, preset_after) =
            after(&api, start.clone(), json!({"flag": null})).await;
        assert_eq!((status, preset_after), (200, worn.1.clone()), "{start}");
        assert_eq!(flag_after, Value::Null, "{start}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_get_reports_it() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_presets");
    let api = Api::new(&server).await;
    let (_, mine_before) = api.get(&mine(FORKED)).await;
    assert_eq!(
        (
            mine_before["preset"].clone(),
            mine_before["preset_displayed"].clone()
        ),
        (Value::Null, json!(true))
    );
    api.put(&mine(FORKED), json!({"preset": "ocean"})).await;
    let (_, answer) = api.get(&mine(FORKED)).await;
    assert_eq!(
        (answer["preset"].clone(), answer["preset_displayed"].clone()),
        (json!("ocean"), json!(true))
    );
    // It reads as the fork's answer.
    let typed: fluxer_proto::models::MyGuildCosmetics = serde_json::from_value(answer).unwrap();
    assert_eq!(
        typed.preset.map(|code| code.as_str().to_owned()),
        Some("ocean".to_owned())
    );
    assert_eq!(typed.preset_displayed, Some(true));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_reset_clears_it_with_the_banner() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_presets");
    let api = Api::new(&server).await;
    let me = server_user(&api).await;
    let reset = |body: Value| {
        let api = &api;
        let me = me.clone();
        async move {
            let (status, _) = api
                .call(
                    reqwest::Method::DELETE,
                    &format!("/guilds/{FORKED}/members/{me}/cosmetics"),
                    Some(body),
                )
                .await;
            assert_eq!(status, 204);
            api.get(&mine(FORKED)).await.1["preset"].clone()
        }
    };
    // The font alone, or the flag alone, keeps it.
    api.put(&mine(FORKED), json!({"preset": "ocean"})).await;
    assert_eq!(reset(json!({"name_font": true})).await, json!("ocean"));
    assert_eq!(reset(json!({"flag": true})).await, json!("ocean"));
    assert_eq!(
        reset(json!({"personal_nameplate": true})).await,
        json!("ocean")
    );
    // The banner takes it off: no new field.
    assert_eq!(reset(json!({"nameplate": true})).await, Value::Null);
    // So does an empty body.
    api.put(&mine(FORKED), json!({"preset": "ocean"})).await;
    assert_eq!(reset(json!({})).await, Value::Null);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_scenario_loads_and_its_members_carry_their_presets() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_presets");
    let mut client = Client::connect(&server).await;
    let list = client.member_list(FORKED, GENERAL, 99).await;
    let cosmetics = |user: &str| {
        row(&list, user)
            .unwrap_or_else(|| panic!("{user} is listed"))
            .get("cosmetics")
            .cloned()
            .unwrap_or(Value::Null)
    };
    // ada: ocean over her own banner (the fallback).
    let ada = cosmetics(ADA);
    assert_eq!(ada["preset"], "ocean");
    assert_eq!(ada["nameplate"]["personal"], true);
    assert!(ada.get("flag").is_none(), "{ada}");
    assert_eq!(cosmetics(GRACE)["preset"], "gold");
    assert_eq!(
        cosmetics(LINUS),
        json!({"nameplate": null, "name_font": null, "preset": "carbon"})
    );
    assert_eq!(
        cosmetics(BOB),
        json!({"nameplate": null, "name_font": null, "preset": "starfield"})
    );
    // mallory: a code no client draws, over the picture "Dunes".
    let mallory = cosmetics(MALLORY);
    assert_eq!(mallory["preset"], "zz_future");
    assert_eq!(mallory["nameplate"]["id"], DUNES);
    // Zoé keeps her flag, relay her picture.
    assert_eq!(cosmetics(ZOE)["flag"], "CA-QC");
    assert!(cosmetics(ZOE).get("preset").is_none());
    let relay = cosmetics(RELAY);
    assert!(
        relay.get("preset").is_none() && relay.get("flag").is_none(),
        "{relay}"
    );
    assert!(relay["nameplate"]["id"].is_string(), "{relay}");
    // hedy wears ember, but preset banners are off for her: none is sent, and she wears
    // nothing else.
    assert_eq!(cosmetics(HEDY), Value::Null);
    // READY's members (the typed READY reads every one).
    let typed: fluxer_proto::ReadyPayload = serde_json::from_value(client.ready.clone()).unwrap();
    assert!(typed.preset_banners());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_request_log_records_preset_saves() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_presets");
    let api = Api::new(&server).await;
    server.request_log().clear();
    api.put(&mine(FORKED), json!({"preset": "ocean", "flag": null}))
        .await;
    let entries = server.request_log().entries();
    let saves: Vec<_> = entries
        .iter()
        .filter(|seen| {
            seen.method == "PUT"
                && seen.path == format!("/api/v1/guilds/{FORKED}/members/@me/cosmetics")
        })
        .collect();
    assert_eq!(saves.len(), 1);
    assert_eq!(
        saves[0].body,
        Some(json!({"preset": "ocean", "flag": null}))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn everywhere_and_the_standing_choice_keep_one() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_presets");
    let api = Api::new(&server).await;
    let mut client = Client::connect(&server).await;
    // The scenario's invite back into "Quiet Room": joining it again gets the standing choice.
    let code = "quietroom";
    // A standing flag first, everywhere.
    let (status, first) = api
        .put("/users/@me/cosmetics/everywhere", json!({"flag": "JP"}))
        .await;
    assert_eq!(status, 202);
    let (status, _) = api
        .call(
            reqwest::Method::DELETE,
            &format!("/users/@me/guilds/{QUIET}"),
            None,
        )
        .await;
    assert_eq!(status, 204);
    // Then a preset everywhere: the preset alone in every community, the flag gone.
    let (status, answer) = api
        .put(
            "/users/@me/cosmetics/everywhere",
            json!({"preset": "sunset"}),
        )
        .await;
    assert_eq!(status, 202, "{answer}");
    // Every community but the one left.
    assert_eq!(
        answer["guild_count"].as_u64(),
        first["guild_count"].as_u64().map(|count| count - 1),
        "{answer}"
    );
    let (_, forked) = api.get(&mine(FORKED)).await;
    assert_eq!(
        (forked["flag"].clone(), forked["preset"].clone()),
        (Value::Null, json!("sunset"))
    );
    // Joined again: the standing choice is the preset alone.
    let (status, _) = api
        .call(reqwest::Method::POST, &format!("/invites/{code}"), None)
        .await;
    assert_eq!(status, 200);
    let created = loop {
        let created = client.dispatch("GUILD_CREATE").await;
        if created["id"] == QUIET {
            break created;
        }
    };
    let me = server_user(&api).await;
    let member = created["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|member| member["user"]["id"] == me.as_str())
        .unwrap();
    assert_eq!(member["cosmetics"]["preset"], "sunset", "{member}");
    assert!(member["cosmetics"].get("flag").is_none(), "{member}");
    // And the reverse: a flag everywhere clears the preset there and in the standing choice.
    let (status, _) = api
        .put("/users/@me/cosmetics/everywhere", json!({"flag": "SE"}))
        .await;
    assert_eq!(status, 202);
    for guild in [FORKED, QUIET] {
        let (_, here) = api.get(&mine(guild)).await;
        assert_eq!(
            (here["flag"].clone(), here["preset"].clone()),
            (json!("SE"), Value::Null),
            "{guild}"
        );
    }
    // `null` everywhere clears it everywhere.
    api.put("/users/@me/cosmetics/everywhere", json!({"preset": "gold"}))
        .await;
    let (status, _) = api
        .put("/users/@me/cosmetics/everywhere", json!({"preset": null}))
        .await;
    assert_eq!(status, 202);
    for guild in [FORKED, QUIET] {
        let (_, here) = api.get(&mine(guild)).await;
        assert_eq!(here["preset"], Value::Null, "{guild}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn off_for_the_user_refuses_and_hides() {
    let server = DevServer::spawn(&fixtures(), "cosmetics_presets_off");
    let api = Api::new(&server).await;
    for path in [mine(FORKED), "/users/@me/cosmetics/everywhere".to_owned()] {
        let (status, refused) = api.put(&path, json!({"preset": "ocean"})).await;
        assert_eq!(
            (status, refused["code"].as_str()),
            (403, Some("MISSING_PERMISSIONS")),
            "{path}"
        );
    }
    // An unlisted code is still a bad body first.
    let (status, _) = api.put(&mine(FORKED), json!({"preset": "zz_future"})).await;
    assert_eq!(status, 400);
    // Clearing is always allowed; flags still work.
    let (status, _) = api.put(&mine(FORKED), json!({"preset": null})).await;
    assert_eq!(status, 200);
    let (status, member) = api.put(&mine(FORKED), json!({"flag": "JP"})).await;
    assert_eq!(
        (status, member["cosmetics"]["flag"].clone()),
        (200, json!("JP"))
    );
    let (_, answer) = api.get(&mine(FORKED)).await;
    assert_eq!(
        (answer["preset"].clone(), answer["preset_displayed"].clone()),
        (Value::Null, json!(false))
    );
}
