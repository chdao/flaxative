//! Game icons (game icons client plan Task 4, spec §8): the `game_icons` scenario advertises
//! the capability, accepts `steam_app_id` in op 3 and publishes the fixture icon of a known
//! id to watchers, answers the own lookup `POST /game-icons/steam/lookup` and serves the
//! fixture WebPs at `game-icons/steam/<hash>.webp`, with the fault cases of
//! `game_icons_faults`. It never imitates Steam. Nothing here leaves the loopback interface.

use std::num::NonZeroU32;
use std::path::PathBuf;
use std::time::Duration;

use fluxer_api::ApiClient;
use fluxer_devserver::DevServer;
use fluxer_devserver::images::{game_icon_fixture_files, game_icon_picture};
use fluxer_proto::models::{GameIcon, IconHash, IconSource};
use futures_util::{SinkExt, StreamExt};
use image::{GenericImageView, ImageFormat};
use secrecy::SecretString;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use uuid::Uuid;

const STEP: Duration = Duration::from_secs(15);
/// The "Forked" guild and its `#general`.
const FORKED: &str = "1554245914976059392";
const GENERAL: &str = "1554245923565993984";
/// The fixture hashes of the table in `src/game_icons.rs`.
const QUEST_HASH: &str = "3f9c0a7d12e4b8a6";
const RACER_HASH: &str = "5b2e81c4d09f3a77";
const RACE_HASH: &str = "7d4a0c9e1b2f6385";
const BIG_HASH: &str = "9e13b7a5c2d40f68";
const WIDE_HASH: &str = "a0c6e2f4b1d39857";
const NOT_WEBP_HASH: &str = "c3f1a9d7e5b20486";
const OFF_HOST_HASH: &str = "e8d6b4a2c0f19735";
/// #1523: "Example Quest"'s cover picture, "Example Glider"'s icon and its broken cover.
const QUEST_COVER_HASH: &str = "6a1e5c3b9d07f24e";
const GLIDER_HASH: &str = "4c8e2a6f0b1d3957";
const GLIDER_COVER_HASH: &str = "d2b0f8e6a4c13579";
/// 2026-11-21T18:30:00Z, the start time of the fixtures, and an hour later.
const START: u64 = 1_795_285_800_000;
const NOW: u64 = START + 3_600_000;

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn token() -> String {
    let text = std::fs::read_to_string(fixtures().join("rest/login_ok.json")).unwrap();
    let login: Value = serde_json::from_str(&text).unwrap();
    login["token"].as_str().unwrap().to_owned()
}

fn api(server: &DevServer) -> ApiClient {
    ApiClient::new(server.instance_url.clone(), Uuid::nil()).with_token(SecretString::from(token()))
}

fn app_id(id: u32) -> NonZeroU32 {
    NonZeroU32::new(id).unwrap()
}

fn icon(hash: &str) -> GameIcon {
    GameIcon {
        source: IconSource::Steam,
        hash: IconHash::parse(hash).unwrap(),
        cover: None,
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

/// `POST /game-icons/steam/lookup` with `body`, raw: status and JSON answer.
async fn lookup_raw(server: &DevServer, body: Value, token: Option<&str>) -> (u16, Value) {
    let mut request = reqwest::Client::new()
        .post(format!(
            "{}api/v1/game-icons/steam/lookup",
            server.instance_url
        ))
        .json(&body);
    if let Some(token) = token {
        request = request.header("authorization", token);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    let body = response.json().await.unwrap_or(Value::Null);
    (status, body)
}

/// `GET {media}/game-icons/steam/<hash>.webp?size=32`: status, content type, cache control,
/// body.
async fn media(server: &DevServer, hash: &str) -> (u16, String, String, Vec<u8>) {
    let response = reqwest::get(format!(
        "{}media/game-icons/steam/{hash}.webp?size=32",
        server.instance_url
    ))
    .await
    .unwrap();
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned()
    };
    let content_type = header("content-type");
    let cache = header("cache-control");
    let status = response.status().as_u16();
    (
        status,
        content_type,
        cache,
        response.bytes().await.unwrap().to_vec(),
    )
}

/// One gateway session over a plain WebSocket, in plain JSON.
struct Client {
    ws: WebSocketStream<TcpStream>,
    ready: Value,
}

impl Client {
    async fn connect(server: &DevServer) -> Self {
        let port = server.instance_url.port().unwrap();
        let stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let (ws, _) =
            tokio_tungstenite::client_async(format!("ws://127.0.0.1:{port}/gateway"), stream)
                .await
                .unwrap();
        let mut client = Self {
            ws,
            ready: Value::Null,
        };
        assert_eq!(client.frame().await["op"], 10);
        client
            .send(2, json!({"token": token(), "properties": {}}))
            .await;
        loop {
            let frame = client.frame().await;
            if frame["op"] == 0 && frame["t"] == "READY" {
                client.ready = frame["d"].clone();
                return client;
            }
        }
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

    /// Subscribes `#general`'s member list (Forked) and returns the first update, as text.
    async fn member_list(&mut self) -> String {
        let mut channels = serde_json::Map::new();
        channels.insert(GENERAL.to_owned(), json!([[0, 99]]));
        let mut subscriptions = serde_json::Map::new();
        subscriptions.insert(
            FORKED.to_owned(),
            json!({"member_list_channels": Value::Object(channels)}),
        );
        self.send(14, json!({"subscriptions": Value::Object(subscriptions)}))
            .await;
        loop {
            let frame = self.frame().await;
            if frame["op"] == 0 && frame["t"] == "GUILD_MEMBER_LIST_UPDATE" {
                return frame["d"].to_string();
            }
        }
    }

    /// Sends an op 3 and waits (a heartbeat round trip) until the server has handled it.
    async fn op3(&mut self, d: Value) {
        self.send(3, d).await;
        self.send(1, Value::Null).await;
        loop {
            if self.frame().await["op"] == 11 {
                return;
            }
        }
    }
}

fn playing(entry: Value) -> Value {
    json!({"status": "online", "afk": false, "mobile": false, "custom_status": null,
        "activities": [entry]})
}

/// The `activities` of the last presence a watcher got.
fn last_activities(server: &DevServer) -> Value {
    let published = server.presence().published();
    published.last().expect("nothing was published")["activities"].clone()
}

#[tokio::test]
async fn discovery_and_ready_advertise_game_icons_only_when_configured() {
    let server = DevServer::spawn(&fixtures(), "game_icons");
    assert_eq!(discovery(&server).await["features"]["game_icons"], true);
    let client = Client::connect(&server).await;
    let features = client.ready["gateway_features"].as_array().unwrap().clone();
    assert!(features.contains(&json!("game_icons")), "{features:?}");
    assert!(
        features.contains(&json!("presence_activities")),
        "{features:?}"
    );

    let server = DevServer::spawn(&fixtures(), "activity");
    assert_eq!(discovery(&server).await["features"].get("game_icons"), None);
    let client = Client::connect(&server).await;
    let features = client.ready["gateway_features"].as_array().unwrap().clone();
    assert!(!features.contains(&json!("game_icons")), "{features:?}");
}

#[tokio::test]
async fn ready_carries_the_fixture_icons() {
    // ada (a friend: READY's presences) plays 1000001 with its icon; in the member list,
    // grace plays 1000002 with its own.
    let server = DevServer::spawn(&fixtures(), "game_icons");
    let mut client = Client::connect(&server).await;
    let text = client.ready.to_string();
    assert!(text.contains(QUEST_HASH), "ada's icon");
    assert!(
        !text.contains("steam_app_id"),
        "the id is never republished"
    );
    let list = client.member_list().await;
    assert!(list.contains(QUEST_HASH), "ada's icon");
    assert!(list.contains(RACER_HASH), "grace's icon");
    assert!(!list.contains("steam_app_id"));
}

#[tokio::test]
async fn op3_steam_app_id_publishes_icon_to_watchers() {
    let server = DevServer::spawn(&fixtures(), "game_icons");
    server.presence().set_clock_ms(Some(NOW));
    let mut client = Client::connect(&server).await;
    client
        .op3(playing(
            json!({"type": 0, "name": "Example Quest", "started_at": START,
            "steam_app_id": 1_000_001}),
        ))
        .await;
    assert_eq!(
        last_activities(&server),
        json!([{"type": 0, "name": "Example Quest", "started_at": START,
            "icon": {"source": "steam", "hash": QUEST_HASH, "cover": QUEST_COVER_HASH}}])
    );
    // A client-sent `icon` is always dropped; a bad id drops only the key.
    for id in [
        json!(0),
        json!(-1),
        json!(4_294_967_296_u64),
        json!("1000001"),
    ] {
        client
            .op3(playing(
                json!({"type": 0, "name": format!("Bad {id}"), "steam_app_id": id,
                "icon": {"source": "steam", "hash": QUEST_HASH}}),
            ))
            .await;
        assert_eq!(
            last_activities(&server),
            json!([{"type": 0, "name": format!("Bad {id}")}]),
            "{id}"
        );
    }
}

#[tokio::test]
async fn unknown_id_publishes_no_icon() {
    let server = DevServer::spawn(&fixtures(), "game_icons");
    let mut client = Client::connect(&server).await;
    for id in [1_000_007_u32, 4_242_420] {
        client
            .op3(playing(
                json!({"type": 0, "name": format!("Game {id}"), "steam_app_id": id}),
            ))
            .await;
        assert_eq!(
            last_activities(&server),
            json!([{"type": 0, "name": format!("Game {id}")}])
        );
    }
}

#[tokio::test]
async fn without_flag_steam_app_id_is_dropped() {
    let server = DevServer::spawn(&fixtures(), "activity");
    let mut client = Client::connect(&server).await;
    client
        .op3(playing(
            json!({"type": 0, "name": "Example Quest", "steam_app_id": 1_000_001}),
        ))
        .await;
    assert_eq!(
        last_activities(&server),
        json!([{"type": 0, "name": "Example Quest"}])
    );
}

#[tokio::test]
async fn lookup_route_answers_icon_null_and_404() {
    let server = DevServer::spawn(&fixtures(), "game_icons");
    let client = api(&server);
    assert_eq!(
        client.own_game_icon(app_id(1_000_001)).await.unwrap().icon,
        Some(icon(QUEST_HASH).with_cover(IconHash::parse(QUEST_COVER_HASH).unwrap()))
    );
    assert_eq!(
        client.own_game_icon(app_id(1_000_009)).await.unwrap().icon,
        Some(icon(GLIDER_HASH).with_cover(IconHash::parse(GLIDER_COVER_HASH).unwrap()))
    );
    assert_eq!(
        client.own_game_icon(app_id(1_000_002)).await.unwrap().icon,
        Some(icon(RACER_HASH))
    );
    // A Steam game without an icon, and one the table does not know: null.
    for id in [1_000_007, 4_242_420] {
        assert_eq!(client.own_game_icon(app_id(id)).await.unwrap().icon, None);
        let (status, body) = lookup_raw(&server, json!({"app_id": id}), Some(&token())).await;
        assert_eq!((status, body), (200, json!({"icon": null})));
    }
    // A bad id is a 400; no token a 401.
    for bad in [
        json!({"app_id": 0}),
        json!({"app_id": "1"}),
        json!({}),
        json!([]),
    ] {
        let (status, _) = lookup_raw(&server, bad.clone(), Some(&token())).await;
        assert_eq!(status, 400, "{bad}");
    }
    let (status, _) = lookup_raw(&server, json!({"app_id": 1_000_001}), None).await;
    assert_eq!(status, 401);
    // The id never travels in the URL: the old path shape is no route.
    let response = reqwest::get(format!(
        "{}api/v1/game-icons/steam/1000001",
        server.instance_url
    ))
    .await
    .unwrap();
    assert_eq!(response.status().as_u16(), 404);

    // A server without the flag: the route is unknown (404), which the client reads as none.
    let server = DevServer::spawn(&fixtures(), "activity");
    let (status, _) = lookup_raw(&server, json!({"app_id": 1_000_001}), Some(&token())).await;
    assert_eq!(status, 404);
    assert_eq!(
        api(&server)
            .own_game_icon(app_id(1_000_001))
            .await
            .unwrap()
            .icon,
        None
    );
}

#[tokio::test]
async fn media_route_serves_fixture_webp() {
    let server = DevServer::spawn(&fixtures(), "game_icons");
    let (status, content_type, cache, body) = media(&server, QUEST_HASH).await;
    assert_eq!(status, 200);
    assert_eq!(content_type, "image/webp");
    assert_eq!(cache, "public, max-age=31536000");
    assert_eq!(
        body,
        std::fs::read(fixtures().join("game-icons/q.webp")).unwrap()
    );
    let decoded = image::load_from_memory_with_format(&body, ImageFormat::WebP).unwrap();
    assert_eq!(decoded.dimensions(), (32, 32));
    // An unknown hash, a bad name: 404.
    for hash in ["0000000000000000", "3F9C0A7D12E4B8A6", "q", "../q"] {
        let (status, ..) = media(&server, hash).await;
        assert_eq!(status, 404, "{hash}");
    }
    // A server without the flag serves none.
    let server = DevServer::spawn(&fixtures(), "activity");
    let (status, ..) = media(&server, QUEST_HASH).await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn race_icon_is_404_then_200_after_2s() {
    let server = DevServer::spawn(&fixtures(), "game_icons");
    let clock = server.game_icons_script();
    // The race's lookup answers null and its file is 404 until 2 s after the first request.
    assert_eq!(
        api(&server)
            .own_game_icon(app_id(1_000_003))
            .await
            .unwrap()
            .icon,
        None
    );
    assert_eq!(media(&server, RACE_HASH).await.0, 404);
    clock.advance_clock(Duration::from_millis(1_900));
    assert_eq!(media(&server, RACE_HASH).await.0, 404);
    clock.advance_clock(Duration::from_millis(100));
    let (status, content_type, _, body) = media(&server, RACE_HASH).await;
    assert_eq!((status, content_type.as_str()), (200, "image/webp"));
    assert_eq!(
        body,
        std::fs::read(fixtures().join("game-icons/race.webp")).unwrap()
    );
    assert_eq!(
        api(&server)
            .own_game_icon(app_id(1_000_003))
            .await
            .unwrap()
            .icon,
        Some(icon(RACE_HASH))
    );
}

#[tokio::test]
async fn fault_icons_are_served_as_they_are() {
    // The faults the client must refuse are served verbatim, labelled WebP.
    let server = DevServer::spawn(&fixtures(), "game_icons_faults");
    for (id, hash, file) in [
        (1_000_004, BIG_HASH, "big.webp"),
        (1_000_005, WIDE_HASH, "wide.webp"),
        (1_000_006, NOT_WEBP_HASH, "not-webp.webp"),
    ] {
        assert_eq!(
            api(&server).own_game_icon(app_id(id)).await.unwrap().icon,
            Some(icon(hash))
        );
        let (status, content_type, _, body) = media(&server, hash).await;
        assert_eq!(
            (status, content_type.as_str()),
            (200, "image/webp"),
            "{file}"
        );
        assert_eq!(
            body,
            std::fs::read(fixtures().join("game-icons").join(file)).unwrap()
        );
    }
    // Its members wear the fault icons.
    let mut client = Client::connect(&server).await;
    assert!(client.ready.to_string().contains(BIG_HASH), "ada, a friend");
    let list = client.member_list().await;
    for hash in [BIG_HASH, WIDE_HASH, NOT_WEBP_HASH, RACE_HASH] {
        assert!(list.contains(hash), "{hash}");
    }
}

#[test]
fn fixture_icons_have_their_sizes() {
    let dir = fixtures().join("game-icons");
    for name in ["q.webp", "r.webp", "race.webp", "g.webp"] {
        let bytes = std::fs::read(dir.join(name)).unwrap();
        assert!(
            bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP",
            "{name}"
        );
        let decoded = image::load_from_memory_with_format(&bytes, ImageFormat::WebP).unwrap();
        assert_eq!(decoded.dimensions(), (32, 32), "{name}");
    }
    let big = std::fs::read(dir.join("big.webp")).unwrap();
    assert!(big.len() > 131_072, "{}", big.len());
    assert!(big.starts_with(b"RIFF") && &big[8..12] == b"WEBP");
    // Its header says 32×32 (VP8X canvas, minus one, 24-bit little endian).
    assert_eq!(&big[12..16], b"VP8X");
    assert_eq!(
        (&big[24..27], &big[27..30]),
        (&[31, 0, 0][..], &[31, 0, 0][..])
    );
    let wide = std::fs::read(dir.join("wide.webp")).unwrap();
    let decoded = image::load_from_memory_with_format(&wide, ImageFormat::WebP).unwrap();
    assert_eq!(decoded.dimensions(), (48, 32));
    let png = std::fs::read(dir.join("not-webp.webp")).unwrap();
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    // The generator draws what is checked in (its encoder is not asked to be byte-stable:
    // only the sizes are compared).
    for (name, bytes) in game_icon_fixture_files() {
        let on_disk = std::fs::read(dir.join(name)).unwrap();
        assert_eq!(on_disk.len() > 131_072, bytes.len() > 131_072, "{name}");
    }
    assert_eq!(
        game_icon_picture('Q', [0x3b, 0x82, 0xf6]).dimensions(),
        (32, 32)
    );
    // #1523: the cover picture is a 128 px square WebP, under the client's 128 KiB cap.
    let cover = std::fs::read(dir.join("q-cover.webp")).unwrap();
    assert!(cover.len() < 131_072, "{}", cover.len());
    let decoded = image::load_from_memory_with_format(&cover, ImageFormat::WebP).unwrap();
    assert_eq!(decoded.dimensions(), (128, 128));
}

/// #1523: the scenario serves covers for some games and not others: Quest's cover is served,
/// Racer has none (its icon alone, as an older server), Glider's cover always fails while its
/// icon is served, and hedy's hand-added game has no icon at all.
#[tokio::test]
async fn covers_for_some_games_one_failing() {
    let server = DevServer::spawn(&fixtures(), "game_icons");
    let mut client = Client::connect(&server).await;
    let list = client.member_list().await;
    assert!(list.contains(QUEST_COVER_HASH), "ada's cover");
    assert!(list.contains(GLIDER_COVER_HASH), "linus's cover");
    assert!(list.contains(GLIDER_HASH), "linus's icon");
    let (status, content_type, _, body) = media(&server, QUEST_COVER_HASH).await;
    assert_eq!((status, content_type.as_str()), (200, "image/webp"));
    assert_eq!(
        body,
        std::fs::read(fixtures().join("game-icons/q-cover.webp")).unwrap()
    );
    let (status, ..) = media(&server, GLIDER_HASH).await;
    assert_eq!(status, 200, "the glider's icon is served");
    for _ in 0..3 {
        let (status, ..) = media(&server, GLIDER_COVER_HASH).await;
        assert_eq!(status, 500, "the glider's cover always fails");
    }
    // Racer's icon carries no cover.
    let (status, body) = lookup_raw(&server, json!({"app_id": 1_000_002}), Some(&token())).await;
    assert_eq!(status, 200);
    assert_eq!(
        body,
        json!({"icon": {"source": "steam", "hash": RACER_HASH}})
    );
    // Without the capability no cover is served either.
    let server = DevServer::spawn(&fixtures(), "activity");
    let (status, ..) = media(&server, QUEST_COVER_HASH).await;
    assert_eq!(status, 404);
}

/// Rewrites `fixtures/game-icons/*` from the generator:
/// `FLUXER_REGENERATE_FIXTURES=1 cargo test -p fluxer-devserver --test game_icons -- --ignored regenerate`.
/// Without the variable it writes nothing: the CI's pass of the `#[ignore]`d tests runs it.
#[test]
#[ignore = "rewrites the checked-in fixture icons with FLUXER_REGENERATE_FIXTURES=1"]
fn regenerate_game_icon_fixtures() {
    if std::env::var_os("FLUXER_REGENERATE_FIXTURES").is_none() {
        println!("FLUXER_REGENERATE_FIXTURES is not set: nothing rewritten");
        return;
    }
    let dir = fixtures().join("game-icons");
    for (name, bytes) in game_icon_fixture_files() {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
}

#[tokio::test]
async fn other_session_racer_publishes_its_icon() {
    // The signed-in user's phone plays "Example Racer" (`phone-plays-racer`).
    let server = DevServer::spawn(&fixtures(), "game_icons");
    let _client = Client::connect(&server).await;
    server.presence().trigger("phone-plays-racer").unwrap();
    assert_eq!(
        last_activities(&server),
        json!([{"type": 0, "name": "Example Racer",
            "icon": {"source": "steam", "hash": RACER_HASH}}])
    );
}

/// The `PRESENCE_UPDATE`s of the scenario's timeline, as a session gets them, until `count`.
async fn timeline_presences(client: &mut Client, count: usize) -> Vec<Value> {
    let mut updates = Vec::new();
    while updates.len() < count {
        let frame = client.frame().await;
        if frame["op"] == 0 && frame["t"] == "PRESENCE_UPDATE" {
            updates.push(frame["d"].clone());
        }
    }
    updates
}

#[tokio::test]
async fn scripted_update_keeps_ada_icon() {
    // `activity`'s three-second update (ada turns dnd, "heads down", no time) arrives in
    // `game_icons` too, and ada keeps her icon Q: a client of `--devserver game_icons` shows
    // two members' icons, Q and R, and hedy's glyph, all the way.
    let server = DevServer::spawn(&fixtures(), "game_icons");
    let mut client = Client::connect(&server).await;
    let update = timeline_presences(&mut client, 1).await.remove(0);
    assert_eq!(update["user"]["id"], "1554240000000000002");
    assert_eq!(update["status"], "dnd");
    assert_eq!(update["custom_status"]["text"], "heads down");
    assert_eq!(
        update["activities"],
        json!([{"type": 0, "name": "Example Quest",
            "icon": {"source": "steam", "hash": QUEST_HASH, "cover": QUEST_COVER_HASH}}])
    );
    // `activity` itself is unchanged: its update has no icon.
    let server = DevServer::spawn(&fixtures(), "activity");
    let mut client = Client::connect(&server).await;
    let update = timeline_presences(&mut client, 1).await.remove(0);
    assert_eq!(update["user"]["id"], "1554240000000000002");
    assert!(!update.to_string().contains("icon"), "{update}");
}

#[tokio::test]
async fn faults_keep_their_icons_and_relay_goes_off_host() {
    // `game_icons_faults` has no scripted update of its own (ada keeps the oversized icon),
    // and relay's icon is a redirect off the media host.
    let server = DevServer::spawn(&fixtures(), "game_icons_faults");
    let mut client = Client::connect(&server).await;
    let list = client.member_list().await;
    assert!(list.contains(OFF_HOST_HASH), "relay");
    let quiet = tokio::time::timeout(Duration::from_secs(4), async {
        timeline_presences(&mut client, 1).await
    })
    .await;
    assert!(quiet.is_err(), "a scripted PRESENCE_UPDATE: {quiet:?}");
    assert_eq!(
        api(&server)
            .own_game_icon(app_id(1_000_008))
            .await
            .unwrap()
            .icon,
        Some(icon(OFF_HOST_HASH))
    );
    // The file is a 302 to `localhost` on the same port, which nothing is asked for here.
    let port = server.instance_url.port().unwrap();
    let response = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
        .get(format!(
            "{}media/game-icons/steam/{OFF_HOST_HASH}.webp?size=32",
            server.instance_url
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 302);
    assert_eq!(
        response.headers()["location"].to_str().unwrap(),
        format!("http://localhost:{port}/media/game-icons/steam/off-host.webp")
    );
    let log = server.request_log();
    assert!(
        !log.entries()
            .iter()
            .any(|seen| seen.path.ends_with("/off-host.webp")),
        "the target was never asked for"
    );
}

#[tokio::test]
async fn hostile_scenario_sends_its_three_icons() {
    let server = DevServer::spawn(&fixtures(), "game_icons_hostile");
    let mut client = Client::connect(&server).await;
    let updates = timeline_presences(&mut client, 3).await;
    let icons: Vec<(String, Value)> = updates
        .iter()
        .map(|update| {
            (
                update["user"]["username"].as_str().unwrap().to_owned(),
                update["activities"][0]["icon"].clone(),
            )
        })
        .collect();
    assert_eq!(
        icons,
        [
            (
                "ada".to_owned(),
                json!({"source": "steam", "hash": "../../x"})
            ),
            (
                "grace".to_owned(),
                json!({"source": "epic", "hash": QUEST_HASH})
            ),
            (
                "hedy".to_owned(),
                json!({"source": "steam", "hash": "0123456789abcdef",
                    "url": "https://evil.example/a.webp", "size": 4096})
            ),
        ]
    );
    // The extras' hash has no file.
    assert_eq!(media(&server, "0123456789abcdef").await.0, 404);
}

#[tokio::test]
async fn upstream_scenario_serves_icons_without_the_capability() {
    // `game_icons_upstream`: the same presences, icons included, from a server without game
    // icons: no capability, no lookup, no file, and `steam_app_id` dropped.
    let server = DevServer::spawn(&fixtures(), "game_icons_upstream");
    assert_eq!(discovery(&server).await["features"].get("game_icons"), None);
    let mut client = Client::connect(&server).await;
    let features = client.ready["gateway_features"].as_array().unwrap().clone();
    assert!(!features.contains(&json!("game_icons")), "{features:?}");
    assert!(features.contains(&json!("presence_activities")));
    let list = client.member_list().await;
    assert!(list.contains(QUEST_HASH) && list.contains(RACER_HASH));
    let (status, _) = lookup_raw(&server, json!({"app_id": 1_000_001}), Some(&token())).await;
    assert_eq!(status, 404);
    assert_eq!(media(&server, QUEST_HASH).await.0, 404);
    client
        .op3(playing(
            json!({"type": 0, "name": "Example Quest", "steam_app_id": 1_000_001}),
        ))
        .await;
    assert_eq!(
        last_activities(&server),
        json!([{"type": 0, "name": "Example Quest"}])
    );
}
