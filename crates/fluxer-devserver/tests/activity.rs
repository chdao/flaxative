//! Game activity in presence (game activity plan, Task 10; *spikes §1.4*): the `activities`
//! of Identify's `presence` and of op 3, held per session, validated as the server branch
//! validates them, flattened over the user's sessions and published in every presence object;
//! the capability flag in discovery and READY, switched by the scenario's
//! `[activity] presence_activities`. The gateway is spoken to with a plain WebSocket so that
//! any JSON can be sent. Nothing here leaves the loopback interface.

use std::path::PathBuf;
use std::time::Duration;

use fluxer_devserver::{ActivityStep, DevServer, PresenceWatch};
use fluxer_proto::{Snowflake, UserStatus};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

const STEP: Duration = Duration::from_secs(15);
/// The "Forked" guild and its `#general`.
const FORKED: &str = "1554245914976059392";
const GENERAL: &str = "1554245923565993984";
const ADA: &str = "1554240000000000002";
const RELAY: &str = "1554240000000000003";
const GRACE: &str = "1554240000000000004";
const LINUS: &str = "1554240000000000005";
const HEDY: &str = "1554240000000000006";
/// 2026-11-21T18:30:00Z, the start time of the fixtures.
const START: u64 = 1_795_285_800_000;
/// The scenario clock the tests pin: an hour after [`START`].
const NOW: u64 = START + 3_600_000;
const DAY: u64 = 86_400_000;

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn token() -> String {
    let text = std::fs::read_to_string(fixtures().join("rest/login_ok.json")).unwrap();
    let login: Value = serde_json::from_str(&text).unwrap();
    login["token"].as_str().unwrap().to_owned()
}

async fn discovery(server: &DevServer) -> Value {
    reqwest::get(format!("{}api/.well-known/fluxer", server.instance_url))
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

fn game(name: &str, started_at: Option<u64>) -> Value {
    let mut entry = json!({"type": 0, "name": name});
    if let Some(at) = started_at {
        entry["started_at"] = json!(at);
    }
    entry
}

/// An op 3 `d`; `activities` only when given.
fn op3(status: &str, activities: Option<Value>) -> Value {
    let mut d = json!({"status": status, "afk": false, "mobile": false, "custom_status": null});
    if let Some(activities) = activities {
        d["activities"] = activities;
    }
    d
}

/// One gateway session over a plain WebSocket, in plain JSON.
struct Client {
    ws: WebSocketStream<TcpStream>,
    ready: Value,
    /// Dispatches received while waiting for something else: `(t, d)`.
    seen: Vec<(String, Value)>,
}

impl Client {
    /// HELLO, IDENTIFY (with `presence` when given), READY.
    async fn connect(server: &DevServer, presence: Option<Value>) -> Self {
        let url = format!(
            "ws://127.0.0.1:{}/gateway",
            server.instance_url.port().unwrap()
        );
        let stream = TcpStream::connect(("127.0.0.1", server.instance_url.port().unwrap()))
            .await
            .unwrap();
        let (ws, _) = tokio_tungstenite::client_async(url, stream).await.unwrap();
        let mut client = Self {
            ws,
            ready: Value::Null,
            seen: Vec::new(),
        };
        let hello = client.frame().await;
        assert_eq!(hello["op"], 10);
        let mut identify = json!({"token": token(), "properties": {}});
        if let Some(presence) = presence {
            identify["presence"] = presence;
        }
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

    /// Sends an op 3 and waits until the server has handled it.
    async fn op3(&mut self, d: Value) {
        self.send(3, d).await;
        self.sync().await;
    }

    /// A heartbeat round trip: everything sent before it has been handled.
    async fn sync(&mut self) {
        self.send(1, Value::Null).await;
        loop {
            let frame = self.frame().await;
            match frame["op"].as_u64() {
                Some(11) => return,
                Some(0) => self.seen.push((
                    frame["t"].as_str().unwrap_or_default().to_owned(),
                    frame["d"].clone(),
                )),
                _ => {}
            }
        }
    }

    /// Subscribes `#general`'s member list and returns the first update.
    async fn member_list(&mut self) -> Value {
        let mut channels = serde_json::Map::new();
        channels.insert(GENERAL.to_owned(), json!([[0, 99]]));
        let mut subscriptions = serde_json::Map::new();
        subscriptions.insert(
            FORKED.to_owned(),
            json!({"member_list_channels": Value::Object(channels)}),
        );
        self.send(14, json!({"subscriptions": Value::Object(subscriptions)}))
            .await;
        self.dispatch("GUILD_MEMBER_LIST_UPDATE").await
    }
}

/// The `activities` of the last presence a watcher got.
fn last_activities(watch: &PresenceWatch) -> Value {
    let published = watch.published();
    let last = published.last().expect("nothing was published");
    last.get("activities")
        .cloned()
        .expect("the presence has no activities")
}

async fn activity_server() -> (DevServer, PresenceWatch) {
    let server = DevServer::spawn(&fixtures(), "activity");
    let watch = server.presence();
    watch.set_clock_ms(Some(NOW));
    (server, watch)
}

/// The member rows of a member list update, by user id.
fn rows(update: &Value) -> Vec<(String, Value)> {
    update["ops"][0]["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| {
            let member = item.get("member")?;
            Some((
                member["user"]["id"].as_str()?.to_owned(),
                member["presence"].clone(),
            ))
        })
        .collect()
}

#[tokio::test]
async fn omitted_keeps() {
    let (server, watch) = activity_server().await;
    let identify = op3("online", Some(json!([game("Example Quest", Some(START))])));
    let mut client = Client::connect(&server, Some(identify)).await;
    assert_eq!(
        last_activities(&watch),
        json!([game("Example Quest", Some(START))])
    );

    // Another status, no key: the game stays.
    client.op3(op3("idle", None)).await;
    let last = watch.published().pop().unwrap();
    assert_eq!(last["status"], "idle");
    assert_eq!(
        last["activities"],
        json!([game("Example Quest", Some(START))])
    );
}

#[tokio::test]
async fn empty_and_null_clear() {
    let (server, watch) = activity_server().await;
    let mut client = Client::connect(&server, None).await;
    for clear in [json!([]), Value::Null] {
        client
            .op3(op3("online", Some(json!([game("Example Quest", None)]))))
            .await;
        assert_eq!(
            last_activities(&watch),
            json!([game("Example Quest", None)])
        );
        client.op3(op3("online", Some(clear.clone()))).await;
        assert_eq!(last_activities(&watch), json!([]), "{clear}");
    }
}

#[tokio::test]
async fn second_session_without_key_changes_nothing() {
    let (server, watch) = activity_server().await;
    let mut client = Client::connect(&server, None).await;
    client
        .op3(op3(
            "online",
            Some(json!([game("Example Quest", Some(START))])),
        ))
        .await;
    let before = watch.published().len();

    watch
        .run(&ActivityStep::OtherSessionPresence {
            session: "phone".to_owned(),
            presence: op3("online", None),
        })
        .unwrap();
    assert_eq!(watch.published().len(), before);
    assert_eq!(
        last_activities(&watch),
        json!([game("Example Quest", Some(START))])
    );
    // Not an op 3 of the client's sessions.
    assert_eq!(watch.ops().len(), 1);
}

#[tokio::test]
async fn second_session_activity_flattens_by_order() {
    let (server, watch) = activity_server().await;
    let mut client = Client::connect(&server, None).await;
    client
        .op3(op3("online", Some(json!([game("Example Quest", None)]))))
        .await;

    let phone = |activities: Value| ActivityStep::OtherSessionPresence {
        session: "phone".to_owned(),
        presence: op3("online", Some(activities)),
    };
    // The session that set its activities last wins.
    watch
        .run(&phone(json!([game("Example Racer", None)])))
        .unwrap();
    assert_eq!(
        last_activities(&watch),
        json!([game("Example Racer", None)])
    );
    client
        .op3(op3("online", Some(json!([game("Example Farm", None)]))))
        .await;
    assert_eq!(last_activities(&watch), json!([game("Example Farm", None)]));
    // The same input again is no change: it does not make the phone the latest.
    let before = watch.published().len();
    watch
        .run(&phone(json!([game("Example Racer", None)])))
        .unwrap();
    assert_eq!(watch.published().len(), before);
    assert_eq!(last_activities(&watch), json!([game("Example Farm", None)]));
    // A new one does.
    watch
        .run(&phone(json!([game("Example Golf", None)])))
        .unwrap();
    assert_eq!(last_activities(&watch), json!([game("Example Golf", None)]));
    // The phone's session ends: the desktop's activity again.
    watch
        .run(&ActivityStep::EndSession {
            session: "phone".to_owned(),
        })
        .unwrap();
    assert_eq!(last_activities(&watch), json!([game("Example Farm", None)]));
    // The scenario's steps by name.
    assert!(watch.step_names().contains(&"phone-plays".to_owned()));
    watch.trigger("phone-plays").unwrap();
    assert_eq!(
        last_activities(&watch),
        json!([game("Example Quest", Some(START))])
    );
    watch.trigger("phone-ends").unwrap();
    assert_eq!(last_activities(&watch), json!([game("Example Farm", None)]));
    assert!(watch.trigger("no-such-step").is_err());
}

#[tokio::test]
async fn invalid_array_follows_w3() {
    let (server, watch) = activity_server().await;
    let long = "x".repeat(129);
    // 65 characters, 130 UTF-16 code units.
    let wide = "🎮".repeat(65);
    let invalid = [
        json!("Example Quest"),
        json!({"type": 0, "name": "Example Quest"}),
        json!(5),
        json!([game("Example Quest", None), game("Example Racer", None)]),
        json!(["Example Quest"]),
        json!([{"name": "Example Quest"}]),
        json!([{"type": -1, "name": "Example Quest"}]),
        json!([{"type": 0.5, "name": "Example Quest"}]),
        json!([{"type": "0", "name": "Example Quest"}]),
        json!([{"type": 0}]),
        json!([{"type": 0, "name": 7}]),
        json!([{"type": 0, "name": ""}]),
        json!([{"type": 0, "name": "  \u{c}\u{202e} "}]),
        json!([{"type": 0, "name": long}]),
        json!([{"type": 0, "name": wide}]),
        json!([{"type": 0, "name": "Example Quest", "started_at": "1795285800000"}]),
        json!([{"type": 0, "name": "Example Quest", "started_at": -1}]),
        json!([{"type": 0, "name": "Example Quest", "started_at": 1.5}]),
        // Another type is dropped, which leaves nothing.
        json!([{"type": 2, "name": "Example Song"}]),
    ];
    let mut status = "online";
    for value in invalid {
        // A connection per case: five op 3s per 20 s each.
        let mut client = Client::connect(&server, None).await;
        client
            .op3(op3("online", Some(json!([game("Example Quest", None)]))))
            .await;
        assert_eq!(
            last_activities(&watch),
            json!([game("Example Quest", None)])
        );
        // The rest of the op 3 applies whatever happens to `activities`.
        status = if status == "online" { "dnd" } else { "online" };
        client.op3(op3(status, Some(value.clone()))).await;
        let last = watch.published().pop().unwrap();
        assert_eq!(last["activities"], json!([]), "{value}");
        assert_eq!(last["status"], status, "{value}");
    }

    // Accepted: the name normalised, unknown members not kept, 128 code units.
    let accepted = [
        (
            json!([{"type": 0, "name": " \u{202e}Example\u{c} Quest ", "details": "x"}]),
            json!([game("Example Quest", None)]),
        ),
        (
            json!([{"type": 0, "name": "🎮".repeat(64), "started_at": null}]),
            json!([game(&"🎮".repeat(64), None)]),
        ),
    ];
    let mut client = Client::connect(&server, None).await;
    for (input, stored) in accepted {
        client.op3(op3("online", Some(input))).await;
        assert_eq!(last_activities(&watch), stored);
    }
}

#[tokio::test]
async fn time_out_of_range_follows_w4() {
    let (server, watch) = activity_server().await;
    let cases = [
        // Up to 24 h ahead: clamped to the scenario clock.
        (
            Some(NOW + 1_000),
            Some(json!([game("Example Quest", Some(NOW))])),
        ),
        (
            Some(NOW + DAY),
            Some(json!([game("Example Quest", Some(NOW))])),
        ),
        (Some(NOW + DAY + 1), None),
        (
            Some(NOW - 365 * DAY),
            Some(json!([game("Example Quest", Some(NOW - 365 * DAY))])),
        ),
        (Some(NOW - 365 * DAY - 1), None),
        (
            Some(START),
            Some(json!([game("Example Quest", Some(START))])),
        ),
    ];
    for (at, stored) in cases {
        // A connection per case: five op 3s per 20 s each.
        let mut client = Client::connect(&server, None).await;
        // Something else first, so that every case is a change.
        client
            .op3(op3("online", Some(json!([game("Example Farm", None)]))))
            .await;
        client
            .op3(op3("online", Some(json!([game("Example Quest", at)]))))
            .await;
        assert_eq!(
            last_activities(&watch),
            stored.unwrap_or_else(|| json!([])),
            "{at:?}"
        );
    }
    // No time and a null time are both "none", published without the member.
    let mut client = Client::connect(&server, None).await;
    client
        .op3(op3(
            "online",
            Some(json!([{"type": 0, "name": "Example Quest", "started_at": null}])),
        ))
        .await;
    let activities = last_activities(&watch);
    assert_eq!(activities, json!([game("Example Quest", None)]));
    assert!(activities[0].get("started_at").is_none());
}

#[tokio::test]
async fn published_in_each_presence_object() {
    let (server, watch) = activity_server().await;
    let mut client = Client::connect(&server, None).await;

    // READY: the flag, and the friends' presences with their activities.
    assert_eq!(
        client.ready["gateway_features"],
        json!(["presence_activities"])
    );
    let ada = client.ready["presences"]
        .as_array()
        .unwrap()
        .iter()
        .find(|presence| presence["user"]["id"] == ADA)
        .unwrap()
        .clone();
    assert_eq!(
        ada["activities"],
        json!([game("Example Quest", Some(START))])
    );

    // Member list rows.
    let update = client.member_list().await;
    let members = rows(&update);
    let row = |user: &str| {
        members
            .iter()
            .find(|(id, _)| id == user)
            .map(|(_, presence)| presence.clone())
            .unwrap()
    };
    assert_eq!(
        row(ADA)["activities"],
        json!([game("Example Quest", Some(START))])
    );
    assert_eq!(
        row(GRACE)["activities"],
        json!([game("Example Racer", None)])
    );
    assert_eq!(row(HEDY)["activities"][0]["name"], "Example Farm");
    assert_eq!(row(HEDY)["custom_status"]["text"], "heads down");
    assert_eq!(row(LINUS)["activities"], json!([]));
    assert_eq!(row(LINUS)["custom_status"]["text"], "brb");
    // As the fixture has it: an entry of another type, for the lenient reader.
    assert_eq!(row(RELAY)["activities"][0]["type"], 2);
    for (user, presence) in &members {
        assert!(presence["activities"].is_array(), "{user}: {presence}");
    }

    // A member who goes offline: today's offline row, without the key.
    server
        .gateway()
        .set_member_status(LINUS.parse::<Snowflake>().unwrap(), UserStatus::Offline);
    let update = client.dispatch("GUILD_MEMBER_LIST_UPDATE").await;
    let linus = rows(&update)
        .into_iter()
        .find(|(id, _)| id == LINUS)
        .unwrap()
        .1;
    assert_eq!(
        linus,
        json!({"status": "offline", "mobile": false, "afk": false})
    );

    // The timeline's PRESENCE_UPDATE.
    let update = client.dispatch("PRESENCE_UPDATE").await;
    assert_eq!(update["user"]["id"], ADA);
    assert_eq!(update["activities"], json!([game("Example Quest", None)]));

    // What a watcher gets of the signed-in user.
    client
        .op3(op3(
            "online",
            Some(json!([game("Example Quest", Some(START))])),
        ))
        .await;
    let last = watch.published().pop().unwrap();
    assert_eq!(
        last["activities"],
        json!([game("Example Quest", Some(START))])
    );
    assert_eq!(last["status"], "online");
}

#[tokio::test]
async fn invisible_and_offline_publish_empty() {
    let (server, watch) = activity_server().await;
    let mut client = Client::connect(&server, None).await;
    client
        .op3(op3("online", Some(json!([game("Example Quest", None)]))))
        .await;
    client.op3(op3("invisible", None)).await;
    let last = watch.published().pop().unwrap();
    assert_eq!(last["status"], "offline");
    assert_eq!(last["activities"], json!([]));
    // Kept while invisible, shown again when visible (W10).
    client.op3(op3("online", None)).await;
    assert_eq!(
        last_activities(&watch),
        json!([game("Example Quest", None)])
    );
    // An invisible other session contributes none, even when it set its activities last.
    watch
        .run(&ActivityStep::OtherSessionPresence {
            session: "phone".to_owned(),
            presence: json!({"status": "invisible", "activities": [game("Example Racer", None)]}),
        })
        .unwrap();
    client.op3(op3("idle", None)).await;
    let last = watch.published().pop().unwrap();
    assert_eq!(last["status"], "idle");
    assert_eq!(last["activities"], json!([game("Example Quest", None)]));
}

#[tokio::test]
async fn gone_with_the_session() {
    let (server, watch) = activity_server().await;
    let mut desktop = Client::connect(
        &server,
        Some(op3("online", Some(json!([game("Example Quest", None)])))),
    )
    .await;
    desktop.sync().await;
    let laptop = Client::connect(
        &server,
        Some(op3("online", Some(json!([game("Example Racer", None)])))),
    )
    .await;
    assert_eq!(
        last_activities(&watch),
        json!([game("Example Racer", None)])
    );
    drop(laptop);
    let deadline = tokio::time::Instant::now() + STEP;
    while last_activities(&watch) != json!([game("Example Quest", None)]) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the ended session's activity stayed"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    desktop.sync().await;
}

#[tokio::test]
async fn sixth_op3_dropped() {
    let (server, watch) = activity_server().await;
    let mut client = Client::connect(&server, None).await;
    for turn in 1..=6 {
        let name = format!("Example Quest {turn}");
        client
            .send(3, op3("online", Some(json!([game(&name, None)]))))
            .await;
    }
    client.sync().await;
    assert_eq!(watch.ops().len(), 5);
    assert_eq!(
        last_activities(&watch),
        json!([game("Example Quest 5", None)])
    );
}

#[tokio::test]
async fn flag_off_ignores_key_and_publishes_none() {
    let server = DevServer::spawn(&fixtures(), "activity_unsupported");
    let watch = server.presence();
    let identify = op3("online", Some(json!([game("Example Quest", None)])));
    let mut client = Client::connect(&server, Some(identify)).await;
    assert!(client.ready.get("gateway_features").is_none());
    for presence in client.ready["presences"].as_array().unwrap() {
        assert!(presence.get("activities").is_none(), "{presence}");
    }
    client
        .op3(op3("dnd", Some(json!([game("Example Racer", None)]))))
        .await;
    // Recorded as sent, but nothing of it is published.
    assert_eq!(watch.ops()[0]["activities"][0]["name"], "Example Racer");
    let published = watch.published();
    assert_eq!(published.len(), 2);
    for presence in &published {
        assert!(presence.get("activities").is_none(), "{presence}");
    }
    let update = client.member_list().await;
    for (user, presence) in rows(&update) {
        assert!(presence.get("activities").is_none(), "{user}: {presence}");
    }
    let update = client.dispatch("PRESENCE_UPDATE").await;
    assert!(update.get("activities").is_none(), "{update}");
}

#[tokio::test]
async fn flag_in_discovery_follows_the_scenario() {
    for (scenario, flag) in [
        ("activity", Some(true)),
        ("activity_unsupported", None),
        ("basic", None),
        ("voice", None),
    ] {
        let server = DevServer::spawn(&fixtures(), scenario);
        let discovery = discovery(&server).await;
        assert_eq!(
            discovery["features"]
                .get("presence_activities")
                .and_then(Value::as_bool),
            flag,
            "{scenario}"
        );
    }
}

#[tokio::test]
async fn existing_scenarios_publish_what_they_did() {
    let server = DevServer::spawn(&fixtures(), "basic");
    let watch = server.presence();
    let mut client = Client::connect(&server, None).await;
    assert!(client.ready.get("gateway_features").is_none());
    // No rate limit and no activities: every op 3 is taken, none publishes the key.
    for turn in 0..7 {
        let status = if turn % 2 == 0 { "dnd" } else { "online" };
        client
            .send(3, op3(status, Some(json!([game("Example Quest", None)]))))
            .await;
    }
    client.sync().await;
    assert_eq!(watch.ops().len(), 7);
    let published = watch.published();
    assert_eq!(published.len(), 7);
    for presence in &published {
        let mut keys: Vec<&str> = presence
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(keys, ["afk", "custom_status", "mobile", "status", "user"]);
    }
    let update = client.member_list().await;
    for (user, presence) in rows(&update) {
        assert!(presence.get("activities").is_none(), "{user}: {presence}");
    }
}

/// `activity_groups` (#1536): the member list shows nine players of "Example Quest", three of
/// "Example Racer" (grace's without a start) and one each of "Example Glider" and "Example
/// Farm"; every quester with a start.
#[tokio::test]
async fn activity_groups_scenario_has_games_of_nine_three_and_one() {
    let server = DevServer::spawn(&fixtures(), "activity_groups");
    let mut client = Client::connect(&server, None).await;
    let update = client.member_list().await;
    let mut games: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for (user, presence) in rows(&update) {
        // Relay's "Example Song" is a type 2 entry of a newer server, not a game.
        let Some(activity) = presence["activities"]
            .get(0)
            .filter(|entry| entry["type"] == 0)
        else {
            continue;
        };
        if activity["name"] == "Example Quest" {
            assert!(activity["started_at"].is_u64(), "{user}: {activity}");
        }
        *games
            .entry(activity["name"].as_str().unwrap().to_owned())
            .or_default() += 1;
    }
    let games: Vec<(&str, usize)> = games.iter().map(|(name, n)| (name.as_str(), *n)).collect();
    assert_eq!(
        games,
        [
            ("Example Farm", 1),
            ("Example Glider", 1),
            ("Example Quest", 9),
            ("Example Racer", 3),
        ]
    );
}
